use super::*;
use data::content_advisory::{Classification, classification};

pub(super) struct Order {
    pub id: String,
    pub rows: Vec<usize>,
    pub changes: catalog::Changes,
    pub filtered: HashMap<Limits, Vec<usize>>,
    pub len: usize,
}
const SCALE: [&str; 4] = ["all", "teen", "explicit", "adult"];
fn rank(name: &str) -> Option<u8> {
    SCALE.iter().position(|v| *v == name).map(|n| n as u8)
}
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) struct Limits {
    pub max_rating: u8,
    pub allow_unrated: bool,
    pub unrated_as: u8,
    pub admin: bool,
}
pub(super) fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "Not allowed for this profile")
}
pub(super) fn limits(req: &Request) -> Result<Option<Limits>, ApiError> {
    let v = &req.params["_limits"];
    if v.is_null() {
        return Ok(None);
    }
    if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="server") {
        return Err(denied());
    }
    Ok(Some(Limits {
        max_rating: v["max_rating"].as_str().and_then(rank).ok_or_else(denied)?,
        allow_unrated: v["allow_unrated"].as_bool().ok_or_else(denied)?,
        unrated_as: v["unrated_as"].as_str().and_then(rank).ok_or_else(denied)?,
        admin: v["admin"].as_bool().ok_or_else(denied)?,
    }))
}
impl Index {
    pub(super) fn rating(&self, i: usize) -> (&str, &'static str) {
        let loc = &self.locations[i];
        let track = &self.library.tracks[i];
        let overrides = &self.privacy.ratings;
        if !overrides.is_empty() {
            if let Some(v) = overrides.get(&format!("song:{}", loc.id)) {
                return (v, "admin");
            }
            for field in ["album", "artist"] {
                let name = search::track_columns::cell(track, field);
                if let Some(v) = overrides.get(&format!("{field}:{name}")) {
                    return (v, "admin");
                }
            }
            for folder in loc.root.join(&loc.relative).ancestors().skip(1) {
                if let Some(v) = overrides.get(&format!("folder:{}", folder.display())) {
                    return (v, "admin");
                }
            }
        }
        match classification(&track.preparation) {
            Classification::Clean => ("all", "tag"),
            Classification::Explicit => ("explicit", "tag"),
            Classification::Unknown => {
                if amp_library_data::music_annotations::lyric_label(
                    &track.preparation,
                    "Explicit language",
                ) {
                    return ("explicit", "genius");
                }
                if let Some((title, creator, rating)) = self.privacy.genius_songs.get(&loc.id) {
                    let (t, c) = self.advisory_identity(i);
                    if &t == title && &c == creator {
                        return (rating, "genius");
                    }
                }
                ("unrated", "default")
            }
        }
    }
    pub(super) fn permits(&self, i: usize, limits: Option<Limits>) -> bool {
        let Some(l) = limits else { return true };
        if l.admin {
            return true;
        }
        match self.rating(i).0 {
            "unrated" => l.allow_unrated && l.unrated_as <= l.max_rating,
            r => rank(r).is_some_and(|n| n <= l.max_rating),
        }
    }
}
#[derive(serde::Deserialize)]
struct Advisory {
    id: String,
    book: bool,
    title: String,
    creator: String,
    rating: String,
}

impl Index {
    fn advisory_identity(&self, i: usize) -> (String, String) {
        let t = &self.library.tracks[i];
        (
            search::track_columns::cell(t, "title"),
            search::track_columns::cell(t, "artist"),
        )
    }
    fn advisory_candidate(&self, i: usize) -> Option<(String, String)> {
        if !self.privacy.shared(&self.locations[i]) || self.rating(i).1 != "default" {
            return None;
        }
        let (title, creator) = self.advisory_identity(i);
        [title.as_str(), creator.as_str()]
            .iter()
            .all(|v| !v.trim().is_empty() && v.len() <= 1024)
            .then_some((title, creator))
    }
}

impl LibraryEngine {
    pub(super) fn advisories(
        &mut self,
        ctx: &Ctx,
        method: &str,
        p: Value,
    ) -> Result<Value, ApiError> {
        if method == "advisory_candidates" {
            let offset: usize = parse(p["offset"].clone())?;
            let limit: usize = parse(p["limit"].clone())?;
            if !(1..=500).contains(&limit) {
                return Err(bad());
            }
            // Page the raw index so applying a batch cannot shift the next offset.
            let count = self.index.locations.len();
            let end = offset.saturating_add(limit).min(count);
            let items: Vec<_> = (offset..end)
                .filter_map(|i| {
                    let (title, creator) = self.index.advisory_candidate(i)?;
                    Some(json!({"id":self.index.locations[i].id,"title":title,"creator":creator}))
                })
                .collect();
            return Ok(json!({"items":items,"next":(end<count).then_some(end)}));
        }
        let items: Vec<Advisory> = parse(p["items"].clone())?;
        if items.len() > 500 {
            return Err(bad());
        }
        let mut next = self.index.privacy.clone();
        let mut applied = 0;
        for item in items {
            let Advisory {
                id,
                book,
                title,
                creator,
                rating,
            } = item;
            if id.trim().is_empty()
                || id.len() > 256
                || rank(&rating).is_none()
                || [&title, &creator]
                    .iter()
                    .any(|v| v.trim().is_empty() || v.len() > 1024)
            {
                return Err(bad());
            }
            if book {
                let key = format!("genius:{id}");
                if next.ratings.contains_key(&format!("book:{id}"))
                    || next.genius_books.contains_key(&key)
                {
                    continue;
                }
                next.genius_books.insert(key, rating);
            } else {
                let Ok(i) = self.index.lookup(&id) else {
                    continue;
                };
                let Some((t, c)) = self.index.advisory_candidate(i) else {
                    continue;
                };
                if t != title
                    || c != creator
                    || next
                        .genius_songs
                        .get(&id)
                        .is_some_and(|(a, b, _)| a == &title && b == &creator)
                {
                    continue;
                }
                next.genius_songs.insert(id, (title, creator, rating));
            }
            applied += 1;
        }
        if applied > 0 {
            next.save(ctx)?;
            self.index.privacy = next;
            self.shared_order = None;
            ctx.announce("library.changed", json!({"ratings":true}));
        }
        Ok(json!({"applied":applied}))
    }
    pub(super) async fn ratings(
        &mut self,
        ctx: &Ctx,
        m: &str,
        p: Value,
    ) -> Result<Value, ApiError> {
        let enabled = matches!(ctx.ask("core","manifest",json!({})).await,Outcome::Ok(Value::Array(a)) if a.iter().any(|v|v["id"]=="remote"));
        if m == "features" {
            return Ok(json!({"privacy":enabled}));
        }
        if !enabled {
            return Err(denied());
        }
        if m == "set_rating" {
            let kind = p["target"]["kind"]
                .as_str()
                .filter(|k| {
                    matches!(
                        *k,
                        "song" | "album" | "artist" | "folder" | "book" | "series"
                    )
                })
                .ok_or_else(bad)?;
            let id = p["target"]["id"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 4096)
                .ok_or_else(bad)?;
            if kind == "song" {
                self.index.lookup(id)?;
            }
            let mut next = self.index.privacy.clone();
            let key = format!("{kind}:{id}");
            match p.get("rating") {
                Some(Value::Null) => {
                    next.ratings.remove(&key);
                }
                Some(Value::String(r))
                    if rank(r).is_some() || matches!(r.as_str(), "unlisted" | "unrated") =>
                {
                    next.ratings.insert(key, r.clone());
                }
                _ => return Err(bad()),
            }
            next.save(ctx)?;
            self.index.privacy = next;
            self.shared_order = None;
            ctx.announce(
                "library.changed",
                json!({"ratings":true,"target":p["target"]}),
            );
            return Ok(Value::Null);
        }
        let count = self.index.locations.len();
        if m == "unrated" {
            let offset: usize = parse(p["offset"].clone())?;
            let limit: usize = parse(p["limit"].clone())?;
            if !(1..=1000).contains(&limit) {
                return Err(bad());
            }
            let ids: Vec<_> = (0..count)
                .filter(|&i| self.index.rating(i).0 == "unrated")
                .collect();
            return Ok(json!(Page {
                total: ids.len(),
                did_you_mean: None,
                songs: ids
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|i| self.index.row(i))
                    .collect()
            }));
        }
        let mut ratings = BTreeMap::from([
            ("all", 0usize),
            ("teen", 0),
            ("explicit", 0),
            ("adult", 0),
            ("unlisted", 0),
            ("unrated", 0),
        ]);
        let mut sources = BTreeMap::from([
            ("admin", 0usize),
            ("tag", 0),
            ("feed", 0),
            ("provider", 0),
            ("default", 0),
        ]);
        for i in 0..count {
            let (r, s) = self.index.rating(i);
            *ratings.entry(r).or_default() += 1;
            *sources.entry(s).or_default() += 1;
        }
        Ok(json!({"ratings":ratings,"sources":sources}))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ratings_read_id3_advisory_on_generated_audio() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("fixture.wav");
        let mut wav = super::super::tests::tone(440.);
        let payload = b"\x03ITUNESADVISORY\x004";
        let mut tag = b"ID3\x04\x00\x00\x00\x00\x00".to_vec();
        tag.push((10 + payload.len()) as u8);
        tag.extend(b"TXXX\x00\x00\x00");
        tag.extend([payload.len() as u8, 0, 0]);
        tag.extend(payload);
        wav.extend(b"id3 ");
        wav.extend((tag.len() as u32).to_le_bytes());
        wav.extend(tag);
        if wav.len() % 2 == 1 {
            wav.push(0)
        }
        let size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&size.to_le_bytes());
        std::fs::write(&path, wav).unwrap();
        let mut p = data::Preparation::default();
        data::genres::read_embedded(&path, &mut p);
        assert_eq!(classification(&p), Classification::Explicit);
    }
    #[tokio::test]
    async fn ratings_filter_catalog_and_stream_from_the_same_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("music");
        std::fs::create_dir(&root).unwrap();
        for i in 0..3 {
            std::fs::write(
                root.join(format!("{i}.wav")),
                super::super::tests::tone(240. + i as f64),
            )
            .unwrap();
        }
        let fake = std::sync::Arc::new(FakeCore::default());
        let c = fake.ctx("library".parse().unwrap(), tmp.path().join("profile"));
        let mut e = LibraryEngine::default();
        e.start(c.clone()).await.unwrap();
        use super::super::tests::{call, finish_scan};
        call(&mut e, &c, "add_folder", json!({"path":root})).await;
        finish_scan(&mut e, &c).await;
        assert_eq!(
            call(&mut e, &c, "features", json!({})).await["privacy"],
            false
        );
        fake.replies.lock().unwrap().insert(
            "core.manifest".into(),
            Outcome::Ok(json!([{"id":"remote"}])),
        );
        for (i, t) in ["2", "4"].iter().enumerate() {
            e.index.library.tracks[i]
                .preparation
                .extensions
                .insert("embedded_tags".into(), json!({"ParentalAdvisory":[t]}));
        }
        for loc in &e.index.locations {
            e.index
                .privacy
                .songs
                .insert(loc.id.clone(), Visibility::Public);
        }
        let id = e.index.locations[1].id.clone();
        let child =
            json!({"max_rating":"all","allow_unrated":true,"unrated_as":"teen","admin":false});
        let req = |method: &str, params: Value| Request {
            id: 1,
            engine: "library".parse().unwrap(),
            origin: Origin::Engine {
                engine: "server".parse().unwrap(),
            },
            method: method.into(),
            params,
        };
        let catalog = |limits: Value| req("share_catalog", json!({"offset":0,"_limits":limits}));
        assert_eq!(e.run(catalog(child.clone()), &c).await.unwrap()["total"], 1);
        assert_eq!(e.run(catalog(Value::Null), &c).await.unwrap()["total"], 3);
        assert_eq!(
            e.run(req("song", json!({"id":id,"_limits":child})), &c)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        for (r, count) in [(json!("all"), 2), (Value::Null, 1), (json!("unlisted"), 1)] {
            call(
                &mut e,
                &c,
                "set_rating",
                json!({"target":{"kind":"song","id":id},"rating":r}),
            )
            .await;
            assert_eq!(
                e.run(catalog(child.clone()), &c).await.unwrap()["total"],
                count
            );
        }
        for rating in [json!("adult"), Value::Null] {
            call(
                &mut e,
                &c,
                "set_rating",
                json!({"target":{"kind":"book","id":"fixture"},"rating":rating}),
            )
            .await;
            assert_eq!(
                e.run(req("book_ratings", json!({})), &c).await.unwrap()["book:fixture"],
                rating
            );
        }
        let mut adult = child;
        adult["max_rating"] = json!("adult");
        assert_eq!(e.run(catalog(adult.clone()), &c).await.unwrap()["total"], 2);
        adult["admin"] = json!(true);
        assert_eq!(e.run(catalog(adult), &c).await.unwrap()["total"], 3);
        let i = 2;
        e.index.library.tracks[i]
            .preparation
            .extensions
            .insert("artist".into(), json!("Fixture Author"));
        let candidates = e
            .run(
                req("advisory_candidates", json!({"offset":0,"limit":20})),
                &c,
            )
            .await
            .unwrap();
        let mut candidate = candidates["items"][0].clone();
        assert_eq!(candidate["id"], e.index.locations[i].id);
        candidate["book"] = json!(false);
        candidate["rating"] = json!("all");
        let payload = json!({"items":[candidate,{"book":true,"id":"fixture","creator":"Writer","title":"Novel","rating":"adult"}]});
        let mut denied = req("apply_advisories", payload.clone());
        denied.origin = Origin::LocalUi;
        assert_eq!(e.run(denied, &c).await.unwrap_err().code, ErrorCode::Denied);
        for count in [2, 0] {
            assert_eq!(
                e.run(req("apply_advisories", payload.clone()), &c)
                    .await
                    .unwrap()["applied"],
                count
            );
        }
        assert_eq!(
            e.run(req("book_ratings", json!({})), &c).await.unwrap()["genius:fixture"],
            "adult"
        );
        e.index.privacy = visibility::Policy::load(&c).unwrap();
        assert_eq!(e.index.rating(i), ("all", "genius"));
        assert_eq!(e.run(catalog(json!({"max_rating":"all","allow_unrated":false,"unrated_as":"teen","admin":false})),&c).await.unwrap()["total"],2);
        e.index.library.tracks[i].preparation.extensions.insert(
            "genius".into(),
            json!({"lyric_matches":{"value":["Explicit language"]}}),
        );
        assert_eq!(e.index.rating(i), ("explicit", "genius"));
        e.index.library.tracks[i]
            .preparation
            .extensions
            .insert("embedded_tags".into(), json!({"ParentalAdvisory":["4"]}));
        assert_eq!(e.index.rating(i), ("explicit", "tag"));
        e.index
            .privacy
            .ratings
            .insert("artist:Fixture Author".into(), "adult".into());
        assert_eq!(e.index.rating(i), ("adult", "admin"));
    }
}
