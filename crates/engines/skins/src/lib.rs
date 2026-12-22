use amp_engine_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const TOKENS: &str = include_str!("../../../../ui/api/skin-tokens.txt");
const CSS: &str = include_str!("../../../../ui/kit/src/tokens.css");
pub struct Skins;

#[derive(Serialize, Deserialize, ts_rs::TS)]
pub struct Resolved {
    pub device: String,
    pub mode: String,
    pub tokens: BTreeMap<String, String>,
}

fn bad() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Check the device, mode and skin tokens.",
    )
}
fn valid_device(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
}
impl Resolved {
    fn validate(&self) -> Result<(), ApiError> {
        if !valid_device(&self.device) || !matches!(self.mode.as_str(), "light" | "dark") {
            return Err(bad());
        }
        for (name, value) in &self.tokens {
            if !TOKENS.lines().any(|s| s == name)
                || value.trim().is_empty()
                || value.len() > 64
                || !value.bytes().all(|b| {
                    b.is_ascii_alphanumeric() || b.is_ascii_whitespace() || b"#(),.%-_".contains(&b)
                })
                || value
                    .split_whitespace()
                    .collect::<String>()
                    .to_ascii_lowercase()
                    .contains("url(")
            {
                return Err(bad());
            }
        }
        Ok(())
    }
}

fn handle(req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
    let mut settings = ctx.settings().get();
    match req.method.as_str() {
        "set_resolved" => {
            let skin: Resolved = serde_json::from_value(req.params).map_err(|_| bad())?;
            skin.validate()?;
            let device = &skin.device;
            if !settings.is_object()
                || !(settings["resolved"].is_null() || settings["resolved"].is_object())
            {
                return Err(bad());
            }
            let value = json!(skin);
            if settings["resolved"][device] != value {
                settings["resolved"][device] = value;
                ctx.settings().set(settings)?;
                ctx.announce("skins.changed", json!({"device":device,"mode":skin.mode}));
            }
            Ok(Value::Null)
        }
        "css" => {
            let device = req.params["device"]
                .as_str()
                .filter(|s| valid_device(s))
                .ok_or_else(bad)?;
            let mut css = String::from(":root{");
            let stored = &settings["resolved"][device];
            if stored.is_null() {
                for line in CSS
                    .lines()
                    .take_while(|line| line.trim() != "}")
                    .map(str::trim)
                    .filter(|line| line.starts_with("--amp-"))
                {
                    css.push_str(line);
                    css.push('\n');
                }
            } else {
                let skin: Resolved = serde_json::from_value(stored.clone()).map_err(|_| bad())?;
                skin.validate()?;
                for (name, value) in skin.tokens {
                    css.push_str(&format!("{name}:{value};"));
                }
            }
            css.push('}');
            Ok(Value::String(css))
        }
        _ => Err(ApiError::new(
            ErrorCode::NotImplemented,
            "Unknown skin method.",
        )),
    }
}

#[async_trait::async_trait]
impl Engine for Skins {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "skins".parse().unwrap(),
            module: Some("settings".parse().unwrap()),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: vec![MethodSpec::local("set_resolved"), MethodSpec::local("css")],
            topics: vec!["skins.changed".into()],
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match handle(req, ctx) {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_and_idempotent() {
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("skins".parse().unwrap(), Default::default());
        let run = |method: &str, params| {
            handle(
                Request {
                    id: 1,
                    engine: "skins".parse().unwrap(),
                    method: method.into(),
                    params,
                    origin: Origin::LocalUi,
                },
                &ctx,
            )
        };
        let set = |tokens| {
            run(
                "set_resolved",
                json!({"device":"this","mode":"dark","tokens":tokens}),
            )
        };
        for value in ["url(x)", "URL (x)", "x;", "{}", "/*", "", &"a".repeat(65)] {
            assert!(set(json!({"--amp-bg":value})).is_err());
        }
        assert!(set(json!({"--unknown":"red"})).is_err());
        for _ in 0..2 {
            set(json!({"--amp-bg":"#123"})).unwrap();
        }
        assert_eq!(fake.events.lock().unwrap().len(), 1);
        assert_eq!(
            run("css", json!({"device":"this"})).unwrap(),
            ":root{--amp-bg:#123;}"
        );
        let fallback = run("css", json!({"device":"tv"})).unwrap();
        assert!(fallback.as_str().unwrap().contains("--amp-bg: #0b0e13"));
    }
}
