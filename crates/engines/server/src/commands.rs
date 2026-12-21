//! Short-lived, at-most-once delivery. The server authenticates the caller and
//! checks the device grant before either queue operation.
use amp_engine_sdk::{ApiError, ErrorCode, Request};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(30);
const TOTAL: usize = 256;
const PER_DEVICE: usize = 32;

fn identifier(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() <= 512 && !s.trim().is_empty() && !s.chars().any(char::is_control))
}

/// Only the exact parameters of supported actions may cross the device boundary.
/// In particular, another server command cannot be nested in a command.
pub fn allowed(request: &Request) -> bool {
    let p = &request.params;
    let Some(fields) = p.as_object() else {
        return false;
    };
    let deck = matches!(p["deck"].as_str(), Some("a" | "b"));
    match (request.engine.as_str(), request.method.as_str()) {
        ("player", "pause" | "next") | ("remote", "session_stop") => fields.is_empty(),
        ("player", "play") => {
            fields.is_empty()
                || (fields.len() == 1
                    && (identifier(&p["song"])
                        || p["queue_index"]
                            .as_u64()
                            .is_some_and(|n| usize::try_from(n).is_ok())))
        }
        ("player", "seek") => {
            fields.len() == 1
                && p["seconds"]
                    .as_f64()
                    .is_some_and(|v| v.is_finite() && v >= 0.)
        }
        ("playlists", "play") => {
            identifier(&p["id"])
                && (fields.len() == 1 || (fields.len() == 2 && p["shuffle"].is_boolean()))
        }
        ("dj", "play") => fields.len() == 1 && deck,
        ("dj", "load") => fields.len() == 2 && deck && identifier(&p["song"]),
        ("dj", "cue") => {
            fields.len() == 2
                && deck
                && p["index"]
                    .as_u64()
                    .is_some_and(|n| u16::try_from(n).is_ok())
        }
        ("remote", "session_start") => {
            fields.is_empty()
                || (fields.len() == 1
                    && p["switches"].as_object().is_some_and(|switches| {
                        switches.iter().all(|(k, v)| {
                            v.is_boolean()
                                && matches!(
                                    k.as_str(),
                                    "request"
                                        | "see_playlists"
                                        | "switch_playlist"
                                        | "play_next"
                                        | "play_now"
                                        | "skip"
                                        | "approve_first"
                                )
                        })
                    }))
        }
        _ => false,
    }
}

struct Pending {
    device: String,
    request: Request,
    expires: Instant,
}
#[derive(Default)]
pub struct Commands(VecDeque<Pending>);
impl Commands {
    fn expire(&mut self, now: Instant) {
        while self.0.front().is_some_and(|p| p.expires <= now) {
            self.0.pop_front();
        }
    }
    pub fn enqueue(&mut self, device: &str, request: Request) -> Result<Value, ApiError> {
        if device.trim().is_empty()
            || device.len() > 256
            || device.chars().any(char::is_control)
            || !allowed(&request)
        {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "This command is not available.",
            ));
        }
        let now = Instant::now();
        self.expire(now);
        if self.0.len() >= TOTAL
            || self.0.iter().filter(|p| p.device == device).count() >= PER_DEVICE
        {
            return Err(ApiError::new(ErrorCode::Busy, "The command queue is full."));
        }
        let id = request.id;
        self.0.push_back(Pending {
            device: device.into(),
            request,
            expires: now + TTL,
        });
        Ok(json!({"queued":true,"id":id}))
    }
    pub fn next(&mut self, device: &str) -> Value {
        self.expire(Instant::now());
        let index = self.0.iter().position(|p| p.device == device);
        match index.and_then(|i| self.0.remove(i)) {
            Some(p) => json!(p.request),
            None => Value::Null,
        }
    }
    pub fn revoke(&mut self, device: &str) {
        self.0.retain(|p| p.device != device);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use amp_engine_sdk::Origin;

    fn request(engine: &str, method: &str, params: Value) -> Request {
        Request {
            id: 1,
            engine: engine.parse().unwrap(),
            method: method.into(),
            params,
            origin: Origin::Companion,
        }
    }
    fn pause(id: u64) -> Request {
        Request {
            id,
            ..request("player", "pause", json!({}))
        }
    }

    #[test]
    fn action_shapes_are_closed() {
        for (engine, method, params) in [
            ("player", "play", json!({})),
            ("player", "play", json!({"song":"a"})),
            ("player", "play", json!({"queue_index":0})),
            ("player", "pause", json!({})),
            ("player", "next", json!({})),
            ("player", "seek", json!({"seconds":0.5})),
            ("playlists", "play", json!({"id":"list","shuffle":true})),
            ("dj", "load", json!({"deck":"a","song":"x"})),
            ("dj", "cue", json!({"deck":"b","index":2})),
            ("dj", "play", json!({"deck":"a"})),
            ("remote", "session_start", json!({})),
            (
                "remote",
                "session_start",
                json!({"switches":{"request":false,"approve_first":true}}),
            ),
            ("remote", "session_stop", json!({})),
        ] {
            let mut cmd = request(engine, method, params);
            assert!(allowed(&cmd), "{engine}.{method}");
            cmd.params["origin"] = json!("local_ui");
            assert!(!allowed(&cmd));
        }
        for (engine, method, params) in [
            ("server", "command", json!({})),
            ("player", "stop", json!({})),
            ("player", "play", json!({"song":"x","queue_index":2})),
            ("player", "play", json!({"song":" "})),
            ("player", "seek", json!({"seconds":-1})),
            ("dj", "cue", json!({"deck":"a","index":65536})),
            ("dj", "load", json!({"deck":"C","song":"x"})),
            ("playlists", "play", json!({"id":"x","shuffle":1})),
            (
                "remote",
                "session_start",
                json!({"switches":{"skip":"false"}}),
            ),
            (
                "remote",
                "session_start",
                json!({"switches":{"admin":true}}),
            ),
            ("remote", "session_stop", Value::Null),
        ] {
            let cmd = request(engine, method, params);
            assert!(!allowed(&cmd));
            assert_eq!(
                Commands::default().enqueue("A", cmd).unwrap_err().code,
                ErrorCode::Denied
            );
        }
    }

    #[test]
    fn fifo_is_scoped_to_the_device_and_revocation_drops_pending_work() {
        let mut q = Commands::default();
        assert_eq!(
            q.enqueue("A", pause(1)).unwrap(),
            json!({"queued":true,"id":1})
        );
        q.enqueue("B", pause(2)).unwrap();
        q.enqueue("A", pause(3)).unwrap();
        q.enqueue("B", pause(4)).unwrap();
        assert_eq!(q.next("A"), json!(pause(1)));
        q.revoke("B");
        assert!(q.next("B").is_null());
        assert_eq!(q.next("A"), json!(pause(3)));
        assert!(q.next("A").is_null());
    }

    #[test]
    fn capacity_and_expiry_are_enforced_without_eviction() {
        let mut q = Commands::default();
        let before = Instant::now();
        for i in 0..TOTAL {
            q.enqueue(&(i / PER_DEVICE).to_string(), pause(i as u64))
                .unwrap();
            if i + 1 == PER_DEVICE {
                assert_eq!(q.enqueue("0", pause(99)).unwrap_err().code, ErrorCode::Busy);
            }
        }
        assert_eq!(
            q.enqueue("new", pause(55)).unwrap_err().code,
            ErrorCode::Busy
        );
        q.expire(before + Duration::from_secs(29));
        assert_eq!(q.0.len(), TOTAL);
        let deadline = q.0.front().unwrap().expires;
        q.expire(deadline);
        assert!(q.0.len() < TOTAL);
        q.expire(Instant::now() + Duration::from_secs(30));
        assert!(q.0.is_empty());
    }
}
