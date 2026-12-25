//! Private Bookshelf -> Podcasts contract shared by installed and built-in engines.
use super::*;
use serde_json::json;

pub const METHOD: &str = "transcript_ready";
pub const PERMISSION: &str = "podcasts.transcript";

pub fn sender(origin: &Origin) -> bool {
    matches!(origin, Origin::Addon {id} | Origin::Engine {engine:id} if id.as_str()=="bookshelf")
}

pub fn spec() -> MethodSpec {
    let mut spec = MethodSpec::local(METHOD);
    spec.allowed = vec![OriginKind::Engine, OriginKind::Addon];
    spec.permission = Some(PERMISSION.into());
    let hash = json!({"type":"string","pattern":"^[a-f0-9]{64}$"});
    spec.addon_doc = Some(AddonDoc {
        params: json!({"type":"object","required":["episode","sha256","cues"],"properties":{
            "episode":hash,"sha256":hash,"cues":{"type":"array","minItems":1,"maxItems":10000,
            "items":{"type":"object","required":["start"],"properties":{"start":{"type":"number","minimum":0},
            "text":{"type":"string","maxLength":8192},"topic_shift":{"type":"boolean"}}}}
        }}),
        reply: json!({"type":"null"}),
        params_example: json!({"episode":"a".repeat(64),"sha256":"b".repeat(64),"cues":[{"start":0,"text":"Welcome"}]}),
        reply_example: Value::Null,
    });
    spec
}

#[test]
fn only_bookshelf_can_send_episode_cues() {
    let spec = spec();
    assert!(!spec.allowed.contains(&OriginKind::LocalUi));
    assert_eq!(spec.permission.as_deref(), Some(PERMISSION));
    assert!(!sender(&Origin::LocalUi));
    assert!(!sender(&Origin::Addon {
        id: "community.test.bookshelf".parse().unwrap()
    }));
    assert!(sender(&Origin::Addon {
        id: "bookshelf".parse().unwrap()
    }));
}
