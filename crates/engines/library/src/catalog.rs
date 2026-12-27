use super::*;
use std::{
    collections::HashSet,
    fs::File,
    io::{BufRead, BufReader, Seek, Write},
};

pub(super) const SCANNING: &str = "scanning-";
// The policy/order generation and the metadata cursor have independent lifetimes.
// During paging the client pins the cursor, then catches up with a bounded delta.
pub(super) const DELTA: &str = "metadata-delta-v1";
#[derive(Default)]
pub(super) struct Changes {
    serial: u64,
    rows: std::collections::VecDeque<usize>,
}
impl Changes {
    pub(super) fn record(&mut self, row: usize) {
        if self.rows.len() == 100_000 {
            self.rows.pop_front();
        }
        self.serial += 1;
        self.rows.push_back(row);
    }

    pub(super) fn select(
        &self,
        revision: &mut String,
        expected: Option<&str>,
        delta: bool,
        rows: &[usize],
    ) -> Result<Option<Vec<usize>>, ApiError> {
        let stale = || {
            ApiError::new(
                ErrorCode::Busy,
                "The library changed. Restart catalog sync from the first page.",
            )
        };
        let mut cursor = match expected {
            Some(v) => v
                .strip_prefix(revision.as_str())
                .and_then(|v| v.strip_prefix("-m"))
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|&n| n <= self.serial)
                .ok_or_else(stale)?,
            None => self.serial,
        };
        let mut patch = None;
        if delta {
            let count = usize::try_from(self.serial - cursor).map_err(|_| stale())?;
            let start = self.rows.len().checked_sub(count).ok_or_else(stale)?;
            let mut ids = Vec::new();
            for &row in self.rows.range(start..) {
                // Only rows in this exact authorized view can be returned.
                if rows.binary_search(&row).is_ok() && !ids.contains(&row) {
                    if ids.len() == 100 {
                        break;
                    }
                    ids.push(row);
                }
                cursor += 1;
            }
            patch = Some(ids);
        }
        revision.push_str(&format!("-m{cursor}"));
        Ok(patch)
    }
}

#[test]
fn delta_is_bounded_deduplicated_and_profile_scoped() {
    let mut changes = Changes::default();
    let visible: Vec<_> = (1..=101).collect();
    for i in [0, 1].into_iter().chain(1..=101) {
        changes.record(i);
    }
    let probe = |cursor| changes.select(&mut "view".to_owned(), Some(cursor), true, &visible);
    let first = probe("view-m0").unwrap().unwrap();
    assert_eq!(first, visible[..100]);
    assert_eq!(probe("view-m102").unwrap(), Some(vec![101]));
    assert_eq!(probe("view-m103").unwrap(), Some(vec![]));
    assert!(probe("parent-m0").is_err());
    assert!(probe("view-m104").is_err());
}

// Busy can also mean an invalidated policy cursor. Only Core's explicit
// admission errors are safe to retry without invalidating the current view.
pub(super) fn congestion(err: &ApiError) -> bool {
    err.code == ErrorCode::Busy
        && matches!(
            err.message.as_str(),
            "Engine is busy." | "Too many reads in progress."
        )
}

// Preserve the immutable paged snapshot and offsets. The overlay is keyed by
// its original revision, including the exact policy and metadata generation.
pub(super) fn save_patch(
    path: &Path,
    base: &str,
    next: &str,
    rows: &Value,
) -> Result<(), ApiError> {
    let mut db =
        rusqlite::Connection::open(path.with_extension("delta.sqlite3")).map_err(|_| failed())?;
    let tx = db.transaction().map_err(|_| failed())?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS patches(id TEXT PRIMARY KEY,base TEXT NOT NULL,row_json TEXT NOT NULL);").map_err(|_|failed())?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS mirror(scope TEXT, base TEXT, cursor TEXT, total INTEGER);",
    )
    .map_err(|_| failed())?;
    let changed: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM (SELECT base FROM patches LIMIT 1) WHERE base<>?1)",
            [base],
            |row| row.get(0),
        )
        .map_err(|_| failed())?;
    if changed {
        tx.execute("DELETE FROM patches", [])
            .map_err(|_| failed())?;
    }
    {
        let mut stmt = tx
            .prepare("INSERT OR REPLACE INTO patches VALUES(?1,?2,?3)")
            .map_err(|_| failed())?;
        for row in rows.as_array().ok_or_else(failed)? {
            let id = row["id"].as_str().ok_or_else(failed)?;
            stmt.execute(rusqlite::params![id, base, row.to_string()])
                .map_err(|_| failed())?;
        }
    }
    // Keep the resume cursor in the same transaction as the rows it covers.
    tx.execute("UPDATE mirror SET cursor=?1 WHERE base=?2", [next, base])
        .map_err(|_| failed())?;
    tx.commit().map_err(|_| failed())
}

pub(super) fn checkpoint(path: &Path, scope: &str, info: &CatalogSummary) -> Result<(), ApiError> {
    let mut db =
        rusqlite::Connection::open(path.with_extension("delta.sqlite3")).map_err(|_| failed())?;
    let tx = db.transaction().map_err(|_| failed())?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS mirror(scope TEXT, base TEXT, cursor TEXT, total INTEGER);
        CREATE TABLE IF NOT EXISTS patches(id TEXT PRIMARY KEY,base TEXT NOT NULL,row_json TEXT NOT NULL);
        DELETE FROM mirror; DELETE FROM patches;").map_err(|_|failed())?;
    tx.execute(
        "INSERT INTO mirror VALUES(?1,?2,?2,?3)",
        rusqlite::params![scope, info.revision, info.total],
    )
    .map_err(|_| failed())?;
    tx.commit().map_err(|_| failed())
}

pub(super) fn resume(path: &Path, scope: &str) -> Option<(String, String, usize)> {
    if scope.is_empty() || path.with_extension("blocked").try_exists().unwrap_or(true) {
        return None;
    }
    overlay(path)?
        .query_row(
            "SELECT base,cursor,total FROM mirror WHERE scope=?1",
            [scope],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok()
}

pub(super) fn overlay(path: &Path) -> Option<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags(
        path.with_extension("delta.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()
}

pub(super) fn apply_patch(
    db: Option<&rusqlite::Connection>,
    page: &mut CatalogPage,
) -> Result<(), ApiError> {
    use rusqlite::OptionalExtension;
    let Some(db) = db else { return Ok(()) };
    let tx = db.unchecked_transaction().map_err(|_| failed())?;
    if !tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM (SELECT base FROM patches LIMIT 1) WHERE base=?1)",
            [&page.revision],
            |r| r.get::<_, bool>(0),
        )
        .map_err(|_| failed())?
    {
        return Ok(());
    }
    let mut query = tx
        .prepare("SELECT row_json FROM patches WHERE id=?1 AND base=?2")
        .map_err(|_| failed())?;
    for song in &mut page.songs {
        let raw: Option<String> = query
            .query_row([&song.id, &page.revision], |r| r.get(0))
            .optional()
            .map_err(|_| failed())?;
        if let Some(raw) = raw {
            let replacement: CatalogTrack = serde_json::from_str(&raw).map_err(|_| failed())?;
            if replacement.id != song.id {
                return Err(failed());
            }
            *song = replacement;
        }
    }
    Ok(())
}

const MAX_BYTES: u64 = 128 * 1024 * 1024;
// Resolve the local pin through Core even when the paired host is offline.
pub(super) async fn source(ctx: &Ctx) -> Result<String, ApiError> {
    source_scope(ctx).await.map(|(source, _)| source)
}

pub(super) async fn source_scope(ctx: &Ctx) -> Result<(String, Option<String>), ApiError> {
    let (id, scope) = match ctx
        .ask("server", "catalog_source", json!({"with_scope":true}))
        .await
    {
        Outcome::Ok(Value::String(id)) => (id, None),
        Outcome::Ok(v) => (
            v["source"].as_str().ok_or_else(failed)?.to_owned(),
            Some(
                v["scope"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(failed)?
                    .to_owned(),
            ),
        ),
        Outcome::Error(e) => return Err(e),
        _ => return Err(failed()),
    };
    if id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok((id, scope))
    } else {
        Err(failed())
    }
}

pub(super) fn digest(songs: &[CatalogTrack]) -> Result<String, ApiError> {
    use sha2::{Digest, Sha256};
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(songs).map_err(|_| failed())?)
    ))
}

#[cfg(test)]
pub(super) async fn sync(ctx: &Ctx) -> Result<(String, Value), ApiError> {
    sync_from(ctx, source(ctx).await?, None, "").await
}

pub(super) async fn sync_from(
    ctx: &Ctx,
    source: String,
    attachment: Option<(u64, &str)>,
    scope: &str,
) -> Result<(String, Value), ApiError> {
    let dir = ctx.data_dir();
    std::fs::create_dir_all(&dir).map_err(|_| failed())?;
    let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| failed())?;
    let path = dir.join(format!("catalog-{source}.json"));
    let blocked = dir.join(format!("catalog-{source}.blocked"));
    let mut old = File::open(&path).ok().map(|f| BufReader::new(f).lines());
    let mut summary: Option<CatalogSummary> = None;
    let mut ids = HashSet::new();
    loop {
        let offset = ids.len();
        // A missing or damaged page falls back to a full transfer.
        let previous = old
            .as_mut()
            .and_then(|lines| lines.next()?.ok())
            .and_then(|line| serde_json::from_str::<CatalogPage>(&line).ok());
        let candidate = previous
            .as_ref()
            .map(|page| digest(&page.songs))
            .transpose()?;
        let request = json!({"catalog_digest":candidate,"source":source,"since":0,"catalog_offset":offset,"catalog_revision":summary.as_ref().map(|s|&s.revision)});
        let mut page: CatalogPage = match ctx.ask("server", "fetch_catalog", request).await {
            Outcome::Ok(v) => serde_json::from_value(v).map_err(|_| failed())?,
            Outcome::Error(e) => {
                if e.code == ErrorCode::Denied
                    || (e.code == ErrorCode::Busy
                        && !congestion(&e)
                        && summary
                            .as_ref()
                            .is_some_and(|s| s.revision.contains("-profile-")))
                {
                    let _ = std::fs::write(&blocked, []);
                }
                return Err(e);
            }
        };
        // A new filtered revision cannot fall back to a former viewer's offline catalog.
        if offset == 0
            && page.revision.contains("-profile-")
            && previous
                .as_ref()
                .is_some_and(|old| old.revision != page.revision)
        {
            std::fs::write(&blocked, []).map_err(|_| ratings::denied())?;
        }
        if let Some(reused) = page.reused_digest.take() {
            if Some(reused) != candidate || !page.songs.is_empty() {
                return Err(failed());
            }
            page.songs = previous.ok_or_else(failed)?.songs;
        }
        let info = summary.get_or_insert_with(|| CatalogSummary {
            revision: page.revision.clone(),
            total: page.total,
        });
        let end = offset + page.songs.len();
        if page.revision.is_empty()
            || page.revision.len() > 128
            || page.revision != info.revision
            || page.total != info.total
            || page.total > 500_000
            || end > page.total
            || page.songs.len() > 100
            || (page.songs.is_empty() && page.total != 0)
            || page.next_offset != (end < page.total).then_some(end)
            || page
                .songs
                .iter()
                .any(|row| row.id.is_empty() || row.id.len() > 256 || !ids.insert(row.id.clone()))
        {
            return Err(failed());
        }
        // Publish validated rows in memory while keeping the disk snapshot atomic.
        if page.next_offset.is_some()
            && let Some((generation, name)) = attachment
        {
            ctx.ask(
                "library",
                "publish_catalog",
                json!({"generation":generation,"source":source,"name":name,"offset":offset,"revision":page.revision,"preview":page.songs}),
            )
            .await;
        }
        // Keep each page independently readable. Only publish a complete generation.
        let bytes = serde_json::to_vec(&page).map_err(|_| failed())?;
        file.write_all(&bytes).map_err(|_| failed())?;
        file.write_all(b"\n").map_err(|_| failed())?;
        if file.as_file().metadata().map_err(|_| failed())?.len() > MAX_BYTES {
            return Err(failed());
        }
        if page.next_offset.is_none() {
            if attachment.is_some() && self::source(ctx).await? != source {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "The paired server changed.",
                ));
            }
            file.as_file().sync_all().map_err(|_| failed())?;
            drop(old);
            std::fs::write(&blocked, []).map_err(|_| ratings::denied())?;
            file.persist(&path).map_err(|_| failed())?;
            checkpoint(&path, scope, info)?;
            if let Err(e) = std::fs::remove_file(&blocked)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(ratings::denied());
            }
            let result = json!(info);
            ctx.announce("library.catalog", result.clone());
            return Ok((source, result));
        }
    }
}

// Keep only byte offsets for the active server. Never hold the file open across refreshes.
#[derive(Default)]
pub(super) struct PageIndex {
    source: String,
    positions: BTreeMap<usize, u64>,
}
impl PageIndex {
    pub(super) async fn read(
        &mut self,
        ctx: &Ctx,
        params: ShareCatalog,
        scope: &str,
    ) -> Result<Value, ApiError> {
        let source = source(ctx).await?;
        if ctx
            .data_dir()
            .join(format!("catalog-{source}.blocked"))
            .try_exists()
            .unwrap_or(true)
        {
            return Err(ratings::denied());
        }
        let path = ctx.data_dir().join(format!("catalog-{source}.json"));
        // A profile can change without changing the paired server or the filename.
        if path.try_exists().map_err(|_| failed())? {
            let matches = overlay(&path).and_then(|db| {
                db.query_row("SELECT 1 FROM mirror WHERE scope=?1", [scope], |_| Ok(()))
                    .ok()
            });
            if matches.is_none() {
                return Err(ratings::denied());
            }
        }
        if self.source != source {
            self.positions.clear();
            self.source = source;
        }
        self.page(&path, params)
    }

    fn page(&mut self, path: &Path, params: ShareCatalog) -> Result<Value, ApiError> {
        let mut file = File::open(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                missing()
            } else {
                failed()
            }
        })?;
        let (mut offset, mut position) = self
            .positions
            .range(..=params.offset)
            .next_back()
            .map(|(&o, &p)| (o, p))
            .unwrap_or_default();
        file.seek(std::io::SeekFrom::Start(position))
            .map_err(|_| failed())?;
        let mut reader = BufReader::new(file);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            let count = reader.read_until(b'\n', &mut bytes).map_err(|_| failed())?;
            if count == 0 {
                return Err(bad());
            }
            let mut page: CatalogPage = serde_json::from_slice(&bytes).map_err(|_| failed())?;
            if params
                .revision
                .as_ref()
                .is_some_and(|v| v != &page.revision)
            {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "The cached catalog changed. Restart from the first page.",
                ));
            }
            let end = offset + page.songs.len();
            if let Some(next) = page.next_offset {
                if next != end || end <= offset || end >= page.total {
                    return Err(failed());
                }
                position += count as u64;
                self.positions.insert(next, position);
            }
            if offset == params.offset {
                apply_patch(overlay(path).as_ref(), &mut page)?;
                return Ok(json!(page));
            }
            if end > params.offset || page.next_offset.is_none() {
                return Err(bad());
            }
            offset = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patches_survive_restart_but_never_cross_profile_generations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog-test.json");
        let snapshot = |rev: &str| {
            std::fs::write(&path,json!({"revision":rev,"total":1,"songs":[{"id":"song","size":3,"title":"before"}],"next_offset":null}).to_string()).unwrap();
        };
        let page = || {
            PageIndex::default()
                .page(
                    &path,
                    ShareCatalog {
                        digest: None,
                        offset: 0,
                        revision: None,
                    },
                )
                .unwrap()
        };
        let title = || {
            paired::Paired::load(dir.path().into(), "test".into(), "Demo".into())
                .unwrap()
                .song("server:test:song")
                .unwrap()["title"]
                .clone()
        };
        snapshot("viewer-a-m2");
        save_patch(
            &path,
            "viewer-a-m2",
            "viewer-a-m3",
            &json!([{"id":"song","size":3,"title":"after"}]),
        )
        .unwrap();
        assert_eq!(page()["songs"][0]["title"], "after");
        assert_eq!(title(), "after");
        snapshot("viewer-b-m2");
        assert_eq!(page()["songs"][0]["title"], "before");
        assert_eq!(title(), "before");
        save_patch(
            &path,
            "viewer-b-m2",
            "viewer-b-m3",
            &json!([{"id":"song","size":3,"title":"latest"}]),
        )
        .unwrap();
        assert_eq!(title(), "latest");
        std::fs::write(dir.path().join("catalog-test.blocked"), []).unwrap();
        assert!(paired::Paired::load(dir.path().into(), "test".into(), "Demo".into()).is_err());
    }

    #[test]
    fn variable_page_sizes_support_forward_and_backward_seeks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snapshot");
        let mut file = File::create(&path).unwrap();
        for (ids, next) in [
            (vec!["a", "b"], Some(2)),
            (vec!["c"], Some(3)),
            (vec!["d"], None),
        ] {
            let songs: Vec<_> = ids
                .iter()
                .map(|id| json!({"id":id,"title":"Beyonc\u{e9}","size":4}))
                .collect();
            writeln!(
                file,
                "{}",
                json!({"revision":"v","total":4,"songs":songs,"next_offset":next})
            )
            .unwrap();
        }
        drop(file);
        let mut index = PageIndex::default();
        let request = |offset| ShareCatalog {
            digest: None,
            offset,
            revision: Some("v".into()),
        };
        assert_eq!(
            index.page(&path, request(3)).unwrap()["songs"][0]["id"],
            "d"
        );
        assert_eq!(index.positions.len(), 2);
        assert_eq!(
            index.page(&path, request(2)).unwrap()["songs"][0]["id"],
            "c"
        );
        assert_eq!(
            index.page(&path, request(1)).unwrap_err().code,
            ErrorCode::BadParams
        );
        assert_eq!(
            index.page(&path, request(4)).unwrap_err().code,
            ErrorCode::BadParams
        );
        assert_eq!(
            index
                .page(
                    &path,
                    ShareCatalog {
                        digest: None,
                        offset: 3,
                        revision: Some("old".into())
                    }
                )
                .unwrap_err()
                .code,
            ErrorCode::Busy
        );
    }
}
