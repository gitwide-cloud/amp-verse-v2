//! Internal, desktop-only Lab output registration.
use super::*;
use serde_json::json;

pub const PERMISSION: &str = "bookshelf.create";
pub const TIMEOUT_MS: u64 = 120_000;
pub fn method(name: &str) -> bool {
    matches!(name, "made_folder" | "add_made")
}
pub fn sender(origin: &Origin) -> bool {
    matches!(origin,Origin::Addon{id}|Origin::Engine{engine:id} if id.as_str()=="lab")
}
pub fn spec(name: &str) -> MethodSpec {
    let mut spec = MethodSpec::local(name);
    spec.allowed = vec![OriginKind::Engine, OriginKind::Addon];
    spec.permission = Some(PERMISSION.into());
    let (params, params_example, key) = if name == "add_made" {
        spec.timeout_ms = TIMEOUT_MS;
        (
            json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"},"text":{"type":"array"},"chapters":{"type":"array"},"sidecar":{"type":"boolean"},"title":{"type":"string"},"author":{"type":["string","null"]}}}),
            json!({"path":"<made_folder>/Book/Book.m4b","sidecar":true}),
            "id",
        )
    } else {
        (json!({"type":"object"}), json!({}), "path")
    };
    spec.addon_doc = Some(AddonDoc {
        params,
        params_example,
        reply: json!({"type":"object","required":[key],"properties":{(key):{"type":"string"}}}),
        reply_example: json!({(key):if key=="id"{"a".repeat(64)}else{"<made_folder>".into()}}),
    });
    spec
}
