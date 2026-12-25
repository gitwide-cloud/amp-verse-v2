//! The sender publishes a confirmed, immutable offer. The recipient opts in
//! per partner and pulls files through the same public-only, pinned transport.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

const MAX: usize = 500;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
#[derive(serde::Deserialize, serde::Serialize, Clone)]
pub(super) struct Track {
    pub(super) song: String,
    pub(super) title: String,
    pub(super) ext: String,
    pub(super) size: u64,
    pub(super) hash: String,
}
#[derive(serde::Deserialize, serde::Serialize)]
struct Offer {
    playlist: String,
    name: String,
    tracks: Vec<Track>,
}
fn digest(v: &impl serde::Serialize) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(v).map_err(|_| bad())?)
    ))
}
fn receiving(ctx: &Ctx, id: &str) -> Result<Value> {
    let cfg = ctx.settings().get();
    let row = &cfg["partners"][id];
    if row["sharing"] != "on" || row["receive_playlists"] != true {
        return Err(denied());
    }
    Ok(row.clone())
}
fn valid(v: &str) -> bool {
    v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())
}
fn title(v: &str) -> bool {
    !v.trim().is_empty() && v.len() <= 256 && !v.chars().any(char::is_control)
}
fn supported(ext: &str) -> bool {
    matches!(ext, "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "opus")
}

async fn build(ctx: &Ctx, playlist: &str) -> Result<(Offer, usize)> {
    let list = ok(ctx
        .ask(
            "playlists",
            "get",
            json!({"id":playlist,"offset":0,"limit":MAX}),
        )
        .await)?;
    let ids = list["song_ids"].as_array().ok_or_else(bad)?;
    if list["total"].as_u64() != Some(ids.len() as u64) || ids.len() > MAX {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "Send up to 500 songs at a time.",
        ));
    }
    let name = list["playlist"]["name"]
        .as_str()
        .filter(|n| title(n))
        .ok_or_else(bad)?
        .to_owned();
    let mut tracks = vec![];
    for id in ids {
        let song = match ctx.ask("library", "partner_song", json!({"id":id})).await {
            Outcome::Ok(v) => v,
            Outcome::Error(e) if e.code == ErrorCode::NotFound => continue,
            Outcome::Error(e) => return Err(e),
        };
        let path = PathBuf::from(song["path"].as_str().ok_or_else(bad)?);
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let size = tokio::fs::metadata(&path)
            .await
            .map_err(|_| failed())?
            .len();
        if !supported(&ext) || !(1..=MAX_BYTES).contains(&size) {
            continue;
        }
        let label = song["title"]
            .as_str()
            .filter(|t| title(t))
            .unwrap_or("Song")
            .to_owned();
        let hash = parse(stream_song(song, json!({"sha256":true}), 0).await?)?;
        tracks.push(Track {
            song: parse(id.clone())?,
            title: label,
            ext,
            size,
            hash,
        });
    }
    let skipped = ids.len() - tracks.len();
    Ok((
        Offer {
            playlist: playlist.into(),
            name,
            tracks,
        },
        skipped,
    ))
}

async fn destination(ctx: &Ctx, id: &str) -> Result<()> {
    let value = partner::request(ctx, id, "playlist_list", json!({"receive":true})).await?;
    if value["receive"] != true {
        return Err(denied());
    }
    Ok(())
}

pub(super) async fn targets(ctx: &Ctx) -> Result<Value> {
    let mut targets = vec![];
    let cfg = ctx.settings().get();
    if let Some(rows) = cfg["partners"].as_object() {
        for (id, row) in rows {
            if row["sharing"] == "on"
                && matches!(
                    tokio::time::timeout(Duration::from_secs(4), destination(ctx, id)).await,
                    Ok(Ok(()))
                )
            {
                targets.push(json!({"id":id,"name":row["name"]}));
            }
        }
    }
    Ok(json!(targets))
}

// Match only public songs on the destination. A remote query must never
// disclose a private or unlisted song, even via a hash membership test.
async fn matches(ctx: &Ctx, sizes: &BTreeSet<u64>) -> Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    let mut offset = 0;
    if sizes.is_empty() {
        return Ok(found);
    }
    loop {
        let page = ok(ctx
            .ask(
                "library",
                "circle_catalog",
                json!({"offset":offset,"limit":100,"sizes":sizes}),
            )
            .await)?;
        let rows = page["songs"].as_array().ok_or_else(bad)?;
        for r in rows {
            if r["visibility"] == "public" && r["size"].as_u64().is_some_and(|n| sizes.contains(&n))
            {
                let song = ok(ctx
                    .ask("library", "partner_song", json!({"id":r["id"]}))
                    .await)?;
                let hash = parse::<String>(stream_song(song, json!({"sha256":true}), 0).await?)?;
                found.insert(hash, parse(r["id"].clone())?);
            }
        }
        offset += rows.len();
        if rows.is_empty() || offset >= parse::<usize>(page["total"].clone())? {
            break;
        }
    }
    Ok(found)
}
fn totals(tracks: &[Track], known: &BTreeSet<String>) -> (usize, usize, u64) {
    let mut bytes = 0;
    let mut seen = BTreeSet::new();
    let mut matched = 0;
    for t in tracks {
        if seen.insert(&t.hash) {
            if known.contains(&t.hash) {
                matched += 1
            } else {
                bytes += t.size;
            }
        }
    }
    (matched, seen.len() - matched, bytes)
}
pub(super) async fn send(ctx: &Ctx, p: Value) -> Result<Value> {
    let id = p["partner"].as_str().ok_or_else(bad)?;
    let playlist = p["playlist"].as_str().ok_or_else(bad)?;
    destination(ctx, id).await?;
    let (offer, skipped) = build(ctx, playlist).await?;
    let sizes: BTreeSet<_> = offer.tracks.iter().map(|t| t.size).collect();
    let hashes: BTreeSet<_> = offer.tracks.iter().map(|t| &t.hash).collect();
    let reply = partner::request(
        ctx,
        id,
        "playlist_list",
        json!({"sizes":sizes,"hashes":hashes}),
    )
    .await?;
    let known: BTreeSet<String> = parse(reply["matched"].clone())?;
    let (matched, missing, bytes) = totals(&offer.tracks, &known);
    let revision = digest(&offer)?;
    let confirm = digest(&(id, &revision, &known, skipped))?;
    let mut out = json!({"playlist":playlist,"name":offer.name,"matched":matched,"missing":missing,"skipped":skipped,"bytes":bytes,"confirm":confirm});
    if let Some(token) = p.get("confirm") {
        if token.as_str() != Some(confirm.as_str()) || offer.tracks.is_empty() {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "Playlist or destination changed. Preview again.",
            ));
        }
        let mut cfg = ctx.settings().get();
        let row = &mut cfg["partners"][id];
        if row["sharing"] != "on" {
            return Err(denied());
        }
        let key = digest(&playlist)?;
        let jobs = &mut row["outbox"];
        if jobs
            .as_object()
            .is_some_and(|o| o.len() >= 64 && !o.contains_key(&key))
        {
            return Err(ApiError::new(ErrorCode::Busy, "Partner outbox is full."));
        }
        jobs[&key] = json!({"playlist":playlist,"id":revision});
        ctx.settings().set(cfg)?;
        out["id"] = json!(revision);
        out["state"] = json!("queued");
    }
    Ok(out)
}

pub(super) async fn serve(ctx: &Ctx, id: &str, p: Value) -> Result<Value> {
    if p["receive"] == true {
        receiving(ctx, id)?;
        return Ok(json!({"receive":true}));
    }
    if p.get("sizes").is_some() {
        receiving(ctx, id)?;
        let sizes: BTreeSet<u64> = parse(p["sizes"].clone())?;
        let hashes: BTreeSet<String> = parse(p["hashes"].clone())?;
        if sizes.len() > MAX || hashes.len() > MAX {
            return Err(bad());
        }
        let found = matches(ctx, &sizes).await?;
        let matched: Vec<_> = hashes
            .into_iter()
            .filter(|h| found.contains_key(h))
            .collect();
        return Ok(json!({"matched":matched}));
    }
    let cfg = ctx.settings().get();
    let jobs = &cfg["partners"][id]["outbox"];
    if p["pending"] == true {
        return Ok(json!(
            jobs.as_object()
                .into_iter()
                .flat_map(|o| o.values())
                .map(|v| &v["id"])
                .collect::<Vec<_>>()
        ));
    }
    if let Some(job) = p["job"].as_str() {
        let entry = jobs
            .as_object()
            .and_then(|o| o.values().find(|v| v["id"] == job))
            .ok_or_else(denied)?;
        let (offer, _) = build(ctx, entry["playlist"].as_str().ok_or_else(bad)?).await?;
        if digest(&offer)? != job {
            return Err(denied());
        }
        return Ok(json!(offer));
    }
    partner_screen::playlists(ctx).await
}

pub(super) async fn fetch(
    ctx: &Ctx,
    id: &str,
    t: &Track,
    mut worker: Option<&mut partner_jobs::Worker>,
) -> Result<String> {
    let mut uploads = music_upload::Uploads::default();
    let mut offset = 0u64;
    let mut transfer = Value::Null;
    loop {
        let row = if let Some(w) = worker.as_deref_mut() {
            w.ready().await?
        } else {
            receiving(ctx, id)?
        };
        let chunk = partner::request(
            ctx,
            id,
            "fetch_file",
            json!({"song_id":t.song,"offset":offset}),
        )
        .await?;
        let data = STANDARD
            .decode(chunk["data"].as_str().ok_or_else(bad)?)
            .map_err(|_| bad())?;
        if chunk["offset"] != offset
            || chunk["length"] != t.size
            || chunk["sha256"] != format!("{:x}", Sha256::digest(&data))
        {
            return Err(bad());
        }
        let end = offset + data.len() as u64;
        let hash = (end == t.size).then_some(&t.hash);
        if let Some(w) = worker.as_deref_mut() {
            if let Some(speed) = row["sync"]["max_mbps"].as_u64().filter(|v| *v > 0) {
                tokio::time::sleep(Duration::from_micros((data.len() as u64) * 8 / speed)).await;
            }
            w.ready().await?;
            w.progress(id, row["name"].as_str().ok_or_else(bad)?, data.len() as u64)?;
        } else {
            receiving(ctx, id)?;
        }
        let response=uploads.receive(ctx,&format!("partner:{id}"),row["name"].as_str().ok_or_else(bad)?,json!({"offset":offset,"total":t.size,"ext":t.ext,"title":t.title,"data":chunk["data"],"transfer":transfer,"sha256":hash})).await?;
        if end == t.size {
            return parse(response["song_id"].clone());
        }
        offset = end;
        transfer = response["transfer"].clone();
    }
}
async fn pull(ctx: &Ctx, id: &str, job: &str) -> Result<()> {
    let row = receiving(ctx, id)?;
    let offer: Offer = parse(partner::request(ctx, id, "playlist_get", json!({"job":job})).await?)?;
    if digest(&offer)? != job
        || !title(&offer.name)
        || offer.tracks.is_empty()
        || offer.tracks.len() > MAX
        || offer.tracks.iter().any(|t| {
            !valid(&t.hash)
                || !title(&t.title)
                || !supported(&t.ext)
                || !(1..=MAX_BYTES).contains(&t.size)
        })
    {
        return Err(bad());
    }
    let mut known = matches(ctx, &offer.tracks.iter().map(|t| t.size).collect()).await?;
    let (_, _, bytes) = totals(&offer.tracks, &known.keys().cloned().collect());
    let cap = row["sync"]["disk_limit_gb"]
        .as_u64()
        .ok_or_else(bad)?
        .saturating_mul(1_000_000_000);
    let used = music_upload::partner_bytes(ctx, id)?;
    if bytes.saturating_add(used) > cap
        || bytes > fs2::available_space(ctx.data_dir()).map_err(|_| failed())?
    {
        return Err(denied());
    }
    let mut songs = vec![];
    for track in &offer.tracks {
        if let std::collections::btree_map::Entry::Vacant(entry) = known.entry(track.hash.clone()) {
            entry.insert(fetch(ctx, id, track, None).await?);
        }
        songs.push(known[&track.hash].clone());
    }
    receiving(ctx, id)?;
    let receipt=ok(ctx.ask("playlists","receive_partner",json!({"id":digest(&(id,job))?,"name":offer.name,"song_ids":songs,"partner":row["name"],"playlist":offer.playlist})).await)?;
    ctx.announce(
        "server.partners",
        json!({"id":id,"playlist":receipt["id"],"state":"copied"}),
    );
    Ok(())
}

pub(super) struct Poll(tokio::task::JoinHandle<()>);
impl Drop for Poll {
    fn drop(&mut self) {
        self.0.abort();
    }
}
pub(super) fn poll(ctx: Ctx) -> Poll {
    Poll(tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let cfg = ctx.settings().get();
            let Some(rows) = cfg["partners"].as_object() else {
                continue;
            };
            for (id, row) in rows {
                if receiving(&ctx, id).is_err() {
                    continue;
                }
                let Ok(jobs) =
                    partner::request(&ctx, id, "playlist_list", json!({"pending":true})).await
                else {
                    continue;
                };
                let Some(jobs) = jobs.as_array() else {
                    continue;
                };
                for job in jobs.iter().take(64).filter_map(Value::as_str) {
                    if !valid(id) || !valid(job) {
                        continue;
                    }
                    let marker = ctx.data_dir().join(format!("playlist-{id}-{job}.done"));
                    if marker.exists() {
                        continue;
                    }
                    if pull(&ctx, id, job).await.is_ok() {
                        let _ = tokio::fs::write(marker, []).await;
                    } else {
                        ctx.announce(
                            "server.partners",
                            json!({"id":id,"state":"retrying","name":row["name"]}),
                        );
                    }
                }
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_deduplicates_files_but_preserves_playlist_slots() {
        let a = Track {
            song: "song".into(),
            title: "A".into(),
            hash: "a".repeat(64),
            ext: "ogg".into(),
            size: 123,
        };
        let b = Track {
            hash: "b".repeat(64),
            size: 456,
            ..a.clone()
        };
        let tracks = vec![a.clone(), b.clone(), a.clone()];
        assert_eq!(totals(&tracks, &BTreeSet::from([b.hash])), (1, 1, 123));
        assert_ne!(
            digest(&tracks).unwrap(),
            digest(&tracks[..2].to_vec()).unwrap()
        );
    }
    #[tokio::test]
    async fn receiving_requires_explicit_opt_in_and_live_grant() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), tmp.path().into());
        for (on, sharing, allowed) in [
            (false, "on", false),
            (true, "on", true),
            (true, "paused", false),
        ] {
            ctx.settings()
                .set(json!({"partners":{"peer":{"sharing":sharing,"receive_playlists":on}}}))
                .unwrap();
            assert_eq!(
                serve(&ctx, "peer", json!({"receive":true})).await.is_ok(),
                allowed
            );
        }
        assert!(
            serve(&ctx, "unknown", json!({"receive":true}))
                .await
                .is_err()
        );
    }
}
