use amp_engine_sdk::*;
use serde_json::json;
use std::{fs, io::Read, path::Path};
pub mod wire;

// Earlier releases wrote Opus archives here. Only manage those files on explicit request.
fn legacy_cache(dir: &Path, clear: bool) -> std::io::Result<u64> {
    if !dir.try_exists()? {
        return Ok(0);
    }
    if !dir.symlink_metadata()?.is_dir() {
        return Err(std::io::Error::other("Invalid cache"));
    }
    let mut total = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || path.extension().is_none_or(|e| e != "ampstem")
            || !path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        let mut magic = [0; 8];
        if fs::File::open(&path)?.read_exact(&mut magic).is_err() || &magic != b"AMPSTEM1" {
            continue;
        }
        if clear {
            fs::remove_file(path)?
        } else {
            total += entry.metadata()?.len()
        }
    }
    Ok(total)
}

pub struct Stems;
#[async_trait::async_trait]
impl Engine for Stems {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "stems".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            topics: vec![],
            module: None,
            topic_permissions: Default::default(),
            depends_on: vec![],
            methods: ["status", "cache", "clear_cache"]
                .map(MethodSpec::local)
                .into(),
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        match r.method.as_str() {
            "status" => Outcome::Ok(json!(wire::Progress::default())),
            "cache" | "clear_cache" => {
                let clear = r.method == "clear_cache";
                let dir = ctx.data_dir().join("cache");
                match tokio::task::spawn_blocking(move || legacy_cache(&dir, clear)).await {
                    Ok(Ok(_)) if clear => Outcome::Ok(json!(null)),
                    Ok(Ok(size)) => Outcome::Ok(json!(wire::Cache {
                        size,
                        cap: 0,
                        quality: "live".into()
                    })),
                    _ => Outcome::Error(ApiError::new(
                        ErrorCode::Failed,
                        "Could not access the legacy stem cache.",
                    )),
                }
            }
            _ => Outcome::Error(ApiError::new(
                ErrorCode::NotFound,
                "Use Lab for custom stem preparation.",
            )),
        }
    }
    async fn stop(&mut self) {}
}
#[cfg(test)]
mod tests;
