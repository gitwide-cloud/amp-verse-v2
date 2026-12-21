//! One bounded request and reply per TLS connection. Device authentication belongs to server.incoming.
use amp_engine_sdk::{ApiError, Ctx, ErrorCode, Outcome};
use base64::{Engine as _, engine::general_purpose::STANDARD};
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

#[expect(
    deprecated,
    reason = "This build explicitly selects Ring for TLS 1.3. Hybrid post-quantum groups are unavailable with Ring."
)]
fn provider() -> Arc<tokio_rustls::rustls::crypto::CryptoProvider> {
    Arc::new(tokio_rustls::rustls::crypto::ring::default_provider())
}

const NAME: &str = "ampverse.local";
const MAX_LINE: usize = 1024 * 1024;
const MAX_CONNECTIONS: usize = 32;
const HANDSHAKE: Duration = Duration::from_secs(10);
const ROUNDTRIP: Duration = Duration::from_secs(125);

fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "The secure server connection failed.")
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

#[cfg(not(test))]
mod storage {
    use super::*;
    use std::{fs, io::Write, path::Path};

    #[cfg(windows)]
    fn protect(path: &Path, directory: bool) -> Result<(), ApiError> {
        use std::{os::windows::process::CommandExt, process::Command};
        let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(failed)?)
            .join("System32");
        let who = Command::new(system.join("whoami.exe"))
            .creation_flags(0x08000000)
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
        let status = Command::new(system.join("icacls.exe"))
            .creation_flags(0x08000000)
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
    fn protect(path: &Path, directory: bool) -> Result<(), ApiError> {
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

    pub fn identity(dir: &Path) -> Result<Identity, ApiError> {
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
async fn serve(
    acceptor: TlsAcceptor,
    stream: TcpStream,
    peer: SocketAddr,
    ctx: Ctx,
) -> Result<(), ApiError> {
    let mut tls = timeout(HANDSHAKE, acceptor.accept(stream))
        .await
        .map_err(|_| expired())?
        .map_err(|_| failed())?;
    let packet: Value = timeout(HANDSHAKE, receive(&mut tls))
        .await
        .map_err(|_| expired())??;
    let reply = ctx
        .ask("server", "incoming", json!({"peer":peer,"packet":packet}))
        .await;
    transmit(&mut tls, &reply).await?;
    tls.shutdown().await.map_err(|_| failed())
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
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let handle = tokio::spawn(async move {
        // Dropping this task aborts outstanding handshakes and requests too.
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
            let run = serve(acceptor.clone(), stream, peer, ctx.clone());
            jobs.spawn(async move {
                let _ = timeout(ROUNDTRIP, run).await;
            });
        }
    });
    Ok((handle, certificate, addr))
}
pub async fn send(addr: SocketAddr, certificate: &str, packet: Value) -> Result<Value, ApiError> {
    let pinned = CertificateDer::from(decode_cert(certificate)?);
    let mut roots = RootCertStore::empty();
    roots.add(pinned.clone()).map_err(|_| invalid())?;
    let config = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| failed())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));
    timeout(ROUNDTRIP, async {
        let mut tls = timeout(HANDSHAKE, async {
            let tcp = TcpStream::connect(addr).await.map_err(|_| failed())?;
            let name = ServerName::try_from(NAME).map_err(|_| failed())?;
            connector.connect(name, tcp).await.map_err(|_| failed())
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
                "The server certificate changed.",
            ));
        }
        transmit(&mut tls, &packet).await?;
        match receive::<Outcome>(&mut tls).await? {
            Outcome::Ok(value) => Ok(value),
            Outcome::Error(e) => Err(ApiError::new(e.code, "The server declined the request.")),
        }
    })
    .await
    .map_err(|_| expired())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use amp_engine_sdk::FakeCore;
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
        let other = STANDARD.encode(Identity::fresh().unwrap().cert);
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
