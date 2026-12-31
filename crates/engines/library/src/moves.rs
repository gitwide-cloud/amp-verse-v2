//! Batch journal. Never overwrite an existing file. A completed destination
//! and its metadata are both verified before the source is retired.
use super::*;
use organize::{Move, Plan};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
type R<T> = Result<T, ApiError>;

#[derive(Serialize, Deserialize)]
struct Pending {
    row: Receipt,
    previous_target_metadata: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Receipt {
    hash: String,
    original_metadata: Option<String>,
    #[serde(default)]
    original_id: String,
    #[serde(default)]
    published_id: String,
    #[serde(default)]
    published_metadata: Option<String>,
}
// A digest does not distinguish our file from an unrelated identical replacement.
// Pair stable file keys with creation time when available to detect recycled IDs.
fn identity(path: &Path) -> R<String> {
    let file = fs::File::open(path).map_err(|_| failed())?;
    handle_identity(&file)
}
fn handle_identity(file: &fs::File) -> R<String> {
    let meta = file.metadata().map_err(|_| failed())?;
    if !meta.is_file() {
        return Err(bad());
    }
    #[cfg(unix)]
    let key = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    #[cfg(windows)]
    let key = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns a live handle and info is a writable native structure.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(failed());
        }
        (
            u64::from(info.dwVolumeSerialNumber),
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        )
    };
    if key.1 == 0 || key.1 == u64::MAX {
        return Err(bad());
    }
    serde_json::to_string(&(key, meta.created().ok())).map_err(|_| failed())
}

// NTFS can give a renamed file the creation time of a recently deleted
// destination. Hold the verified staging object across rename so restoring
// that timestamp never touches a replacement at the published path.
#[cfg(windows)]
fn staging_handle(path: &Path, key: &str) -> R<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES};
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .open(path)
        .map_err(|_| failed())?;
    if handle_identity(&file)? != key {
        return Err(bad());
    }
    Ok(file)
}

#[cfg(windows)]
fn restore_created(file: &fs::File, created: std::time::SystemTime) -> R<()> {
    use std::os::windows::fs::FileTimesExt;
    if file
        .metadata()
        .and_then(|m| m.created())
        .map_err(|_| failed())?
        != created
    {
        file.set_times(fs::FileTimes::new().set_created(created))
            .map_err(|_| failed())?;
    }
    Ok(())
}

fn receipt(path: &Path) -> R<Receipt> {
    let r: Receipt = serde_json::from_reader(fs::File::open(path).map_err(|_| failed())?)
        .map_err(|_| failed())?;
    if r.original_id.is_empty() || r.published_id.is_empty() {
        return Err(ApiError::new(
            ErrorCode::Failed,
            "This older sort journal has no file identities. No files were removed for this item.",
        ));
    }
    Ok(r)
}
fn verify(path: &Path, id: &str, hash: &str) -> R<()> {
    if identity(path)? != id || journal::digest(path)? != hash || identity(path)? != id {
        return Err(failed());
    }
    Ok(())
}
fn revision_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
// A preparation record only carries the content key. Directory sidecars and
// other songs' artwork are shared assets, never a single move's property.
fn carry_artwork(e: &Move, prep: &data::Preparation) -> R<()> {
    if e.root == e.destination {
        return Ok(());
    }
    let Some(id) = prep
        .extensions
        .get("artwork_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let read = |root: &Path| -> R<Option<Vec<u8>>> {
        let relative = Path::new("ampdj/artwork.ampdb");
        if !root.join(relative).try_exists().map_err(|_| failed())? {
            return Ok(None);
        }
        journal::checked(root, relative, false)?;
        let bytes = data::artwork::read(root, id).map_err(|_| failed())?;
        if bytes.as_deref().is_some_and(|b| revision_digest(b) != id) {
            return Err(failed());
        }
        Ok(bytes)
    };
    if read(&e.destination)?.is_some() {
        return Ok(());
    }
    let bytes = read(&e.root)?.ok_or_else(missing)?;
    journal::checked(
        &e.destination,
        Path::new("ampdj/artwork.ampdb"),
        !e.destination
            .join("ampdj/artwork.ampdb")
            .try_exists()
            .map_err(|_| failed())?,
    )?;
    if data::artwork::save(&e.destination, &bytes).map_err(|_| failed())? != id
        || read(&e.destination)?.is_none()
    {
        return Err(failed());
    }
    Ok(())
}

fn revision(path: &Path) -> Option<String> {
    data::preparation::revision(path)
        .as_deref()
        .map(revision_digest)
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
pub(super) fn bulk_job(profile: &Path) -> R<Option<String>> {
    Ok(last(profile)?.and_then(|(_, plan)| plan.bulk.map(|_| plan.job)))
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
        // Stop releases the audio but retains the queue and its selected song ID.
        if engine == "player" && report["state"] == "stopped" {
            continue;
        }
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
    let source_id = identity(&source)?;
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
        let row = receipt(&record)?;
        if row.published_id != source_id
            || row.original_metadata != revision(&target)
            || (e.copy
                && (identity(&target)? != row.original_id
                    || row.published_metadata != revision(&source)))
        {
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
            original_id: source_id.clone(),
            published_id: String::new(),
            published_metadata: None,
        }
    };
    let stage = journal::staged(&source, &target)?;
    stage.as_file().sync_all().map_err(|_| failed())?;
    if stage.as_file().metadata().map_err(|_| failed())?.len() != e.bytes
        || journal::digest(stage.path())? != receipt.hash
        || journal::digest(&source)? != receipt.hash
        || identity(&source)? != source_id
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
fn remember(record: &Path, row: &Receipt, staged_id: &str, previous: Option<&[u8]>) -> R<()> {
    let mut row = row.clone();
    row.published_id = staged_id.to_owned();
    store(
        &record.with_extension("pending"),
        &Pending {
            row,
            previous_target_metadata: previous.map(revision_digest),
        },
    )
}

// A pending entry proves ownership of the staged file, never of a path alone.
// Only the job's fixed paths are used. Neither is obtained from the pending file.
fn recover_publication(e: &Move, record: &Path) -> R<bool> {
    let pending = record.with_extension("pending");
    let Pending {
        mut row,
        previous_target_metadata,
    } = serde_json::from_reader(fs::File::open(&pending).map_err(|_| failed())?)
        .map_err(|_| failed())?;
    data::storage::register(&e.root);
    data::storage::register(&e.destination);
    let source = journal::checked(&e.root, &e.from, false)?;
    verify(&source, &row.original_id, &row.hash)?;
    let (mut intended, before) =
        data::preparation::load_with_revision(&source).map_err(|_| failed())?;
    if before.as_deref().map(revision_digest) != row.original_metadata
        || data::song_registry::registered_id(&intended).is_some()
    {
        return Err(failed());
    }
    if !e
        .destination
        .join(&e.to)
        .try_exists()
        .map_err(|_| failed())?
    {
        // No output. Re-stage from the verified original and leave unknown temporary files alone.
        fs::remove_file(pending).map_err(|_| failed())?;
        return Ok(false);
    }
    let target = journal::checked(&e.destination, &e.to, false)?;
    verify(&target, &row.published_id, &row.hash)?;
    carry_artwork(e, &intended)?;
    intended.extensions.remove("_amp_sync");
    intended
        .extensions
        .insert("genius_song_id".into(), json!(e.id));
    let (_, current) = data::preparation::load_with_revision(&target).map_err(|_| failed())?;
    if current.as_deref().map(revision_digest) == previous_target_metadata {
        data::preparation::save_if_unchanged(&e.destination, &e.to, &intended, current.as_deref())
            .map_err(|_| failed())?;
    }
    let (mut actual, published) =
        data::preparation::load_with_revision(&target).map_err(|_| failed())?;
    actual.extensions.remove("_amp_sync");
    if serde_json::to_value(actual).map_err(|_| failed())?
        != serde_json::to_value(intended).map_err(|_| failed())?
    {
        return Err(failed());
    }
    row.published_metadata = published.as_deref().map(revision_digest);
    store(record, &row)?;
    fs::remove_file(pending).map_err(|_| failed())?;
    Ok(true)
}

fn publish(e: &Move, copy: Copy, undo: bool) -> R<data::Preparation> {
    let Copy {
        stage,
        source,
        target,
        record,
        mut receipt,
        preparation,
        before,
        after,
    } = copy;
    let source_id = if undo {
        receipt.published_id.clone()
    } else {
        receipt.original_id.clone()
    };
    if journal::checked(&e.root, &e.from, false)? != source
        || journal::checked(&e.destination, &e.to, !(undo && e.copy))? != target
        || data::preparation::revision(&source) != before
        || identity(&source)? != source_id
    {
        return Err(failed());
    }
    if undo && e.copy {
        verify(&target, &receipt.original_id, &receipt.hash)?;
        verify(&source, &receipt.published_id, &receipt.hash)?;
        if revision(&source) != receipt.published_metadata
            || revision(&target) != receipt.original_metadata
        {
            return Err(failed());
        }
        let prev = data::preparation::load(&target).map_err(|_| failed())?;
        fs::remove_file(&source).map_err(|_| failed())?;
        fs::remove_file(record).map_err(|_| failed())?;
        return Ok(prev);
    }
    carry_artwork(e, &preparation)?;
    // Close the writer before measuring identity. SMB can assign a provisional
    // index while the create handle remains open across a rename.
    let stage = stage.into_temp_path();
    let staged_id = identity(&stage)?;
    #[cfg(windows)]
    let held = staging_handle(&stage, &staged_id)?;
    #[cfg(windows)]
    let created = held
        .metadata()
        .and_then(|m| m.created())
        .map_err(|_| failed())?;
    let pending = record.with_extension("pending");
    if !undo {
        remember(&record, &receipt, &staged_id, after.as_deref())?
    }
    if stage.persist_noclobber(&target).is_err() {
        if !undo {
            let _ = fs::remove_file(&pending);
        }
        return Err(failed());
    }
    #[cfg(windows)]
    {
        restore_created(&held, created)?;
        drop(held);
    }
    verify(&target, &staged_id, &receipt.hash)?;
    if data::preparation::save_if_unchanged(&e.destination, &e.to, &preparation, after.as_deref())
        .is_err()
    {
        if verify(&target, &staged_id, &receipt.hash).is_ok() {
            fs::remove_file(&target).map_err(|_| failed())?;
            if !undo {
                let _ = fs::remove_file(&pending);
            }
        }
        return Err(failed());
    }
    if !undo {
        receipt.published_id = staged_id.clone();
        receipt.published_metadata = revision(&target);
        if let Err(error) = store(&record, &receipt) {
            // Publication failed before we could journal it. Never retire the source.
            if verify(&target, &staged_id, &receipt.hash).is_ok()
                && revision(&target) == receipt.published_metadata
            {
                fs::remove_file(&target).map_err(|_| failed())?;
                let _ = fs::remove_file(&pending);
            }
            return Err(error);
        }
        fs::remove_file(pending).map_err(|_| failed())?;
    }
    verify(&source, &source_id, &receipt.hash)?;
    if identity(&target)? != staged_id || data::preparation::revision(&source) != before {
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

// A receipt is durable before source retirement. A crash here must not be
// confused with a completed move, or cause a second destination to be created.
fn resume(e: &Move, record: &Path) -> R<data::Preparation> {
    let row = receipt(record)?;
    let target = journal::checked(&e.destination, &e.to, false)?;
    verify(&target, &row.published_id, &row.hash)?;
    let prep = data::preparation::load(&target).map_err(|_| failed())?;
    if analysis::moved_id(&prep).as_ref() != Some(&e.id) {
        return Err(failed());
    }
    if e.root.join(&e.from).try_exists().map_err(|_| failed())? {
        let source = journal::checked(&e.root, &e.from, false)?;
        verify(&source, &row.original_id, &row.hash)?;
        if revision(&source) != row.original_metadata
            || revision(&target) != row.published_metadata
            || identity(&target)? != row.published_id
            || identity(&source)? != row.original_id
        {
            return Err(failed());
        }
        carry_artwork(e, &prep)?;
        if !e.copy {
            if identity(&source)? != row.original_id
                || identity(&target)? != row.published_id
                || revision(&source) != row.original_metadata
                || revision(&target) != row.published_metadata
            {
                return Err(failed());
            }
            fs::remove_file(source).map_err(|_| failed())?
        }
    } else if e.copy {
        return Err(missing());
    }
    Ok(prep)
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
        let (progress, status) = tokio::sync::watch::channel(
            json!({"job":job,"kind":plan.kind,"done":0,"total":total,"state":"running","failed":0,"skipped":0}),
        );
        self.sort_status = Some(status);
        let kind = plan.kind.clone();
        self.organize_plan = Some(plan);
        let job = job.to_string();
        let answer = json!({"job":job});
        let c = c.clone();
        self.sort_task = Some(tokio::spawn(async move {
            let report = |mut value: Value| {
                value["kind"] = json!(kind);
                progress.send_replace(value.clone());
                c.announce("library.organize", value);
            };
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
                report(
                    json!({"job":job,"done":n+1,"total":total,"state":"running","skipped":skipped,"failed":errors,"current":n+1}),
                );
            }
            report(
                json!({"job":job,"done":total,"total":total,"state":if errors==0{"done"}else{"failed"},"skipped":skipped,"failed":errors,"current":null}),
            );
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
        if plan.kind == "books" && record.try_exists().map_err(|_| failed())? {
            return Ok(json!({"completed":true}));
        }
        c.announce("library.organize",json!({"job":plan.job,"done":n,"total":plan.moves.len(),"state":"running","current":e.from}));
        let edit = plan.bulk.as_ref().and_then(|rows| rows.get(&e.id)).cloned();
        self.apply_step(c, e, record, false, plan.kind == "books", edit.as_ref())
            .await
    }
    async fn apply_step(
        &mut self,
        c: &Ctx,
        e: Move,
        record: PathBuf,
        undo: bool,
        book: bool,
        edit: Option<&organize::Edit>,
    ) -> R<Value> {
        let Some(edit) = edit else {
            return self.transfer(c, e, record, undo, book).await;
        };
        let i = self.index.lookup(&e.id)?;
        if self.scans.running() || self.analysis_locks.contains_key(&e.id) {
            return Ok(json!({"skipped":true}));
        }
        let fields = self.overrides.current(&e.id);
        let recorded = record.try_exists().map_err(|_| failed())?;
        if fields != edit.before && !(recorded && fields == edit.after) {
            return Err(layout::error(
                "The track changed. Review the selection again.",
            ));
        }
        let tag_only = e.root == e.destination && e.from == e.to;
        let loc = &self.index.locations[i];
        if tag_only {
            if loc.root != e.root
                || loc.folder != e.root
                || loc.relative != e.from
                || !self.folders.contains_key(&e.root)
                || self.book_roots.contains(&e.root)
            {
                return Err(missing());
            }
            let file = journal::checked(&e.root, &e.from, false)?
                .metadata()
                .map_err(|_| missing())?;
            if file.len() != e.bytes || e.modified.is_some_and(|m| file.modified().ok() != Some(m))
            {
                return Err(layout::error(
                    "The track changed. Review the selection again.",
                ));
            }
            if !recorded {
                store(&record, &json!({"tags":true}))?;
            }
        }
        // File receipts cover both parts. Undo overrides first so a failed reverse move remains retryable.
        if undo && fields != edit.before {
            self.overrides.replace(c, &e.id, edit.before.clone())?;
            let ext = &mut self.index.library.tracks[i].preparation.extensions;
            for (k, v) in edit.raw.as_object().ok_or_else(bad)? {
                if v.is_null() {
                    ext.remove(k);
                } else {
                    ext.insert(k.clone(), v.clone());
                }
            }
            self.refresh_tags(c, &e.id)?;
            self.cache_track(i);
        }
        let reply = if tag_only {
            if undo {
                fs::remove_file(record).map_err(|_| failed())?;
            }
            json!({"moved":true,"id":e.id})
        } else {
            self.transfer(c, e.clone(), record, undo, book).await?
        };
        if !undo && reply["moved"] == true && fields != edit.after {
            self.overrides.replace(c, &e.id, edit.after.clone())?;
            self.refresh_tags(c, &e.id)?;
            self.cache_track(i);
        }
        Ok(reply)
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
        let pending = record.with_extension("pending");
        let interrupted = !undo && pending.try_exists().map_err(|_| failed())?;
        let mut retry = !undo && record.try_exists().map_err(|_| failed())?;
        let indexed_target =
            (retry || interrupted) && loc.root == e.destination && loc.relative == e.to;
        // Windows scans use verbatim paths. Keep the configured folder key for privacy and undo.
        let same_folder = e.root == e.destination
            && e.root == loc.root
            && browse::display(&loc.folder) == browse::display(&loc.root);
        let folder = if same_folder {
            &loc.folder
        } else {
            &e.destination
        };
        let reason = if self.scans.running() {
            "Library scan in progress. Try again when it finishes."
        } else if !indexed_target && (loc.root != e.root || loc.relative != e.from) {
            "The file location changed. Reopen the song and try again."
        } else if !self.folders.contains_key(folder)
            || (!same_folder && (loc.root != loc.folder || !self.folders.contains_key(&e.root)))
        {
            "The file is outside the configured music folders. Check Library folders."
        } else if self.book_roots.contains(folder) || self.book_roots.contains(&e.destination) {
            "This folder is managed by Bookshelf."
        } else if !self.index.privacy.keeps_audience(loc, folder) {
            "The file is private or the destination has different sharing settings."
        } else {
            ""
        };
        if !reason.is_empty() {
            return Ok(json!({"skipped":true,"reason":reason}));
        }
        if interrupted && !retry {
            if !inactive(c, &e.id, &e.destination.join(&e.to)).await? {
                return Ok(json!({"skipped":true,"reason":"Playback is active or unknown."}));
            }
            let entry = e.clone();
            let path = record.clone();
            retry = tokio::task::spawn_blocking(move || recover_publication(&entry, &path))
                .await
                .map_err(|_| failed())??;
            if !retry && indexed_target {
                return Err(missing());
            }
        } else if interrupted {
            fs::remove_file(&pending).map_err(|_| failed())?;
        }
        let entry = e.clone();
        let prep = if retry {
            if !inactive(c, &e.id, &e.destination.join(&e.to)).await? {
                return Ok(json!({"skipped":true,"reason":"Playback is active or unknown."}));
            }
            tokio::task::spawn_blocking(move || resume(&entry, &record))
                .await
                .map_err(|_| failed())??
        } else {
            let copy = tokio::task::spawn_blocking(move || stage(&entry, record, undo))
                .await
                .map_err(|_| failed())??;
            if !idle(c, &e).await? {
                return Ok(json!({"skipped":true,"reason":"Playback is active or unknown."}));
            }
            let entry = e.clone();
            tokio::task::spawn_blocking(move || publish(&entry, copy, undo))
                .await
                .map_err(|_| failed())??
        };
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
        if !same_folder {
            loc.folder = e.destination.clone();
        }
        loc.root = e.destination;
        loc.relative = e.to;
        loc.modified = path.metadata().ok().and_then(|m| m.modified().ok());
        self.index.docs[i] = search::document(track);
        self.cache_track(i);
        self.shared_order = None;
        c.announce(
            "library.changed",
            json!({"added":[],"removed":[],"changed":[e.id]}),
        );
        Ok(json!({"moved":true,"id":e.id,"path":path,"completed":retry}))
    }

    /// Use the same checked journal as sorting, but never choose a different filename.
    pub(super) async fn rename_local(
        &mut self,
        c: &Ctx,
        i: usize,
        filename: &str,
    ) -> R<Option<String>> {
        self.guard_sort()?;
        let loc = &self.index.locations[i];
        if filename.is_empty()
            || filename != layout::component(filename, 255)
            || filename.contains(['/', '\\', ':'])
            || Path::new(filename).extension() != loc.relative.extension()
        {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "Choose a valid filename and keep the original extension.",
            ));
        }
        let to = loc.relative.with_file_name(filename);
        if to == loc.relative {
            return Ok(None);
        }
        if self.scans.running() || self.analysis_locks.contains_key(&loc.id) {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Wait for scanning or analysis to finish.",
            ));
        }
        journal::checked(&loc.root, &to, true).map_err(|_| {
            ApiError::new(
                ErrorCode::BadParams,
                "This filename is in use or unavailable.",
            )
        })?;
        let entry = Move {
            id: loc.id.clone(),
            copy: false,
            root: loc.root.clone(),
            from: loc.relative.clone(),
            destination: loc.root.clone(),
            to,
            bytes: loc.size,
            modified: loc.modified,
        };
        if !idle(c, &entry).await? {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Unload the track from the player and DJ before renaming it.",
            ));
        }
        let plan = Plan {
            bulk: None,
            job: data::coordination::token(),
            kind: "music".into(),
            moves: vec![entry.clone()],
        };
        let profile = c.data_dir();
        begin(&profile, &plan)?;
        let record = profile
            .join("file-journal")
            .join(&plan.job)
            .join("0.receipt");
        self.organize_plan = None;
        let result = self.transfer(c, entry, record, false, false).await?;
        if result["moved"] != true {
            return Err(ApiError::new(
                ErrorCode::Busy,
                result["reason"]
                    .as_str()
                    .unwrap_or("The file could not be renamed."),
            ));
        }
        Ok(Some(plan.job))
    }

    pub(super) async fn undo_sorted(&mut self, c: &Ctx) -> R<Option<Value>> {
        self.undo_job(c, None).await
    }

    pub(super) async fn undo_job(&mut self, c: &Ctx, expected: Option<&str>) -> R<Option<Value>> {
        if self.busy() {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Wait for sorting to finish before undoing it.",
            ));
        }
        let Some((row, plan)) = last(&c.data_dir())? else {
            return Ok(None);
        };
        if expected.is_some_and(|job| job != plan.job) {
            return Err(failed());
        }
        let dir = c.data_dir().join("file-journal").join(&plan.job);
        if plan.kind != "books" {
            for entry in fs::read_dir(&dir).map_err(|_| failed())? {
                if entry
                    .map_err(|_| failed())?
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "pending")
                {
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "Retry this interrupted sort job before undoing it.",
                    ));
                }
            }
        }
        let mut done = 0;
        for (n, e) in plan.moves.iter().enumerate().rev() {
            let record = dir.join(format!("{n}.receipt"));
            if !record.try_exists().map_err(|_| failed())? {
                continue;
            }
            let reply = self
                .apply_step(
                    c,
                    reverse(e),
                    record,
                    true,
                    plan.kind == "books",
                    plan.bulk.as_ref().and_then(|rows| rows.get(&e.id)),
                )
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
        self.sort_status = None;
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

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn tunneled_birth_time_restored_on_original_handle_only() {
        use std::os::windows::fs::FileTimesExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let staged = root.join("staged");
        let published = root.join("dest");
        fs::write(&staged, b"fixture").unwrap();
        let key = identity(&staged).unwrap();
        let held = staging_handle(&staged, &key).unwrap();
        let created = held.metadata().unwrap().created().unwrap();
        fs::rename(&staged, &published).unwrap();
        // Simulate NTFS tunneling even on a share that does not enable it.
        let old = created - std::time::Duration::from_secs(60);
        held.set_times(fs::FileTimes::new().set_created(old))
            .unwrap();
        let changed = held.metadata().unwrap().created().unwrap();
        // Some SMB servers ignore creation time updates altogether.
        if changed != created {
            assert_ne!(identity(&published).unwrap(), key);
        }
        fs::rename(&published, &staged).unwrap();
        fs::copy(&staged, &published).unwrap();
        let replacement = identity(&published).unwrap();
        restore_created(&held, created).unwrap();
        drop(held);
        assert_eq!(identity(&staged).unwrap(), key);
        assert_eq!(identity(&published).unwrap(), replacement);
        assert!(staging_handle(&published, &key).is_err());
    }

    fn fixture(dir: &Path) -> (Move, PathBuf) {
        let base = dir.canonicalize().unwrap();
        let root = base.join("HDD");
        let destination = base.join("NAS");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&destination).unwrap();
        let from = PathBuf::from("before.wav");
        let input = root.join(&from);
        let bytes = crate::tests::tone(220.);
        fs::write(&input, &bytes).unwrap();
        let id = data::song_registry::legacy_id(&input.to_string_lossy());
        let entry = Move {
            root,
            from,
            id,
            copy: true,
            destination,
            to: "after.wav".into(),
            bytes: bytes.len() as u64,
            modified: None,
        };
        (entry, base.join("0.receipt"))
    }
    fn interrupted(e: &Move, record: &Path, save_metadata: bool) {
        let copy = stage(e, record.to_owned(), false).unwrap();
        let temp = copy.stage.into_temp_path();
        remember(
            record,
            &copy.receipt,
            &identity(&temp).unwrap(),
            copy.after.as_deref(),
        )
        .unwrap();
        temp.persist_noclobber(&copy.target).unwrap();
        if save_metadata {
            data::preparation::save_if_unchanged(
                &e.destination,
                &e.to,
                &copy.preparation,
                copy.after.as_deref(),
            )
            .unwrap();
        }
    }
    #[test]
    fn cross_root_artwork_follows_copy_move_and_recovery_without_claiming_sidecars() {
        for (copy, recovery) in [(true, false), (false, false), (false, true)] {
            let temp = tempfile::tempdir().unwrap();
            let (mut e, record) = fixture(temp.path());
            e.copy = copy;
            data::storage::register(&e.root);
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(4, 4)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let bytes = png.into_inner();
            let id = data::artwork::save(&e.root, &bytes).unwrap();
            let mut prep = data::Preparation::default();
            prep.extensions.insert("artwork_id".into(), json!(id));
            data::preparation::save(&e.root, &e.from, &prep).unwrap();
            let source_cover = e.root.join("cover.png");
            let target_cover = e.destination.join("cover.png");
            fs::write(&source_cover, &bytes).unwrap();
            fs::write(&target_cover, b"other album").unwrap();
            if recovery {
                interrupted(&e, &record, true);
                assert!(recover_publication(&e, &record).unwrap());
                resume(&e, &record).unwrap();
            } else {
                let staged = stage(&e, record.clone(), false).unwrap();
                publish(&e, staged, false).unwrap();
            }
            assert_eq!(e.root.join(&e.from).exists(), copy);
            assert_eq!(
                data::preparation::load(&e.destination.join(&e.to))
                    .unwrap()
                    .extensions["artwork_id"],
                id
            );
            assert_eq!(
                data::artwork::read(&e.destination, &id).unwrap().unwrap(),
                bytes
            );
            let store = e.destination.join("ampdj/artwork.ampdb");
            let stamp = identity(&store).unwrap();
            carry_artwork(&e, &prep).unwrap();
            assert_eq!(identity(&store).unwrap(), stamp);
            let undo = reverse(&e);
            let staged = stage(&undo, record, true).unwrap();
            publish(&undo, staged, true).unwrap();
            assert_eq!(data::artwork::read(&e.root, &id).unwrap().unwrap(), bytes);
            assert_eq!(fs::read(source_cover).unwrap(), bytes);
            assert_eq!(fs::read(target_cover).unwrap(), b"other album");
            assert!(e.root.join(&e.from).exists());
            assert!(!e.destination.join(&e.to).exists());
        }
    }
    #[test]
    fn corrupt_artwork_cannot_retire_the_original() {
        let temp = tempfile::tempdir().unwrap();
        let (mut e, record) = fixture(temp.path());
        e.copy = false;
        data::storage::register(&e.root);
        let id = data::artwork::save(&e.root, b"expected").unwrap();
        let mut prep = data::Preparation::default();
        prep.extensions.insert("artwork_id".into(), json!(id));
        data::preparation::save(&e.root, &e.from, &prep).unwrap();
        let db = rusqlite::Connection::open(e.root.join("ampdj/artwork.ampdb")).unwrap();
        db.execute("UPDATE artwork SET data=?1", [b"changed".as_slice()])
            .unwrap();
        drop(db);
        let staged = stage(&e, record.clone(), false).unwrap();
        assert!(publish(&e, staged, false).is_err());
        assert!(!record.exists());
        assert!(e.root.join(&e.from).exists());
        assert!(!e.destination.join(&e.to).exists());
        assert!(data::artwork::read(&e.destination, &id).unwrap().is_none());
    }

    #[test]
    fn retry_pre_receipt_at_either_publication_boundary() {
        for saved in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let (mut entry, record) = fixture(temp.path());
            entry.copy = false;
            let source = entry.root.join(&entry.from);
            let target = entry.destination.join(&entry.to);
            data::storage::register(&entry.root);
            let prep = data::Preparation {
                cue_in: 0.025,
                ..Default::default()
            };
            data::preparation::save(&entry.root, &entry.from, &prep).unwrap();
            interrupted(&entry, &record, saved);
            let published = identity(&target).unwrap();
            assert!(!record.exists());
            assert!(recover_publication(&entry, &record).unwrap());
            assert!(
                source.exists() && record.exists() && !record.with_extension("pending").exists()
            );
            let result = resume(&entry, &record).unwrap();
            assert_eq!(result.cue_in, 0.025);
            assert_eq!(published, identity(&target).unwrap());
            assert!(!source.exists());
            let undo = reverse(&entry);
            let copy = stage(&undo, record.clone(), true).unwrap();
            assert_eq!(publish(&undo, copy, true).unwrap().cue_in, 0.025);
            assert!(source.exists() && !target.exists());
        }
    }
    #[test]
    fn retry_before_publish_restages_only_with_original_intact() {
        let temp = tempfile::tempdir().unwrap();
        let (entry, record) = fixture(temp.path());
        let copy = stage(&entry, record.clone(), false).unwrap();
        let temp_path = copy.stage.into_temp_path();
        remember(&record, &copy.receipt, &identity(&temp_path).unwrap(), None).unwrap();
        assert!(!recover_publication(&entry, &record).unwrap());
        assert!(temp_path.exists());
        assert!(!record.with_extension("pending").exists());
        let copy = stage(&entry, record.clone(), false).unwrap();
        publish(&entry, copy, false).unwrap();
        assert!(entry.root.join(&entry.from).exists());
    }
    #[test]
    fn pending_never_adopts_replacements_or_edited_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let (entry, record) = fixture(temp.path());
        interrupted(&entry, &record, true);
        let source = entry.root.join(&entry.from);
        let target = entry.destination.join(&entry.to);
        let held = temp.path().join("held.wav");
        for path in [&source, &target] {
            fs::rename(path, &held).unwrap();
            fs::copy(&held, path).unwrap();
            assert!(recover_publication(&entry, &record).is_err());
            assert!(!record.exists() && source.exists() && target.exists());
            fs::remove_file(path).unwrap();
            fs::rename(&held, path).unwrap();
        }
        let (mut changed, current) = data::preparation::load_with_revision(&target).unwrap();
        changed.cue_in = 0.04;
        data::preparation::save_if_unchanged(
            &entry.destination,
            &entry.to,
            &changed,
            current.as_deref(),
        )
        .unwrap();
        assert!(recover_publication(&entry, &record).is_err());
        assert_eq!(data::preparation::load(&target).unwrap().cue_in, 0.04);
        assert!(!record.exists() && source.exists() && target.exists());
    }
    #[test]
    fn interruption_after_receipt_retires_only_the_verified_original() {
        let temp = tempfile::tempdir().unwrap();
        let (mut entry, record) = fixture(temp.path());
        let source = entry.root.join(&entry.from);
        let target = entry.destination.join(&entry.to);
        let copy = stage(&entry, record.clone(), false).unwrap();
        publish(&entry, copy, false).unwrap();
        // Copy leaves the same state as a move interrupted immediately after journaling.
        entry.copy = false;
        let held = temp.path().join("saved.wav");
        for path in [&source, &target] {
            fs::rename(path, &held).unwrap();
            fs::copy(&held, path).unwrap();
            assert!(resume(&entry, &record).is_err());
            assert!(source.exists() && target.exists() && record.exists());
            fs::remove_file(path).unwrap();
            fs::rename(&held, path).unwrap();
        }
        let prep = resume(&entry, &record).unwrap();
        assert_eq!(analysis::moved_id(&prep), Some(entry.id.clone()));
        assert!(!source.exists());
        resume(&entry, &record).unwrap();
        let undo = reverse(&entry);
        let copy = stage(&undo, record.clone(), true).unwrap();
        publish(&undo, copy, true).unwrap();
        assert_eq!(fs::read(&source).unwrap(), crate::tests::tone(220.));
        assert!(!target.exists() && !record.exists());
    }
    #[test]
    fn copy_undo_refuses_replacement_or_later_cue_edit() {
        let temp = tempfile::tempdir().unwrap();
        let (entry, record) = fixture(temp.path());
        let source = entry.root.join(&entry.from);
        let target = entry.destination.join(&entry.to);
        let copy = stage(&entry, record.clone(), false).unwrap();
        publish(&entry, copy, false).unwrap();
        let undo = reverse(&entry);
        let held = temp.path().join("saved.wav");
        for path in [&source, &target] {
            fs::rename(path, &held).unwrap();
            fs::copy(&held, path).unwrap();
            assert!(stage(&undo, record.clone(), true).is_err());
            fs::remove_file(path).unwrap();
            fs::rename(&held, path).unwrap();
        }
        let (mut prep, revision) = data::preparation::load_with_revision(&target).unwrap();
        prep.cue_in = 0.03;
        data::preparation::save_if_unchanged(
            &entry.destination,
            &entry.to,
            &prep,
            revision.as_deref(),
        )
        .unwrap();
        assert!(stage(&undo, record.clone(), true).is_err());
        assert!(source.exists() && target.exists() && record.exists());
    }
    #[test]
    fn failed_receipt_rolls_back_our_target_without_deleting_source() {
        let temp = tempfile::tempdir().unwrap();
        let (mut entry, record) = fixture(temp.path());
        entry.copy = false;
        let copy = stage(&entry, record.clone(), false).unwrap();
        fs::write(&record, b"other job").unwrap();
        assert!(publish(&entry, copy, false).is_err());
        assert_eq!(fs::read(&record).unwrap(), b"other job");
        assert_eq!(
            fs::read(entry.root.join(&entry.from)).unwrap(),
            crate::tests::tone(220.)
        );
        assert!(!entry.destination.join(&entry.to).exists());
    }
}
