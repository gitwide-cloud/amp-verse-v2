mod identify;
mod scan;
mod sonic;
use amp_engine_sdk::*;
use async_trait::async_trait;
pub use scan::scan_file;
use serde_json::{Value, json};

fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the Quick analysis request.")
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "Quick analysis could not finish.")
}

#[derive(Default)]
pub struct Quick {
    _private: (),
}
#[async_trait]
impl Engine for Quick {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "quick".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: ["scan", "identify", "validate_key"]
                .into_iter()
                .map(|name| MethodSpec {
                    allowed: vec![OriginKind::Engine],
                    timeout_ms: 120000,
                    ..MethodSpec::local(name)
                })
                .collect(),
            topics: vec![],
            module: Some("library".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec!["library".parse().unwrap()],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="genius") {
            return Outcome::error(ErrorCode::Denied, "Only Genius may request Quick analysis.");
        }
        let result = match req.method.as_str() {
            "scan" => scan(req.params, ctx).await,
            "identify" => identify::identify(req.params, ctx).await,
            "validate_key" => identify::validate_key(req.params).await,
            _ => Err(ApiError::new(
                ErrorCode::NotImplemented,
                "Unknown Quick method.",
            )),
        };
        match result {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {}
}
async fn scan(params: Value, ctx: &Ctx) -> Result<Value, ApiError> {
    let id = params["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(bad)?;
    let prior = params["priors"]["bpm"]
        .as_f64()
        .filter(|p| (70.0..=180.0).contains(p));
    let path = if let Some(input) = params["input"].as_str() {
        input.to_owned()
    } else {
        let song = match ctx.ask("library", "song", json!({"id":id})).await {
            Outcome::Ok(value) => value,
            Outcome::Error(error) => return Err(error),
        };
        song["path"].as_str().ok_or_else(failed)?.to_owned()
    };
    tokio::task::spawn_blocking(move || scan_file(std::path::Path::new(&path), prior))
        .await
        .map_err(|_| failed())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_genius_reaches_library() {
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("quick".parse().unwrap(), Default::default());
        let mut engine = Quick::default();
        for origin in [
            Origin::LocalUi,
            Origin::Engine {
                engine: "player".parse().unwrap(),
            },
            Origin::Engine {
                engine: "genius".parse().unwrap(),
            },
        ] {
            let request = Request {
                id: 1,
                engine: "quick".parse().unwrap(),
                method: "scan".into(),
                params: json!({"id":"test"}),
                origin,
            };
            let expected = if matches!(&request.origin,Origin::Engine{engine} if engine.as_str()=="genius")
            {
                ErrorCode::NotInstalled
            } else {
                ErrorCode::Denied
            };
            assert!(
                matches!(engine.handle(request,&ctx).await,Outcome::Error(e) if e.code==expected)
            );
        }
        assert_eq!(core.calls.lock().unwrap().len(), 1);
    }
}
