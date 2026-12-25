//! Batch journal. Never overwrite an existing file. A completed destination
//! and its metadata are both verified before the source is retired.
use super::*;
use organize::{Move, Plan};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
type R<T> = Result<T, ApiError>;

#[derive(Serialize, Deserialize)]
struct Receipt {
    hash: String,
    original_metadata: Option<String>,
}
fn revision(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    data::preparation::revision(path).map(|b| format!("{:x}", Sha256::digest(b)))
}
fn store(path: &Path, item: &impl Serialize) -> R<()> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(bad)?).map_err(|_| failed())?;
    serde_json::to_writer(&mut file, item).map_err(|_| failed())?;
    file.as_file().sync_all().map_err(|_| failed())?;
    file.persist_noclobber(path).map_err(|_| failed())?;
    Ok(())
}

fn last(profile: &Path) -> R<Option<(PathBuf, Plan)>> {
    let dir = profile.join("file-journal");
    if !dir.try_exists().map_err(|_| failed())? {
        return Ok(None);
    }
    let n = journal::latest(&dir)?;
    if n == 0 {
        return Ok(None);
    }
    let path = journal::checked(profile, Path::new(&format!("file-journal/{n}.json")), false)?;
    let value: Value = serde_json::from_reader(fs::File::open(&path).map_err(|_| missing())?)
        .map_err(|_| failed())?;
    let Some(plan) = value.get("organize") else {
        return Ok(None);
    };
    let plan: Plan = parse(plan.clone())?;
    if plan.job.len() != 36 || !plan.job.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err(bad());
    }
    Ok(Some((path, plan)))
}
fn begin(profile: &Path, plan: &Plan) -> R<()> {
    let dir = profile.join("file-journal");
    fs::create_dir_all(&dir).map_err(|_| failed())?;
    let n = journal::latest(&dir)?.checked_add(1).ok_or_else(failed)?;
    fs::create_dir(dir.join(&plan.job)).map_err(|_| failed())?;
    store(&dir.join(format!("{n}.json")), &json!({"organize":plan}))
}

async fn idle(ctx: &Ctx, e: &Move) -> R<bool> {
    inactive(ctx, &e.id, &e.root.join(&e.from)).await
}
pub(super) async fn inactive(ctx: &Ctx, id: &str, path: &Path) -> R<bool> {
    for engine in ["player", "dj"] {
        let report = match ctx.ask(engine, "state", json!({})).await {
            Outcome::Ok(v) => v,
            Outcome::Error(err) if err.code == ErrorCode::NotInstalled => continue,
            _ => return Ok(false),
        };
        let slots = if engine == "player" {
            vec![&report]
        } else {
            vec![&report["a"], &report["b"]]
        };
        for slot in slots {
            let Some(song) = slot.get("song") else {
                return Ok(false);
            };
            if song.is_null() {
                continue;
            }
            let Some(song) = song.as_str() else {
                return Ok(false);
            };
            if song == id || song.strip_prefix("book:") == Some(id) || Path::new(song) == path {
                return Ok(false);
            }
            if !song.starts_with("song_")
                && !song.starts_with("server:")
                && !song.starts_with("book:")
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn reverse(e: &Move) -> Move {
    Move {
        root: e.destination.clone(),
        from: e.to.clone(),
        destination: e.root.clone(),
        to: e.from.clone(),
        modified: None,
        ..e.clone()
    }
}

struct Copy {
    stage: tempfile::NamedTempFile,
    source: PathBuf,
    target: PathBuf,
    record: PathBuf,
    receipt: Receipt,
    preparation: data::Preparation,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}
fn stage(e: &Move, record: PathBuf, undo: bool) -> R<Copy> {
    data::storage::register(&e.root);
    data::storage::register(&e.destination);
    let source = journal::checked(&e.root, &e.from, false)?;
    let metadata = source.metadata().map_err(|_| missing())?;
    if metadata.len() != e.bytes
        || e.modified
            .is_some_and(|m| metadata.modified().ok() != Some(m))
    {
        return Err(bad());
    }
    let target = journal::checked(&e.destination, &e.to, !(undo && e.copy))?;
    let (mut preparation, before) =
        data::preparation::load_with_revision(&source).map_err(|_| failed())?;
    if data::song_registry::registered_id(&preparation).is_some() {
        return Err(bad());
    }
    let after = data::preparation::revision(&target);
    let receipt = if undo {
        let row: Receipt = serde_json::from_reader(fs::File::open(&record).map_err(|_| failed())?)
            .map_err(|_| failed())?;
        if row.original_metadata != revision(&target) {
            return Err(failed());
        }
        row
    } else {
        if after.is_some()
            && data::preparation::load(&target)
                .ok()
                .and_then(|p| analysis::moved_id(&p))
                .as_ref()
                != Some(&e.id)
        {
            return Err(failed());
        }
        Receipt {
            hash: journal::digest(&source)?,
            original_metadata: revision(&source),
        }
    };
    let stage = journal::staged(&source, &target)?;
    stage.as_file().sync_all().map_err(|_| failed())?;
    if stage.as_file().metadata().map_err(|_| failed())?.len() != e.bytes
        || journal::digest(stage.path())? != receipt.hash
        || journal::digest(&source)? != receipt.hash
    {
        return Err(failed());
    }
    preparation.extensions.remove("_amp_sync");
    preparation
        .extensions
        .insert("genius_song_id".into(), json!(e.id));
    Ok(Copy {
        stage,
        source,
        target,
        record,
        receipt,
        preparation,
        before,
        after,
    })
}
fn publish(e: &Move, copy: Copy, undo: bool) -> R<data::Preparation> {
    let Copy {
        stage,
        source,
        target,
        record,
        receipt,
        preparation,
        before,
        after,
    } = copy;
    if journal::checked(&e.root, &e.from, false)? != source
        || journal::checked(&e.destination, &e.to, !(undo && e.copy))? != target
        || data::preparation::revision(&source) != before
    {
        return Err(failed());
    }
    if undo && e.copy {
        if journal::digest(&target)? != receipt.hash
            || journal::digest(&source)? != receipt.hash
            || revision(&target) != receipt.original_metadata
        {
            return Err(failed());
        }
        let prev = data::preparation::load(&target).map_err(|_| failed())?;
        fs::remove_file(&source).map_err(|_| failed())?;
        fs::remove_file(record).map_err(|_| failed())?;
        return Ok(prev);
    }
    stage.persist_noclobber(&target).map_err(|_| failed())?;
    if journal::digest(&target)? != receipt.hash {
        return Err(failed());
    }
    if data::preparation::save_if_unchanged(&e.destination, &e.to, &preparation, after.as_deref())
        .is_err()
    {
        if journal::digest(&target)? == receipt.hash {
            fs::remove_file(&target).map_err(|_| failed())?
        }
        return Err(failed());
    }
    if !undo {
        store(&record, &receipt)?
    }
    if journal::digest(&source)? != receipt.hash || data::preparation::revision(&source) != before {
        return Err(failed());
    }
    if !e.copy {
        fs::remove_file(source).map_err(|_| failed())?;
    }
    if undo {
        fs::remove_file(record).map_err(|_| failed())?
    }
    Ok(preparation)
}

impl LibraryEngine {
    fn busy(&self) -> bool {
        self.sort_task
            .as_ref()
            .is_some_and(|job| !job.is_finished())
    }

    pub(super) fn run_sort(&mut self, c: &Ctx, p: &Value) -> R<Value> {
        if self.busy() {
            return Err(ApiError::new(ErrorCode::Busy, "A sorting run is active."));
        }
        let job = p["job"].as_str().ok_or_else(bad)?;
        let profile = c.data_dir();
        let latest = last(&profile)?;
        let plan = if let Some((_, plan)) = latest.filter(|(_, plan)| plan.job == job) {
            plan
        } else {
            let plan = self
                .organize_plan
                .as_ref()
                .filter(|v| v.job == job)
                .ok_or_else(missing)?;
            begin(&profile, plan)?;
            plan.clone()
        };
        let total = plan.moves.len();
        self.organize_plan = Some(plan);
        let job = job.to_string();
        let answer = json!({"job":job});
        let c = c.clone();
        self.sort_task = Some(tokio::spawn(async move {
            let mut skipped = 0;
            let mut errors = 0;
            for n in 0..total {
                match c
                    .ask("library", "organize_step", json!({"job":job,"index":n}))
                    .await
                {
                    Outcome::Ok(v) if v["skipped"] == true => skipped += 1,
                    Outcome::Ok(_) => (),
                    Outcome::Error(_) => errors += 1,
                }
                c.announce("library.organize",json!({"job":job,"done":n+1,"total":total,"state":"running","skipped":skipped,"failed":errors,"current":n+1}));
            }
            c.announce("library.organize",json!({"job":job,"done":total,"total":total,"state":if errors==0{"done"}else{"failed"},"skipped":skipped,"failed":errors,"current":null}));
        }));
        Ok(answer)
    }

    pub(super) async fn sort_step(&mut self, c: &Ctx, p: &Value) -> R<Value> {
        let plan = self
            .organize_plan
            .as_ref()
            .filter(|v| p["job"] == v.job)
            .ok_or_else(missing)?;
        let n = p["index"].as_u64().ok_or_else(bad)? as usize;
        let e = plan.moves.get(n).ok_or_else(missing)?.clone();
        let record = c
            .data_dir()
            .join("file-journal")
            .join(&plan.job)
            .join(format!("{n}.receipt"));
        if record.try_exists().map_err(|_| failed())? {
            return Ok(json!({"completed":true}));
        }
        c.announce("library.organize",json!({"job":plan.job,"done":n,"total":plan.moves.len(),"state":"running","current":e.from}));
        self.transfer(c, e, record, false, plan.kind == "books")
            .await
    }
    async fn transfer(
        &mut self,
        c: &Ctx,
        e: Move,
        record: PathBuf,
        undo: bool,
        book: bool,
    ) -> R<Value> {
        if !idle(c, &e).await? {
            return Ok(json!({"skipped":true,"reason":"Playback is active or unknown."}));
        }
        if book {
            if self.scans.running() {
                return Ok(json!({"skipped":true}));
            }
            let token = record
                .parent()
                .and_then(Path::file_name)
                .and_then(|n| n.to_str())
                .ok_or_else(bad)?;
            let result = match c
                .ask(
                    "bookshelf",
                    "organize_transfer",
                    json!({"job":token,"entry":e,"undo":undo}),
                )
                .await
            {
                Outcome::Ok(result) if result["moved"] == true => result,
                Outcome::Ok(_) => return Ok(json!({"skipped":true})),
                Outcome::Error(err) => return Err(err),
            };
            if undo {
                fs::remove_file(record).map_err(|_| failed())?;
            } else {
                store(&record, &json!({"book":true}))?;
            }
            return Ok(result);
        }
        let i = self.index.lookup(&e.id)?;
        let loc = &self.index.locations[i];
        if !self.index.privacy.keeps_audience(loc, &e.destination)
            || loc.root != e.root
            || loc.relative != e.from
            || loc.root != loc.folder
            || !self.folders.contains_key(&e.destination)
            || self.book_roots.contains(&e.destination)
            || self.scans.running()
        {
            return Ok(json!({"skipped":true,"reason":"Unavailable, private or scanning."}));
        }
        let entry = e.clone();
        let copy = tokio::task::spawn_blocking(move || stage(&entry, record, undo))
            .await
            .map_err(|_| failed())??;
        if !idle(c, &e).await? {
            return Ok(json!({"skipped":true,"reason":"Playback is active or unknown."}));
        }
        let entry = e.clone();
        let prep = tokio::task::spawn_blocking(move || publish(&entry, copy, undo))
            .await
            .map_err(|_| failed())??;
        if e.copy {
            if undo {
                self.overrides.alias(c, e.destination.join(&e.to), None)?
            } else {
                self.overrides
                    .alias(c, e.root.join(&e.from), Some(e.destination.join(&e.to)))?
            }
        }
        let track = &mut self.index.library.tracks[i];
        track.path = e.to.clone();
        track.preparation = prep;
        self.overrides.overlay(&e.id, track);
        let path = e.destination.join(&e.to);
        let loc = &mut self.index.locations[i];
        loc.folder = e.destination.clone();
        loc.root = e.destination;
        loc.relative = e.to;
        loc.modified = path.metadata().ok().and_then(|m| m.modified().ok());
        self.index.docs[i] = search::document(track);
        self.shared_order = None;
        c.announce(
            "library.changed",
            json!({"added":[],"removed":[],"changed":[e.id]}),
        );
        Ok(json!({"moved":true,"id":e.id,"path":path}))
    }

    pub(super) async fn undo_sorted(&mut self, c: &Ctx) -> R<Option<Value>> {
        if self.busy() {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Wait for sorting to finish before undoing it.",
            ));
        }
        let Some((row, plan)) = last(&c.data_dir())? else {
            return Ok(None);
        };
        let dir = c.data_dir().join("file-journal").join(&plan.job);
        let mut done = 0;
        for (n, e) in plan.moves.iter().enumerate().rev() {
            let record = dir.join(format!("{n}.receipt"));
            if !record.try_exists().map_err(|_| failed())? {
                continue;
            }
            let reply = self
                .transfer(c, reverse(e), record, true, plan.kind == "books")
                .await?;
            if reply["moved"] != true {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Some items are busy. Try undo again when playback and scanning finish.",
                ));
            }
            done += 1;
        }
        fs::remove_file(row).map_err(|_| failed())?;
        let _ = fs::remove_dir(dir);
        self.organize_plan = None;
        Ok(Some(json!({"job":plan.job,"undone":done})))
    }
    pub(super) fn guard_sort(&self) -> R<()> {
        if self.busy() {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Wait for sorting to finish.",
            ));
        }
        Ok(())
    }
}
