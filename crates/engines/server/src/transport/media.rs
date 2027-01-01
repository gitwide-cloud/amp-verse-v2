//! One signed read per QUIC stream. Only the small header is JSON on the wire.
use super::*;
use quinn::{
    Connection, Endpoint,
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
};
use tokio_rustls::rustls;
const ALPN: &[u8] = b"amp-audio/1";
const HEADER: usize = 4096;
const BLOCK: usize = 256 * 1024;

// QUIC Initial packets require this suite. Application traffic uses the existing TLS provider.
fn initial() -> rustls::quic::Suite {
    rustls::crypto::ring::cipher_suite::TLS13_AES_128_GCM_SHA256
        .tls13()
        .unwrap()
        .quic_suite()
        .unwrap()
}
// Both rustls endpoints check for the Initial suite. Keep it last so AMP peers
// negotiate one of the existing 256-bit suites for the stream.
fn media_provider() -> Arc<rustls::crypto::CryptoProvider> {
    let mut tls = provider();
    Arc::make_mut(&mut tls)
        .cipher_suites
        .push(rustls::crypto::ring::cipher_suite::TLS13_AES_128_GCM_SHA256);
    tls
}
pub(super) fn listen(addr: SocketAddr, cfg: ServerConfig) -> Result<Endpoint, ApiError> {
    let mut cfg = ServerConfig::builder_with_provider(media_provider())
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| failed())?
        .with_no_client_auth()
        .with_cert_resolver(cfg.cert_resolver.clone());
    cfg.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = QuicServerConfig::with_initial(Arc::new(cfg), initial()).map_err(|_| failed())?;
    let mut cfg = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    let mut transport = quinn::TransportConfig::default();
    transport
        .max_concurrent_uni_streams(0u8.into())
        .max_concurrent_bidi_streams(2u8.into())
        .datagram_receive_buffer_size(None);
    cfg.transport_config(Arc::new(transport));
    Endpoint::server(cfg, addr).map_err(|_| failed())
}
fn pack(mut result: Outcome) -> Result<Vec<u8>, ApiError> {
    let mut audio = Vec::new();
    if let Outcome::Ok(ref mut v) = result {
        let data = v
            .as_object_mut()
            .and_then(|m| m.remove("data"))
            .ok_or_else(invalid)?;
        audio = STANDARD
            .decode(data.as_str().ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
    }
    let mut buf = serde_json::to_vec(&result).map_err(|_| invalid())?;
    if buf.len() > HEADER || audio.len() > BLOCK {
        return Err(invalid());
    }
    buf.push(b'\n');
    buf.extend(audio);
    Ok(buf)
}
fn unpack(buf: &[u8]) -> Result<Value, ApiError> {
    let pos = buf
        .iter()
        .position(|b| *b == b'\n')
        .filter(|n| *n <= HEADER)
        .ok_or_else(invalid)?;
    let bytes = &buf[pos + 1..];
    if bytes.len() > BLOCK {
        return Err(invalid());
    }
    match serde_json::from_slice::<Outcome>(&buf[..pos]).map_err(|_| invalid())? {
        Outcome::Error(e) => Err(e),
        Outcome::Ok(mut v) => {
            let fields = v.as_object_mut().ok_or_else(invalid)?;
            fields.insert("data".into(), Value::String(STANDARD.encode(bytes)));
            Ok(v)
        }
    }
}
pub(super) async fn serve(endpoint: Endpoint, ctx: Ctx) {
    let mut jobs = JoinSet::new();
    loop {
        while jobs.try_join_next().is_some() {}
        if jobs.len() >= MAX_CONNECTIONS {
            jobs.join_next().await;
            continue;
        }
        let Some(incoming) = endpoint.accept().await else {
            break;
        };
        let ctx = ctx.clone();
        jobs.spawn(async move {
            let Ok(Ok(conn)) = timeout(HANDSHAKE, incoming).await else {
                return;
            };
            while let Ok(Ok((mut tx, mut rx))) =
                timeout(Duration::from_secs(30), conn.accept_bi()).await
            {
                let Ok(Ok(buf)) = timeout(HANDSHAKE, rx.read_to_end(HEADER)).await else {
                    break;
                };
                let Ok(packet) = serde_json::from_slice::<Value>(&buf) else {
                    break;
                };
                if packet["method"] != "stream" || packet["params"].get("sha256").is_some() {
                    break;
                }
                let reply = dispatch(&ctx, conn.remote_address(), packet).await;
                let Ok(bytes) = pack(reply) else { break };
                if !matches!(timeout(HANDSHAKE, tx.write_all(&bytes)).await, Ok(Ok(())))
                    || tx.finish().is_err()
                {
                    break;
                }
            }
        });
    }
}
async fn connect_media(addr: SocketAddr, cert: &str) -> Result<(Endpoint, Connection), ApiError> {
    let der = CertificateDer::from(decode_cert(cert)?);
    let mut roots = RootCertStore::empty();
    roots.add(der.clone()).map_err(|_| invalid())?;
    let mut cfg = ClientConfig::builder_with_provider(media_provider())
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| failed())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = QuicClientConfig::with_initial(Arc::new(cfg), initial()).map_err(|_| failed())?;
    let bind = if addr.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let mut endpoint =
        Endpoint::client(bind.parse().map_err(|_| invalid())?).map_err(|_| failed())?;
    endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
    let conn = endpoint
        .connect(addr, NAME)
        .map_err(|_| failed())?
        .await
        .map_err(|_| failed())?;
    let chain = conn
        .peer_identity()
        .and_then(|v| v.downcast::<Vec<CertificateDer<'static>>>().ok())
        .ok_or_else(invalid)?;
    if chain.first() != Some(&der) {
        return Err(invalid());
    }
    Ok((endpoint, conn))
}
#[derive(Default)]
pub(crate) struct Media {
    live: Option<(Endpoint, Connection)>,
    target: Option<(SocketAddr, String)>,
    retry: Option<std::time::Instant>,
    pub(crate) alternate: Option<SocketAddr>,
}
impl Media {
    pub(crate) async fn read(
        &mut self,
        addr: SocketAddr,
        cert: &str,
        packet: &Value,
    ) -> Result<Option<Value>, ApiError> {
        if self
            .target
            .as_ref()
            .is_none_or(|(a, c)| *a != addr || c != cert)
        {
            *self = Self {
                target: Some((addr, cert.into())),
                ..Default::default()
            };
        }
        if self
            .retry
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return Ok(None);
        }
        // Recheck LAN TLS when the QUIC retry window ends, even on TCP-only networks.
        self.alternate = None;
        if self
            .live
            .as_ref()
            .is_none_or(|(_, c)| c.close_reason().is_some())
        {
            let Ok(Ok(pair)) = timeout(Duration::from_millis(900), connect_media(addr, cert)).await
            else {
                self.retry = Some(std::time::Instant::now());
                return Ok(None);
            };
            self.live = Some(pair);
        }
        let conn = &self.live.as_ref().ok_or_else(failed)?.1;
        let req = serde_json::to_vec(packet).map_err(|_| invalid())?;
        if req.len() > HEADER {
            return Err(invalid());
        }
        let result = timeout(Duration::from_secs(15), async {
            let (mut tx, mut rx) = conn.open_bi().await.map_err(|_| failed())?;
            tx.write_all(&req).await.map_err(|_| failed())?;
            tx.finish().map_err(|_| failed())?;
            // Detect a dropped network promptly without cutting short a slow transfer.
            let reply = rx.read_to_end(BLOCK + HEADER + 1);
            tokio::pin!(reply);
            tokio::select! {
                result = &mut reply => result,
                ack = timeout(Duration::from_secs(3), tx.stopped()) => {
                    if !matches!(ack, Ok(Ok(None))) {
                        return Err(failed());
                    }
                    reply.await
                }
            }
            .map_err(|_| failed())
        })
        .await;
        match result {
            Ok(Ok(bytes)) => unpack(&bytes).map(Some),
            _ => {
                self.live = None;
                self.retry = Some(std::time::Instant::now());
                Ok(None)
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn pinned_audio_reuses_connection_with_binary_payload() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Arc::new(amp_engine_sdk::FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), tmp.path().into());
        let bytes = vec![255; BLOCK];
        let v = json!({"offset":0,"length":BLOCK,"data":STANDARD.encode(&bytes)});
        let frame = pack(Outcome::Ok(v.clone())).unwrap();
        assert!(frame.len() < BLOCK + 100 && frame.ends_with(&bytes));
        assert!(unpack(&frame[..3]).is_err());
        core.replies
            .lock()
            .unwrap()
            .insert("server.incoming".into(), Outcome::Ok(v.clone()));
        let (task, cert, addr) = super::super::listen(ctx, "127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let mut media = Media::default();
        let p = json!({"method":"stream","params":{"id":"tone","offset":0}});
        let wrong = STANDARD.encode(Identity::fresh().unwrap().cert);
        assert!(media.read(addr, &wrong, &p).await.unwrap().is_none());
        assert!(core.calls.lock().unwrap().is_empty());
        assert_eq!(media.read(addr, &cert, &p).await.unwrap(), Some(v.clone()));
        let cid = media.live.as_ref().unwrap().1.stable_id();
        media.alternate = Some(addr);
        media.retry = Some(std::time::Instant::now());
        assert!(media.read(addr, &cert, &p).await.unwrap().is_none());
        assert_eq!(media.alternate, Some(addr));
        media.retry = Some(std::time::Instant::now() - Duration::from_secs(61));
        assert_eq!(media.read(addr, &cert, &p).await.unwrap(), Some(v));
        assert_eq!(media.alternate, None);
        assert_eq!(media.live.as_ref().unwrap().1.stable_id(), cid);
        task.abort();
    }
}
