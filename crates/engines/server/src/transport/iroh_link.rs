//! Each stream carries one signed server request and one outcome. No LAN privileges.
use super::{
    ApiError, Ctx, ErrorCode, HANDSHAKE, MAX_CONNECTIONS, MAX_LINE, Outcome, ROUNDTRIP, Value,
    expired, failed, invalid,
};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, SecretKey,
    endpoint::{Connection, QuicTransportConfig, presets},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::{
    sync::{OnceCell, Semaphore},
    task::JoinSet,
    time::timeout,
};

const ALPN: &[u8] = b"amp-verse/rpc/1";
const STREAMS: usize = 4;
static IDS: LazyLock<Mutex<HashMap<PathBuf, Arc<String>>>> = LazyLock::new(Default::default);

struct Registration(PathBuf, Arc<String>);
impl Registration {
    fn install(ctx: &Ctx, id: EndpointId) -> Self {
        let registration = Self(ctx.data_dir(), Arc::new(id.to_string()));
        IDS.lock()
            .unwrap()
            .insert(registration.0.clone(), registration.1.clone());
        registration
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        let mut ids = IDS.lock().unwrap();
        if ids.get(&self.0).is_some_and(|id| Arc::ptr_eq(id, &self.1)) {
            ids.remove(&self.0);
        }
    }
}
pub(crate) fn local_id(ctx: &Ctx) -> Option<String> {
    IDS.lock()
        .unwrap()
        .get(&ctx.data_dir())
        .map(|id| id.as_ref().clone())
}

fn config() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(0u32.into())
        .max_concurrent_bidi_streams((STREAMS as u32).into())
        .receive_window((MAX_LINE as u32).into())
        .send_window(MAX_LINE as u64)
        .build()
}

pub(crate) async fn listen(ctx: Ctx, secret: [u8; 32]) -> Result<(), ApiError> {
    let endpoint = Endpoint::builder(presets::N0)
        .secret_key(SecretKey::from_bytes(&secret))
        .transport_config(config())
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .map_err(|_| failed())?;
    let _registration = Registration::install(&ctx, endpoint.id());
    let mut peers = JoinSet::new();
    let budget = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    while let Some(incoming) = endpoint.accept().await {
        while peers.try_join_next().is_some() {}
        if peers.len() >= MAX_CONNECTIONS {
            incoming.refuse();
            continue;
        }
        let ctx = ctx.clone();
        let budget = budget.clone();
        peers.spawn(async move {
            if let Ok(Ok(connection)) = timeout(HANDSHAKE, incoming).await {
                serve(connection, budget, move |packet| {
                    let ctx = ctx.clone();
                    async move { super::dispatch_iroh(&ctx, packet).await }
                })
                .await;
            }
        });
    }
    Err(failed())
}

async fn serve<F, Fut>(connection: Connection, budget: Arc<Semaphore>, dispatch: F)
where
    F: Fn(Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Outcome> + Send + 'static,
{
    let dispatch = Arc::new(dispatch);
    let mut streams = JoinSet::new();
    loop {
        let stream = tokio::select! {
            Some(_) = streams.join_next(), if !streams.is_empty() => continue,
            _ = tokio::time::sleep(Duration::from_secs(90)), if streams.is_empty() => break,
            result = connection.accept_bi(), if streams.len() < STREAMS => result,
        };
        let Ok((mut tx, mut rx)) = stream else { break };
        let Ok(permit) = budget.clone().try_acquire_owned() else {
            continue;
        };
        let dispatch = dispatch.clone();
        streams.spawn(async move {
            let _permit = permit;
            let _ = timeout(ROUNDTRIP, async {
                let Ok(Ok(bytes)) = timeout(HANDSHAKE, rx.read_to_end(MAX_LINE)).await else {
                    return;
                };
                let reply = match serde_json::from_slice::<Value>(&bytes) {
                    Ok(packet) => dispatch(packet).await,
                    Err(_) => Outcome::Error(invalid()),
                };
                let Ok(mut bytes) = serde_json::to_vec(&reply) else {
                    return;
                };
                if bytes.len() > MAX_LINE {
                    let Ok(error) = serde_json::to_vec(&Outcome::Error(invalid())) else {
                        return;
                    };
                    bytes = error;
                }
                if tx.write_all(&bytes).await.is_ok() {
                    let _ = tx.finish();
                }
            })
            .await;
        });
    }
    connection.close(0u32.into(), b"idle");
}

#[derive(Default)]
struct Client {
    endpoint: OnceCell<Endpoint>,
    peers: Mutex<HashMap<EndpointId, Connection>>,
}
static CLIENT: LazyLock<Client> = LazyLock::new(Default::default);

pub(super) fn connected(id: &str) -> bool {
    id.parse().is_ok_and(|id| CLIENT.live(id).is_some())
}

impl Client {
    fn live(&self, id: EndpointId) -> Option<Connection> {
        self.peers
            .lock()
            .unwrap()
            .get(&id)
            .filter(|c| c.close_reason().is_none())
            .cloned()
    }
    async fn connect(&self, addr: EndpointAddr) -> Result<Connection, ApiError> {
        let id = addr.id;
        if let Some(connection) = self.live(id) {
            return Ok(connection);
        }
        let endpoint = self
            .endpoint
            .get_or_try_init(|| async {
                Endpoint::builder(presets::N0)
                    .transport_config(config())
                    .bind()
                    .await
                    .map_err(|_| failed())
            })
            .await?;
        let connection = endpoint.connect(addr, ALPN).await.map_err(|_| failed())?;
        let mut peers = self.peers.lock().unwrap();
        peers.retain(|_, c| c.close_reason().is_none());
        if peers.len() < MAX_CONNECTIONS {
            peers.insert(id, connection.clone());
        }
        Ok(connection)
    }
    async fn exchange(&self, addr: EndpointAddr, packet: Value) -> Result<Value, ApiError> {
        let bytes = serde_json::to_vec(&packet).map_err(|_| invalid())?;
        if bytes.len() > MAX_LINE {
            return Err(invalid());
        }
        let conn = timeout(HANDSHAKE, self.connect(addr))
            .await
            .map_err(|_| expired())??;
        // Never replay a command after an ambiguous write or response failure.
        let (mut tx, mut rx) = conn.open_bi().await.map_err(|_| failed())?;
        tx.write_all(&bytes).await.map_err(|_| failed())?;
        tx.finish().map_err(|_| failed())?;
        let bytes = rx.read_to_end(MAX_LINE).await.map_err(|_| failed())?;
        match serde_json::from_slice::<Outcome>(&bytes).map_err(|_| invalid())? {
            Outcome::Ok(v) => Ok(v),
            Outcome::Error(e) => Err(e),
        }
    }
}

pub(crate) async fn send(id: &str, packet: Value) -> Result<Value, ApiError> {
    static ACTIVE: Semaphore = Semaphore::const_new(MAX_CONNECTIONS);
    let id = id.parse::<EndpointId>().map_err(|_| invalid())?;
    let _permit = ACTIVE
        .try_acquire()
        .map_err(|_| ApiError::new(ErrorCode::Busy, "All peer connections are busy."))?;
    timeout(ROUNDTRIP, CLIENT.exchange(EndpointAddr::new(id), packet))
        .await
        .map_err(|_| expired())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    async fn local() -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .clear_relay_transports()
            .clear_address_lookup()
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .transport_config(config())
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap()
    }
    #[tokio::test]
    async fn loopback_reuses_a_connection_and_propagates_denials() {
        let server = local().await;
        let profile = tempfile::tempdir().unwrap();
        let core = Arc::new(amp_engine_sdk::FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), profile.path().into());
        let old = Registration::install(&ctx, server.id());
        let active = Registration::install(&ctx, server.id());
        drop(old);
        assert_eq!(local_id(&ctx), Some(server.id().to_string()));
        drop(active);
        assert_eq!(local_id(&ctx), None);
        let addr = EndpointAddr::from_parts(
            server.id(),
            server
                .bound_sockets()
                .into_iter()
                .map(iroh::TransportAddr::Ip),
        );
        let client = Client::default();
        client.endpoint.set(local().await).unwrap();
        let task = tokio::spawn(async move {
            let peer = server.accept().await.unwrap().await.unwrap();
            serve(peer, Arc::new(Semaphore::new(2)), |request| async move {
                if request["deny"] == true {
                    Outcome::Error(ApiError::new(ErrorCode::Denied, "Denied"))
                } else {
                    Outcome::Ok(request)
                }
            })
            .await;
        });
        timeout(Duration::from_secs(15), async {
            assert!(client.live(addr.id).is_none());
            let data = json!({"request":1});
            assert_eq!(
                client.exchange(addr.clone(), data.clone()).await.unwrap(),
                data
            );
            assert!(client.live(addr.id).is_some());
            assert_eq!(
                client
                    .exchange(addr.clone(), json!({"deny":true}))
                    .await
                    .unwrap_err()
                    .code,
                ErrorCode::Denied
            );
            assert_eq!(
                client
                    .exchange(addr, json!("x".repeat(MAX_LINE)))
                    .await
                    .unwrap_err()
                    .code,
                ErrorCode::BadParams
            );
        })
        .await
        .unwrap();
        task.abort();
        client.endpoint.get().unwrap().close().await;
    }
}
