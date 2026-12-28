use super::*;
use sha2::{Digest, Sha256};
pub(super) async fn handle(ctx: &Ctx, device: &str, p: &Value) -> Result<Value> {
    let identity = profile_identity(ctx, device, p).await?;
    if identity["profile"] != identity["view_profile"] {
        return Err(denied());
    }
    let owner = identity["view_profile"].as_str().ok_or_else(denied)?;
    state(&ctx.data_dir(), owner, identity["profile"].as_str(), p)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

fn public_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && !url.contains(['?', '#', '@', '\\'])
        && url.len() <= 4096
}

fn valid_feed(id: &str, feed: &Value) -> bool {
    let Some(url) = feed["url"].as_str() else {
        return false;
    };
    public_url(url)
        && id == format!("{:x}", Sha256::digest(url.as_bytes()))
        && feed["title"].is_string()
        && feed["episodes"].as_array().is_some_and(|items| {
            items.iter().all(|e| {
                e["id"].as_str().is_some_and(valid_id)
                    && e["url"].as_str().is_some_and(public_url)
                    && e["title"].is_string()
                    && e["date"].is_string()
                    && e["mime"].is_string()
            })
        })
}

fn state(dir: &std::path::Path, owner: &str, caller: Option<&str>, p: &Value) -> Result<Value> {
    let path = dir.join(format!(
        "podcasts-{:x}.json",
        Sha256::digest(owner.as_bytes())
    ));
    let mut data: Value = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| failed())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        _ => return Err(failed()),
    };
    // Legacy files consist solely of episode positions keyed by SHA-256.
    if data.get("revision").is_none() {
        data = json!({"revision":0,"progress":data,"feeds":{},"saves":{},"notes":{}});
    }
    let before = data["revision"].as_u64().ok_or_else(failed)?;
    let mut revision = before;
    if p.get("changes").is_some() || p.get("edits").is_some() {
        if caller != Some(owner) || p["expected_owner"] != owner {
            return Err(denied());
        }
        for key in ["progress", "feeds", "saves", "notes"] {
            let Some(changes) = (if key == "progress" {
                p.get("changes")
            } else {
                p["edits"].get(key)
            }) else {
                continue;
            };
            let rows = changes
                .as_object()
                .filter(|v| v.len() <= 1024)
                .ok_or_else(bad)?;
            for (id, item) in rows {
                if !valid_id(id) {
                    return Err(bad());
                }
                let updated = item["updated"]
                    .as_u64()
                    .filter(|t| *t <= now() * 1000 + 300000)
                    .ok_or_else(bad)?;
                if updated <= data[key][id]["updated"].as_u64().unwrap_or_default() {
                    continue;
                }
                let v = &item["value"];
                let mut row = match key {
                    "progress" => {
                        json!({"seconds":item["seconds"].as_f64().filter(|s|*s>=0.).ok_or_else(bad)?})
                    }
                    _ if v.is_null() => json!({"value":null}),
                    "feeds" if valid_feed(id, v) => json!({"value":v}),
                    "saves" if v.is_boolean() => json!({"value":v}),
                    "notes" if v.as_str().is_some_and(|s| s.len() <= 4096) => json!({"value":v}),
                    _ => return Err(bad()),
                };
                revision = revision.checked_add(1).ok_or_else(failed)?;
                row["updated"] = json!(updated);
                row["revision"] = json!(revision);
                data[key][id] = row;
            }
        }
        if revision != before {
            data["revision"] = json!(revision);
            let bytes = serde_json::to_vec(&data).map_err(|_| failed())?;
            if bytes.len() > 512 * 1024 {
                return Err(bad());
            }
            let tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
            std::io::Write::write_all(&mut tmp.as_file(), &bytes).map_err(|_| failed())?;
            tmp.as_file().sync_all().map_err(|_| failed())?;
            tmp.persist(path).map_err(|_| failed())?;
        }
    }
    if caller != Some(owner) {
        data = json!({"progress":data["progress"],"revision":revision});
    }
    data["owner"] = json!(owner);
    if let Some(since) = p["since"]
        .as_u64()
        .filter(|s| *s <= before && p["expected_owner"] == owner)
    {
        for key in ["progress", "feeds", "saves", "notes"] {
            if let Some(map) = data[key].as_object_mut() {
                map.retain(|_, row| row["revision"].as_u64().unwrap_or_default() > since);
            }
        }
        data["delta"] = json!(true);
    }
    Ok(data)
}
#[test]
fn podcast_profile_delta_protects_owner_and_keeps_unfollow() {
    let dir = tempfile::tempdir().unwrap();
    let url = "https://example.invalid/rss";
    let id = format!("{:x}", Sha256::digest(url.as_bytes()));
    let push = json!({"expected_owner":"a","edits":{"feeds":{id.clone():{"updated":1,"value":{"url":url,"title":"Feed","episodes":[]}}},"notes":{id.clone():{"updated":1,"value":"chapter"}},"saves":{id.clone():{"updated":1,"value":true}}}});
    let read = |caller, p: &Value| state(dir.path(), "a", Some(caller), p);
    assert!(read("b", &push).is_err());
    let initial = read("a", &push).unwrap();
    assert_eq!(initial["revision"], 3);
    assert!(read("b", &json!({})).unwrap().get("notes").is_none());
    let changed=read("a",&json!({"since":3,"expected_owner":"a","edits":{"feeds":{id.clone():{"updated":2,"value":null}}}})).unwrap();
    assert_eq!(changed["revision"], 4);
    assert_eq!(changed["delta"], true);
    assert!(changed["feeds"][&id]["value"].is_null());
    assert_eq!(changed["notes"], json!({}));
    assert_eq!(
        read("a", &json!({"since":3,"expected_owner":"b"})).unwrap()["notes"][&id]["value"],
        "chapter"
    );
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
