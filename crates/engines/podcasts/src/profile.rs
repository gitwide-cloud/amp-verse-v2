use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Extras {
    pub(super) revision: u64,
    pub(super) saves: BTreeSet<String>,
    pub(super) notes: BTreeMap<String, String>,
    pub(super) pending: BTreeMap<String, BTreeMap<String, Value>>,
}

pub(super) fn now() -> Result<u64, ApiError> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| failed())?
        .as_millis() as u64)
}

// Credentials and signed enclosure URLs stay on the device that fetched the feed.
fn plain_url(url: &str) -> bool {
    feed::http_url(url).is_ok() && !url.contains(['?', '#', '@', '\\']) && url.len() <= 4096
}
fn public_feed(feed: &Feed) -> Option<Value> {
    if !plain_url(&feed.url) {
        return None;
    }
    let episodes:Vec<_>=feed.episodes.iter().filter(|e|plain_url(&e.url)).map(|e|{
        json!({"id":e.id,"title":e.title,"date":e.date,"url":e.url,"mime":e.mime,"duration":e.duration})
    }).collect();
    let artwork = if plain_url(&feed.artwork) {
        feed.artwork.as_str()
    } else {
        ""
    };
    Some(
        json!({"url":feed.url,"title":feed.title,"author":feed.author,"categories":feed.categories,"artwork":artwork,"episodes":episodes}),
    )
}
impl Extras {
    pub(super) fn follow(&mut self, id: &str, feed: Option<&Feed>, updated: u64) {
        let value = match feed {
            Some(feed) => {
                let Some(value) = public_feed(feed) else {
                    return;
                };
                value
            }
            None => Value::Null,
        };
        self.edit("feeds", id, value, updated);
    }
    pub(super) fn edit(&mut self, key: &str, id: &str, value: Value, updated: u64) {
        self.set(key, id, &value);
        let map = self.pending.entry(key.into()).or_default();
        let stamp = map
            .get(id)
            .and_then(|row| row["updated"].as_u64())
            .unwrap_or_default();
        map.insert(
            id.into(),
            json!({"updated":updated.max(stamp.saturating_add(1)),"value":value}),
        );
    }
    fn set(&mut self, key: &str, id: &str, value: &Value) {
        match key {
            "saves" => {
                if value == true {
                    self.saves.insert(id.into());
                } else {
                    self.saves.remove(id);
                }
            }
            "notes" => {
                if let Some(note) = value.as_str() {
                    self.notes.insert(id.into(), note.into());
                } else {
                    self.notes.remove(id);
                }
            }
            _ => {}
        }
    }
    pub(super) fn apply(
        &mut self,
        feeds: &mut BTreeMap<String, Feed>,
        response: &Value,
    ) -> Result<(), ApiError> {
        self.revision = response["revision"].as_u64().ok_or_else(bad)?;
        for key in ["feeds", "saves", "notes"] {
            let Some(items) = response[key].as_object() else {
                continue;
            };
            for (id, row) in items {
                if let Some(edits) = self.pending.get_mut(key)
                    && let Some(edit) = edits.get(id)
                {
                    if row["updated"].as_u64() < edit["updated"].as_u64() {
                        continue;
                    }
                    edits.remove(id);
                }
                let v = &row["value"];
                if key != "feeds" {
                    self.set(key, id, v);
                    continue;
                }
                if v.is_null() {
                    feeds.remove(id);
                    continue;
                }
                let feed: Feed = parse(v.clone())?;
                if !plain_url(&feed.url)
                    || *id != format!("{:x}", Sha256::digest(feed.url.as_bytes()))
                    || feed.episodes.iter().any(|e| {
                        !plain_url(&e.url)
                            || e.id.len() != 64
                            || !e.id.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    || (!feed.artwork.is_empty() && !plain_url(&feed.artwork))
                {
                    return Err(bad());
                }
                if feeds.get(id).and_then(public_feed).as_ref() != Some(v) {
                    feeds.insert(id.clone(), feed);
                }
            }
        }
        self.pending.retain(|_, edits| !edits.is_empty());
        Ok(())
    }
}

#[test]
fn offline_edits_survive_until_ack_and_private_urls_are_excluded() {
    let mut data = Extras::default();
    let url = "https://example.invalid/rss";
    let id = format!("{:x}", Sha256::digest(url.as_bytes()));
    let mut feed:Feed=parse(json!({"title":"Music","url":url,"episodes":[{"id":"e".repeat(64),"url":"https://example.invalid/e.mp3?signature=sensitive","date":"","title":"Private","mime":"audio/mpeg"}]})).unwrap();
    data.follow(&id, Some(&feed), 1);
    assert!(!serde_json::to_string(&data).unwrap().contains("sensitive"));
    let value = data.pending["feeds"][&id].clone();
    data.pending.clear();
    data.edit("notes", "e", json!("local"), 5);
    data.edit("saves", "e", json!(true), 6);
    let mut feeds = BTreeMap::new();
    let response = json!({"feeds":{id.clone():value},"notes":{"e":{"value":"old"}},"saves":{"e":{"value":false}},"revision":42});
    data.apply(&mut feeds, &response).unwrap();
    assert_eq!(feeds[&id].title, "Music");
    assert!(data.saves.contains("e"));
    assert_eq!(data.notes["e"], "local");
    data.pending.clear();
    data.apply(&mut feeds, &response).unwrap();
    assert_eq!(data.notes["e"], "old");
    assert!(!data.saves.contains("e"));
    feed.url = "https://example.invalid/rss?key=sensitive".into();
    assert!(public_feed(&feed).is_none());
}
