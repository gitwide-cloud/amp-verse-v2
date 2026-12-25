//! Desktop hosts share their existing Core and library. The server ships with the desktop binary.
use super::Entry;
use amp_engine_sdk::*;
use serde_json::{Value, json};

const PERMISSIONS: [(&str, &str, &str); 3] = [
    (
        "net.lan",
        "Use your home network",
        "Connect your paired devices to this desktop.",
    ),
    (
        "files",
        "Read files and write server data",
        "Read songs for streaming and save server data.",
    ),
    (
        "library.read",
        "Read your music library",
        "Share this desktop library with paired clients.",
    ),
];
pub(super) fn entry(version: &str) -> Entry {
    Entry {
        id: "server".into(),
        name: "Server".into(),
        version: version.into(),
        min_app: "2.0.0".into(),
        icon_letter: Some("S".into()),
        provides: vec!["server".into()],
        size: 0,
        platforms: Default::default(),
        permissions: PERMISSIONS.map(|(name, _, _)| name.to_owned()).into(),
        notes: "Share your desktop library without installing another app.".into(),
    }
}
async fn call(ctx: &Ctx, p: Value) -> Result<Value, ApiError> {
    match ctx.ask("server", "desktop_host", p).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
fn info(version: &str, state: &Value) -> Value {
    let permissions=PERMISSIONS.map(|(name,label,why)|json!({"name":name,"label":label,"why":why,"granted":state["grants"][name]==true,"new":state["installed"]!=true}));
    json!({"id":"server","name":"Server","icon_letter":"S","version":version,
        "description":"Share this desktop's library with paired devices while AMP Verse is open.",
        "publisher":{"name":"AMP Verse"},"official":true,"warnings":[],"enabled":state["enabled"],
        "state":if state["running"]==true{"running"}else if state["enabled"]==true{"unavailable"}else{"stopped"},"permissions":permissions,
        "size_bytes":0,"runs_on":"local","uses":{},"needs":[],"skin_tokens":[],"skin_parts":[],
        "provides":["server"],"update":null,"trust":"Enabling Server allows devices on your home network to pair, stream and download from this desktop. Updates are included with AMP Verse."})
}
pub(crate) async fn installed(version: &str, ctx: &Ctx) -> Result<Option<Value>, ApiError> {
    let state = call(ctx, json!({"method":"status"})).await?;
    Ok((state["installed"] == true).then(|| info(version, &state)))
}
pub(crate) async fn handle(version: &str, req: &Request, ctx: &Ctx) -> Result<Value, ApiError> {
    if req.method == "inspect" {
        return Ok(info(version, &call(ctx, json!({"method":"status"})).await?));
    }
    let method = match req.method.as_str() {
        "retry" => "enable",
        "install" | "grant" | "enable" | "disable" | "remove" => req.method.as_str(),
        "open_server" => return call(ctx, json!({"method":"status"})).await,
        _ => {
            return Err(ApiError::new(
                ErrorCode::NotImplemented,
                "Server updates with AMP Verse.",
            ));
        }
    };
    let result = call(
        ctx,
        json!({"method":method,"permission":req.params["permission"],"on":req.params["on"]}),
    )
    .await?;
    ctx.announce("addons.changed", json!({"id":"server"}));
    Ok(result)
}
