//! In-memory deck loads only. No filesystem access or automatic offline saves.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::Cursor;

const MAX_COMPRESSED: u64 = 64 * 1024 * 1024;
const CHUNK: usize = 256 * 1024;

async fn read(ctx: &Ctx, params: &Value) -> Result<Value, ApiError> {
    match ctx.ask("player", "dj_audio", params).await {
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

pub(super) async fn decode(ctx: &Ctx, song: &str, local: bool) -> Result<Vec<f32>, ApiError> {
    let mut query = json!({"song":song,"offset":0,"local":local});
    let mut bytes = Vec::new();
    loop {
        let part = read(ctx, &query).await?;
        let length = part["length"]
            .as_u64()
            .filter(|n| (1..=MAX_COMPRESSED).contains(n))
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::Failed,
                    "This track exceeds the DJ transfer limit of 64 MiB.",
                )
            })?;
        if bytes.is_empty() {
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
        if bytes.len() + chunk.len() > length as usize {
            return Err(failed());
        }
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
    let check = read(ctx, &query).await?;
    if check["data"] != ""
        || check["scope"] != query["scope"]
        || check["variant"] != query["variant"]
        || check["offset"] != query["offset"]
        || check["length"] != query["length"]
    {
        return Err(failed());
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(Vec<u8>, bool);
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
            if self.1 && offset == self.0.len() {
                return Outcome::error(ErrorCode::Denied, "Profile changed");
            }
            let end = self.0.len().min(offset + 4096);
            Outcome::Ok(
                json!({"scope":"one","variant":"original","length":self.0.len(),
                "offset":offset,"data":STANDARD.encode(&self.0[offset..end])}),
            )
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
                Arc::new(Fixture(std::fs::read(file.path()).unwrap(), deny)),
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
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
