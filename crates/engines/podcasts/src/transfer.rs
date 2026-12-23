//! Transfer limits, progress throttling and MIME checks adapted from v1 podcasts.rs.
use crate::{bad, failed, feed::http_url};
use amp_engine_sdk::ApiError;
use reqwest::{Client, Response, StatusCode, header, redirect::Policy};
use sha2::{Digest, Sha256};
use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    time::{Duration, Instant},
};
use tokio::{fs, io::AsyncWriteExt, net::lookup_host, time::timeout};

const FEED: usize = 8 * 1024 * 1024;
const EPISODE: u64 = 2 * 1024 * 1024 * 1024;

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

async fn request(raw: &str, resume: Option<&(u64, String)>) -> Result<Response, ApiError> {
    let mut url = http_url(raw).map_err(|_| bad())?;
    for _ in 0..=8 {
        let port = url.port_or_known_default().ok_or_else(bad)?;
        let mut client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(20))
            .user_agent("AMP-Verse/2");
        match url.host().ok_or_else(bad)? {
            url::Host::Domain(host) => {
                let addresses: Vec<SocketAddr> = lookup_host((host, port))
                    .await
                    .map_err(|_| failed())?
                    .collect();
                if addresses.is_empty() || addresses.iter().any(|a| !public(a.ip())) {
                    return Err(bad());
                }
                client = client.resolve_to_addrs(host, &addresses);
            }
            url::Host::Ipv4(ip) if public(ip.into()) => (),
            url::Host::Ipv6(ip) if public(ip.into()) => (),
            _ => return Err(bad()),
        }
        let mut req = client
            .build()
            .map_err(|_| failed())?
            .get(url.clone())
            .header(header::ACCEPT_ENCODING, "identity");
        if let Some((offset, validator)) = resume {
            req = req
                .header(header::RANGE, format!("bytes={offset}-"))
                .header(header::IF_RANGE, validator.as_str());
        }
        let res = req.send().await.map_err(|_| failed())?;
        if !res.status().is_redirection() {
            return Ok(res);
        }
        let target = url
            .join(field(&res, header::LOCATION).ok_or_else(failed)?)
            .map_err(|_| bad())?;
        if url.scheme() == "https" && target.scheme() != "https" {
            return Err(bad());
        }
        url = http_url(target.as_str()).map_err(|_| bad())?;
    }
    Err(failed())
}

fn field(res: &Response, key: header::HeaderName) -> Option<&str> {
    res.headers().get(key)?.to_str().ok()
}

pub async fn fetch(url: &str) -> Result<String, ApiError> {
    fetch_limit(url, FEED).await
}
pub(crate) async fn fetch_limit(url: &str, limit: usize) -> Result<String, ApiError> {
    timeout(Duration::from_secs(30), async {
        let mut res = request(url, None).await?;
        if res.status() != StatusCode::OK || res.content_length().is_some_and(|n| n > limit as u64)
        {
            return Err(failed());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|_| failed())? {
            if bytes.len() + chunk.len() > limit {
                return Err(failed());
            }
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes).map_err(|_| failed())
    })
    .await
    .map_err(|_| failed())?
}

fn validator(res: &Response) -> Option<&str> {
    field(res, header::ETAG)
        .filter(|s| s.starts_with('"') && s.ends_with('"'))
        .or_else(|| field(res, header::LAST_MODIFIED))
}

async fn resume(dest: &Path, key: &str) -> Option<(u64, String)> {
    let meta = fs::symlink_metadata(dest.with_added_extension("part"))
        .await
        .ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() >= EPISODE {
        return None;
    }
    let text = fs::read_to_string(dest.with_added_extension("validator"))
        .await
        .ok()?;
    let (saved, value) = text.split_once('\n')?;
    (saved == key).then(|| (meta.len(), value.to_owned()))
}

fn expected(res: &Response, prior: Option<(u64, String)>) -> Result<(u64, Option<u64>), ApiError> {
    let length = field(res, header::CONTENT_LENGTH)
        .map(|s| s.parse::<u64>())
        .transpose()
        .map_err(|_| failed())?;
    if res.status() == StatusCode::OK {
        return Ok((0, length));
    }
    let (offset, value) = prior.ok_or_else(failed)?;
    if res.status() != StatusCode::PARTIAL_CONTENT || validator(res) != Some(value.as_str()) {
        return Err(failed());
    }
    let range = field(res, header::CONTENT_RANGE).ok_or_else(failed)?;
    let (_, size) = range.split_once('/').ok_or_else(failed)?;
    let total = size.parse::<u64>().map_err(|_| failed())?;
    if total <= offset
        || range != format!("bytes {offset}-{}/{total}", total - 1)
        || length.is_some_and(|n| n != total - offset)
    {
        return Err(failed());
    }
    Ok((offset, Some(total)))
}

async fn receive(
    mut res: Response,
    dest: &Path,
    key: &str,
    prior: Option<(u64, String)>,
    progress: impl Fn(u64, Option<u64>),
) -> Result<(), ApiError> {
    let mime = field(&res, header::CONTENT_TYPE)
        .unwrap_or("")
        .to_ascii_lowercase();
    let (mut count, total) = expected(&res, prior)?;
    if mime.starts_with("text/")
        || mime.starts_with("video/")
        || total.is_some_and(|n| n == 0 || n > EPISODE)
    {
        return Err(failed());
    }
    let part = dest.with_added_extension("part");
    let marker = dest.with_added_extension("validator");
    let mut file = if count == 0 {
        for path in [&part, &marker] {
            match fs::remove_file(path).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed()),
                _ => (),
            }
        }
        let file = fs::File::create_new(&part).await.map_err(|_| failed())?;
        if let Some(value) = validator(&res) {
            let mut meta = fs::File::create_new(&marker).await.map_err(|_| failed())?;
            meta.write_all(format!("{key}\n{value}").as_bytes())
                .await
                .map_err(|_| failed())?;
            meta.flush().await.map_err(|_| failed())?;
        }
        file
    } else {
        fs::OpenOptions::new()
            .append(true)
            .open(&part)
            .await
            .map_err(|_| failed())?
    };
    let mut last = Instant::now();
    while let Some(chunk) = res.chunk().await.map_err(|_| failed())? {
        count += chunk.len() as u64;
        if count > total.unwrap_or(EPISODE) {
            return Err(failed());
        }
        file.write_all(&chunk).await.map_err(|_| failed())?;
        if last.elapsed() > Duration::from_millis(200) {
            progress(count, total);
            last = Instant::now();
        }
    }
    file.flush().await.map_err(|_| failed())?;
    if count == 0
        || total.is_some_and(|n| count != n)
        || file.metadata().await.map_err(|_| failed())?.len() != count
    {
        return Err(failed());
    }
    drop(file);
    tempfile::TempPath::try_from_path(part)
        .map_err(|_| failed())?
        .persist_noclobber(dest)
        .map_err(|_| failed())?;
    let _ = fs::remove_file(marker).await;
    progress(count, total);
    Ok(())
}

pub async fn download(
    url: &str,
    dest: &Path,
    progress: impl Fn(u64, Option<u64>) + Send + Sync,
) -> Result<(), ApiError> {
    if fs::try_exists(dest).await.map_err(|_| failed())? {
        return Err(bad());
    }
    fs::create_dir_all(dest.parent().ok_or_else(bad)?)
        .await
        .map_err(|_| failed())?;
    let key = format!("{:x}", Sha256::digest(url.as_bytes()));
    let prior = resume(dest, &key).await;
    let res = timeout(Duration::from_secs(45), request(url, prior.as_ref()))
        .await
        .map_err(|_| failed())??;
    receive(res, dest, &key, prior, progress).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_non_public_addresses() {
        for addr in [
            "127.0.0.1",
            "10.1.1.2",
            "169.254.169.254",
            "::ffff:192.168.0.1",
            "fc00::1",
            "::1",
            "2002:7f00:1::",
        ] {
            assert!(!public(addr.parse().unwrap()));
        }
        assert!(public("1.1.1.1".parse().unwrap()));
    }

    fn fixture(status: u16, range: &str, tag: &str, length: u64, body: &str) -> Response {
        http::Response::builder()
            .status(status)
            .header(header::CONTENT_RANGE, range)
            .header(header::ETAG, tag)
            .header(header::CONTENT_LENGTH, length)
            .body(body.as_bytes().to_vec())
            .unwrap()
            .into()
    }

    #[tokio::test]
    async fn interrupted_download_resumes_only_matching_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("episode.mp3");
        let first = fixture(200, "", "\"original\"", 6, "abc");
        assert!(
            receive(first, &dest, "source", None, |_, _| {})
                .await
                .is_err()
        );
        assert!(!dest.exists());
        assert!(resume(&dest, "changed").await.is_none());
        let prior = resume(&dest, "source").await.unwrap();
        assert_eq!(prior.0, 3);
        for (range, etag) in [
            ("bytes 2-5/6", "\"original\""),
            ("bytes 3-5/6", "\"other\""),
        ] {
            assert!(expected(&fixture(206, range, etag, 3, "def"), Some(prior.clone())).is_err());
        }
        let tail = fixture(206, "bytes 3-5/6", "\"original\"", 3, "def");
        receive(tail, &dest, "source", Some(prior), |_, _| {})
            .await
            .unwrap();
        assert_eq!(fs::read(&dest).await.unwrap(), b"abcdef");
        let collision = fixture(200, "", "\"other\"", 3, "xyz");
        assert!(
            receive(collision, &dest, "source", None, |_, _| {})
                .await
                .is_err()
        );
        assert_eq!(fs::read(dest).await.unwrap(), b"abcdef");
    }
}
