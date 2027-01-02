//! In-memory deck loads only. No filesystem access or automatic offline saves.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::Cursor;

const MAX_COMPRESSED: u64 = 64 * 1024 * 1024;
const CHUNK: usize = 256 * 1024;

async fn read(ctx: &Ctx, params: &Value) -> Result<Value, ApiError> {
    let mut reply = ctx.ask("player", "dj_audio", params).await;
    // A cold Opus encode can still be running on the first request.
    if matches!(&reply, Outcome::Error(e) if e.code == ErrorCode::Timeout
        || (e.code == ErrorCode::Busy && params["offset"] == 0 && params["local"] == false))
    {
        reply = ctx.ask("player", "dj_audio", params).await;
    }
    match reply {
        Outcome::Ok(reply) => Ok(reply),
        Outcome::Error(e)
            if matches!(
                e.code,
                ErrorCode::NotInstalled | ErrorCode::NotImplemented | ErrorCode::NotFound
            ) =>
        {
            Err(ApiError::new(
                ErrorCode::NotFound,
                "Save this song offline in Library before loading it in DJ.",
            ))
        }
        Outcome::Error(e) => Err(e),
    }
}

mod progressive;
pub(super) use progressive::{Stream, open};

async fn fetch(ctx: &Ctx, query: &mut Value) -> Result<Vec<u8>, ApiError> {
    let mut part = read(ctx, query).await?;
    // An original (including an offline copy) may be a large lossless file.
    // Start a new compact stream before consuming any bytes. Never splice
    // representations or relax the compressed/decompressed memory limits.
    if query["length"].is_null()
        && query["song"]
            .as_str()
            .is_some_and(|song| song.starts_with("server:"))
        && part["length"].as_u64().is_some_and(|n| n > MAX_COMPRESSED)
        && (query["local"] == true || part["variant"] == "original")
    {
        let scope = part["scope"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(failed)?;
        *query =
            json!({"song":query["song"],"offset":0,"local":false,"compact":true,"scope":scope});
        let retry = read(ctx, query).await?;
        if retry["scope"] != scope {
            return Err(ApiError::new(ErrorCode::Denied, "The DJ profile changed."));
        }
        part = retry;
    }
    validate(query, part)
}

fn validate(query: &mut Value, part: Value) -> Result<Vec<u8>, ApiError> {
    let length = part["length"]
        .as_u64()
        .filter(|n| (1..=MAX_COMPRESSED).contains(n))
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::Failed,
                "No playable DJ copy fits in memory. Try a shorter or compressed version.",
            )
        })?;
    if query["length"].is_null() {
        if !part["scope"].is_string() || !part["variant"].is_string() {
            return Err(failed());
        }
        query["scope"] = part["scope"].clone();
        query["variant"] = part["variant"].clone();
        query["length"] = json!(length);
    }
    if part["offset"] != query["offset"]
        || part["scope"] != query["scope"]
        || part["length"] != query["length"]
        || part["variant"] != query["variant"]
    {
        return Err(failed());
    }
    let data = part["data"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= CHUNK.div_ceil(3) * 4)
        .ok_or_else(failed)?;
    let chunk = STANDARD.decode(data).map_err(|_| failed())?;

    if chunk.is_empty()
        || chunk.len() > CHUNK
        || query["offset"].as_u64().ok_or_else(failed)? + chunk.len() as u64 > length
    {
        return Err(failed());
    }
    Ok(chunk)
}

fn authorize_end(query: &Value, check: Value) -> Result<(), ApiError> {
    if check["data"] != ""
        || check["scope"] != query["scope"]
        || check["variant"] != query["variant"]
        || check["offset"] != query["offset"]
        || check["length"] != query["length"]
    {
        return Err(failed());
    }
    Ok(())
}

pub(super) async fn decode(ctx: &Ctx, song: &str, local: bool) -> Result<Vec<f32>, ApiError> {
    let mut query = json!({"song":song,"offset":0,"local":local});
    let mut bytes = Vec::new();
    loop {
        let chunk = fetch(ctx, &mut query).await?;
        let length = query["length"].as_u64().ok_or_else(failed)?;
        bytes.try_reserve(chunk.len()).map_err(|_| failed())?;
        bytes.extend(chunk);
        query["offset"] = json!(bytes.len());
        if bytes.len() == length as usize {
            break;
        }
    }
    let samples = tokio::task::spawn_blocking(move || {
        amp_pcm::decode_source(Box::new(Cursor::new(bytes)), None)
    })
    .await
    .map_err(|_| failed())?
    .map_err(|_| failed())?;
    // Revalidate after the potentially long decode, before replacing either deck.
    authorize_end(&query, read(ctx, &query).await?)?;
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Gate {
        stalled: tokio::sync::Notify,
        resume: tokio::sync::Notify,
        interrupted: std::sync::Mutex<Option<Value>>,
        in_flight: tokio::sync::Mutex<()>,
    }
    struct Fixture(Vec<u8>, bool, std::sync::atomic::AtomicUsize, Option<Gate>);
    #[async_trait::async_trait]
    impl Backend for Fixture {
        fn get(&self, _: &EngineId) -> Value {
            Value::Null
        }
        fn set(&self, _: &EngineId, _: Value) -> Result<(), ApiError> {
            Ok(())
        }
        fn announce(&self, _: &EngineId, _: &str, _: Value) {}
        async fn ask(&self, _: &EngineId, engine: EngineId, method: &str, p: Value) -> Outcome {
            assert_eq!(engine.as_str(), "player");
            assert_eq!(method, "dj_audio");
            let offset = p["offset"].as_u64().unwrap() as usize;
            if p["song"].as_str().unwrap().ends_with(":large") && p["compact"] != true {
                return Outcome::Ok(
                    json!({"scope":"one","variant":"original","length":MAX_COMPRESSED+1,"offset":0,"data":"//8="}),
                );
            }
            // Simulate independent stalls during transfer and final authorization.
            if (offset == 4096 || offset == self.0.len())
                && self.2.swap(offset, std::sync::atomic::Ordering::Relaxed) != offset
            {
                return Outcome::error(ErrorCode::Timeout, "Slow range");
            }
            if self.1 && offset == self.0.len() {
                return Outcome::error(ErrorCode::Denied, "Profile changed");
            }
            if let Some(gate) = &self.3
                && offset == 65536
            {
                {
                    let mut interrupted = gate.interrupted.lock().unwrap();
                    if let Some(first) = interrupted.as_ref() {
                        assert_eq!(first, &p);
                    } else {
                        *interrupted = Some(p);
                        return Outcome::error(ErrorCode::Failed, "Wi-Fi disconnected");
                    }
                }
                let _active = gate.in_flight.lock().await;
                gate.stalled.notify_one();
                if tokio::time::timeout(std::time::Duration::from_secs(10), gate.resume.notified())
                    .await
                    .is_err()
                {
                    return Outcome::error(ErrorCode::Failed, "Stall was never released");
                }
            }
            let end = self.0.len().min(offset + 4096);
            Outcome::Ok(
                json!({"scope":"one","variant":if self.3.is_some() || p["compact"] == true {"opus-compact"} else {"original"},"length":self.0.len(),
                "offset":offset,"data":STANDARD.encode(&self.0[offset..end])}),
            )
        }
    }

    #[tokio::test]
    async fn progressive_opus_plays_before_last_range_and_holds_during_stall() {
        let dir = tempfile::tempdir().unwrap();
        let file = amp_pcm::tone();
        let samples = amp_pcm::decode(file.path()).unwrap();
        let mut opus = Vec::new();
        amp_pcm::write_opus(&mut opus, 128, 2, |emit| {
            for _ in 0..18 {
                emit(&samples)?;
            }
            Ok(())
        })
        .unwrap();
        assert!(opus.len() > 140000);
        for (deny, unload) in [(false, false), (true, false), (false, true)] {
            let backend = Arc::new(Fixture(
                opus.clone(),
                deny,
                0usize.into(),
                Some(Gate::default()),
            ));
            let gate = backend.3.as_ref().unwrap();
            let ctx = Ctx::new("dj".parse().unwrap(), dir.path().into(), backend.clone());
            let song = format!("server:{}:test", "a".repeat(64));
            let stream = tokio::time::timeout(std::time::Duration::from_secs(5), open(&ctx, &song))
                .await
                .unwrap()
                .unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(5), gate.stalled.notified())
                .await
                .unwrap();
            let mut voice = Voice::default();
            voice.load(Audio {
                stream: Some(stream.clone()),
                parts: None,
                song,
                samples: Arc::new(vec![]),
                bpm: None,
                key: None,
                cues: vec![],
            });
            voice.playing = true;
            assert!(stream.reconnecting());
            assert!(voice.state().reconnecting);
            if unload {
                assert!(gate.in_flight.try_lock().is_err());
                drop(stream);
                voice.stop_stream();
                let _released =
                    tokio::time::timeout(std::time::Duration::from_secs(2), gate.in_flight.lock())
                        .await
                        .expect("dropping a deck must cancel its pending retry");
                assert!(!voice.playing);
                assert!(voice.state().song.is_none());
                continue;
            }
            let mut out = vec![0.; 96000];
            mixer::preview_block(&mut voice, &mut out);
            assert!(out.iter().any(|s| s.abs() > 0.01));
            for _ in 0..16 {
                mixer::preview_block(&mut voice, &mut out);
            }
            let stalled = voice.pos;
            mixer::preview_block(&mut voice, &mut out);
            assert_eq!(voice.pos, stalled);
            assert!(voice.playing);
            assert!(voice.state().buffering);
            gate.resume.notify_one();
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while stream.loading() && !stream.failed() {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            mixer::preview_block(&mut voice, &mut out);
            assert!(!stream.reconnecting());
            if deny {
                assert_eq!(voice.pos, stalled);
                assert!(!voice.playing);
                assert!(voice.state().song.is_none());
            } else {
                assert!(voice.pos > stalled);
                assert!(out.iter().any(|s| s.abs() > 0.01));
                assert!(!voice.state().buffering);
            }
        }
    }

    #[tokio::test]
    async fn ranges_decode_in_memory_and_final_denial_discards_deck() {
        let dir = tempfile::tempdir().unwrap();
        let song = format!("server:{}:fixture", "a".repeat(64));
        let file = amp_pcm::tone();
        let ctx = |deny| {
            Ctx::new(
                "dj".parse().unwrap(),
                dir.path().into(),
                Arc::new(Fixture(
                    std::fs::read(file.path()).unwrap(),
                    deny,
                    0usize.into(),
                    None,
                )),
            )
        };
        assert_eq!(
            decode(&ctx(false), &song, false).await.unwrap(),
            amp_pcm::decode(file.path()).unwrap()
        );
        assert_eq!(
            decode(&ctx(true), &song, false).await.unwrap_err().code,
            ErrorCode::Denied
        );
        let large = format!("server:{}:large", "a".repeat(64));
        let mut compact = Vec::new();
        let samples = amp_pcm::decode(file.path()).unwrap();
        amp_pcm::write_opus(&mut compact, 96, 2, |emit| emit(&samples)).unwrap();
        let expected =
            amp_pcm::decode_source(Box::new(Cursor::new(compact.clone())), None).unwrap();
        let linked = Ctx::new(
            "dj".parse().unwrap(),
            dir.path().into(),
            Arc::new(Fixture(compact, false, 0usize.into(), None)),
        );
        for offline in [true, false] {
            assert_eq!(decode(&linked, &large, offline).await.unwrap(), expected);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
