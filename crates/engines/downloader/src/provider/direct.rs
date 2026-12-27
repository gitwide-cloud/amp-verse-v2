//! Portable direct audio. The package supplies routing rules only.
use super::{Error, Manifest, Provider, Result};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{net::IpAddr, path::Path, time::Duration};
use tokio::{io::AsyncWriteExt, time::timeout};
use url::Url;

const LIMIT: u64 = 512 * 1024 * 1024;
fn bad() -> Error {
    Error::Msg("Use a direct HTTPS audio link on a listed host.".into())
}
fn failed() -> Error {
    Error::Msg("The audio file is incomplete, invalid or unavailable.".into())
}

pub(crate) fn valid(bytes: &[u8], m: &Manifest) -> bool {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .is_some_and(|v| {
            v.as_object().is_some_and(|o| {
                o.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "name" | "amp_runtime" | "description" | "hosts" | "path_prefixes"
                    )
                })
            })
        })
        && (1..=32).contains(&m.hosts.len())
        && m.hosts.iter().all(|h| {
            h.len() <= 253
                && h.contains('.')
                && h.rsplit('.').next().is_some_and(|t| {
                    t.len() >= 2
                        && !matches!(t, "local" | "localhost" | "internal" | "home" | "lan")
                        && t.bytes().all(|b| b.is_ascii_lowercase())
                })
                && h.split('.').all(|s| {
                    !s.is_empty()
                        && s.len() <= 63
                        && !s.starts_with('-')
                        && !s.ends_with('-')
                        && s.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
        })
        && m.path_prefixes.len() <= 32
        && m.path_prefixes.iter().all(|s| {
            s.starts_with('/')
                && s.len() <= 256
                && !s.contains("..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-~".contains(&b))
        })
}
fn extension(u: &Url) -> String {
    u.path()
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}
pub(super) fn accepts(m: &Manifest, u: &Url) -> bool {
    let path = u.path().to_ascii_lowercase();
    u.scheme() == "https"
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && u.fragment().is_none()
        && u.domain().is_some_and(|h| m.hosts.iter().any(|s| s == h))
        && (m.path_prefixes.is_empty() || m.path_prefixes.iter().any(|s| u.path().starts_with(s)))
        && !["%2f", "%5c", "%25", "%00", "%2e"]
            .iter()
            .any(|v| path.contains(v))
        && (m.amp_runtime.as_deref() == Some("extractor")
            || matches!(
                extension(u).as_str(),
                "mp3" | "m4a" | "wav" | "ogg" | "flac" | "opus" | "aac" | "webm"
            ))
}
fn parse(p: &Provider, raw: &str) -> Result<Url> {
    let u = Url::parse(raw).map_err(|_| bad())?;
    if raw.len() > 4096
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || !accepts(&p.manifest, &u)
    {
        return Err(bad());
    }
    Ok(u)
}
fn identity(u: &Url) -> String {
    format!("{:x}", Sha256::digest(u.as_str().as_bytes()))
}
pub(super) fn describe(p: &Provider, request: &Value) -> Result<Value> {
    match request["verb"].as_str() {
        Some("ping") => Ok(json!({"ok":true})),
        Some("inspect" | "resolve") => {
            let u = parse(p, request["url"].as_str().ok_or_else(bad)?)?;
            let name = u
                .path()
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .rsplit_once('.')
                .ok_or_else(bad)?
                .0;
            Ok(
                json!({"ok":true,"kind":"song","title":name.chars().take(96).collect::<String>(),"container":extension(&u),"id":identity(&u)}),
            )
        }
        _ => Err(bad()),
    }
}
fn public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => !matches!(
            v.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
                | [168, 63, 129, 16]
        ),
        IpAddr::V6(v) => {
            matches!(v.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    v.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..]
                )
        }
    }
}

fn signature(ext: &str, b: &[u8]) -> bool {
    match ext {
        "wav" => b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WAVE"),
        "flac" => b.starts_with(b"fLaC"),
        "ogg" | "opus" => b.starts_with(b"OggS"),
        "m4a" => b.get(4..8) == Some(b"ftyp"),
        "webm" => b.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        "mp3" => {
            b.starts_with(b"ID3")
                || b.starts_with(&[0xff]) && b.get(1).is_some_and(|v| v & 0xe0 == 0xe0)
        }
        "aac" => b.starts_with(&[0xff]) && b.get(1).is_some_and(|v| v & 0xf6 == 0xf0),
        _ => false,
    }
}
async fn save(mut r: reqwest::Response, ext: &str, out: &Path) -> Result<u64> {
    use reqwest::header;
    let mime = r
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let len = match r.headers().get(header::CONTENT_LENGTH) {
        Some(v) => Some(
            v.to_str()
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(failed)?,
        ),
        None => r.content_length(),
    };
    if r.status() != reqwest::StatusCode::OK
        || !(mime.starts_with("audio/") || mime == "application/ogg")
        || len.is_some_and(|n| n == 0 || n > LIMIT)
    {
        return Err(failed());
    }
    let mut file = tokio::fs::File::create_new(out).await?;
    let mut size = 0;
    let mut head = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|_| failed())? {
        size += chunk.len() as u64;
        if size > LIMIT {
            return Err(failed());
        }
        if head.len() < 12 {
            head.extend_from_slice(&chunk[..chunk.len().min(12 - head.len())]);
            if head.len() == 12 && !signature(ext, &head) {
                return Err(failed());
            }
        }
        file.write_all(&chunk).await?;
    }
    if size < 12 || len.is_some_and(|n| n != size) {
        return Err(failed());
    }
    file.flush().await?;
    Ok(size)
}
async fn request(u: Url) -> Result<reqwest::Response> {
    #[cfg(test)]
    if u.domain() == Some("audio.invalid") {
        let mut data = tone();
        if u.path() == "/songs/bad.wav" {
            data.fill(0)
        }
        return Ok(http::Response::builder()
            .status(200)
            .header("content-type", "audio/wav")
            .body(data)
            .unwrap()
            .into());
    }
    let host = u.domain().ok_or_else(bad)?;
    let addresses = tokio::net::lookup_host((host, 443))
        .await
        .map_err(|_| failed())?
        .collect::<Vec<_>>();
    if addresses.is_empty() || addresses.iter().any(|a| !public(a.ip())) {
        return Err(bad());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(15))
        .resolve_to_addrs(host, &addresses);
    #[cfg(target_os = "android")]
    let client = {
        let roots = tokio::task::spawn_blocking(|| {
            let mut certs = Vec::new();
            for root in [
                "/apex/com.android.conscrypt/cacerts",
                "/system/etc/security/cacerts",
            ] {
                if let Ok(files) = std::fs::read_dir(root) {
                    for entry in files.flatten().take(512) {
                        if let Ok(data) = std::fs::read(entry.path())
                            && let Ok(cert) = reqwest::Certificate::from_pem(&data)
                        {
                            certs.push(cert);
                        }
                    }
                }
                if !certs.is_empty() {
                    break;
                }
            }
            certs
        })
        .await
        .map_err(|_| failed())?;
        if roots.is_empty() {
            return Err(failed());
        }
        client.tls_certs_only(roots)
    };
    client
        .build()
        .map_err(|_| failed())?
        .get(u)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|_| failed())
}
pub(super) async fn fetch(p: &Provider, raw: &str, id: &str, out: &Path) -> Result<u64> {
    let u = parse(p, raw)?;
    if id != identity(&u) {
        return Err(bad());
    }
    let ext = extension(&u);
    timeout(Duration::from_secs(180), async {
        let r = request(u).await?;
        save(r, &ext, out).await
    })
    .await
    .map_err(|_| failed())?
}

#[cfg(test)]
pub(crate) fn tone() -> Vec<u8> {
    let n = 8000_u32;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + n * 2).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend([1, 0, 1, 0]);
    bytes.extend(n.to_le_bytes());
    bytes.extend((n * 2).to_le_bytes());
    bytes.extend([2, 0, 16, 0]);
    bytes.extend(b"data");
    bytes.extend((n * 2).to_le_bytes());
    for i in 0..n {
        let phase = i as f64 * std::f64::consts::TAU * 440. / n as f64;
        bytes.extend(((phase.sin() * 500.) as i16).to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn direct_limits_and_content_checks() {
        for ip in [
            "127.0.0.1",
            "::1",
            "::ffff:192.168.1.2",
            "172.18.0.1",
            "169.254.169.254",
            "10.1.1.1",
            "fd00::1",
        ] {
            assert!(!public(ip.parse().unwrap()))
        }
        let dir = tempfile::tempdir().unwrap();
        for (index, (status, mime, len, data)) in [
            (200, "audio/wav", LIMIT + 1, tone()),
            (302, "audio/wav", 16044, tone()),
            (200, "text/html", 16044, tone()),
            (200, "audio/wav", 15, b"<html>bad</html>".to_vec()),
            (200, "audio/wav", 0, Vec::new()),
        ]
        .into_iter()
        .enumerate()
        {
            let r = http::Response::builder()
                .status(status)
                .header("Content-Type", mime)
                .header("Content-Length", len)
                .body(data)
                .unwrap();
            assert!(
                save(r.into(), "wav", &dir.path().join(index.to_string()))
                    .await
                    .is_err()
            );
        }
    }
}
