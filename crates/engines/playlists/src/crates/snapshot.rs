//! A generated crate freezes song IDs, never the right to share them. Keep
//! each playlist segment's dependencies so a later privacy change can hide it.
use super::*;

#[derive(serde::Deserialize, Serialize)]
pub(super) struct Snapshot {
    pub generated_at: i64,
    segments: Vec<Segment>,
}
#[derive(serde::Deserialize, Serialize)]
struct Segment {
    lists: Vec<String>,
    songs: Vec<String>,
}

// Library stores canonical Windows paths but the folder picker returns
// normal drive and UNC paths. Compare the same spelling without any IO.
#[cfg(windows)]
fn within(path: &Path, root: &Path) -> bool {
    fn key(p: &Path) -> PathBuf {
        let raw = p.to_string_lossy().replace('/', r"\").to_lowercase();
        if let Some(unc) = raw.strip_prefix(r"\\?\unc\") {
            PathBuf::from(format!(r"\\{unc}"))
        } else {
            PathBuf::from(raw.strip_prefix(r"\\?\").unwrap_or(&raw))
        }
    }
    key(path).starts_with(key(root))
}
#[cfg(not(windows))]
fn within(path: &Path, root: &Path) -> bool {
    path.starts_with(root)
}

pub(super) fn usable(path: &Path, roots: &[Folder]) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
        && roots
            .iter()
            .any(|r| !r.paired_only && within(path, &r.music))
}

pub(super) fn folder_input(p: &Value, roots: &[Folder]) -> Result<PathBuf> {
    let path: PathBuf = parse(p["folder"].clone())?;
    if !usable(&path, roots) || path.to_string_lossy().len() > 4096 {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "Choose an indexed music folder or one of its subfolders.",
        ));
    }
    Ok(path)
}

// Read only the local catalog. No directory walks, network filesystem reads
// or caller-supplied paths passed to the file system.
pub(super) async fn folders(ctx: &Ctx, roots: &[Folder], paths: &[PathBuf]) -> Result<Vec<String>> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    if paths.iter().any(|p| !usable(p, roots)) {
        return Err(missing());
    }
    let mut offset = 0usize;
    let mut total = None;
    let mut songs = vec![];
    loop {
        let page = ask(
            ctx,
            "library",
            "songs",
            json!({"offset":offset,"limit":1000,"skip":false}),
        )
        .await?;
        let rows = page["songs"].as_array().ok_or_else(failed)?;
        let count: usize = parse(page["total"].clone())?;
        if total.replace(count).is_some_and(|n| n != count)
            || rows.len() > 1000
            || rows.len() + offset > count
            || (rows.is_empty() && offset < count)
        {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "The library changed. Try updating the crate again.",
            ));
        }
        for row in rows {
            let Some(path) = row["path"].as_str().map(Path::new) else {
                continue;
            };
            if paths.iter().any(|dir| within(path, dir)) {
                songs.push(parse(row["id"].clone())?);
            }
        }
        offset += rows.len();
        if offset == count {
            return Ok(songs);
        }
    }
}

pub(super) async fn playlist(
    ctx: &Ctx,
    roots: &[Folder],
    id: &str,
    audience: Option<bool>,
) -> Result<Value> {
    if id.starts_with("crate:") {
        let c = load(ctx)?.remove(id).ok_or_else(missing)?;
        if c.summary.kind != "playlist"
            || c.info
                .entries
                .iter()
                .any(|e| !matches!(e, Entry::Song { .. }))
        {
            return Err(bad());
        }
        let mut c = c;
        let ids = Box::pin(expand(ctx, roots, &mut c, audience)).await?;
        return Ok(json!({"song_ids":ids}));
    }
    indexed(
        ctx,
        roots.to_vec(),
        "get".into(),
        json!({"id":id}),
        audience,
    )
    .await
}

impl Snapshot {
    pub(super) async fn generate(ctx: &Ctx, roots: &[Folder], c: &Crate) -> Result<Self> {
        let mut segments: Vec<Segment> = vec![];
        let mut count = 0usize;
        for entry in &c.info.entries {
            match entry {
                Entry::Song { id } => {
                    if !segments.last().is_some_and(|s| s.lists.is_empty()) {
                        segments.push(Segment {
                            lists: vec![],
                            songs: vec![],
                        });
                    }
                    segments
                        .last_mut()
                        .ok_or_else(failed)?
                        .songs
                        .push(id.clone());
                    count += 1;
                }
                Entry::Playlist { id } => {
                    let mut page = playlist(ctx, roots, id, None).await?;
                    let songs: Vec<String> = parse(page["song_ids"].take())?;
                    count += songs.len();
                    let mut lists = vec![id.clone()];
                    for source in page["station"]["sources"].as_array().into_iter().flatten() {
                        if matches!(source["type"].as_str(), Some("Playlist" | "Crate")) {
                            let key = source["id"].as_str().ok_or_else(bad)?;
                            lists.push(key.to_owned());
                            if source["type"] == "Crate" {
                                let nested = load(ctx)?.remove(key).ok_or_else(missing)?;
                                if let Some(snapshot) = nested.snapshot {
                                    lists.extend(
                                        snapshot.segments.into_iter().flat_map(|s| s.lists),
                                    );
                                } else {
                                    lists.extend(nested.info.entries.into_iter().filter_map(|e| {
                                        match e {
                                            Entry::Playlist { id } => Some(id),
                                            _ => None,
                                        }
                                    }));
                                }
                            }
                        }
                    }
                    lists.sort();
                    lists.dedup();
                    segments.push(Segment { lists, songs });
                }
            }
            if count > 100_000 {
                return Err(bad());
            }
        }
        if !c.folders.is_empty() {
            let songs = folders(ctx, roots, &c.folders).await?;
            if count + songs.len() > 100_000 {
                return Err(bad());
            }
            segments.push(Segment {
                lists: vec![],
                songs,
            });
        }
        Ok(Self {
            generated_at: now(),
            segments,
        })
    }

    pub(super) async fn ids(&self, ctx: &Ctx, audience: Option<bool>) -> Result<Vec<String>> {
        let allowed = if let Some(public) = audience {
            let refs = self
                .segments
                .iter()
                .flat_map(|s| s.lists.iter().map(String::as_str))
                .collect::<HashSet<_>>();
            Some(
                project(ctx, public, &refs.into_iter().collect::<Vec<_>>(), &[])
                    .await?
                    .lists
                    .into_iter()
                    .collect::<HashSet<_>>(),
            )
        } else {
            None
        };
        let mut seen = HashSet::new();
        Ok(self
            .segments
            .iter()
            .filter(|s| {
                allowed
                    .as_ref()
                    .is_none_or(|a| s.lists.iter().all(|k| a.contains(k)))
            })
            .flat_map(|s| &s.songs)
            .filter(|id| seen.insert(*id))
            .cloned()
            .collect())
    }
}
