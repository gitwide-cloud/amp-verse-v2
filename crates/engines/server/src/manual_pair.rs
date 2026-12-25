//! Manual pairing on routed private networks. No unauthenticated application data.
use super::*;
use sha2::{Digest, Sha256};
use tokio_rustls::rustls::{
    self,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};

pub(super) fn parse_manual(p: &Value) -> Result<(SocketAddr, String, String)> {
    let (address, fp, code) = if let Some(link) = p.get("link") {
        let raw = link
            .as_str()
            .filter(|s| s.len() <= 350)
            .and_then(|s| s.strip_prefix("ampverse://"))
            .ok_or_else(bad)?;
        let (socket, query) = raw.split_once("?fp=").ok_or_else(bad)?;
        let (fp, code) = query.split_once("&code=").ok_or_else(bad)?;
        let addr: SocketAddr = socket.parse().map_err(|_| bad())?;
        let address = if p.get("address").is_some() {
            parse(p["address"].clone())?
        } else {
            addr
        };
        (address, fp, code)
    } else {
        (
            parse(p["address"].clone())?,
            p["fingerprint"].as_str().ok_or_else(bad)?,
            p["code"].as_str().ok_or_else(bad)?,
        )
    };
    if !lan(address.ip())
        || address.port() == 0
        || fp.len() != 64
        || !fp.bytes().all(|b| b.is_ascii_hexdigit())
        || code.len() != 8
        || !code.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(bad());
    }
    Ok((address, fp.to_ascii_lowercase(), code.to_owned()))
}

// The first handshake obtains only the public leaf certificate. Always abort it.
// transport::send then performs normal pinned TLS including hostname, validity,
// and proof of private-key ownership before the invitation code can be sent.
#[derive(Debug, Default)]
struct Capture(std::sync::OnceLock<Vec<u8>>);
impl ServerCertVerifier for Capture {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if leaf.len() <= 6144 {
            let _ = self.0.set(leaf.as_ref().to_vec());
        }
        Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::UnknownIssuer,
        ))
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::BadSignature,
        ))
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::BadSignature,
        ))
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        transport::provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
pub(super) async fn certificate(address: SocketAddr, fp: Option<&str>) -> Result<String> {
    use std::sync::Arc;
    let capture = Arc::new(Capture::default());
    let config = rustls::ClientConfig::builder_with_provider(transport::provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| failed())?
        .dangerous()
        .with_custom_certificate_verifier(capture.clone())
        .with_no_client_auth();
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        let stream = tokio::net::TcpStream::connect(address)
            .await
            .map_err(|_| failed())?;
        let name = ServerName::try_from(transport::NAME).map_err(|_| failed())?;
        let _ = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await;
        let cert = capture.0.get().ok_or_else(failed)?;
        if fp.is_some_and(|expected| format!("{:x}", Sha256::digest(cert)) != expected) {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Server fingerprint does not match the invitation.",
            ));
        }
        Ok(STANDARD.encode(cert))
    })
    .await
    .map_err(|_| ApiError::new(ErrorCode::Timeout, "Server did not respond."))?
}
