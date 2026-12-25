//! Public trust bootstrap only. Credentials and playback never use this port.
use super::*;
use axum::{
    Router,
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

struct Setup {
    address: SocketAddr,
    root: String,
    der: Vec<u8>,
    fingerprint: String,
}
impl Setup {
    fn new(address: SocketAddr, root: &str) -> Result<Self> {
        let der = STANDARD.decode(root).map_err(|_| failed())?;
        Ok(Self {
            address,
            root: root.into(),
            fingerprint: format!("{:x}", Sha256::digest(&der)),
            der,
        })
    }
    fn response(&self, path: &str) -> Response {
        let url = format!("https://{}/", self.address);
        let root = &self.root;
        let fp = &self.fingerprint;
        let (mime,bytes)=match path{
 "/" => ("text/html; charset=utf-8",format!(r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>AMP Verse setup</title><h1>AMP Verse web player</h1><p>Check this SHA-256 fingerprint against the one shown on your server before trusting this certificate.</p><pre>{fp}</pre><p>Only install a certificate from a server you own. A trusted certificate authority can affect other connections on your device.</p><p>Android or Windows: <a href="/ca.crt">Download the CA certificate</a>. Install it through your device's certificate settings. <a href="/ca.pem">PEM format</a></p><p>iPhone or iPad: <a href="/amp.mobileconfig">Download the profile</a>. Review it in Settings → General → VPN &amp; Device Management. Certificate trust is under General → About → Certificate Trust Settings.</p><p><a href="{url}">Open AMP Verse</a></p><p>Enter pairing codes only on the HTTPS player. Never enter them on this page.</p></html>"#).into_bytes()),
 "/ca.crt"=>("application/x-x509-ca-cert",self.der.clone()),
 "/ca.pem"=>("application/x-pem-file",format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",root.as_bytes().chunks(64).map(String::from_utf8_lossy).collect::<Vec<_>>().join("\n")).into_bytes()),
 "/amp.mobileconfig"|"/ca.mobileconfig"=>("application/x-apple-aspen-config",format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>PayloadType</key><string>Configuration</string><key>PayloadVersion</key><integer>1</integer><key>PayloadDisplayName</key><string>AMP Verse Local CA</string><key>PayloadIdentifier</key><string>cloud.gitwide.ampverse.ca.{fp}</string><key>PayloadUUID</key><string>57722412-5812-4652-928C-C187A58D41D7</string><key>PayloadContent</key><array><dict><key>PayloadType</key><string>com.apple.security.root</string><key>PayloadVersion</key><integer>1</integer><key>PayloadIdentifier</key><string>cloud.gitwide.ampverse.ca.{fp}.root</string><key>PayloadUUID</key><string>39550871-4410-4B51-9A8F-F87F68E528DF</string><key>PayloadDisplayName</key><string>AMP Verse Local CA</string><key>PayloadContent</key><data>{root}</data></dict></array></dict></plist>"#).into_bytes()),
 _=>return Redirect::to(&url).into_response()
 };
        ([(header::CONTENT_TYPE,mime),(header::CACHE_CONTROL,"no-store"),(header::CONTENT_SECURITY_POLICY,"default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"),(header::REFERRER_POLICY,"no-referrer"),(header::X_CONTENT_TYPE_OPTIONS,"nosniff")],bytes).into_response()
    }
}
async fn handle(
    State(setup): State<Arc<Setup>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if !lan(peer.ip()) || req.method() != axum::http::Method::GET {
        return StatusCode::FORBIDDEN.into_response();
    }
    setup.response(req.uri().path())
}
pub(super) async fn start(address: SocketAddr, root: &str) -> Result<tokio::task::JoinHandle<()>> {
    let app = Router::new()
        .fallback(handle)
        .with_state(Arc::new(Setup::new(address, root)?));
    let listener = tokio::net::TcpListener::bind(SocketAddr::new(address.ip(), 18794))
        .await
        .map_err(|_| ApiError::new(ErrorCode::Busy, "The web setup port is in use."))?;
    Ok(tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn bootstrap_serves_only_public_ca_and_fixed_redirect() {
        let dir = tempfile::tempdir().unwrap();
        let address: SocketAddr = "192.168.1.12:18793".parse().unwrap();
        let identity = web_ca::issue(dir.path(), "Fixture", address.ip()).unwrap();
        let page = Setup::new(address, &identity.root).unwrap();
        for path in [
            "/api",
            "/media/song",
            "/web/pair",
            "//outside.invalid",
            "/secrets/web-ca/identity.json",
        ] {
            let r = page.response(path);
            assert_eq!(r.status(), 303);
            assert_eq!(r.headers()[header::LOCATION], "https://192.168.1.12:18793/");
        }
        for path in ["/", "/ca.crt", "/ca.pem", "/amp.mobileconfig"] {
            let r = page.response(path);
            assert_eq!(r.status(), 200);
            let body = axum::body::to_bytes(r.into_body(), 65536).await.unwrap();
            match path {
                "/" => assert!(String::from_utf8_lossy(&body).contains(&page.fingerprint)),
                "/ca.crt" => assert_eq!(&body[..], page.der),
                "/ca.pem" => assert!(body.starts_with(b"-----BEGIN CERTIFICATE-----")),
                _ => assert!(String::from_utf8_lossy(&body).contains(&identity.root)),
            }
        }
    }
}
