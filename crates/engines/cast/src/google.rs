//! Google Cast V2. Pin the leaf certificate on the first successful session, or use a manual pin.
use super::*;
use std::io::{self, ErrorKind};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::watch,
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        self, DigitallySignedStruct, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        crypto::{ring, verify_tls12_signature, verify_tls13_signature},
        pki_types::{CertificateDer, ServerName, UnixTime},
    },
};
const CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const MEDIA: &str = "urn:x-cast:com.google.cast.media";
const APP: &str = "CC1AD845";
const ROOT: &str = "receiver-0";
pub(super) const CHANGED: &str =
    "This speaker's identity changed. Forget it in Cast to pair it again.";
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Device {
    pub ip: Ipv4Addr,
    pub port: u16,
    pub pin: String,
}
impl Device {
    pub fn configured(ip: Ipv4Addr, pin: String) -> Result<Self, ApiError> {
        if !ip.is_private() || pin.len() != 64 || !pin.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        Ok(Self {
            ip,
            port: 8009,
            pin,
        })
    }
}
impl ServerCertVerifier for Device {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if !self.pin.is_empty()
            && !format!("{:x}", Sha256::digest(leaf.as_ref())).eq_ignore_ascii_case(&self.pin)
        {
            return Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer,
            ));
        }
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            msg,
            cert,
            sig,
            &provider().signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            msg,
            cert,
            sig,
            &provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
#[expect(
    deprecated,
    reason = "Cast firmware compatibility requires Ring. AMP device TLS uses a separate provider."
)]
fn provider() -> rustls::crypto::CryptoProvider {
    ring::default_provider()
}

fn invalid() -> io::Error {
    ErrorKind::InvalidData.into()
}
// CastMessage has two zero-valued enums and four length-delimited strings.
fn field(out: &mut Vec<u8>, tag: u8, value: &str) {
    out.push(tag);
    let mut n = value.len();
    while n >= 128 {
        out.push((n as u8) | 128);
        n >>= 7;
    }
    out.push(n as u8);
    out.extend(value.as_bytes());
}
async fn send(
    s: &mut (impl AsyncWrite + Unpin),
    ns: &str,
    dest: &str,
    value: Value,
) -> io::Result<()> {
    let mut buf = vec![8, 0];
    field(&mut buf, 18, "sender-0");
    field(&mut buf, 26, dest);
    field(&mut buf, 34, ns);
    buf.extend([40, 0]);
    field(&mut buf, 50, &value.to_string());
    s.write_u32(buf.len() as u32).await?;
    s.write_all(&buf).await?;
    s.flush().await
}
fn number(b: &mut &[u8]) -> io::Result<usize> {
    let mut n = 0;
    for shift in [0, 7, 14, 21] {
        let (&x, rest) = b.split_first().ok_or_else(invalid)?;
        *b = rest;
        n |= usize::from(x & 127) << shift;
        if x < 128 {
            return Ok(n);
        }
    }
    Err(invalid())
}
async fn receive(s: &mut (impl AsyncRead + Unpin)) -> io::Result<(String, Value)> {
    let len = s.read_u32().await? as usize;
    if len > 1024 * 1024 {
        return Err(invalid());
    }
    let mut buf = vec![0; len];
    s.read_exact(&mut buf).await?;
    let mut b = &buf[..];
    let (mut ns, mut payload) = (None, None);
    while !b.is_empty() {
        let tag = number(&mut b)?;
        match tag & 7 {
            0 => {
                let v = number(&mut b)?;
                if matches!(tag, 8 | 40) && v != 0 {
                    return Err(invalid());
                }
            }
            2 => {
                let n = number(&mut b)?;
                let (v, rest) = b.split_at_checked(n).ok_or_else(invalid)?;
                b = rest;
                match tag {
                    34 => ns = Some(std::str::from_utf8(v).map_err(|_| invalid())?.to_owned()),
                    50 => payload = Some(serde_json::from_slice(v).map_err(|_| invalid())?),
                    _ => {}
                }
            }
            _ => return Err(invalid()),
        }
    }
    Ok((ns.ok_or_else(invalid)?, payload.ok_or_else(invalid)?))
}
async fn message(s: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> io::Result<(String, Value)> {
    loop {
        let (ns, v) = receive(s).await?;
        if ns == HEARTBEAT && v["type"] == "PING" {
            send(s, HEARTBEAT, ROOT, json!({"type":"PONG"})).await?
        } else if ns == CONNECTION && v["type"] == "CLOSE" {
            return Err(invalid());
        } else {
            return Ok((ns, v));
        }
    }
}
async fn launch(s: &mut (impl AsyncRead + AsyncWrite + Unpin), url: &str) -> io::Result<String> {
    send(s, CONNECTION, ROOT, json!({"type":"CONNECT"})).await?;
    send(
        s,
        RECEIVER,
        ROOT,
        json!({"type":"LAUNCH","appId":APP,"requestId":1}),
    )
    .await?;
    let (session, dest) = loop {
        let (ns, v) = message(s).await?;
        if ns != RECEIVER {
            continue;
        }
        if v["type"] == "LAUNCH_ERROR" {
            return Err(invalid());
        }
        if let Some(app) = v["status"]["applications"]
            .as_array()
            .and_then(|apps| apps.iter().find(|a| a["appId"] == APP))
        {
            let id = |k: &str| {
                app[k]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 256)
                    .map(String::from)
                    .ok_or_else(invalid)
            };
            break (id("sessionId")?, id("transportId")?);
        }
    };
    send(s, CONNECTION, &dest, json!({"type":"CONNECT"})).await?;
    send(s,MEDIA,&dest,json!({"type":"LOAD","requestId":2,"autoplay":true,"sessionId":session,"media":{"contentId":url,"contentType":"audio/wav","streamType":"LIVE"}})).await?;
    loop {
        let (ns, v) = message(s).await?;
        if ns != MEDIA {
            continue;
        }
        match v["type"].as_str() {
            Some("LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST") => return Err(invalid()),
            Some("MEDIA_STATUS")
                if matches!(
                    v["status"][0]["playerState"].as_str(),
                    Some("BUFFERING" | "PLAYING")
                ) =>
            {
                return Ok(session);
            }
            _ => {}
        }
    }
}
pub(super) struct Session {
    pub volume: watch::Sender<Option<f32>>,
    pub device: Device,
}
pub(super) async fn start(mut device: Device, url: &str) -> Result<Session, ApiError> {
    let (stream, session) = timeout(Duration::from_secs(9), async {
        let ip = device.ip;
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| failed())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(device.clone()))
            .with_no_client_auth();
        let tcp = tokio::net::TcpStream::connect((ip, device.port))
            .await
            .map_err(|_| ApiError::new(ErrorCode::Failed, "Could not connect to this Google speaker."))?;
        let mut stream = TlsConnector::from(Arc::new(config))
            .connect(ServerName::IpAddress(IpAddr::V4(ip).into()), tcp)
            .await
            .map_err(|error| {
                if matches!(
                    error
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<rustls::Error>()),
                    Some(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::UnknownIssuer
                    ))
                ) {
                    ApiError::new(ErrorCode::Failed, CHANGED)
                } else {
                    failed()
                }
            })?;
        let leaf = stream
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|c| c.first())
            .ok_or_else(failed)?;
        device.pin = format!("{:x}", Sha256::digest(leaf.as_ref()));
        let session = launch(&mut stream, url).await.map_err(|_| ApiError::new(ErrorCode::Failed, "Google Cast could not start the live audio stream."))?;
        Ok::<_, ApiError>((stream, session))
    })
    .await
    .map_err(|_| ApiError::new(ErrorCode::Failed, "Google Cast timed out. Check that the speaker can reach this device on the local network."))??;
    let (tx, rx) = watch::channel(None);
    tokio::spawn(maintain(stream, session, rx));
    Ok(Session { volume: tx, device })
}

async fn maintain(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    session: String,
    mut volume: watch::Receiver<Option<f32>>,
) {
    let (mut rd, mut wr) = tokio::io::split(stream);
    let mut ping = tokio::time::interval(Duration::from_secs(5));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ping.tick().await;
    let mut request_id = 4u64;
    loop {
        // Retain the same pending read across heartbeat ticks, including partial Cast frames.
        let frame = timeout(Duration::from_secs(20), receive(&mut rd));
        tokio::pin!(frame);
        loop {
            let kind = tokio::select! {
                change=volume.changed()=>{
                    if change.is_ok() {
                        let value=*volume.borrow_and_update();
                        if let Some(level)=value {
                            let msg=json!({"type":"SET_VOLUME","requestId":request_id,"volume":{"level":level}});
                            request_id+=1;
                            if !matches!(timeout(Duration::from_secs(2),send(&mut wr,RECEIVER,ROOT,msg)).await,Ok(Ok(()))){return}
                        }
                        continue;
                    }
                    let _=timeout(Duration::from_secs(2),send(&mut wr,RECEIVER,ROOT,json!({"type":"STOP","requestId":3,"sessionId":session}))).await;
                    return;
                }
                _=ping.tick()=>"PING",
                reply=&mut frame=>{
                    let Ok(Ok((ns,v)))=reply else{return};
                    if ns==CONNECTION && v["type"]=="CLOSE" {return}
                    if ns==MEDIA && v["status"][0]["playerState"]=="IDLE" {return}
                    if ns==HEARTBEAT && v["type"]=="PING" {"PONG"} else {break}
                }
            };
            if !matches!(
                timeout(
                    Duration::from_secs(2),
                    send(&mut wr, HEARTBEAT, ROOT, json!({"type":kind}))
                )
                .await,
                Ok(Ok(()))
            ) {
                return;
            }
            if kind == "PONG" {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cast_receiver_load_and_keepalive() {
        let (mut sender, mut receiver) = tokio::io::duplex(8192);
        let url = format!("http://192.0.2.1:1234/{}.wav", "x".repeat(160));
        let server = async {
            let (ns, v) = receive(&mut receiver).await.unwrap();
            assert_eq!(ns, CONNECTION);
            assert_eq!(v["type"], "CONNECT");
            let (ns, v) = receive(&mut receiver).await.unwrap();
            assert_eq!(ns, RECEIVER);
            assert_eq!(v["appId"], APP);
            send(&mut receiver, HEARTBEAT, "sender-0", json!({"type":"PING"}))
                .await
                .unwrap();
            assert_eq!(receive(&mut receiver).await.unwrap().1["type"], "PONG");
            send(&mut receiver,RECEIVER,"sender-0",json!({"type":"RECEIVER_STATUS","status":{"applications":[{"appId":APP,"sessionId":"s1","transportId":"t1"}]}})).await.unwrap();
            assert_eq!(receive(&mut receiver).await.unwrap().0, CONNECTION);
            let (ns, v) = receive(&mut receiver).await.unwrap();
            assert_eq!(ns, MEDIA);
            assert_eq!(v["media"]["contentId"], url);
            assert_eq!(v["media"]["streamType"], "LIVE");
            assert_eq!(v["sessionId"], "s1");
            send(
                &mut receiver,
                MEDIA,
                "sender-0",
                json!({"type":"MEDIA_STATUS","status":[{"playerState":"PLAYING"}]}),
            )
            .await
            .unwrap();
        };
        timeout(Duration::from_secs(3), async {
            let (result, ()) = tokio::join!(launch(&mut sender, &url), server);
            assert_eq!(result.unwrap(), "s1");
        })
        .await
        .unwrap()
    }
    #[tokio::test]
    async fn dropping_feed_stops_only_its_session() {
        let (sender, mut receiver) = tokio::io::duplex(8192);
        let (tx, rx) = watch::channel(None);
        let task = tokio::spawn(maintain(sender, "s1".into(), rx));
        tx.send(Some(0.25)).unwrap();
        let (ns, v) = timeout(Duration::from_secs(3), receive(&mut receiver))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ns, RECEIVER);
        assert_eq!(v["type"], "SET_VOLUME");
        assert_eq!(v["volume"]["level"], 0.25);
        drop(tx);
        let (ns, v) = timeout(Duration::from_secs(3), receive(&mut receiver))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ns, RECEIVER);
        assert_eq!(v["type"], "STOP");
        assert_eq!(v["sessionId"], "s1");
        task.await.unwrap();
    }

    #[tokio::test]
    async fn rejects_oversized_and_truncated_frames() {
        for bytes in [
            vec![0, 16, 0, 1],
            vec![0, 0, 0, 2, 50, 42],
            vec![0, 0, 0, 4, 128, 128, 128, 128],
        ] {
            let mut b = bytes.as_slice();
            assert!(receive(&mut b).await.is_err());
        }
    }
    #[test]
    fn requires_private_ip_and_exact_pin() {
        let cert = CertificateDer::from(b"receiver".to_vec());
        let pin = format!("{:x}", Sha256::digest(cert.as_ref()));
        assert!(Device::configured(Ipv4Addr::LOCALHOST, pin.clone()).is_err());
        assert!(Device::configured(Ipv4Addr::new(192, 0, 2, 1), pin.clone()).is_err());
        let ip = Ipv4Addr::new(192, 168, 1, 2);
        let d = Device::configured(ip, pin).unwrap();
        let name = ServerName::IpAddress(IpAddr::V4(ip).into());
        assert!(
            d.verify_server_cert(&cert, &[], &name, &[], UnixTime::now())
                .is_ok()
        );
        assert!(
            d.verify_server_cert(
                &CertificateDer::from(vec![1]),
                &[],
                &name,
                &[],
                UnixTime::now()
            )
            .is_err()
        );
    }
}
