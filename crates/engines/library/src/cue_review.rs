//! Review queues and learning examples live in the profile, never in shared preparation files.
use super::*;
use data::Preparation;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
type R<T> = Result<T, ApiError>;
mod peer;

fn db(ctx: &Ctx) -> R<Connection> {
    std::fs::create_dir_all(ctx.data_dir()).map_err(|_| failed())?;
    let c = Connection::open(ctx.data_dir().join("cue-review.sqlite")).map_err(|_| failed())?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS review(id TEXT PRIMARY KEY,song TEXT, source TEXT, item TEXT, action TEXT, delta TEXT);
 CREATE INDEX IF NOT EXISTS review_song ON review(song,action);
 CREATE TABLE IF NOT EXISTS examples(id TEXT PRIMARY KEY, song TEXT, source TEXT, item TEXT);
 CREATE INDEX IF NOT EXISTS examples_song ON examples(song,source);
 CREATE TABLE IF NOT EXISTS tuning(peer TEXT PRIMARY KEY, samples TEXT);").map_err(|_|failed())?;
    Ok(c)
}
fn rows(c: &Connection, sql: &str, args: impl rusqlite::Params) -> R<Vec<Value>> {
    let mut q = c.prepare(sql).map_err(|_| failed())?;
    let mut cursor = q.query(args).map_err(|_| failed())?;
    let mut values = Vec::new();
    while let Some(row) = cursor.next().map_err(|_| failed())? {
        let text: String = row.get(0).map_err(|_| failed())?;
        values.push(serde_json::from_str(&text).map_err(|_| failed())?);
    }
    Ok(values)
}
fn emit(c: &Connection, ctx: &Ctx, song: &str) -> R<()> {
    let n:i64=c.query_row("SELECT count(*) FROM review WHERE song=? AND action IS NULL AND song NOT IN(SELECT song FROM review WHERE action='never_for_song')",[song],|r|r.get(0)).map_err(|_|failed())?;
    ctx.announce("library.cue_suggestions", json!({"song":song,"count":n}));
    Ok(())
}
fn features(p: &Preparation, at: f64) -> Value {
    let g = p.extensions.get("genius").unwrap_or(&Value::Null);
    let bars = g["bars"]["value"].as_array();
    let bar = bars
        .map(|bs| bs.partition_point(|b| b["start"].as_f64().unwrap_or(0.) <= at))
        .unwrap_or(0);
    let beat = g["beats"]["value"]
        .as_array()
        .map(|bs| bs.partition_point(|b| b.as_f64().unwrap_or(0.) <= at));
    let row = bars
        .and_then(|bs| bs.get(bar.saturating_sub(1)))
        .unwrap_or(&Value::Null);
    let phrase = g["phrases"]["value"].as_array().is_some_and(|a| {
        a.iter()
            .any(|v| v.as_f64().is_some_and(|s| (s - at).abs() < 0.25))
    });
    // Deep stores mean spectral flux per bar as an onset feature.
    let onset = row["onset"].as_f64();
    json!({"bar":bar,"beat":beat,"energy":row["energy"].as_f64(),"phrase":phrase,"onset":onset})
}
fn hash(v: Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))
}
pub(super) fn track_imports(ctx: &Ctx, song: &str, p: &Preparation) -> R<()> {
    let mut c = db(ctx)?;
    let tx = c.transaction().map_err(|_| failed())?;
    tx.execute(
        "DELETE FROM examples WHERE song=? AND source LIKE 'import:%'",
        [song],
    )
    .map_err(|_| failed())?;
    for cue in &p.manual_cues {
        let Some(source) = cue
            .extensions
            .get("set_by")
            .and_then(Value::as_str)
            .filter(|s| s.starts_with("import:"))
        else {
            continue;
        };
        let kind = cue
            .extensions
            .get("import_kind")
            .and_then(Value::as_str)
            .unwrap_or("hot");
        let example =
            json!({"source":source,"kind":kind,"accepted":true,"features":features(p,cue.seconds)});
        tx.execute(
            "INSERT INTO examples VALUES (?,?,?,?)",
            params![
                hash(json!([song, cue.id])),
                song,
                source,
                example.to_string()
            ],
        )
        .map_err(|_| failed())?;
    }
    tx.commit().map_err(|_| failed())
}
fn status(c: &Connection) -> R<Value> {
    let mut stats = json!({"examples":0,"accepted":0,"rejected":0,"imported":0,"by_app":{}});
    let mut q=c.prepare("SELECT source,json_extract(item,'$.accepted'),count(*) FROM examples GROUP BY source,2").map_err(|_|failed())?;
    let mut cursor = q.query([]).map_err(|_| failed())?;
    while let Some(r) = cursor.next().map_err(|_| failed())? {
        let src: String = r.get(0).map_err(|_| failed())?;
        let accepted: bool = r.get(1).map_err(|_| failed())?;
        let n: u64 = r.get(2).map_err(|_| failed())?;
        for k in ["examples", if accepted { "accepted" } else { "rejected" }] {
            stats[k] = json!(stats[k].as_u64().unwrap_or(0) + n)
        }
        if let Some(app) = src.strip_prefix("import:") {
            stats["imported"] = json!(stats["imported"].as_u64().unwrap_or(0) + n);
            stats["by_app"][app] = json!(n);
        }
    }
    Ok(stats)
}

fn rate(examples: &[Value], f: &Value, kind: &str) -> (f64, Option<String>) {
    let mut score = 0.;
    let mut norm = 0.;
    let mut app = None;
    for ex in examples {
        let old = &ex["features"];
        if old["bar"] == 0 || f["bar"] == 0 || (ex["kind"] != kind && ex["kind"] != "hot") {
            continue;
        }
        let source = ex["source"].as_str().unwrap_or_default();
        let mut weight = if source.starts_with("import:") {
            2.
        } else {
            1.
        };
        if ex["peer"] == true {
            weight = 0.25;
        }
        norm += weight;
        if old["phrase"] != f["phrase"]
            || old["bar"].as_u64().unwrap_or_default() % 8
                != f["bar"].as_u64().unwrap_or_default() % 8
        {
            continue;
        }
        if old["energy"]
            .as_f64()
            .zip(f["energy"].as_f64())
            .is_some_and(|(a, b)| (a - b).abs() > 0.25)
        {
            continue;
        }
        if let Some((a, b)) = old["onset"].as_f64().zip(f["onset"].as_f64())
            && (a - b).abs() > a.abs().max(b.abs()) * 0.5
        {
            weight *= 0.5;
        }
        if ex["accepted"] == true {
            score += weight;
            if let Some(name) = source.strip_prefix("import:") {
                app = Some(name.to_owned())
            }
        } else {
            score -= weight
        }
    }
    (score / (1. + norm), app)
}
fn propose(
    c: &Connection,
    song: &str,
    p: &Preparation,
    source: &str,
    cue: Value,
    reason: &str,
    confidence: f64,
) -> R<()> {
    let at = cue["position"]
        .as_f64()
        .filter(|s| s.is_finite() && *s >= 0. && *s <= 86400.)
        .ok_or_else(bad)?;
    if p.analysis.as_ref().is_some_and(|a| at > a.duration) {
        return Ok(());
    }
    let mut existing = None;
    for current in p.manual_cues.iter().chain(&p.cues) {
        if (current.seconds - at).abs() <= 0.001 {
            return Ok(());
        }
        if (cue["slot"].is_u64() && cue["slot"].as_u64() == current.number.map(u64::from))
            || (current.seconds - at).abs() <= 2.
        {
            existing = Some(current);
            break;
        }
    }
    if source == "genius"
        && existing.is_some_and(|v| {
            confidence
                <= v.extensions
                    .get("confidence")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.5)
        })
    {
        return Ok(());
    }
    let key = hash(json!([
        song,
        source,
        cue["kind"],
        cue["slot"],
        (at * 1000.).round() as u64
    ]));
    let mut item = json!({"suggestion":key,"song":song,"source":source,"cue":cue,"confidence":confidence,"reason":reason,"kind":"add"});
    if let Some(v) = existing {
        item["kind"] = json!(if (at - v.seconds).abs() <= 2. {
            "move"
        } else {
            "replace"
        });
        item["replaces"] = json!({"id":v.id,"slot":v.number,"position":v.seconds,"name":v.label,"set_by":v.extensions.get("set_by").and_then(Value::as_str).unwrap_or("user")});
        item["guard"] = json!(v);
    }
    c.execute("INSERT OR IGNORE INTO review(id,song,source,item) SELECT ?,?,?,? WHERE NOT EXISTS(SELECT 1 FROM review WHERE song=? AND action='never_for_song')",params![key,song,source,item.to_string(),song]).map_err(|_|failed())?;
    Ok(())
}
pub(super) fn analyzed(ctx: &Ctx, song: &str, p: &Preparation) -> R<()> {
    let Some(g) = p.extensions.get("genius") else {
        return Ok(());
    };
    if !g["mix_in"]["value"].is_array()
        && !g["mix_out"]["value"].is_array()
        && !g["sections"]["value"].is_array()
    {
        return Ok(());
    }
    if p.manual_cues.iter().any(|v| {
        v.extensions
            .get("set_by")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("import:"))
    }) {
        track_imports(ctx, song, p)?
    }
    let mut c = db(ctx)?;
    let tx = c.transaction().map_err(|_| failed())?;
    tx.execute(
        "DELETE FROM review WHERE song=? AND source='genius' AND action IS NULL",
        [song],
    )
    .map_err(|_| failed())?;
    let mut examples = rows(
        &tx,
        "SELECT item FROM examples WHERE song<>? ORDER BY rowid DESC LIMIT 512",
        [song],
    )?;
    for remote in rows(&tx, "SELECT samples FROM tuning LIMIT 20", [])? {
        if let Some(items) = remote.as_array() {
            examples.extend(items.iter().cloned())
        }
    }
    for (field, kind) in [("mix_in", "intro"), ("mix_out", "outro")] {
        let Some(points) = g[field]["value"].as_array() else {
            continue;
        };
        let mut best = None;
        for candidate in points.iter().take(16) {
            let Some(at) = candidate["seconds"]
                .as_f64()
                .filter(|s| (0.0..=86400.).contains(s))
            else {
                continue;
            };
            let (learned, app) = rate(&examples, &features(p, at), kind);
            let confidence = (candidate["score"].as_f64().unwrap_or_default() / 5. + 0.2 * learned)
                .clamp(0., 1.);
            if confidence < 0.5
                || best
                    .as_ref()
                    .is_some_and(|(score, _, _)| *score >= confidence)
            {
                continue;
            }
            let reason = if learned > 0.
                && let Some(name) = app
            {
                format!(
                    "Like the cues you set in {}",
                    match name.as_str() {
                        "virtualdj" => "VirtualDJ",
                        "serato" => "Serato",
                        "mixxx" => "Mixxx",
                        "rekordbox" => "rekordbox",
                        "traktor" => "Traktor",
                        "engine_dj" => "Engine DJ",
                        _ => "your DJ software",
                    }
                )
            } else {
                format!("Strong {kind} phrase")
            };
            best = Some((confidence, at, reason));
        }
        if let Some((confidence, at, reason)) = best {
            propose(
                &tx,
                song,
                p,
                "genius",
                json!({"position":at,"kind":kind,"name":kind}),
                &reason,
                confidence,
            )?;
        }
    }
    if let Some(sections) = g["sections"]["value"].as_array() {
        for part in sections.iter().take(64) {
            let Some(label @ ("drop" | "breakdown")) = part["label"].as_str() else {
                continue;
            };
            if part["start"]
                .as_f64()
                .is_some_and(|v| (0.0..=86400.).contains(&v))
            {
                propose(
                    &tx,
                    song,
                    p,
                    "genius",
                    json!({"position":part["start"],"kind":label,"name":label}),
                    &format!("{label} detected"),
                    g["sections"]["confidence"]
                        .as_f64()
                        .unwrap_or(0.5)
                        .clamp(0., 1.),
                )?;
            }
        }
    }
    tx.commit().map_err(|_| failed())?;
    emit(&c, ctx, song)
}

impl LibraryEngine {
    fn accept_delta(&self, i: usize, item: &Value, replace: bool) -> R<Value> {
        let loc = &self.index.locations[i];
        let row = json!({"id":loc.id,"path":loc.root.join(&loc.relative),"stamp":[loc.size,loc.modified]});
        let (_, before, _) = self.dj_current(&row)?;
        let mut p: Preparation = parse(before.clone())?;
        let slot = if replace {
            let guard = &item["guard"];
            if !guard.is_object() {
                return Err(bad());
            }
            let existing = [&mut p.manual_cues, &mut p.cues]
                .into_iter()
                .find_map(|list| {
                    list.iter()
                        .position(|c| json!(c) == *guard)
                        .map(|i| list.remove(i))
                })
                .ok_or_else(|| {
                    ApiError::new(ErrorCode::Busy, "This cue has changed. Review it again.")
                })?;
            existing.number
        } else {
            None
        };
        let slot = slot
            .or_else(|| {
                (1..=8).find(|n| {
                    !p.manual_cues
                        .iter()
                        .chain(&p.cues)
                        .any(|c| c.number == Some(*n))
                })
            })
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::Busy,
                    "All eight cue slots are in use. Free a slot or choose Replace.",
                )
            })?;
        let cue = &item["cue"];
        let v = json!({"id":format!("review-{}",item["suggestion"].as_str().ok_or_else(bad)?),"seconds":cue["position"],"label":cue["name"],"kind":if cue["kind"]=="loop"{"loop"}else{"hot_cue"},"number":slot,"length":cue["length"],"color":cue["color"],"set_by":"user","locked":true,"confidence":item["confidence"],"review_source":item["source"],"import_kind":cue["kind"]});
        p.manual_cues.push(parse(v)?);
        p.validate().map_err(|_| bad())?;
        Ok(super::dj_preview::apply::record(&row, &before, &json!(p)))
    }

    fn answer(&mut self, ctx: &Ctx, c: &mut Connection, p: Value, undo: bool) -> R<Value> {
        let key = p["suggestion"].as_str().ok_or_else(bad)?;
        let (text, prior, old): (String, Option<String>, Option<String>) = c
            .query_row(
                "SELECT item,action,delta FROM review WHERE id=?",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|_| failed())?
            .ok_or_else(missing)?;
        let item: Value = serde_json::from_str(&text).map_err(|_| failed())?;
        let song = item["song"].as_str().ok_or_else(bad)?;
        let i = self.index.lookup(song)?;
        let tx = c.transaction().map_err(|_| failed())?;
        let delta = if undo {
            if prior.is_none() {
                return Err(bad());
            }
            tx.execute("UPDATE review SET action=NULL,delta=NULL WHERE id=?", [key])
                .map_err(|_| failed())?;
            tx.execute("DELETE FROM examples WHERE id=?", [key])
                .map_err(|_| failed())?;
            old.map(|v| serde_json::from_str::<Value>(&v).map_err(|_| failed()))
                .transpose()?
        } else {
            if prior.is_some()||tx.query_row("SELECT EXISTS(SELECT 1 FROM review WHERE song=? AND action='never_for_song')",[song],|r|r.get::<_,bool>(0)).map_err(|_|failed())?{return Err(missing())}
            let action = p["action"].as_str().ok_or_else(bad)?;
            let delta = match action {
                "add" | "replace" => Some(self.accept_delta(i, &item, action == "replace")?),
                "skip" | "never_for_song" => None,
                _ => return Err(bad()),
            };
            let loc = &self.index.library.tracks[i].preparation;
            let ex = json!({"kind":item["cue"]["kind"],"source":item["source"],"accepted":delta.is_some(),"features":features(loc,item["cue"]["position"].as_f64().ok_or_else(bad)?)});
            tx.execute(
                "INSERT INTO examples VALUES(?,?,?,?)",
                params![key, song, item["source"].as_str(), ex.to_string()],
            )
            .map_err(|_| failed())?;
            tx.execute(
                "UPDATE review SET action=?,delta=? WHERE id=?",
                params![action, delta.as_ref().map(Value::to_string), key],
            )
            .map_err(|_| failed())?;
            delta
        };
        if let Some(delta) = delta {
            if self.scans.running() {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Wait for the scan to finish.",
                ));
            }
            self.dj_apply(ctx, &delta, undo)?;
        }
        tx.commit().map_err(|_| failed())?;
        emit(c, ctx, song)?;
        Ok(json!({"suggestion":key}))
    }
    pub(super) fn review(&mut self, ctx: &Ctx, method: &str, p: Value) -> R<Value> {
        let mut c = db(ctx)?;
        match method{
    "cue_learning"=>status(&c),
    "cue_share"=>peer::share(self,&c,p),
    "cue_receive"=>peer::receive(self,ctx,&mut c,p),
    "cue_suggestion_answer"|"cue_suggestion_undo"=>self.answer(ctx,&mut c,p,method=="cue_suggestion_undo"),
    "cue_suggestions_summary"=>c.query_row("SELECT count(distinct song),count(*) FROM review WHERE action IS NULL AND song NOT IN(SELECT song FROM review WHERE action='never_for_song')",[],|r|Ok(json!({"songs":r.get::<_,u64>(0)?,"total":r.get::<_,u64>(1)?}))).map_err(|_|failed()),
    "cue_suggestions"=>{
      let limit=p["limit"].as_u64().unwrap_or(50).clamp(1,500);
      let offset=p["offset"].as_u64().unwrap_or(0);
      let mut list=rows(&c,"SELECT item FROM review WHERE action IS NULL AND song NOT IN(SELECT song FROM review WHERE action='never_for_song') AND (?1 IS NULL OR song=?1) ORDER BY rowid DESC LIMIT ?2 OFFSET ?3",params![p["song"].as_str(),limit,offset])?;
      for row in &mut list{row.as_object_mut().ok_or_else(failed)?.remove("guard");}
      Ok(Value::Array(list))
    }
    _=>Err(bad())
  }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[tokio::test]
    async fn cue_review_requires_a_decision_and_preserves_newer_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let dir = root.join("music");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("one.wav");
        let audio = super::super::tests::tone(250.);
        std::fs::write(&path, &audio).unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("library".parse().unwrap(), root.join("profile"));
        let mut e = LibraryEngine::default();
        e.start(ctx.clone()).await.unwrap();
        super::super::tests::call(&mut e, &ctx, "add_folder", json!({"path":dir})).await;
        super::super::tests::finish_scan(&mut e, &ctx).await;
        let id = e.index.locations[0].id.clone();
        let cue =
            json!({"id":"old","label":"Private cue","seconds":0.01,"number":1,"kind":"hot_cue"});
        super::super::tests::call(&mut e, &ctx, "set_cues", json!({"id":id,"cues":[cue]})).await;
        let analyze = |score: f64| Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: "apply_analysis".into(),
            params: json!({"id":id,"state":"done","fields":{"mix_in":{"value":[{"score":score,"seconds":0.05}],"source":"deep"}}}),
            origin: Origin::Engine {
                engine: "genius".parse().unwrap(),
            },
        };
        e.run(analyze(1.), &ctx).await.unwrap();
        assert_eq!(
            e.review(&ctx, "cue_suggestions_summary", json!({}))
                .unwrap()["total"],
            0
        );
        e.run(analyze(4.), &ctx).await.unwrap();
        let items = e
            .review(&ctx, "cue_suggestions", json!({"song":id}))
            .unwrap();
        assert_eq!(items[0]["kind"], "move");
        assert_eq!(items[0]["replaces"]["set_by"], "user");
        let key = &items[0]["suggestion"];
        let read = || data::preparation::load(&path).unwrap().manual_cues;
        assert_eq!(read()[0].seconds, 0.01);
        for action in ["add", "replace", "skip", "never_for_song"] {
            e.review(
                &ctx,
                "cue_suggestion_answer",
                json!({"suggestion":key,"action":action}),
            )
            .unwrap();
            let saved = read();
            assert_eq!(saved.len(), if action == "add" { 2 } else { 1 });
            assert_eq!(
                saved[0].seconds,
                if action == "replace" { 0.05 } else { 0.01 }
            );
            if action == "add" {
                assert_eq!(saved[1].number, Some(2));
            }
            let stats = e.review(&ctx, "cue_learning", json!({})).unwrap();
            assert_eq!(stats["examples"], 1);
            assert_eq!(
                stats["accepted"],
                u64::from(matches!(action, "add" | "replace"))
            );
            e.review(&ctx, "cue_suggestion_undo", json!({"suggestion":key}))
                .unwrap();
            assert_eq!(read()[0].seconds, 0.01);
            assert_eq!(read().len(), 1);
        }
        let all=(1..=8).map(|n|json!({"id":format!("id{n}"),"number":n,"seconds":0.01,"label":"Mine","kind":"hot_cue"})).collect::<Vec<_>>();
        super::super::tests::call(&mut e, &ctx, "set_cues", json!({"id":id,"cues":all})).await;
        assert_eq!(
            e.review(
                &ctx,
                "cue_suggestion_answer",
                json!({"suggestion":key,"action":"add"})
            )
            .unwrap_err()
            .code,
            ErrorCode::Busy
        );
        assert_eq!(
            e.review(
                &ctx,
                "cue_suggestion_answer",
                json!({"suggestion":key,"action":"replace"})
            )
            .unwrap_err()
            .code,
            ErrorCode::Busy
        );
        assert_eq!(read().len(), 8);
        assert_eq!(std::fs::read(&path).unwrap(), audio);
        e.stop().await;
    }
    #[test]
    fn cue_review_imports_teach_but_cannot_leak_private_songs() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("library".parse().unwrap(), tmp.path().to_owned());
        let mut p = Preparation::default();
        p.extensions.insert("genius".into(),json!({"bars":{"value":[{"start":0.,"energy":0.4}]},"mix_in":{"value":[{"score":3.,"seconds":1.}]}}));
        p.manual_cues.push(parse(json!({"id":"mine","number":1,"label":"Private","kind":"hot_cue","seconds":0.25,"set_by":"import:serato"})).unwrap());
        track_imports(&ctx, "one", &p).unwrap();
        track_imports(&ctx, "one", &p).unwrap();
        let c = db(&ctx).unwrap();
        assert_eq!(status(&c).unwrap()["by_app"]["serato"], 1);
        let mut bytes = vec![1, 0, 0, 200];
        bytes.resize(79, 0);
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        p.extensions.insert(
            "audio_id".into(),
            json!({"algo":2,"fp":URL_SAFE_NO_PAD.encode(bytes),"duration_ms":30000,"leading_ms":0}),
        );
        let mut engine = LibraryEngine::default();
        engine.index.insert(
            data::Track {
                title: "hidden title".into(),
                path: "hidden.wav".into(),
                preparation: p.clone(),
            },
            Location {
                art: None,
                folder: PathBuf::new(),
                root: PathBuf::new(),
                relative: "hidden.wav".into(),
                id: "one".into(),
                size: 0,
                modified: None,
            },
        );
        let request = json!({"scope":"partner","analysis":true,"ids":["one"],"unlisted":["one"],"tuning":true});
        engine.index.privacy.default = Visibility::Private;
        assert_eq!(
            peer::share(&engine, &c, request.clone()).unwrap(),
            json!({"sets":[],"tuning":[]})
        );
        engine.index.privacy.default = Visibility::Unlisted;
        let mut circle = request.clone();
        circle["scope"] = json!("circle");
        assert_eq!(
            peer::share(&engine, &c, circle).unwrap(),
            json!({"sets":[],"tuning":[]})
        );
        assert_eq!(
            peer::share(&engine, &c, request.clone()).unwrap()["sets"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        engine.index.privacy.default = Visibility::Public;
        let mut bundle = peer::share(&engine, &c, request).unwrap();
        assert!(!bundle.to_string().contains("hidden"));
        assert!(!bundle.to_string().contains("Private"));
        assert_eq!(bundle["tuning"].as_array().unwrap().len(), 1);
        bundle["source"] = json!("partner:demo");
        bundle["name"] = json!("Alex");
        bundle["learn_from"] = json!(true);
        engine.index.library.tracks[0]
            .preparation
            .manual_cues
            .clear();
        let mut other = bundle.clone();
        other["sets"][0]["audio_id"]["leading_ms"] = json!(41);
        engine.review(&ctx, "cue_receive", other).unwrap();
        assert_eq!(
            engine
                .review(&ctx, "cue_suggestions_summary", json!({}))
                .unwrap()["total"],
            0
        );
        engine.review(&ctx, "cue_receive", bundle).unwrap();
        assert!(
            engine.index.library.tracks[0]
                .preparation
                .manual_cues
                .is_empty()
        );
        assert_eq!(
            engine.review(&ctx, "cue_suggestions", json!({})).unwrap()[0]["reason"],
            "Alex's cue"
        );
        engine
            .review(
                &ctx,
                "cue_receive",
                json!({"source":"partner:demo","learn_from":false}),
            )
            .unwrap();
        assert_eq!(
            engine
                .review(&ctx, "cue_suggestions_summary", json!({}))
                .unwrap()["total"],
            0
        );
        p.manual_cues.clear();
        analyzed(&ctx, "another", &p).unwrap();
        assert_eq!(
            rows(&c, "SELECT item FROM review", []).unwrap()[0]["reason"],
            "Like the cues you set in Serato"
        );
    }
}
