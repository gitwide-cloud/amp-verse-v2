//! Local app update commands shared by the desktop and phone add-on managers.
use super::*;

const METHODS: [(&str, u64); 4] = [
    ("app_status", 6000),
    ("app_set_channel", 6000),
    ("app_check", 26000),
    ("app_install", 331000),
];

pub fn methods() -> impl Iterator<Item = MethodSpec> {
    METHODS.into_iter().map(|(name, timeout_ms)| MethodSpec {
        timeout_ms,
        ..MethodSpec::local(name)
    })
}

pub async fn route(req: &Request, ctx: &Ctx) -> Option<Outcome> {
    let (name, _) = METHODS.iter().find(|(name, _)| *name == req.method)?;
    if !matches!(req.origin, Origin::LocalUi)
        && !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server" && *name!="app_set_channel")
    {
        return Some(Outcome::error(
            ErrorCode::Denied,
            "App updates are local only.",
        ));
    }
    Some(ctx.ask("updater", &name[4..], &req.params).await)
}
