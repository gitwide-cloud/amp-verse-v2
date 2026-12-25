//! Only the authenticated Server engine may import or export these reduced records.
use super::*;
use crate::visibility::audio_id::{AudioId, Match, match_audio};
fn kind(v: &Value) -> &str {
    match v.as_str() {
        Some(s @ ("intro" | "outro" | "drop" | "breakdown" | "loop")) => s,
        _ => "hot",
    }
}
fn sample(v: &Value) -> Value {
    let f = &v["features"];
    json!({"accepted":v["accepted"]==true,"kind":kind(&v["kind"]),"features":{"phrase":f["phrase"]==true,"bar":f["bar"].as_u64().map(|x|1+x.saturating_sub(1)%8),"energy":f["energy"].as_f64().map(|x|(x.clamp(0.,1.)*10.).round()/10.)}})
}
fn identity(p: &Preparation) -> Option<AudioId> {
    let id: AudioId = parse(p.extensions.get("audio_id")?.clone()).ok()?;
    (id.fp.len() <= 20000 && match_audio(&id, &id) == Match::Version).then_some(id)
}
pub(super) fn share(e: &LibraryEngine, c: &Connection, p: Value) -> R<Value> {
    if p["analysis"] != true {
        return Ok(json!({"sets":[],"tuning":[]}));
    }
    let ids = p["ids"]
        .as_array()
        .filter(|ids| ids.len() <= 25)
        .ok_or_else(bad)?;
    let allowed = p["unlisted"].as_array();
    let mut sets = vec![];
    for id in ids {
        let Ok(i) = e.index.lookup(id.as_str().ok_or_else(bad)?) else {
            continue;
        };
        match e.index.privacy.level(&e.index.locations[i]) {
            Visibility::Public => {}
            Visibility::Unlisted
                if p["scope"] == "partner" && allowed.is_some_and(|a| a.contains(id)) => {}
            _ => continue,
        }
        let prep = &e.index.library.tracks[i].preparation;
        let Some(audio) = identity(prep) else {
            continue;
        };
        let cues=prep.manual_cues.iter().take(8).map(|cue|json!({"position":cue.seconds,"slot":cue.number,"kind":kind(cue.extensions.get("import_kind").unwrap_or(&Value::Null)),"length":cue.extensions.get("length").and_then(Value::as_f64)})).collect::<Vec<_>>();
        if !cues.is_empty() {
            sets.push(json!({"audio_id":audio,"cues":cues}));
        }
    }
    let mut tuning = vec![];
    if p["tuning"] == true {
        for example in rows(
            c,
            "SELECT json_object('song',song,'data',json(item)) FROM examples ORDER BY rowid DESC LIMIT 512",
            [],
        )? {
            let Ok(i) = e.index.lookup(example["song"].as_str().ok_or_else(bad)?) else {
                continue;
            };
            if e.index.privacy.level(&e.index.locations[i]) == Visibility::Public {
                tuning.push(sample(&example["data"]));
                if tuning.len() == 32 {
                    break;
                }
            }
        }
    }
    Ok(json!({"sets":sets,"tuning":tuning}))
}
pub(super) fn receive(e: &LibraryEngine, ctx: &Ctx, c: &mut Connection, p: Value) -> R<Value> {
    let source = p["source"]
        .as_str()
        .filter(|s| s.len() <= 160 && (s.starts_with("circle:") || s.starts_with("partner:")))
        .ok_or_else(bad)?;
    let tx = c.transaction().map_err(|_| failed())?;
    if p["learn_from"] != true {
        tx.execute("DELETE FROM tuning WHERE peer=?", [source])
            .map_err(|_| failed())?;
        tx.execute(
            "DELETE FROM review WHERE source=? AND action IS NULL",
            [source],
        )
        .map_err(|_| failed())?;
        tx.commit().map_err(|_| failed())?;
        return Ok(Value::Null);
    }
    if let Some(samples) = p["tuning"].as_array() {
        let reduced = samples
            .iter()
            .take(32)
            .map(|v| {
                let mut x = sample(v);
                x["peer"] = json!(true);
                x
            })
            .collect::<Vec<_>>();
        tx.execute(
            "INSERT OR REPLACE INTO tuning VALUES(?,?)",
            params![source, json!(reduced).to_string()],
        )
        .map_err(|_| failed())?;
    }
    let name = p["name"]
        .as_str()
        .filter(|s| s.len() <= 100 && !s.contains(['/', '\\']) && !s.chars().any(char::is_control))
        .unwrap_or("Partner");
    let mut touched = vec![];
    let mut sets = vec![];
    for set in p["sets"]
        .as_array()
        .filter(|a| a.len() <= 25)
        .ok_or_else(bad)?
    {
        let remote: AudioId = parse(set["audio_id"].clone())?;
        if remote.fp.len() > 20000 || match_audio(&remote, &remote) != Match::Version {
            continue;
        }
        sets.push((remote, set));
    }
    if !sets.is_empty() {
        for (i, t) in e.index.library.tracks.iter().enumerate() {
            let loc = &e.index.locations[i];
            if !e.index.privacy.shared(loc) {
                continue;
            }
            let prep = &t.preparation;
            let Some(local) = identity(prep) else {
                continue;
            };
            for (remote, set) in &sets {
                if local.duration_ms.abs_diff(remote.duration_ms) > 500
                    || match_audio(&local, remote) != Match::Version
                {
                    continue;
                }
                for cue in set["cues"].as_array().ok_or_else(bad)?.iter().take(8) {
                    let Some(at) = cue["position"]
                        .as_f64()
                        .filter(|v| *v >= 0. && *v < local.duration_ms as f64 / 1000.)
                    else {
                        continue;
                    };
                    let slot = cue["slot"].as_u64().filter(|v| (1..=8).contains(v));
                    let length = cue["length"]
                        .as_f64()
                        .filter(|v| *v > 0. && *v + at <= local.duration_ms as f64 / 1000.);
                    let k = kind(&cue["kind"]);
                    if k == "loop" && length.is_none() {
                        continue;
                    }
                    propose(
                        &tx,
                        &loc.id,
                        prep,
                        source,
                        json!({"slot":slot,"position":at,"kind":k,"length":length,"name":k}),
                        &format!("{name}'s cue"),
                        0.65,
                    )?;
                }
                touched.push(&loc.id);
            }
        }
    }
    tx.commit().map_err(|_| failed())?;
    for song in touched {
        emit(c, ctx, song)?
    }
    Ok(Value::Null)
}
