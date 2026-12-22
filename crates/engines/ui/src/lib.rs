use amp_engine_sdk::*;
use async_trait::async_trait;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io::ErrorKind, path::PathBuf};
use ts_rs::TS;

pub struct Ui;
#[derive(Deserialize, Serialize, TS, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    Desktop,
    Phone,
    Tv,
    Web,
}
#[derive(Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Touch,
    Pointer,
    Remote,
    Keyboard,
}
#[derive(Deserialize, TS)]
pub struct Report {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub input: Input,
    #[ts(optional)]
    pub tv: Option<bool>,
    #[ts(optional)]
    pub web: Option<bool>,
}
#[derive(Deserialize, TS)]
pub struct LayoutRequest {
    pub client: Report,
}
#[derive(Deserialize, TS)]
pub struct Client {
    pub client: String,
}
#[derive(Serialize, Deserialize, TS)]
pub struct Theme {
    pub name: String,
}
#[derive(Deserialize, TS)]
pub struct SetScreenState {
    pub client: String,
    pub key: String,
    #[ts(type = "unknown")]
    pub value: Value,
}
#[derive(Default, Deserialize, Serialize, TS)]
pub struct ScreenState(#[ts(type = "Record<string, unknown>")] BTreeMap<String, Value>);

const MAX_BYTES: usize = 64 * 1024;
fn bad() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Check the client, theme or screen state.",
    )
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "Could not read or save UI preferences.")
}
fn parse<T: DeserializeOwned>(v: Value) -> Result<T, ApiError> {
    serde_json::from_value(v).map_err(|_| bad())
}
fn check(id: &str) -> Result<(), ApiError> {
    if id.trim().is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
        return Err(bad());
    }
    Ok(())
}
fn layout(r: Report, s: &Value) -> Result<Layout, ApiError> {
    check(&r.id)?;
    if r.width == 0 || r.height == 0 {
        return Err(bad());
    }
    if let Some(v) = s
        .get("layouts")
        .and_then(|m| m.get(&r.id))
        .or_else(|| s.get("layout"))
        .filter(|v| !v.is_null() && *v != "auto")
    {
        return parse(v.clone());
    }
    Ok(
        if r.tv.unwrap_or(false) || matches!(r.input, Input::Remote) {
            Layout::Tv
        } else if matches!(r.input, Input::Touch) && r.width.min(r.height) < 720 {
            Layout::Phone
        } else if r.web.unwrap_or(false) {
            Layout::Web
        } else {
            Layout::Desktop
        },
    )
}
fn screen(ctx: &Ctx, client: &str) -> Result<(PathBuf, ScreenState), ApiError> {
    check(client)?;
    let file = ctx
        .data_dir()
        .join(format!("{:x}.json", Sha256::digest(client.as_bytes())));
    let state = match fs::read(&file) {
        Ok(bytes) if bytes.len() <= MAX_BYTES => {
            serde_json::from_slice(&bytes).map_err(|_| failed())?
        }
        Err(e) if e.kind() == ErrorKind::NotFound => ScreenState::default(),
        _ => return Err(failed()),
    };
    Ok((file, state))
}
fn run(req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
    let p = req.params;
    match req.method.as_str() {
        "layout" => Ok(json!(layout(
            parse::<LayoutRequest>(p)?.client,
            &ctx.settings().get()
        )?)),
        "theme" => {
            let s = ctx.settings().get();
            Ok(json!(Theme {
                name: s
                    .get("theme")
                    .and_then(Value::as_str)
                    .unwrap_or("system")
                    .to_owned()
            }))
        }
        "set_theme" => {
            let theme: Theme = parse(p)?;
            check(&theme.name)?;
            let mut s = ctx.settings().get();
            if !s.is_object() {
                return Err(failed());
            }
            if s["theme"] != theme.name {
                s["theme"] = json!(theme.name);
                ctx.settings().set(s)?;
                ctx.announce("ui.theme", &theme)
            }
            Ok(Value::Null)
        }
        "screen_state" => Ok(json!(screen(ctx, &parse::<Client>(p)?.client)?.1)),
        "set_screen_state" => {
            let SetScreenState { client, key, value } = parse(p)?;
            check(&key)?;
            let (file, mut state) = screen(ctx, &client)?;
            state.0.insert(key, value);
            let bytes = serde_json::to_vec(&state).map_err(|_| bad())?;
            if bytes.len() > MAX_BYTES {
                return Err(ApiError::new(
                    ErrorCode::BadParams,
                    "Screen state must fit in 64 KiB.",
                ));
            }
            let mut tmp = tempfile::NamedTempFile::new_in(ctx.data_dir()).map_err(|_| failed())?;
            use std::io::Write;
            tmp.write_all(&bytes).map_err(|_| failed())?;
            tmp.as_file().sync_all().map_err(|_| failed())?;
            tmp.persist(file).map_err(|_| failed())?;
            Ok(Value::Null)
        }
        _ => Err(ApiError::new(
            ErrorCode::NotImplemented,
            "Unknown UI method.",
        )),
    }
}
#[async_trait]
impl Engine for Ui {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "ui".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "layout",
                "theme",
                "set_theme",
                "screen_state",
                "set_screen_state",
            ]
            .map(MethodSpec::local)
            .into(),
            topics: vec!["ui.theme".into()],
            module: Some("settings".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match run(req, ctx) {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {}
}
#[cfg(test)]
mod tests;
