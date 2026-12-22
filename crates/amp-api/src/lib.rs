pub mod contributions;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
pub const API_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, TS, Eq, Ord, PartialOrd, Hash)]

pub struct EngineId(String);
impl<'de> Deserialize<'de> for EngineId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}
impl EngineId {
    pub fn new(s: impl Into<String>) -> Result<Self, ApiError> {
        s.into().try_into()
    }
    pub fn is_community(&self) -> bool {
        self.0.starts_with("community.")
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for EngineId {
    type Error = ApiError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        let valid_length = if let Some(rest) = s.strip_prefix("community.") {
            s.len() <= 64
                && rest.split_once('.').is_some_and(|(publisher, name)| {
                    !publisher.is_empty() && !name.is_empty() && !name.contains('.')
                })
        } else {
            s.len() <= 32
        };
        if valid_length
            && s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')
        {
            Ok(Self(s))
        } else {
            Err(ApiError::new(ErrorCode::BadParams, "Invalid engine ID."))
        }
    }
}
impl std::str::FromStr for EngineId {
    type Err = ApiError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}
impl std::fmt::Display for EngineId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Envelope {
    Request(Request),
    Reply(Reply),
    Announcement(Announcement),
    Subscribe { topics: Vec<String> },
    Unsubscribe { topics: Vec<String> },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Request {
    pub id: u64,
    pub engine: EngineId,
    pub method: String,
    #[ts(type = "unknown")]
    pub params: Value,
    #[serde(skip_deserializing)]
    #[ts(skip)]
    pub origin: Origin,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Reply {
    pub id: u64,
    #[serde(flatten)]
    pub outcome: Outcome,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok(#[ts(type = "unknown")] Value),
    Error(ApiError),
}
impl Outcome {
    pub fn error(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::Error(ApiError::new(code, message))
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}
impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ApiError {}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS, Copy, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    BadParams,
    NotInstalled,
    NotImplemented,
    Busy,
    RateLimited,
    Denied,
    Timeout,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Announcement {
    pub engine: EngineId,
    pub topic: String,
    pub seq: u64,
    #[ts(type = "unknown")]
    pub data: Value,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    #[default]
    LocalUi,
    PairedDevice {
        device: String,
    },
    Guest {
        session: String,
    },
    Companion,
    Discord {
        session: Option<String>,
    },
    Addon {
        id: EngineId,
    },
    Engine {
        engine: EngineId,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS, Copy, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    LocalUi,
    PairedDevice,
    Guest,
    Companion,
    Discord,
    Engine,
    Addon,
}
impl Origin {
    pub fn kind(&self) -> OriginKind {
        match self {
            Self::LocalUi => OriginKind::LocalUi,
            Self::PairedDevice { .. } => OriginKind::PairedDevice,
            Self::Guest { .. } => OriginKind::Guest,
            Self::Companion => OriginKind::Companion,
            Self::Discord { .. } => OriginKind::Discord,
            Self::Addon { .. } => OriginKind::Addon,
            Self::Engine { .. } => OriginKind::Engine,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Edition {
    Lite,
    Server,
    Full,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct ModuleInfo {
    pub edition: Edition,
    pub id: ModuleId,
    pub name: String,
    pub title: String,
    pub kind: ModuleKind,
    pub state: String,
    pub engines: Vec<EngineId>,
    pub menu: ModuleMenu,
    pub contributions_in: Vec<String>,
}
pub type ModuleId = EngineId;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ModuleKind {
    BuiltIn,
    Addon,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct ModuleMenu {
    pub order: u16,
    pub group: MenuGroup,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MenuGroup {
    Main,
    Addons,
    Bottom,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Manifest {
    #[serde(default)]
    pub module: Option<ModuleId>,
    pub id: EngineId,
    pub version: String,
    pub methods: Vec<MethodSpec>,
    pub topics: Vec<String>,
    #[serde(default)]
    pub topic_permissions: std::collections::BTreeMap<String, String>,
    pub depends_on: Vec<EngineId>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct AddonCall {
    pub unix_ms: u64,
    pub method: String,
    pub outcome: String,
    pub elapsed_ms: u64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct AddonDoc {
    #[ts(type = "unknown")]
    pub params: Value,
    #[ts(type = "unknown")]
    pub reply: Value,
    #[ts(type = "unknown")]
    pub params_example: Value,
    #[ts(type = "unknown")]
    pub reply_example: Value,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct MethodSpec {
    pub permission: Option<String>,
    pub addon_doc: Option<AddonDoc>,
    pub name: String,
    pub allowed: Vec<OriginKind>,
    #[serde(default = "timeout")]
    pub timeout_ms: u64,
}
fn timeout() -> u64 {
    5000
}
impl MethodSpec {
    pub fn local(name: &str) -> Self {
        Self {
            name: name.into(),
            permission: None,
            addon_doc: None,
            allowed: vec![OriginKind::LocalUi],
            timeout_ms: timeout(),
        }
    }
}

pub mod secrets {
    pub const SERVICE: &str = "cloud.gitwide.ampverse.v2";
    pub const ACOUSTID: &str = "acoustid";
    pub const ALL: &[&str] = &[ACOUSTID];
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};
    #[test]
    fn validate_id() {
        for id in ["", "0", ".", "a-b", "abcZ", "à", &"a".repeat(33)] {
            assert!(from_value::<EngineId>(json!(id)).is_err())
        }
        assert!(EngineId::new("dj.ai").is_ok());
    }
    #[test]
    fn community_namespace_is_bounded() {
        let id = format!("community.acme.{}", "x".repeat(49));
        assert_eq!(id.len(), 64);
        assert!(EngineId::new(&id).unwrap().is_community());
        assert!(!EngineId::new("cast").unwrap().is_community());
        for invalid in [
            "community.acme",
            "community..a",
            "community.acme.",
            "community.a.b.c",
            &format!("{id}x"),
        ] {
            assert!(from_value::<EngineId>(json!(invalid)).is_err());
        }
    }
    #[test]
    fn ignore_origin() {
        let Envelope::Request(req)=from_value(json!({"kind":"request","id":1,"engine":"demo","method":"echo","params":null,"origin":"companion"})).unwrap()else{panic!()};
        assert_eq!(req.origin, Origin::LocalUi);
    }
    #[test]
    fn flat_reply() {
        let msg = Envelope::Reply(Reply {
            id: 1,
            outcome: Outcome::Ok(json!(42)),
        });
        let wire = json!({"kind":"reply","id":1,"ok":42});
        assert_eq!(to_value(&msg).unwrap(), wire);
        assert_eq!(from_value::<Envelope>(wire).unwrap(), msg);
    }
}
