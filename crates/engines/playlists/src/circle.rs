//! Private, read-only playlist imports. Resolve again at playback so removed
//! tracks become placeholders and new exact matches can fill existing gaps.
use super::*;
use serde::Deserialize;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    title: String,
    artist: String,
    audio_hash: String,
    duration_ms: u64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    id: String,
    name: String,
    visibility: String,
    updated: i64,
    songs: Vec<Reference>,
}
impl Snapshot {
    fn summary(&self) -> Summary {
        Summary {
            id: format!("circle:{}", self.id),
            kind: "playlist".into(),
            name: self.name.clone(),
            folder: String::new(),
            smart: false,
        }
    }
    async fn resolve(&self, ctx: &Ctx) -> Result<Vec<Option<String>>> {
        let identities: Vec<_> = self
            .songs
            .iter()
            .map(|s| json!({"audio_hash":s.audio_hash,"duration_ms":s.duration_ms}))
            .collect();
        let ids: Vec<Option<String>> = parse(
            ask(
                ctx,
                "library",
                "circle_matches",
                json!({"songs":identities}),
            )
            .await?,
        )?;
        if ids.len() != self.songs.len() {
            return Err(failed());
        }
        Ok(ids)
    }
}

pub(super) fn summaries(ctx: &Ctx, p: &Value) -> Result<Vec<Value>> {
    if p["folder"].is_string() {
        return Ok(vec![]);
    }
    let matcher = p["query"]
        .as_str()
        .filter(|q| !q.trim().is_empty())
        .map(Matcher::new);
    let mut out = vec![];
    if let Some(rows) = ctx.settings().get()["circle_lists"].as_object() {
        for value in rows.values() {
            let list: Snapshot = parse(value.clone())?;
            if matcher
                .as_ref()
                .is_none_or(|m| m.score(&Doc::title(&list.name)).is_some())
            {
                out.push(json!(list.summary()));
            }
        }
    }
    Ok(out)
}

pub(super) async fn dispatch(ctx: &Ctx, req: Request) -> Result<Value> {
    if req.method == "receive_circle" {
        if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="circles") {
            return Err(missing());
        }
        let snapshot: Snapshot = parse(req.params)?;
        if snapshot.id.len() != 32
            || !snapshot.id.bytes().all(|b| b.is_ascii_hexdigit())
            || snapshot.visibility != "public"
            || !(1..=500).contains(&snapshot.songs.len())
            || snapshot.songs.iter().any(|s| {
                s.title.len() > 200
                    || s.artist.len() > 200
                    || s.audio_hash.len() != 16
                    || !s.audio_hash.bytes().all(|b| b.is_ascii_hexdigit())
                    || !(1..=86_400_000).contains(&s.duration_ms)
            })
        {
            return Err(bad());
        }
        name(snapshot.name.clone())?;
        let id = snapshot.summary().id;
        let mut cfg = ctx.settings().get();
        let prev = &cfg["circle_lists"][&id];
        let snapshot = if prev.is_null() {
            if cfg["circle_lists"]
                .as_object()
                .is_some_and(|items| items.len() >= 50)
            {
                return Err(bad());
            }
            snapshot
        } else {
            parse(prev.clone())?
        };
        let resolved = snapshot.resolve(ctx).await?;
        let matched = resolved.iter().flatten().count();
        cfg["circle_lists"][&id] = json!(snapshot);
        ctx.settings().set(cfg)?;
        ctx.announce("playlists.changed", Changed { id: id.clone() });
        return Ok(json!({"playlist":id,"matched":matched,"missing":resolved.len()-matched}));
    }
    if !matches!(req.origin, Origin::LocalUi) {
        return Err(missing());
    }
    let id = req.params["id"].as_str().ok_or_else(bad)?;
    let mut cfg = ctx.settings().get();
    if cfg["circle_lists"][id].is_null() {
        return Err(missing());
    }
    let list: Snapshot = parse(cfg["circle_lists"][id].take())?;
    if req.method == "delete" {
        cfg["circle_lists"]
            .as_object_mut()
            .ok_or_else(failed)?
            .remove(id);
        ctx.settings().set(cfg)?;
        ctx.announce("playlists.changed", Changed { id: id.into() });
        return Ok(Value::Null);
    }
    if !matches!(req.method.as_str(), "get" | "play") {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Imported circle playlists are read-only.",
        ));
    }
    let resolved = list.resolve(ctx).await?;
    let mut song_ids: Vec<_> = resolved.iter().flatten().cloned().collect();
    if req.method == "play" {
        if song_ids.is_empty() {
            return Err(missing());
        }
        ask(
            ctx,
            "player",
            "set_queue",
            mood_queue(
                json!({"ids":song_ids,"start":0,"shuffle":req.params["shuffle"]==true}),
                &req.params["mood_skips"],
            ),
        )
        .await?;
        ask(ctx, "player", "play", json!({"queue_index":0})).await?;
        return Ok(json!({"song_ids":song_ids}));
    }
    let page: Get = parse(req.params)?;
    let offset = page.offset.unwrap_or(0);
    let limit = page.limit.unwrap_or(500);
    let total = song_ids.len();
    song_ids = song_ids.into_iter().skip(offset).take(limit).collect();
    let entries: Vec<_> = list
        .songs
        .iter()
        .zip(resolved)
        .enumerate()
        .skip(offset)
        .take(limit)
        .map(|(index, (reference, song))| json!({"index":index,"reference":reference,"song":song}))
        .collect();
    Ok(
        json!({"playlist":list.summary(),"options":Options::default(),"filters":[],"song_ids":song_ids,"total":total,"entries":entries,"entry_total":list.songs.len(),"read_only":true}),
    )
}

#[cfg(test)]
#[tokio::test]
async fn circle_import_preserves_order_and_gaps_without_sharing_the_copy() {
    use std::sync::Arc;
    let root = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let c = core.ctx("playlists".parse().unwrap(), root.path().into());
    let reference = json!({"title":"Example","artist":"Artist","duration_ms":12345,"audio_hash":"0011223344556677"});
    let mut doc = json!({"id":"a".repeat(32),"name":"Imported","updated":12,"visibility":"public","songs":[reference,reference,reference]});
    let request = |method: &str, params: Value, origin| Request {
        id: 1,
        method: method.into(),
        engine: "playlists".parse().unwrap(),
        params,
        origin,
    };
    let source = Origin::Engine {
        engine: "circles".parse().unwrap(),
    };
    assert!(
        dispatch(&c, request("receive_circle", doc.clone(), Origin::LocalUi))
            .await
            .is_err()
    );
    doc["songs"][1]["audio_hash"] = json!("1122334455667788");
    core.replies.lock().unwrap().insert(
        "library.circle_matches".into(),
        Outcome::Ok(json!(["first", null, "first"])),
    );
    let result = dispatch(&c, request("receive_circle", doc.clone(), source.clone()))
        .await
        .unwrap();
    assert_eq!(result["matched"], 2);
    assert_eq!(result["missing"], 1);
    let params = json!({"id":result["playlist"]});
    let list = dispatch(&c, request("get", params.clone(), Origin::LocalUi))
        .await
        .unwrap();
    assert!(list["entries"][1]["song"].is_null());
    assert_eq!(list["song_ids"], json!(["first", "first"]));
    assert!(
        dispatch(&c, request("get", params.clone(), source.clone()))
            .await
            .is_err()
    );
    doc["songs"][0]["path"] = json!("forbidden");
    assert!(
        dispatch(&c, request("receive_circle", doc, source))
            .await
            .is_err()
    );
    core.replies.lock().unwrap().insert(
        "library.circle_matches".into(),
        Outcome::Ok(json!(["first", "next", "first"])),
    );
    let list = dispatch(&c, request("get", params, Origin::LocalUi))
        .await
        .unwrap();
    assert_eq!(list["song_ids"], json!(["first", "next", "first"]));
}
