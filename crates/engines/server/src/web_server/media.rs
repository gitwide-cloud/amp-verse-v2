//! Paired HTTPS only. The portal validates Host, Origin, cookie and role before dispatch.
//! Resolve opaque IDs through Core so Library applies its server visibility policy.
use amp_engine_sdk::{Ctx, Outcome};
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::stream;
use serde_json::{Value, json};
use std::{io, path::Path};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

#[cfg(test)]
async fn serve(ctx: &Ctx, uri: &Uri, headers: &HeaderMap) -> Response {
    serve_for(ctx, uri, headers, Value::Null).await
}
pub(super) async fn serve_for(
    ctx: &Ctx,
    uri: &Uri,
    headers: &HeaderMap,
    limits: Value,
) -> Response {
    let mut response = match lookup(ctx, uri, headers, limits).await {
        Ok(response) => response,
        Err(code) => code.into_response(),
    };
    let h = response.headers_mut();
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn lookup(
    ctx: &Ctx,
    uri: &Uri,
    headers: &HeaderMap,
    limits: Value,
) -> Result<Response, StatusCode> {
    let tail = uri
        .path()
        .strip_prefix("/media/")
        .ok_or(StatusCode::NOT_FOUND)?;
    let artwork = tail.strip_suffix("/art");
    let id = artwork.unwrap_or(tail);
    if !(1..=256).contains(&id.len())
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err(StatusCode::NOT_FOUND);
    }
    let mut params = json!({"id":id});
    if !limits.is_null() {
        params["_limits"] = limits;
    }
    let query = uri.query().unwrap_or_default();
    if artwork.is_some() {
        let size = match query {
            "" => 256,
            q => q
                .strip_prefix("size=")
                .and_then(number)
                .filter(|n| (1..=1024).contains(n))
                .ok_or(StatusCode::BAD_REQUEST)?,
        };
        params["size"] = json!(size);
        let Outcome::Ok(Value::String(url)) = ctx.ask("library", "artwork", params).await else {
            return Err(StatusCode::NOT_FOUND);
        };
        let png = url
            .strip_prefix("data:image/png;base64,")
            .and_then(|s| STANDARD.decode(s).ok())
            .filter(|v| v.starts_with(b"\x89PNG\r\n\x1a\n"))
            .ok_or(StatusCode::NOT_FOUND)?;
        return Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response());
    }
    if !matches!(query, "" | "format=original" | "format=aac") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let Outcome::Ok(song) = ctx.ask("library", "song", params).await else {
        return Err(StatusCode::NOT_FOUND);
    };
    let path = Path::new(song["path"].as_str().ok_or(StatusCode::NOT_FOUND)?);
    let mime = match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" | "m4b" => "audio/mp4",
        "aac" => "audio/aac",
        _ => return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE),
    };
    // Never relabel an unsupported format as AAC. This endpoint serves originals.
    if query == "format=aac" && mime != "audio/aac" {
        return Err(StatusCode::NOT_ACCEPTABLE);
    }
    if !path.is_absolute()
        || !tokio::fs::symlink_metadata(path)
            .await
            .is_ok_and(|m| m.is_file())
    {
        return Err(StatusCode::NOT_FOUND);
    }
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let len = file
        .metadata()
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?
        .len();
    let mut builder = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, mime);
    let mut count = len;
    // We issue no validators, so an If-Range precondition never matches.
    if headers.contains_key(header::RANGE) && !headers.contains_key(header::IF_RANGE) {
        let mut values = headers.get_all(header::RANGE).iter();
        let range = values
            .next()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| byte_range(v, len));
        let Some((start, end)) = range.filter(|_| values.next().is_none()) else {
            return Ok((
                StatusCode::RANGE_NOT_SATISFIABLE,
                [
                    (header::CONTENT_RANGE, format!("bytes */{len}")),
                    (header::ACCEPT_RANGES, "bytes".to_owned()),
                ],
            )
                .into_response());
        };
        file.seek(io::SeekFrom::Start(start))
            .await
            .map_err(|_| StatusCode::NOT_FOUND)?;
        count = end - start + 1;
        builder = builder
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
    }
    // Pull at most 64 KiB per poll. A disconnected client drops its file handle.
    let chunks = stream::try_unfold(file.take(count), |mut input| async move {
        if input.limit() == 0 {
            return Ok::<_, io::Error>(None);
        }
        let mut bytes = vec![0; input.limit().min(64 * 1024) as usize];
        input.read_exact(&mut bytes).await?;
        Ok(Some((bytes, input)))
    });
    builder
        .header(header::CONTENT_LENGTH, count)
        .body(Body::from_stream(chunks))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

fn number(text: &str) -> Option<u64> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

// One inclusive byte range. Open ends and suffix ranges are used for media seeks.
fn byte_range(value: &str, len: u64) -> Option<(u64, u64)> {
    let last = len.checked_sub(1)?;
    let (unit, spec) = value.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (from, to) = spec.trim().split_once('-')?;
    if from.is_empty() {
        let suffix = number(to)?;
        return (suffix > 0).then_some((len.saturating_sub(suffix), last));
    }
    let start = number(from)?;
    let end = if to.is_empty() {
        last
    } else {
        number(to)?.min(last)
    };
    (start <= end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use amp_engine_sdk::FakeCore;
    use axum::body::to_bytes;
    use std::sync::Arc;

    fn flac() -> Vec<u8> {
        // STREAMINFO followed by one 4096-sample fixed-block mono silent frame
        // (44.1 kHz, 16 bits, constant subframe with header and frame checksums).
        let mut bytes = b"fLaC".to_vec();
        bytes.extend([0x80, 0, 0, 34]);
        let mut info = [0; 34];
        info[..4].copy_from_slice(&[0x10, 0, 0x10, 0]);
        let format = (44100u64 << 44) | (15u64 << 36) | 4096;
        info[10..18].copy_from_slice(&format.to_be_bytes());
        bytes.extend(info);
        bytes.extend([0xff, 0xf8, 0xc9, 0x08, 0, 0x95, 0, 0, 0, 0x21, 0xbd]);
        bytes
    }
    #[tokio::test]
    async fn flac_stream_is_private_and_seeks_by_byte() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), dir.path().into());
        let file = dir.path().join("fixture.FLAC");
        let audio = flac();
        std::fs::write(&file, &audio).unwrap();
        assert!(!amp_pcm::decode(&file).unwrap().is_empty());
        core.replies
            .lock()
            .unwrap()
            .insert("library.song".into(), Outcome::Ok(json!({"path":file})));
        let uri = "/media/song_1".parse().unwrap();
        let mut h = HeaderMap::new();
        let all = serve(&ctx, &uri, &h).await;
        assert_eq!(all.status(), StatusCode::OK);
        assert_eq!(all.headers()[header::CONTENT_TYPE], "audio/flac");
        assert_eq!(all.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(all.headers()[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(
            to_bytes(all.into_body(), 100).await.unwrap().as_ref(),
            audio
        );
        h.insert(header::RANGE, HeaderValue::from_static("bytes=2-5"));
        let r = serve(&ctx, &uri, &h).await;
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r.headers()[header::CONTENT_RANGE], "bytes 2-5/53");
        assert_eq!(r.headers()[header::CONTENT_LENGTH], "4");
        assert_eq!(r.headers()[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(
            to_bytes(r.into_body(), 4).await.unwrap().as_ref(),
            &audio[2..6]
        );
        h.insert(header::RANGE, HeaderValue::from_static("bytes=53-"));
        let r = serve(&ctx, &uri, &h).await;
        assert_eq!(r.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(r.headers()[header::CONTENT_RANGE], "bytes */53");
        let r = serve(
            &ctx,
            &"/media/song_1?format=aac".parse().unwrap(),
            &HeaderMap::new(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::NOT_ACCEPTABLE);
        assert!(
            core.calls
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.method == "song" && r.params == json!({"id":"song_1"}))
        );
    }
    #[test]
    fn bounded_ranges() {
        assert_eq!(byte_range("bytes=0-0", 10), Some((0, 0)));
        assert_eq!(byte_range("bytes=9-", 10), Some((9, 9)));
        assert_eq!(byte_range("BYTES=-2", 10), Some((8, 9)));
        assert_eq!(byte_range("bytes=-20", 10), Some((0, 9)));
        assert_eq!(byte_range("bytes=2-12", 10), Some((2, 9)));
        assert_eq!(byte_range("bytes=0-", 0), None);
        for bad in [
            "bytes=-",
            "bytes=-0",
            "bytes=4-2",
            "bytes=10-",
            "items=0-1",
            "bytes=1-3,6-7",
            "bytes=+1-",
            "bytes=18446744073709551616-",
        ] {
            assert_eq!(byte_range(bad, 10), None);
        }
    }
    #[tokio::test]
    async fn traversal_never_reaches_library_and_unknown_ids_do_not_disclose_paths() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), dir.path().into());
        for bad in [
            "/media/",
            "/media/../outside",
            "/media/..",
            "/media/%2e%2e%2fetc",
            "/media/a%5cb",
            "/media/a/other",
            "/media/a?path=hidden",
            "/media/a/art?size=0",
            "/media/a/art?size=1025",
        ] {
            let r = serve(&ctx, &bad.parse().unwrap(), &HeaderMap::new()).await;
            assert!(r.status().is_client_error());
            assert_eq!(r.headers()[header::CACHE_CONTROL], "private, no-store");
        }
        assert!(core.calls.lock().unwrap().is_empty());
        let r = serve(&ctx, &"/media/unknown".parse().unwrap(), &HeaderMap::new()).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert!(to_bytes(r.into_body(), 64).await.unwrap().is_empty());
    }
    #[tokio::test]
    async fn artwork_uses_library_thumbnail_and_is_never_cached() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), dir.path().into());
        let image = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        core.replies.lock().unwrap().insert(
            "library.artwork".into(),
            Outcome::Ok(json!(format!("data:image/png;base64,{image}"))),
        );
        let r = serve(
            &ctx,
            &"/media/song_1/art?size=96".parse().unwrap(),
            &HeaderMap::new(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            STANDARD.encode(to_bytes(r.into_body(), 128).await.unwrap()),
            image
        );
        assert_eq!(
            core.calls.lock().unwrap()[0].params,
            json!({"id":"song_1","size":96})
        );
    }
}
