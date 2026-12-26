use super::*;
use std::{
    collections::HashSet,
    fs::File,
    io::{BufRead, BufReader, Seek, Write},
};

pub(super) const SCANNING: &str = "scanning-";
const MAX_BYTES: u64 = 128 * 1024 * 1024;
// Resolve the local pin through Core even when the paired host is offline.
pub(super) async fn source(ctx: &Ctx) -> Result<String, ApiError> {
    match ctx.ask("server", "catalog_source", json!({})).await {
        Outcome::Ok(Value::String(id))
            if id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Ok(id)
        }
        Outcome::Error(e) => Err(e),
        _ => Err(failed()),
    }
}

pub(super) fn digest(songs: &[CatalogTrack]) -> Result<String, ApiError> {
    use sha2::{Digest, Sha256};
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(songs).map_err(|_| failed())?)
    ))
}

pub(super) async fn sync(ctx: &Ctx) -> Result<(String, Value), ApiError> {
    sync_from(ctx, source(ctx).await?, None).await
}

pub(super) async fn sync_from(
    ctx: &Ctx,
    source: String,
    attachment: Option<(u64, &str)>,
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
                if e.code == ErrorCode::Denied {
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
                .any(|row| row.id.is_empty() || !ids.insert(row.id.clone()))
        {
            return Err(failed());
        }
        // Preview only a validated page from the still-paired server. This never
        // publishes the temporary file or replaces a complete catalog on disk.
        if offset == 0
            && page.next_offset.is_some()
            && let Some((generation, name)) = attachment
        {
            ctx.ask(
                "library",
                "publish_catalog",
                json!({"generation":generation,"source":source,"name":name,"preview":page.songs}),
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
            file.persist(path).map_err(|_| failed())?;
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
        if self.source != source {
            self.positions.clear();
            self.source = source;
        }
        self.page(
            &ctx.data_dir().join(format!("catalog-{}.json", self.source)),
            params,
        )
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
            let page: CatalogPage = serde_json::from_slice(&bytes).map_err(|_| failed())?;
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
