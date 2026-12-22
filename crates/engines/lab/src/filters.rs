use super::*;

pub struct Filters;
#[async_trait::async_trait]
impl Engine for Filters {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "lab.filters".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: ["list", "render", "preview"]
                .map(|name| MethodSpec {
                    allowed: vec![OriginKind::Engine],
                    timeout_ms: if name == "render" { 60000 } else { 5000 },
                    ..MethodSpec::local(name)
                })
                .into(),
            topics: vec![],
            module: Some("lab".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _ctx: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, r: Request, _ctx: &Ctx) -> Outcome {
        if !matches!(r.origin,Origin::Engine{engine} if engine.as_str()=="lab") {
            return Outcome::error(ErrorCode::Denied, "Only Lab may manage its filters.");
        }
        match r.method.as_str() {
            "list" => Outcome::Ok(json!([
                "set_auto_tune",
                "set_robot",
                "set_lofi",
                "set_flanger",
                "set_reverb"
            ])),
            "render" | "preview" => {
                // Lab supplies its own profile directory, never a client-supplied path.
                let Some(dir) = r.params["dir"].as_str().map(std::path::PathBuf::from) else {
                    return Outcome::Error(bad());
                };
                match tokio::task::spawn_blocking(move || {
                    editor::edit(
                        &dir,
                        if r.method == "preview" {
                            "project_read"
                        } else {
                            "project_render"
                        },
                        r.params["render"].clone(),
                    )
                })
                .await
                {
                    Ok(Ok(v)) => Outcome::Ok(v),
                    Ok(Err(e)) => Outcome::Error(e),
                    Err(_) => Outcome::Error(failed()),
                }
            }
            _ => Outcome::error(ErrorCode::NotImplemented, "Unknown Lab filter method."),
        }
    }
    async fn stop(&mut self) {}
}
