use amp_engine_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const TOKENS: &str = include_str!("../../../../ui/api/skin-tokens.txt");
const CSS: &str = include_str!("../../../../ui/kit/src/tokens.css");
mod package;
#[derive(Default)]
pub struct Skins {
    upload: package::Upload,
}

fn storage(_: std::io::Error) -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "Could not read or save this skin. Check device storage.",
    )
}

fn style_path(ctx: &Ctx, info: &Value) -> Option<std::path::PathBuf> {
    let filename = info["file"].as_str()?;
    (filename.starts_with("skin-")
        && filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .then(|| ctx.data_dir().join(filename))
}

fn installed(settings: &Value, id: &str) -> bool {
    package::BUILTIN.contains(&id)
        || id == "system"
        || settings["installed"][id]["info"]["id"] == id
}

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

fn handle(upload: &mut package::Upload, req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
    let mut settings = ctx.settings().get();
    match req.method.as_str() {
        "list" => Ok(Value::Array(
            settings["installed"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .map(|v| v["info"].clone())
                .collect(),
        )),
        "active" => {
            let Some(id) = settings["active"].as_str() else {
                return Ok(Value::Null);
            };
            if id == "system" || package::BUILTIN.contains(&id) {
                return Ok(json!({"id":id,"kind":"amp"}));
            }
            let record = &settings["installed"][id];
            let mut active = record["info"].clone();
            active["css_text"] = Value::String(
                std::fs::read_to_string(style_path(ctx, record).ok_or_else(bad)?)
                    .map_err(storage)?,
            );
            Ok(active)
        }
        "import" => {
            use std::io::Write;
            let Some((info, css)) = upload.receive(&req.params)? else {
                return Ok(json!({"received":upload.received()}));
            };
            let id = info["id"].as_str().ok_or_else(bad)?;
            std::fs::create_dir_all(ctx.data_dir()).map_err(storage)?;
            let mut tmp = tempfile::Builder::new()
                .prefix("skin-")
                .tempfile_in(ctx.data_dir())
                .map_err(storage)?;
            tmp.write_all(css.as_bytes()).map_err(storage)?;
            tmp.as_file().sync_all().map_err(storage)?;
            let old = style_path(ctx, &settings["installed"][id]);
            let (_, path) = tmp.keep().map_err(|e| storage(e.error))?;
            settings["installed"][id] =
                json!({"info":info,"file":path.file_name().and_then(|f|f.to_str())});
            if let Err(e) = ctx.settings().set(settings) {
                let _ = std::fs::remove_file(path);
                return Err(e);
            }
            if let Some(file) = old {
                let _ = std::fs::remove_file(file);
            }
            ctx.announce("skins.changed", json!({"id":id}));
            Ok(json!({"skin":info,"report":[]}))
        }
        "apply" | "remove" => {
            let id = req.params["id"]
                .as_str()
                .filter(|id| installed(&settings, id))
                .ok_or_else(bad)?;
            let mut remove = None;
            if req.method == "apply" {
                if !req.params["device"].is_null() && req.params["device"] != "this" {
                    return Err(bad());
                }
                settings["active"] = json!(id);
            } else {
                let old = settings["installed"]
                    .as_object_mut()
                    .and_then(|m| m.remove(id))
                    .ok_or_else(bad)?;
                remove = style_path(ctx, &old);
                if settings["active"] == id {
                    settings["active"] = json!("system");
                }
            }
            ctx.settings().set(settings)?;
            if let Some(file) = remove {
                let _ = std::fs::remove_file(file);
            }
            ctx.announce("skins.changed", json!({"id":id}));
            Ok(Value::Null)
        }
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
            methods: [
                "set_resolved",
                "css",
                "list",
                "active",
                "import",
                "apply",
                "remove",
            ]
            .into_iter()
            .map(MethodSpec::local)
            .collect(),
            topics: vec!["skins.changed".into()],
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match handle(&mut self.upload, req, ctx) {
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
                &mut package::Upload::default(),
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
        assert!(fallback.as_str().unwrap().contains("--amp-bg: #0b0c10"));
    }
}

#[cfg(test)]
#[test]
fn import_both_catalog_skins_and_persist_selection() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let fake = std::sync::Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let ctx = fake.ctx("skins".parse().unwrap(), dir.path().into());
    let mut upload = package::Upload::default();
    let mut run = |method: &str, params| {
        handle(
            &mut upload,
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
    assert_eq!(run("active", json!({})).unwrap(), Value::Null);
    for (id, data) in [
        (
            "aces-united",
            include_bytes!("../../../../skins/aces-united.ampskin").as_slice(),
        ),
        (
            "aces-united-light",
            include_bytes!("../../../../skins/aces-united-light.ampskin").as_slice(),
        ),
    ] {
        let chunk = |offset: usize, last: bool, bytes: &[u8]| json!({"upload_id":id,"name":format!("{id}.ampskin"),"data_base64":STANDARD.encode(bytes),"offset":offset,"last":last});
        assert_eq!(
            run("import", chunk(0, false, &data[..16])).unwrap()["received"],
            16
        );
        assert!(run("import", chunk(17, true, &data[16..])).is_err());
        let reply = run("import", chunk(16, true, &data[16..])).unwrap();
        assert_eq!(reply["skin"]["id"], id);
        run("apply", json!({"id":id,"device":"this"})).unwrap();
        let active = run("active", json!({})).unwrap();
        assert_eq!(active["id"], id);
        let css = active["css_text"].as_str().unwrap();
        assert!(css.contains("--amp-accent:") && css.contains("[data-part=\"nav\"]"));
        assert_eq!(css.matches("url(data:image/png;base64,").count(), 2);
    }
    assert_eq!(run("list", json!({})).unwrap().as_array().unwrap().len(), 2);
    run("remove", json!({"id":"aces-united-light"})).unwrap();
    assert_eq!(run("active", json!({})).unwrap()["id"], "system");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
