//! TLS 1.3 JSON Lines and Companion WebSockets. Device authentication belongs to server.incoming.
pub(crate) mod iroh_link;
pub(crate) mod media;

async fn dispatch_iroh(ctx: &Ctx, packet: Value) -> Outcome {
    ctx.ask(
        "server",
        "incoming",
        json!({"peer":super::IROH_PEER,"iroh":true,"packet":packet}),
    )
    .await
}

#[cfg(not(test))]
pub(super) fn endpoint_secret(dir: &std::path::Path) -> Result<[u8; 32], ApiError> {
    // The endpoint has its own seed, kept under the same protections as the server certificate.
    let _ = storage::identity(dir)?;
    let folder = dir
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or_else(failed)?
        .join("secrets/server-tls");
    let path = folder.join("iroh.seed");
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.len() == 32 => {
            storage::protect(&path, false)?;
            std::fs::read(path)
                .map_err(|_| failed())?
                .try_into()
                .map_err(|_| failed())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let file = tempfile::NamedTempFile::new_in(folder).map_err(|_| failed())?;
            storage::protect(file.path(), false)?;
            let seed = rand::random::<[u8; 32]>();
            std::io::Write::write_all(&mut file.as_file(), &seed).map_err(|_| failed())?;
            file.as_file().sync_all().map_err(|_| failed())?;
            file.persist_noclobber(path).map_err(|_| failed())?;
            Ok(seed)
        }
        _ => Err(failed()),
    }
}
use amp_engine_sdk::{ApiError, Ctx, ErrorCode, Outcome};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        ClientConfig, RootCertStore, ServerConfig,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName},
        version::TLS13,
    },
};
use tokio_tungstenite::{
    accept_hdr_async_with_config,
    tungstenite::{
        Message,
        handshake::server::{ErrorResponse, Request, Response},
        http::StatusCode,
        protocol::WebSocketConfig,
    },
};

#[expect(
    deprecated,
    reason = "This build explicitly selects Ring for TLS 1.3. Hybrid post-quantum groups are unavailable with Ring."
)]
pub(super) fn provider() -> Arc<tokio_rustls::rustls::crypto::CryptoProvider> {
    use tokio_rustls::rustls::CipherSuite;
    let mut provider = tokio_rustls::rustls::crypto::ring::default_provider();
    provider.cipher_suites.retain(|suite| {
        matches!(
            suite.suite(),
            CipherSuite::TLS13_AES_256_GCM_SHA384 | CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
        )
    });
    Arc::new(provider)
}

pub(super) const NAME: &str = "ampverse.local";
const MAX_LINE: usize = 1536 * 1024; // A 1 MiB source chunk expands in base64.
const MAX_CONNECTIONS: usize = 32;
const HANDSHAKE: Duration = Duration::from_secs(10);
const ROUNDTRIP: Duration = Duration::from_secs(125);

fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "The secure server connection failed.")
}
pub(super) fn disconnected(e: &ApiError) -> bool {
    (e.code == ErrorCode::Failed && e.message == failed().message)
        || (e.code == ErrorCode::Timeout && e.message == expired().message)
}
fn expired() -> ApiError {
    ApiError::new(
        ErrorCode::Timeout,
        "The secure server connection timed out.",
    )
}
fn invalid() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Invalid or oversized server packet.")
}

#[derive(Serialize, Deserialize)]
struct Identity {
    cert: Vec<u8>,
    key: Vec<u8>,
}
impl Identity {
    fn fresh() -> Result<Self, ApiError> {
        let pair =
            rcgen::generate_simple_self_signed(vec![NAME.to_owned()]).map_err(|_| failed())?;
        Ok(Self {
            cert: pair.cert.der().to_vec(),
            key: pair.key_pair.serialize_der(),
        })
    }
}

pub(super) mod storage {
    use super::*;
    #[cfg(any(not(test), unix))]
    use std::fs;
    #[cfg(not(test))]
    use std::io::Write;
    use std::path::Path;

    #[cfg(windows)]
    pub(crate) fn protect(path: &Path, directory: bool) -> Result<(), ApiError> {
        let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(failed)?)
            .join("System32");
        let who = amp_process::command(system.join("whoami.exe"))
            .args(["/user", "/fo", "csv", "/nh"])
            .output()
            .map_err(|_| failed())?;
        let text = String::from_utf8_lossy(&who.stdout);
        let sid = text
            .trim()
            .rsplit(',')
            .next()
            .ok_or_else(failed)?
            .trim_matches('"');
        if !who.status.success()
            || !sid.starts_with("S-1-")
            || !sid[2..].chars().all(|c| c == '-' || c.is_ascii_digit())
        {
            return Err(failed());
        }
        let grant = if directory {
            format!("*{sid}:(OI)(CI)F")
        } else {
            format!("*{sid}:F")
        };
        let status = amp_process::command(system.join("icacls.exe"))
            .arg(path)
            .args(["/inheritance:r", "/grant:r", &grant])
            .output()
            .map_err(|_| failed())?;
        if !status.status.success() {
            return Err(failed());
        }
        Ok(())
    }

    #[cfg(unix)]
    pub(crate) fn protect(path: &Path, directory: bool) -> Result<(), ApiError> {
        use std::os::unix::fs::PermissionsExt;
        let mode = if directory { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|_| failed())?;
        let actual = fs::metadata(path)
            .map_err(|_| failed())?
            .permissions()
            .mode();
        if actual & 0o777 != mode {
            return Err(failed());
        }
        Ok(())
    }

    #[cfg(not(test))]
    pub(super) fn identity(dir: &Path) -> Result<Identity, ApiError> {
        let secrets = dir
            .parent()
            .and_then(Path::parent)
            .ok_or_else(failed)?
            .join("secrets");
        let folder = secrets.join("server-tls");
        for path in [&secrets, &folder] {
            fs::create_dir_all(path).map_err(|_| failed())?;
            if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
                return Err(failed());
            }
        }
        protect(&folder, true)?;
        let file = folder.join("identity.json");
        match fs::symlink_metadata(&file) {
            Ok(meta) if meta.is_file() && meta.len() <= 65536 => {
                protect(&file, false)?;
                serde_json::from_slice(&fs::read(&file).map_err(|_| failed())?)
                    .map_err(|_| failed())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Protect the empty file before writing any private material. Never replace an existing identity.
                let mut temp = tempfile::NamedTempFile::new_in(&folder).map_err(|_| failed())?;
                protect(temp.path(), false)?;
                let identity = Identity::fresh()?;
                serde_json::to_writer(&mut temp, &identity).map_err(|_| failed())?;
                temp.flush().map_err(|_| failed())?;
                temp.as_file().sync_all().map_err(|_| failed())?;
                temp.persist_noclobber(file).map_err(|_| failed())?;
                Ok(identity)
            }
            _ => Err(failed()),
        }
    }
}
fn decode_cert(certificate: &str) -> Result<Vec<u8>, ApiError> {
    if certificate.len() > 16384 || certificate.is_empty() {
        return Err(invalid());
    }
    STANDARD.decode(certificate).map_err(|_| invalid())
}
pub fn fingerprint(certificate: &str) -> Result<String, ApiError> {
    Ok(format!("{:x}", Sha256::digest(decode_cert(certificate)?)))
}
async fn receive<T: serde::de::DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
) -> Result<T, ApiError> {
    let mut bytes = Vec::new();
    BufReader::new(stream.take((MAX_LINE + 1) as u64))
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|_| failed())?;
    if bytes.pop() != Some(b'\n') {
        return Err(invalid());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}
async fn transmit(
    stream: &mut (impl AsyncWrite + Unpin),
    packet: &impl Serialize,
) -> Result<(), ApiError> {
    let mut bytes = serde_json::to_vec(packet).map_err(|_| invalid())?;
    if bytes.len() > MAX_LINE {
        return Err(invalid());
    }
    bytes.push(b'\n');
    stream.write_all(&bytes).await.map_err(|_| failed())?;
    stream.flush().await.map_err(|_| failed())
}
#[allow(
    clippy::result_large_err,
    reason = "Tungstenite requires the HTTP response by value"
)]
fn upgrade(request: &Request, response: Response) -> Result<Response, ErrorResponse> {
    if request.uri() != "/api" || request.headers().contains_key("origin") {
        let mut rejected = ErrorResponse::new(None);
        *rejected.status_mut() = StatusCode::FORBIDDEN;
        return Err(rejected);
    }
    Ok(response)
}

async fn dispatch(ctx: &Ctx, peer: SocketAddr, packet: Value) -> Outcome {
    ctx.ask("server", "incoming", json!({"peer":peer,"packet":packet}))
        .await
}

async fn companion(
    stream: BufReader<tokio_rustls::server::TlsStream<TcpStream>>,
    peer: SocketAddr,
    ctx: Ctx,
) -> Result<(), ApiError> {
    let config = WebSocketConfig::default()
        .max_frame_size(Some(MAX_LINE))
        .max_message_size(Some(MAX_LINE));
    let mut ws = timeout(
        HANDSHAKE,
        accept_hdr_async_with_config(stream, upgrade, Some(config)),
    )
    .await
    .map_err(|_| expired())?
    .map_err(|_| invalid())?;
    let mut idle = HANDSHAKE;
    loop {
        // Control frames are handled by tungstenite. They cannot prolong the first-packet deadline.
        let text = timeout(idle, async {
            while let Some(message) = ws.next().await {
                match message.map_err(|_| invalid())? {
                    Message::Text(text) => return Ok(Some(text)),
                    Message::Close(_) => break,
                    Message::Ping(_) | Message::Pong(_) => continue,
                    _ => return Err(invalid()),
                }
            }
            Ok(None)
        })
        .await
        .map_err(|_| expired())??;
        let Some(text) = text else {
            let _ = ws.flush().await;
            return Ok(());
        };
        idle = ROUNDTRIP;
        timeout(ROUNDTRIP, async {
            let outcome = match serde_json::from_str::<Value>(&text) {
                Ok(packet)
                    if packet["method"] == "companion"
                        && packet["signature"].is_string()
                        && packet["params"]["kind"] == "request"
                        && packet["params"].get("origin").is_none()
                        && packet.get("origin").is_none() =>
                {
                    dispatch(&ctx, peer, packet).await
                }
                _ => Outcome::Error(invalid()),
            };
            let mut data = serde_json::to_string(&outcome).map_err(|_| failed())?;
            if data.len() > MAX_LINE {
                data = serde_json::to_string(&Outcome::Error(invalid())).map_err(|_| failed())?;
            }
            ws.send(Message::Text(data.into()))
                .await
                .map_err(|_| failed())
        })
        .await
        .map_err(|_| expired())??;
    }
}

async fn serve(
    acceptor: TlsAcceptor,
    stream: TcpStream,
    peer: SocketAddr,
    ctx: Ctx,
) -> Result<(), ApiError> {
    let tls = timeout(HANDSHAKE, acceptor.accept(stream))
        .await
        .map_err(|_| expired())?
        .map_err(|_| failed())?;
    // Peek only inside TLS and retain the inspected bytes for either parser.
    let mut tls = BufReader::new(tls);
    let first = timeout(HANDSHAKE, tls.fill_buf())
        .await
        .map_err(|_| expired())?
        .map_err(|_| failed())?
        .first()
        .copied();
    if first == Some(b'G') {
        return companion(tls, peer, ctx).await;
    }
    let packet: Value = timeout(HANDSHAKE, receive(&mut tls))
        .await
        .map_err(|_| expired())??;
    timeout(ROUNDTRIP, async {
        let reply = dispatch(&ctx, peer, packet).await;
        transmit(&mut tls, &reply).await?;
        tls.shutdown().await.map_err(|_| failed())
    })
    .await
    .map_err(|_| expired())?
}
pub async fn listen(
    ctx: Ctx,
    bind: SocketAddr,
) -> Result<(JoinHandle<()>, String, SocketAddr), ApiError> {
    let socket = TcpListener::bind(bind).await.map_err(|_| failed())?;
    let addr = socket.local_addr().map_err(|_| failed())?;
    #[cfg(test)]
    let identity = Identity::fresh()?;
    #[cfg(not(test))]
    let identity = {
        let dir = ctx.data_dir();
        tokio::task::spawn_blocking(move || storage::identity(&dir))
            .await
            .map_err(|_| failed())??
    };
    let certificate = STANDARD.encode(&identity.cert);
    let config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| failed())?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(identity.cert)],
            PrivatePkcs8KeyDer::from(identity.key).into(),
        )
        .map_err(|_| failed())?;
    let media = media::listen(addr, config.clone()).ok();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let handle = tokio::spawn(async move {
        // Dropping this task aborts outstanding handshakes and requests too.
        let mut media_task = JoinSet::new();
        if let Some(endpoint) = media {
            media_task.spawn(media::serve(endpoint, ctx.clone()));
        }
        let mut jobs = JoinSet::new();
        loop {
            while jobs.try_join_next().is_some() {}
            if jobs.len() >= MAX_CONNECTIONS {
                jobs.join_next().await;
                continue;
            }
            let (stream, peer) = match socket.accept().await {
                Ok(client) => client,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            jobs.spawn(serve(acceptor.clone(), stream, peer, ctx.clone()));
        }
    });
    Ok((handle, certificate, addr))
}
async fn connect(
    addr: SocketAddr,
    certificate: &str,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, ApiError> {
    let pinned = CertificateDer::from(decode_cert(certificate)?);
    let mut roots = RootCertStore::empty();
    roots.add(pinned.clone()).map_err(|_| invalid())?;
    let config = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| failed())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));
    let tls = timeout(HANDSHAKE, async {
        let tcp = TcpStream::connect(addr).await.map_err(|_| failed())?;
        let name = ServerName::try_from(NAME).map_err(|_| failed())?;
        connector.connect(name, tcp).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData {
                ApiError::new(ErrorCode::Denied, "This isn't the server you scanned.")
            } else {
                failed()
            }
        })
    })
    .await
    .map_err(|_| expired())??;
    if tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|chain| chain.first())
        != Some(&pinned)
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "This isn't the server you scanned.",
        ));
    }
    Ok(tls)
}
pub async fn send(addr: SocketAddr, certificate: &str, packet: Value) -> Result<Value, ApiError> {
    send_routed(addr, certificate, None, packet).await
}

// Accept only explicitly configured socket addresses. Tunnel URLs need a separate transport.
fn fallback(remote: &Value) -> Option<SocketAddr> {
    match remote["mode"].as_str()? {
        "manual" | "direct" | "tailscale" => (),
        _ => return None,
    }
    let addr: SocketAddr = remote["address"].as_str()?.parse().ok()?;
    let ip = addr.ip().to_canonical();
    if addr.port() == 0 || ip.is_unspecified() || ip.is_multicast() || ip.is_loopback() {
        return None;
    }
    Some(addr)
}

pub(super) fn direct_address(remote: &Value) -> Option<SocketAddr> {
    if remote["mode"] != "direct" {
        return None;
    }
    fallback(remote)
}

pub(super) fn apply_advertised(cfg: &mut Value, address: &Value, endpoint: &Value) -> bool {
    if endpoint.is_null() {
        return apply_direct(cfg, address);
    }
    let Some(id) = endpoint
        .as_str()
        .and_then(|id| id.parse::<iroh::EndpointId>().ok())
    else {
        return false;
    };
    let remote = &mut cfg["remote"];
    if !remote.is_null() && remote["advertised"] != true {
        return false;
    }
    let next = json!({"mode":"iroh","iroh_id":id.to_string(),"advertised":true});
    if *remote == next {
        return false;
    }
    *remote = next;
    true
}

fn apply_direct(cfg: &mut Value, address: &Value) -> bool {
    let previous = &cfg["remote"];
    if !previous.is_null() && previous["advertised"] != true {
        return false;
    }
    let next = if address.is_null() {
        Value::Null
    } else {
        let candidate = json!({"mode":"direct","address":address,"advertised":true});
        if direct_address(&candidate).is_none() {
            return false;
        }
        candidate
    };
    if *previous == next {
        return false;
    }
    cfg["remote"] = next;
    true
}

pub(super) async fn send_paired(
    ctx: &Ctx,
    peer: &super::Peer,
    packet: Value,
) -> Result<Value, ApiError> {
    send_paired_preferred(ctx, peer, packet, &mut None).await
}

pub(super) async fn send_paired_preferred(
    ctx: &Ctx,
    peer: &super::Peer,
    packet: Value,
    preferred: &mut Option<SocketAddr>,
) -> Result<Value, ApiError> {
    let cfg = ctx.settings().get();
    let remote = &cfg["remote"];
    let alternate = fallback(remote).filter(|a| *a != peer.address);
    let endpoint = if remote["mode"] == "iroh" && super::away_method(&packet) {
        remote["iroh_id"].as_str()
    } else {
        None
    };
    // The media reader already probes LAN. Avoid a second LAN timeout on every audio range.
    if packet["method"] == "stream"
        && let Some(id) = endpoint
        && iroh_link::connected(id)
    {
        return iroh_link::send(id, packet).await;
    }
    send_preferred(
        peer.address,
        &peer.certificate,
        alternate,
        packet,
        endpoint,
        preferred,
    )
    .await
}

pub(super) async fn send_routed(
    addr: SocketAddr,
    certificate: &str,
    alternate: Option<SocketAddr>,
    packet: Value,
) -> Result<Value, ApiError> {
    send_with_iroh(addr, certificate, alternate, packet, None).await
}

pub(super) async fn send_with_iroh(
    addr: SocketAddr,
    certificate: &str,
    alternate: Option<SocketAddr>,
    packet: Value,
    endpoint: Option<&str>,
) -> Result<Value, ApiError> {
    send_preferred(addr, certificate, alternate, packet, endpoint, &mut None).await
}

async fn send_preferred(
    addr: SocketAddr,
    certificate: &str,
    alternate: Option<SocketAddr>,
    packet: Value,
    endpoint: Option<&str>,
    preferred: &mut Option<SocketAddr>,
) -> Result<Value, ApiError> {
    timeout(ROUNDTRIP, async {
        // Choose a route before sending the signed packet, never after an ambiguous reply.
        let (first, second) = match alternate {
            Some(other) if *preferred == Some(other) => (other, Some(addr)),
            _ => (addr, alternate),
        };
        *preferred = None;
        let direct = if alternate.is_some() || endpoint.is_some() {
            timeout(Duration::from_secs(2), connect(first, certificate))
                .await
                .unwrap_or_else(|_| Err(expired()))
        } else {
            connect(addr, certificate).await
        };
        let (route, selected) = match (direct, second) {
            (Err(e), Some(other)) if disconnected(&e) => (connect(other, certificate).await, other),
            (result, _) => (result, first),
        };
        let mut tls = match route {
            Err(e) if disconnected(&e) && endpoint.is_some() => {
                return iroh_link::send(endpoint.ok_or_else(invalid)?, packet).await;
            }
            other => other?,
        };
        *preferred = alternate.filter(|a| *a == selected);
        transmit(&mut tls, &packet).await?;
        match receive::<Outcome>(&mut tls).await? {
            Outcome::Ok(value) => Ok(value),
            Outcome::Error(e) if e.message.trim().is_empty() => {
                Err(ApiError::new(e.code, "The server declined the request."))
            }
            Outcome::Error(e) => Err(e),
        }
    })
    .await
    .map_err(|_| expired())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use amp_engine_sdk::FakeCore;
    #[test]
    fn fallback_accepts_only_configured_remote_sockets() {
        for mode in ["direct", "manual", "tailscale"] {
            let a = "192.0.2.1:18791";
            assert_eq!(fallback(&json!({"mode":mode,"address":a})), a.parse().ok());
        }
        for address in [
            "127.0.0.1:30",
            "[::ffff:127.0.0.1]:33",
            "0.0.0.0:1",
            "192.0.2.2:0",
            "not-an-ip:99",
        ] {
            assert!(fallback(&json!({"mode":"manual","address":address})).is_none());
        }
        for mode in ["off", "tunnel", "unknown"] {
            assert!(fallback(&json!({"mode":mode,"address":"192.0.2.3:9876"})).is_none());
        }
    }

    #[test]
    fn advertised_iroh_endpoint_respects_override_and_revocation() {
        let mut cfg = json!({});
        let id = json!(iroh::SecretKey::from_bytes(&[7; 32]).public().to_string());
        assert!(!apply_advertised(&mut cfg, &Value::Null, &json!("invalid")));
        assert!(apply_advertised(&mut cfg, &Value::Null, &id));
        assert_eq!(cfg["remote"]["iroh_id"], id);
        assert!(!apply_advertised(&mut cfg, &Value::Null, &id));
        assert!(apply_advertised(&mut cfg, &Value::Null, &Value::Null));
        assert!(cfg["remote"].is_null());
        cfg["remote"] = json!({"mode":"off"});
        assert!(!apply_advertised(&mut cfg, &Value::Null, &id));
    }

    #[test]
    fn advertised_addresses_rotate_clear_and_preserve_local_override() {
        let mut cfg = json!({});
        assert!(!apply_direct(&mut cfg, &json!("127.0.0.1:18791")));
        for addr in ["203.0.113.1:18791", "203.0.113.2:18791"] {
            assert!(apply_direct(&mut cfg, &json!(addr)));
            assert_eq!(fallback(&cfg["remote"]), addr.parse().ok());
            assert!(!apply_direct(&mut cfg, &json!(addr)));
        }
        assert!(apply_direct(&mut cfg, &Value::Null));
        assert!(cfg["remote"].is_null());
        cfg["remote"] = json!({"mode":"manual","address":"203.0.113.5:1234"});
        assert!(!apply_direct(&mut cfg, &json!("203.0.113.1:18791")));
        assert!(!apply_direct(&mut cfg, &Value::Null));
        assert_eq!(cfg["remote"]["address"], "203.0.113.5:1234");
    }

    #[tokio::test]
    async fn pinned_loopback_rejects_wrong_identity_before_dispatch() {
        let temp = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        core.replies
            .lock()
            .unwrap()
            .insert("server.incoming".into(), Outcome::Ok(json!({"ok":true})));
        let ctx = core.ctx(
            "server".parse().unwrap(),
            temp.path().join("engines/server"),
        );
        let (handle, cert, addr) = listen(ctx, "127.0.0.1:0".parse().unwrap()).await.unwrap();
        let missing = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unavailable = missing.local_addr().unwrap();
        drop(missing);
        let stream = json!({"method":"stream","params":{"offset":0}});
        let mut preferred = None;
        send_preferred(
            unavailable,
            &cert,
            Some(addr),
            stream.clone(),
            None,
            &mut preferred,
        )
        .await
        .unwrap();
        assert_eq!(preferred, Some(addr));
        let slow = TcpListener::bind(unavailable).await.unwrap();
        send_preferred(
            unavailable,
            &cert,
            Some(addr),
            stream.clone(),
            None,
            &mut preferred,
        )
        .await
        .unwrap();
        assert!(
            timeout(Duration::from_millis(20), slow.accept())
                .await
                .is_err()
        );
        drop(slow);
        preferred = Some(unavailable);
        send_preferred(addr, &cert, Some(unavailable), stream, None, &mut preferred)
            .await
            .unwrap();
        assert_eq!(preferred, None);
        assert_eq!(core.calls.lock().unwrap().len(), 3);
        core.calls.lock().unwrap().clear();
        let request = json!({"method":"sync","since":123});
        assert_eq!(
            send_routed(unavailable, &cert, Some(addr), request.clone())
                .await
                .unwrap(),
            json!({"ok":true})
        );
        assert_eq!(core.calls.lock().unwrap().len(), 1);
        core.calls.lock().unwrap().clear();
        let other = STANDARD.encode(Identity::fresh().unwrap().cert);
        assert!(
            send_routed(unavailable, &other, Some(addr), request)
                .await
                .is_err()
        );
        assert_ne!(fingerprint(&cert).unwrap(), fingerprint(&other).unwrap());
        let packet = json!({"method":"sync","since":123});
        assert!(send(addr, &other, packet.clone()).await.is_err());
        assert!(core.calls.lock().unwrap().is_empty());
        assert_eq!(
            send(addr, &cert, packet.clone()).await.unwrap(),
            json!({"ok":true})
        );
        {
            let calls = core.calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].params["packet"], packet);
            let peer: SocketAddr = serde_json::from_value(calls[0].params["peer"].clone()).unwrap();
            assert!(peer.ip().is_loopback());
        }
        handle.abort();
        let _ = handle.await;
        assert!(!temp.path().join("secrets").exists());
    }
    #[tokio::test]
    async fn companion_sessions_use_the_pinned_socket_and_only_forward_signed_requests() {
        use tokio_tungstenite::{client_async, tungstenite::client::IntoClientRequest};
        let temp = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx(
            "server".parse().unwrap(),
            temp.path().join("engines/server"),
        );
        let (handle, cert, addr) = listen(ctx, "127.0.0.1:0".parse().unwrap()).await.unwrap();
        for path in ["/api", "/other", "/api?extra"] {
            let mut request = format!("wss://ampverse.local{path}")
                .into_client_request()
                .unwrap();
            if path == "/api" {
                request
                    .headers_mut()
                    .insert("Origin", "https://example.org".parse().unwrap());
            }
            assert!(
                client_async(request, connect(addr, &cert).await.unwrap())
                    .await
                    .is_err()
            );
        }
        let tls = connect(addr, &cert).await.unwrap();
        let (mut ws, _) = client_async("wss://ampverse.local/api", tls).await.unwrap();
        let key = crate::auth::device_key().unwrap();
        let device = format!("{:x}", Sha256::digest(key.verifying_key().to_bytes()));
        for packet in [
            json!({"method":"pair_finish"}),
            json!({"method":"companion","params":{"kind":"request"}}),
            crate::auth::sign(
                &key,
                &device,
                "companion",
                json!({"kind":"request","origin":"local_ui"}),
                100,
            ),
        ] {
            ws.send(Message::Text(packet.to_string().into()))
                .await
                .unwrap();
            let reply = ws.next().await.unwrap().unwrap();
            assert!(matches!(
                serde_json::from_str::<Outcome>(reply.to_text().unwrap()).unwrap(),
                Outcome::Error(_)
            ));
        }
        assert!(core.calls.lock().unwrap().is_empty());
        for id in 1..=2 {
            let params =
                json!({"kind":"request","id":id,"engine":"player","method":"play","params":{}});
            let packet = crate::auth::sign(&key, &device, "companion", params, 100);
            core.replies
                .lock()
                .unwrap()
                .insert("server.incoming".into(), Outcome::Ok(json!({"id":id})));
            ws.send(Message::Text(packet.to_string().into()))
                .await
                .unwrap();
            let reply = ws.next().await.unwrap().unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(reply.to_text().unwrap()).unwrap(),
                json!({"ok":{"id":id}})
            );
            let calls = core.calls.lock().unwrap();
            assert_eq!(calls.len(), id);
            assert_eq!(calls[id - 1].params["packet"], packet);
            assert_eq!(calls[0].params["peer"], calls[id - 1].params["peer"]);
        }
        ws.close(None).await.unwrap();
        handle.abort();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn oversized_and_partial_packets_are_rejected() {
        let oversized = vec![b' '; MAX_LINE + 2];
        assert!(receive::<Value>(&mut oversized.as_slice()).await.is_err());
        assert!(receive::<Value>(&mut &b"{}"[..]).await.is_err());
        assert!(
            transmit(&mut tokio::io::sink(), &"x".repeat(MAX_LINE))
                .await
                .is_err()
        );
    }
}

#[cfg(test)]
#[test]
fn device_transport_requires_256_bit_tls13() {
    use tokio_rustls::rustls::CipherSuite;
    let suites = provider()
        .cipher_suites
        .iter()
        .map(|suite| suite.suite())
        .collect::<Vec<_>>();
    assert_eq!(suites.len(), 2);
    assert!(suites.contains(&CipherSuite::TLS13_AES_256_GCM_SHA384));
    assert!(suites.contains(&CipherSuite::TLS13_CHACHA20_POLY1305_SHA256));
}
