//! Versioned process boundary for the optional analysis add-on. No DSP implementation.
use crate::Preparation;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
pub const PROTOCOL: u32 = 1;
pub const ENGINE_ID: &str = "amp-prep-heuristic-7";
pub const JOB_TYPE: &str = "preparation";
#[derive(Serialize, Deserialize)]
pub struct Request {
    pub protocol: u32,
    pub root: PathBuf,
    pub relative: PathBuf,
    pub draft: Option<Preparation>,
    /// Explicit user-requested refresh; ordinary discovery never sets this.
    #[serde(default)]
    pub force: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    Prepared {
        protocol: u32,
        preparation: Box<Preparation>,
    },
    Skipped {
        protocol: u32,
    },
    Error {
        protocol: u32,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_requests_do_not_force_analysis() {
        let input =
            serde_json::json!({"protocol":1,"root":"fixture","relative":"song.wav","draft":null});
        let request: Request = serde_json::from_value(input.clone()).unwrap();
        assert!(!request.force);
        let mut refresh = input;
        refresh["force"] = true.into();
        let request: Request = serde_json::from_value(refresh).unwrap();
        assert!(request.force);
    }
}
