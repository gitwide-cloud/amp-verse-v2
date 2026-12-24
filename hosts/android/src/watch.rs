//! Project only display metadata from Remote's authorized Library response.
use serde_json::{Value, json};

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|v| !v.is_empty())
}

#[derive(Default)]
pub struct Track {
    device: String,
    song: String,
    details: Value,
}

impl Track {
    /// Fetch once per paired device and song. A failed lookup may be retried.
    pub fn request(&mut self, settings: &Value, state: &Value) -> Option<Value> {
        let id = text(&state["song"]).unwrap_or_default();
        let device = text(&settings["peer"]["device"]).unwrap_or_default();
        if !matches!(state["state"].as_str(), Some("playing" | "paused"))
            || id.is_empty()
            || state["book"].is_object()
            || id.starts_with("file:")
        {
            *self = Self::default();
            return None;
        }
        if self.device != device || self.song != id || device.is_empty() {
            *self = Self {
                device: device.into(),
                song: id.into(),
                details: Value::Null,
            };
        }
        self.details
            .is_null()
            .then(|| json!({"engine":"library","method":"song","params":{"id":id}}))
    }

    pub fn receive(&mut self, reply: &Value) {
        let Some(title) = text(&reply["title"]) else {
            return;
        };
        let art = text(&reply["art"])
            .filter(|s| s.starts_with("data:image/png;base64,") && s.len() <= 512 * 1024);
        self.details = json!({"title":title,"artist":text(&reply["artist"]),"art":art});
    }

    pub fn project(&self, settings: &Value, state: &mut Value) {
        let name = text(&settings["server_name"])
            .or_else(|| text(&settings["peer"]["name"]))
            .unwrap_or("Server");
        state["name"] = json!(name);
        if let Some(chapter) = text(&state["book"]["chapter"]) {
            state["title"] = json!(chapter);
            state["artist"] = state["book"]["title"].clone();
        } else if self.details.is_object() {
            for field in ["title", "artist", "art"] {
                if self.details[field].is_string() {
                    state[field] = self.details[field].clone();
                }
            }
        }
    }
}
