//! Enforce the authenticated viewer's limits before dispatch and after queue reads.
use super::*;
pub(super) struct Guard(Value);
fn blocked() -> ApiError {
    ApiError::new(ErrorCode::Denied, "Not allowed for this profile")
}
impl Guard {
    async fn visible(&self, ctx: &Ctx, ids: &[Value]) -> Result<Vec<bool>> {
        let mut result = Vec::new();
        for part in ids.chunks(2000) {
            let allowed: Vec<bool> = parse(ok(ctx
                .ask("library", "has_songs", json!({"ids":part,"_limits":self.0}))
                .await)?)?;
            if allowed.len() != part.len() {
                return Err(blocked());
            }
            result.extend(allowed);
        }
        Ok(result)
    }
    pub(super) async fn check(
        ctx: &Ctx,
        device: &str,
        engine: &str,
        method: &str,
        p: &Value,
    ) -> Result<Self> {
        if !matches!(engine, "library" | "player" | "playlists" | "dj" | "dj.ai")
            || matches!(
                method,
                "pause" | "stop" | "position" | "set_volume" | "settings" | "list"
            )
        {
            return Ok(Self(Value::Null));
        }
        let limits = profile_limits(ctx, device).await?;
        // Households with no profiles still use Remote control consent and its existing allowlist.
        if limits.is_null() || limits["admin"] == true || limits["no_profiles"] == true {
            return Ok(Self(Value::Null));
        }
        let guard = Self(limits);
        let ids = match (engine, method) {
            ("library", "song") => std::slice::from_ref(&p["id"]),
            ("player", "play") | ("dj", "load") if p["song"].is_string() => {
                std::slice::from_ref(&p["song"])
            }
            ("player", "set_queue" | "enqueue") => {
                p["ids"].as_array().ok_or_else(blocked)?.as_slice()
            }
            ("player", "queue" | "state") | ("playlists", "get") => return Ok(guard),
            // Shared decks, playlist playback and implicit queue navigation can advance
            // to another listener's track without an ID to authorize at this boundary.
            _ => return Err(blocked()),
        };
        if guard.visible(ctx, ids).await?.iter().all(|v| *v) {
            Ok(guard)
        } else {
            Err(blocked())
        }
    }
    pub(super) async fn project(&self, ctx: &Ctx, method: &str, mut value: Value) -> Result<Value> {
        if self.0.is_null() {
            return Ok(value);
        }
        if method == "state"
            && !value["song"].is_null()
            && !self
                .visible(ctx, std::slice::from_ref(&value["song"]))
                .await?[0]
        {
            return Ok(json!({"state":"stopped","song":null,"queue_index":null}));
        }
        let field = match method {
            "queue" => "ids",
            "get" => "song_ids",
            _ => return Ok(value),
        };
        let ids = value[field].as_array().ok_or_else(blocked)?;
        let mask = self.visible(ctx, ids).await?;
        let start = value["start"]
            .as_u64()
            .map(|n| n as usize)
            .filter(|&i| mask.get(i) == Some(&true))
            .map(|i| mask[..i].iter().filter(|v| **v).count());
        let kept: Vec<_> = ids
            .iter()
            .zip(&mask)
            .filter(|(_, show)| **show)
            .map(|(id, _)| id.clone())
            .collect();
        value["hidden_for_profile"] = json!(mask.len() - kept.len());
        if method == "queue" {
            value["start"] = json!(start)
        } else {
            value["total"] = json!(kept.len());
            if let Some(o) = value.as_object_mut() {
                o.remove("crate");
            }
        }
        value[field] = Value::Array(kept);
        Ok(value)
    }
}
pub(super) async fn project(
    ctx: &Ctx,
    guard: Option<Guard>,
    method: &str,
    outcome: Outcome,
) -> Outcome {
    match (guard, outcome) {
        (Some(g), Outcome::Ok(value)) => match g.project(ctx, method, value).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        },
        (_, result) => result,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn restricted_queue_preserves_selection_and_fails_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let c = core.ctx("server".parse().unwrap(), tmp.path().into());
        let guard = Guard(json!({"max_rating":"all"}));
        let q = json!({"ids":["a","b","c"],"start":2});
        assert!(guard.project(&c, "queue", q.clone()).await.is_err());
        core.replies.lock().unwrap().insert(
            "library.has_songs".into(),
            Outcome::Ok(json!([false, true, true])),
        );
        let result = guard.project(&c, "queue", q).await.unwrap();
        assert_eq!(
            result,
            json!({"ids":["b","c"],"start":1,"hidden_for_profile":1})
        );
    }
}
