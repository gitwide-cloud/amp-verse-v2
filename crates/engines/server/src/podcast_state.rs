use super::*;
use sha2::{Digest, Sha256};
pub(super) async fn handle(ctx: &Ctx, device: &str, p: &Value) -> Result<Value> {
    let identity = profile_identity(ctx, device, p).await?;
    let owner = identity["view_profile"].as_str().ok_or_else(denied)?;
    state(&ctx.data_dir(), owner, identity["profile"].as_str(), p)
}
fn state(dir: &std::path::Path, owner: &str, caller: Option<&str>, p: &Value) -> Result<Value> {
    let path = dir.join(format!(
        "podcasts-{:x}.json",
        Sha256::digest(owner.as_bytes())
    ));
    let mut progress: Value = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| failed())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        _ => return Err(failed()),
    };
    if let Some(changes) = p.get("changes") {
        if caller != Some(owner) || p["expected_owner"] != owner {
            return Err(denied());
        }
        let rows = changes
            .as_object()
            .filter(|v| v.len() <= 1024)
            .ok_or_else(bad)?;
        for (id, item) in rows {
            if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(bad());
            }
            let seconds = item["seconds"]
                .as_f64()
                .filter(|s| *s >= 0.)
                .ok_or_else(bad)?;
            let updated = item["updated"]
                .as_u64()
                .filter(|t| *t <= now() * 1000 + 300000)
                .ok_or_else(bad)?;
            if updated > progress[id]["updated"].as_u64().unwrap_or_default() {
                progress[id] = json!({"seconds":seconds,"updated":updated});
            }
        }
        let bytes = serde_json::to_vec(&progress).map_err(|_| failed())?;
        if bytes.len() > 512 * 1024 {
            return Err(bad());
        }
        let tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
        std::io::Write::write_all(&mut tmp.as_file(), &bytes).map_err(|_| failed())?;
        tmp.as_file().sync_all().map_err(|_| failed())?;
        tmp.persist(path).map_err(|_| failed())?;
    }
    Ok(json!({"owner":owner,"progress":progress}))
}
#[test]
fn profiles_keep_separate_episode_positions() {
    let dir = tempfile::tempdir().unwrap();
    let id = "d".repeat(64);
    let mut edit = json!({"expected_owner":"a","changes":{id.clone():{"seconds":45,"updated":2}}});
    state(dir.path(), "a", Some("a"), &edit).unwrap();
    assert!(state(dir.path(), "a", Some("b"), &edit).is_err());
    edit["changes"][&id]["updated"] = json!(1);
    edit["changes"][&id]["seconds"] = json!(8);
    assert_eq!(
        state(dir.path(), "a", Some("a"), &edit).unwrap()["progress"][&id]["seconds"],
        45.0
    );
    assert!(state(dir.path(), "b", Some("b"), &json!({})).unwrap()["progress"][&id].is_null());
}
