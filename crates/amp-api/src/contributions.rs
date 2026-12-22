use crate::EngineId;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FilterGroup {
    Voice,
    Stems,
    Space,
    Texture,
}

#[derive(Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ActionTarget {
    Song,
    Songs,
    Playlist,
}

#[derive(Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct FilterParam {
    pub id: String,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub unit: String,
}

#[derive(Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct FilterContribution {
    pub id: String,
    pub name: String,
    pub group: FilterGroup,
    pub params: Vec<FilterParam>,
    pub momentary: bool,
    pub engine: EngineId,
    pub method: String,
}

#[derive(Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StemContribution {
    pub id: String,
    pub name: String,
    pub parts: Vec<String>,
    pub engine: EngineId,
    pub method: String,
}

#[derive(Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LibraryAction {
    pub id: String,
    pub label: String,
    pub applies_to: ActionTarget,
    pub engine: EngineId,
    pub method: String,
}

#[derive(Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ViewContribution {
    pub id: String,
    pub name: String,
    pub engine: EngineId,
    pub method: String,
}

#[derive(Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ServiceContribution {
    pub id: String,
    pub name: String,
    pub engine: EngineId,
}
