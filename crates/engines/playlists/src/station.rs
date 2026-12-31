use super::*;
use std::collections::{BTreeSet, HashSet};

pub(super) fn validate(value: &Value) -> Result<Option<Value>> {
    if value.is_null() {
        return Ok(None);
    }
    let text = |v: &Value| {
        v.as_str().is_some_and(|s| {
            !s.trim().is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
        })
    };
    let sources = value["sources"].as_array().ok_or_else(bad)?;
    let ok = match value["kind"].as_str() {
        Some("genre" | "artist") => text(&value["terms"]),
        Some("similar") => text(&value["seed"]),
        Some("sonic") => value["seed"].is_null() || text(&value["seed"]),
        Some("mood") => matches!(
            value["mood"].as_str(),
            Some("calm" | "upbeat" | "intense" | "mellow")
        ),
        Some("discovery" | "energy" | "custom") => true,
        _ => false,
    };
    if let Some(r) = value.get("radio") {
        if !r.is_object()
            || !r["discovery"].as_u64().is_some_and(|n| n <= 100)
            || !r["energy"].as_u64().is_some_and(|n| (1..=10).contains(&n))
            || !matches!(r["variety"].as_str(), Some("focused" | "balanced" | "wide"))
            || !matches!(
                r["mood"].as_str(),
                Some("any" | "upbeat" | "calm" | "mellow" | "intense")
            )
            || !r["avoid"].is_boolean()
            || !r["seeds"].as_array().is_some_and(|a| {
                a.len() <= 24
                    && a.iter().all(|v| {
                        matches!(
                            v["type"].as_str(),
                            Some("song" | "artist" | "genre" | "bpm")
                        ) && text(&v["value"])
                    })
            })
            || !r["feedback"].as_array().is_some_and(|a| {
                a.len() <= 128 && a.iter().all(|v| v["like"].is_boolean() && text(&v["id"]))
            })
        {
            return Err(bad());
        }
    }
    if !ok
        || !(1..=64).contains(&sources.len())
        || value.to_string().len() > 65536
        || value
            .get("excluded")
            .is_some_and(|ids| ids.as_array().is_none_or(|rows| !rows.iter().all(text)))
        || !sources.iter().all(|s| match s["type"].as_str() {
            Some("All") => sources.len() == 1,
            Some("Playlist" | "Crate") => text(&s["id"]),
            Some("Folder") => text(&s["path"]),
            _ => false,
        })
    {
        return Err(bad());
    }
    Ok(Some(value.clone()))
}

// Resolve current membership on each open, without recursively following a station inside a crate.
pub(super) async fn query(
    ctx: &Ctx,
    roots: Vec<Folder>,
    mut query: Value,
    audience: Option<bool>,
) -> Result<Value> {
    let Some(v) = validate(&query["rule"]["station"])? else {
        return Ok(query);
    };
    if (v["kind"] == "discovery" || v["radio"].is_object()) && audience.is_none() {
        let owned = roots.clone();
        let likes = tokio::task::spawn_blocking(move || list(&owned))
            .await
            .map_err(|_| failed())??
            .into_iter()
            .find(|s| !s.smart && s.name.eq_ignore_ascii_case("Likes"));
        if let Some(l) = likes
            && let Ok(mut page) = Box::pin(indexed(
                ctx,
                roots.clone(),
                "get".into(),
                json!({"id":l.id}),
                None,
            ))
            .await
        {
            query["liked_ids"] = page["song_ids"].take();
        }
    }
    let mut ids = BTreeSet::new();
    let mut lists = HashSet::new();
    for s in v["sources"].as_array().ok_or_else(bad)? {
        match s["type"].as_str() {
            Some("Playlist") => {
                lists.insert(s["id"].as_str().ok_or_else(bad)?.to_owned());
            }
            Some("Crate") => {
                let key = s["id"].as_str().ok_or_else(bad)?;
                if let Some(public) = audience
                    && project(ctx, public, &[key], &[]).await?.lists.is_empty()
                {
                    return Err(missing());
                }
                for entry in crates::station_entries(ctx, key, audience).await? {
                    match entry {
                        Entry::Song { id } => {
                            ids.insert(id);
                        }
                        Entry::Playlist { id } => {
                            lists.insert(id);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if lists.len() > 1024 {
        return Err(bad());
    }
    for id in lists {
        let (root, smart, _) = resolve(&roots, &id)?;
        if smart {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "A station source cannot contain another station.",
            ));
        }
        let selected = vec![root.clone()];
        let mut page = Box::pin(indexed(
            ctx,
            selected,
            "get".into(),
            json!({"id":id}),
            audience,
        ))
        .await?;
        ids.extend(parse::<Vec<String>>(page["song_ids"].take())?);
    }
    query["station_ids"] = json!(ids);
    Ok(query)
}

#[test]
fn station_sources_are_explicit() {
    let valid = json!({"kind":"similar","seed":"A","sources":[{"type":"Crate","id":"crate:q"},{"type":"Playlist","id":"list:1"}]});
    assert_eq!(validate(&valid).unwrap(), Some(valid));
    assert!(validate(&json!({"kind":"similar","sources":[{"type":"All"}]})).is_err());
    assert!(validate(&json!({"kind":"custom","sources":[]})).is_err());
    for seed in [Value::Null, json!("start")] {
        let station =
            json!({"kind":"sonic","seed":seed,"sources":[{"type":"Playlist","id":"test"}]});
        assert_eq!(validate(&station).unwrap(), Some(station));
    }
    assert!(validate(&json!({"kind":"sonic","seed":"  ","sources":[{"type":"All"}]})).is_err());
    assert!(validate(&Value::Null).unwrap().is_none());
}
