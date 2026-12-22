use super::*;
use std::{
    collections::HashSet,
    fs::File,
    io::{BufReader, Write},
};

const MAX_BYTES: u64 = 128 * 1024 * 1024;
// Resolve the local pin through Core even when the paired host is offline.
async fn source(ctx: &Ctx) -> Result<String, ApiError> {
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

pub(super) async fn sync(ctx: &Ctx) -> Result<Value, ApiError> {
    let source = source(ctx).await?;
    let dir = ctx.data_dir();
    std::fs::create_dir_all(&dir).map_err(|_| failed())?;
    let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| failed())?;
    let mut summary: Option<CatalogSummary> = None;
    let mut ids = HashSet::new();
    loop {
        let offset = ids.len();
        let request = json!({"source":source,"since":0,"catalog_offset":offset,"catalog_revision":summary.as_ref().map(|s|&s.revision)});
        let page: CatalogPage = match ctx.ask("server", "fetch_catalog", request).await {
            Outcome::Ok(v) => serde_json::from_value(v).map_err(|_| failed())?,
            Outcome::Error(e) => return Err(e),
        };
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
        // Keep each page independently readable. Only publish a complete generation.
        let bytes = serde_json::to_vec(&page).map_err(|_| failed())?;
        file.write_all(&bytes).map_err(|_| failed())?;
        file.write_all(b"\n").map_err(|_| failed())?;
        if file.as_file().metadata().map_err(|_| failed())?.len() > MAX_BYTES {
            return Err(failed());
        }
        if page.next_offset.is_none() {
            file.as_file().sync_all().map_err(|_| failed())?;
            file.persist(dir.join(format!("catalog-{source}.json")))
                .map_err(|_| failed())?;
            let result = json!(info);
            ctx.announce("library.catalog", result.clone());
            return Ok(result);
        }
    }
}

pub(super) async fn read(ctx: &Ctx, params: ShareCatalog) -> Result<Value, ApiError> {
    let source = source(ctx).await?;
    let file = File::open(ctx.data_dir().join(format!("catalog-{source}.json"))).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            missing()
        } else {
            failed()
        }
    })?;
    let mut offset = 0;
    for entry in
        serde_json::Deserializer::from_reader(BufReader::new(file)).into_iter::<CatalogPage>()
    {
        let page = entry.map_err(|_| failed())?;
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
        if offset == params.offset {
            return Ok(json!(page));
        }
        offset += page.songs.len();
        if offset > params.offset {
            break;
        }
    }
    Err(bad())
}
