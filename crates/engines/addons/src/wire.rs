use crate::package::Publisher;
use amp_api::EngineId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct OutputRequest {
    pub id: EngineId,
    #[ts(optional)]
    pub lines: Option<u32>,
}
#[derive(Serialize, TS)]
pub struct OutputLine {
    pub t: u64,
    pub text: String,
}
#[derive(Serialize, TS)]
pub struct Output {
    pub lines: Vec<OutputLine>,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub id: EngineId,
    pub permission: String,
    pub on: bool,
    #[ts(optional)]
    pub confirm_transcript_sharing: Option<bool>,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AddonId {
    pub id: EngineId,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub path: String,
}

#[derive(Deserialize, TS)]
#[serde(untagged)]
pub enum Inspect {
    File(Import),
    Installed(AddonId),
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Remove {
    pub id: EngineId,
    pub keep_data: bool,
}

#[derive(Serialize, TS)]
pub struct PermissionInfo {
    pub name: String,
    pub why: String,
    pub label: String,
    pub granted: bool,
    pub new: bool,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AddonState {
    Running,
    Stopped,
    Unavailable,
    UpdateReady,
}

#[derive(Serialize, TS)]
pub struct PendingUpdate {
    pub version: String,
    pub notes: String,
    pub new_permissions: Vec<String>,
}
#[derive(Serialize, TS)]
pub struct AddonInfo {
    pub update: Option<PendingUpdate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon_letter: Option<String>,
    pub warnings: Vec<String>,
    pub id: EngineId,
    pub name: String,
    pub version: String,
    pub publisher: Publisher,
    pub description: String,
    pub official: bool,
    pub enabled: bool,
    pub state: AddonState,
    pub permissions: Vec<PermissionInfo>,
    pub size_bytes: u64,
    pub runs_on: String,
    pub uses: BTreeMap<EngineId, String>,
    pub needs: Vec<EngineId>,
    pub skin_tokens: Vec<crate::package::SkinToken>,
    pub skin_parts: Vec<crate::package::SkinPart>,
    pub provides: Vec<String>,
    pub trust: String,
}

#[derive(Deserialize, TS, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct UpdateApproval {
    pub version: String,
    pub permissions: Vec<String>,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequest {
    pub id: EngineId,
    #[ts(optional)]
    pub approve: Option<UpdateApproval>,
}

#[derive(Serialize, TS)]
#[serde(untagged)]
pub enum InstallResult {
    Installed(Box<AddonInfo>),
    Missing { needs: Vec<EngineId> },
    Approval { approval_required: Box<AddonInfo> },
}
