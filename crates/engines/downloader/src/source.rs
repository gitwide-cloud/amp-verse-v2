use super::*;
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};
pub(super) const MAX_PACKAGE: u64 = 50 * 1024 * 1024;
const MAX_FILES: usize = 200;
const MAX_ENTRIES: usize = 1024;
const INVALID: &str = "Choose a valid single-disk source ZIP or folder.";
const LARGE: &str = "Use at most 50 MiB, 200 files and 1,024 total entries.";
const UNSAFE: &str = "Remove unsafe paths, links, duplicate names or special files.";
const MANIFEST: &str = "Check provider.json and the program or script it names.";
const RECEIPT: &str = ".ampverse-import.json";
const WRITE: &str = "Could not save the source in this profile.";
type Check<T> = Result<T, &'static str>;
pub(super) fn error(message: &'static str) -> ApiError {
    ApiError::new(
        if message == WRITE {
            ErrorCode::Failed
        } else {
            ErrorCode::BadParams
        },
        message,
    )
}

#[derive(Deserialize, TS)]
pub struct SourcePath {
    pub path: String,
}
#[derive(Serialize, TS)]
pub struct SourceReview {
    pub name: String,
    pub description: String,
    pub hosts: Vec<String>,
    pub runtime: String,
    pub files: usize,
    pub size: usize,
}
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RemoveSource {
    pub name: String,
}
pub(super) struct Snapshot {
    pub path: String,
    pub review: SourceReview,
    files: BTreeMap<String, Vec<u8>>,
    entry: String,
}

fn safe(path: &str) -> bool {
    path.len() <= 240
        && path.split('/').count() <= 16
        && path.split('/').all(|s| {
            let stem = s
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            !s.is_empty()
                && !s.ends_with([' ', '.'])
                && s.bytes()
                    .all(|b| (32..127).contains(&b) && !br#"<>:"\|?*~"#.contains(&b))
                && !matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                && !((stem.starts_with("LPT") || stem.starts_with("COM"))
                    && stem.len() == 4
                    && stem.as_bytes()[3].is_ascii_digit())
        })
}
#[derive(Default)]
struct Files {
    seen: HashSet<String>,
    size: u64,
    items: BTreeMap<String, Vec<u8>>,
}
impl Files {
    fn check(&mut self, name: &str) -> Check<()> {
        if !safe(name) || !self.seen.insert(name.to_ascii_lowercase()) {
            return Err(UNSAFE);
        }
        if self.seen.len() > MAX_ENTRIES {
            return Err(LARGE);
        }
        Ok(())
    }
    fn read(&mut self, name: &str, input: impl Read, len: u64) -> Check<()> {
        if self.items.len() >= MAX_FILES {
            return Err(LARGE);
        }
        self.size = self
            .size
            .checked_add(len)
            .filter(|n| *n <= MAX_PACKAGE)
            .ok_or(LARGE)?;
        if matches!(
            name.rsplit('/').next(),
            Some("provider.json" | "mobile.json")
        ) && len > 65536
        {
            return Err(MANIFEST);
        }
        let mut data = Vec::with_capacity(len as usize);
        input
            .take(len + 1)
            .read_to_end(&mut data)
            .map_err(|_| INVALID)?;
        if data.len() as u64 != len {
            return Err(INVALID);
        }
        self.items.insert(name.into(), data);
        Ok(())
    }
    fn folder(&mut self, root: &Path, prefix: &str) -> Check<()> {
        for f in fs::read_dir(root).map_err(|_| INVALID)? {
            let f = f.map_err(|_| INVALID)?;
            let name = format!("{}{}", prefix, f.file_name().to_str().ok_or(UNSAFE)?);
            self.check(&name)?;
            let meta = metadata(&f.path())?;
            if meta.is_dir() {
                self.folder(&f.path(), &format!("{name}/"))?;
            } else {
                self.read(
                    &name,
                    File::open(f.path()).map_err(|_| INVALID)?,
                    meta.len(),
                )?;
            }
        }
        Ok(())
    }
    fn archive(&mut self, path: &Path) -> Check<()> {
        let mut reader = BufReader::new(File::open(path).map_err(|_| INVALID)?);
        let n = count(&mut reader)?;
        let mut archive = zip::ZipArchive::new(reader).map_err(|_| INVALID)?;
        if archive.len() != n || archive.has_overlapping_files().map_err(|_| INVALID)? {
            return Err(UNSAFE);
        }
        for i in 0..n {
            let file = archive.by_index(i).map_err(|_| INVALID)?;
            let full = file.name().map_err(|_| INVALID)?.to_string();
            let name = full.strip_suffix('/').unwrap_or(&full);
            self.check(name)?;
            let kind = file.unix_mode().unwrap_or(0) & 0o170000;
            if file.name_raw() != full.as_bytes()
                || file.is_symlink()
                || (kind != 0 && kind != if file.is_dir() { 0o040000 } else { 0o100000 })
            {
                return Err(UNSAFE);
            }
            let len = file.size();
            if file.is_dir() {
                if len != 0 {
                    return Err(INVALID);
                }
            } else {
                self.read(name, file, len)?
            }
        }
        Ok(())
    }
}
fn metadata(path: &Path) -> Check<fs::Metadata> {
    let m = fs::symlink_metadata(path).map_err(|_| INVALID)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(UNSAFE);
        }
    }
    if !m.is_file() && !m.is_dir() {
        return Err(UNSAFE);
    }
    Ok(m)
}
// ZIP's name index collapses exact duplicates. Check the original count before opening entries.
pub(super) fn count<R: Read + Seek>(r: &mut R) -> Check<usize> {
    let size = r.seek(SeekFrom::End(0)).map_err(|_| INVALID)?;
    if size > MAX_PACKAGE {
        return Err(LARGE);
    }
    let mut tail = vec![0; size.min(65535 + 22) as usize];
    r.seek(SeekFrom::End(-(tail.len() as i64)))
        .map_err(|_| INVALID)?;
    r.read_exact(&mut tail).map_err(|_| INVALID)?;
    let i = tail
        .windows(22)
        .rposition(|w| w.starts_with(b"PK\x05\x06"))
        .ok_or(INVALID)?;
    let end = &tail[i..];
    let word = |i| u16::from_le_bytes([end[i], end[i + 1]]) as usize;
    if word(20) + 22 != end.len() || word(4) != 0 || word(6) != 0 || word(8) != word(10) {
        return Err(INVALID);
    }
    if word(10) > MAX_ENTRIES {
        return Err(LARGE);
    }
    Ok(word(10))
}

pub(super) fn inspect(path: String) -> Check<Snapshot> {
    let input = Path::new(&path);
    if !input.is_absolute()
        || input
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return Err(INVALID);
    }
    let mut files = Files::default();
    if metadata(input)?.is_dir() {
        files.folder(input, "")?
    } else if input
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("zip"))
    {
        files.archive(input)?
    } else {
        return Err(INVALID);
    }
    let mut roots = files.items.keys().filter_map(|name| {
        name.strip_suffix("provider.json")
            .filter(|p| p.is_empty() || p.ends_with('/'))
    });
    let root = roots
        .next()
        .ok_or("This folder has no provider.json.")?
        .to_owned();
    if roots.next().is_some() || root.matches('/').count() > 1 {
        return Err(MANIFEST);
    }
    let items = files
        .items
        .into_iter()
        .map(|(name, data)| Ok((name.strip_prefix(&root).ok_or(MANIFEST)?.to_string(), data)))
        .collect::<Check<BTreeMap<_, _>>>()?;
    if items.keys().any(|k| k.eq_ignore_ascii_case(RECEIPT)) {
        return Err(UNSAFE);
    }
    let m: provider::Manifest =
        serde_json::from_slice(&items["provider.json"]).map_err(|_| MANIFEST)?;
    if m.name.is_empty() || m.name.chars().count() > 40 {
        return Err("Use a source name between 1 and 40 characters.");
    }
    if !m.valid()
        || !safe(&m.name)
        || m.hosts
            .iter()
            .any(|h| h.is_empty() || h.chars().any(|c| c.is_whitespace() || c.is_control()))
    {
        return Err(MANIFEST);
    }
    if m.amp_runtime.as_deref() == Some("direct") {
        if items.len() != 1 || !provider::direct::valid(&items["provider.json"], &m) {
            return Err(
                "A direct source must contain only provider.json with exact HTTPS hosts and no program.",
            );
        }
        return Ok(Snapshot {
            path,
            review: SourceReview {
                name: m.name,
                description: m.description,
                hosts: m.hosts,
                runtime: "direct".into(),
                files: 1,
                size: files.size as usize,
            },
            files: items,
            entry: String::new(),
        });
    }
    if let Some(bytes) = items.get("mobile.json") {
        let mobile = portable(bytes)?;
        if mobile.name != m.name {
            return Err("Use the same source name in mobile.json and provider.json.");
        }
    }
    let python = m.amp_runtime.is_some();
    let run = m.run.get(usize::from(python)).ok_or(MANIFEST)?;
    let mut entry = run.strip_prefix("./").unwrap_or(run).to_string();
    if !safe(&entry) || entry.starts_with('-') {
        return Err(MANIFEST);
    }
    if cfg!(windows) && !python && Path::new(&entry).extension().is_none() {
        entry.push_str(".exe")
    }
    if !items.contains_key(&entry)
        || (python && !entry.ends_with(".py"))
        || (!python && cfg!(windows) && !entry.to_ascii_lowercase().ends_with(".exe"))
    {
        return Err(MANIFEST);
    }
    let review = SourceReview {
        name: m.name,
        description: m.description,
        hosts: m.hosts,
        runtime: if python { "python" } else { "program" }.into(),
        files: items.len(),
        size: files.size as usize,
    };
    Ok(Snapshot {
        path,
        review,
        files: items,
        entry,
    })
}

impl Snapshot {
    pub(super) fn available(&self, dir: &Path) -> Check<()> {
        let target = dir.join(&self.review.name);
        if !dir.try_exists().map_err(|_| WRITE)? {
            return Ok(());
        }
        if !metadata(dir)?.is_dir() {
            return Err(UNSAFE);
        }
        if target.try_exists().map_err(|_| WRITE)?
            || provider::Registry::load(dir)
                .map_err(|_| WRITE)?
                .all()
                .iter()
                .any(|p| p.name().eq_ignore_ascii_case(&self.review.name))
        {
            return Err("A source with this name is already installed.");
        }
        Ok(())
    }
    fn stage(&self, dir: &Path) -> Check<tempfile::TempDir> {
        let current = inspect(self.path.clone())?;
        if current.files != self.files {
            return Err("This source changed after inspection. Check it again.");
        }
        drop(current);
        fs::create_dir_all(dir).map_err(|_| WRITE)?;
        self.available(dir)?;
        let staged = tempfile::tempdir_in(dir.parent().ok_or(WRITE)?).map_err(|_| WRITE)?;
        for (name, data) in &self.files {
            let file = staged.path().join(name);
            fs::create_dir_all(file.parent().ok_or(WRITE)?).map_err(|_| WRITE)?;
            let mut output = File::create_new(file).map_err(|_| WRITE)?;
            output.write_all(data).map_err(|_| WRITE)?;
            if name == &self.entry && self.review.runtime == "program" {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    output
                        .set_permissions(fs::Permissions::from_mode(0o700))
                        .map_err(|_| WRITE)?;
                }
            }
        }
        Ok(staged)
    }

    // Called only by the explicit LocalUi approval, never inspection or enumeration.
    pub(super) async fn install(self, dir: PathBuf) -> Check<Value> {
        let (staged, snapshot, dir) = tokio::task::spawn_blocking(move || {
            let staged = self.stage(&dir)?;
            Ok::<_, &'static str>((staged, self, dir))
        })
        .await
        .map_err(|_| WRITE)??;
        let provider = provider::Provider {
            dir: staged.path().canonicalize().map_err(|_| WRITE)?,
            manifest: serde_json::from_slice(&snapshot.files["provider.json"])
                .map_err(|_| MANIFEST)?,
        };
        // Bound the single ping separately from ordinary provider jobs. Never expose
        // provider stderr, filesystem errors or arbitrary output to the UI.
        tokio::time::timeout(
            std::time::Duration::from_secs(8),
            provider::process::ping(&provider),
        )
        .await
        .map_err(|_| "The source took too long to answer ping.")?
        .map_err(|e| match e {
            provider::Error::Msg(_) if snapshot.review.runtime == "python" => {
                "The Python runtime is unavailable. Install a compatible Downloader package."
            }
            provider::Error::Provider { message, .. }
                if message == "Provider declined the request." =>
            {
                "The source declined ping."
            }
            _ => "The source failed its ping check. Check the program and runtime.",
        })?;
        tokio::task::spawn_blocking(move || {
            // Programs may write in their working directory. Publish exactly the reviewed package.
            let mut checked = Files::default();
            if !metadata(staged.path())?.is_dir() {
                return Err(UNSAFE);
            }
            checked.folder(staged.path(), "")?;
            if checked.items != snapshot.files {
                return Err("The source changed during ping. Nothing was installed.");
            }
            snapshot.available(&dir)?;
            let target = dir.join(&snapshot.review.name);
            let mut marker = File::create_new(staged.path().join(RECEIPT)).map_err(|_| WRITE)?;
            serde_json::to_writer(&mut marker, &snapshot.files.keys().collect::<Vec<_>>())
                .map_err(|_| WRITE)?;
            drop(marker);
            fs::rename(staged.path(), target).map_err(|_| WRITE)?;
            Ok(json!(snapshot.review))
        })
        .await
        .map_err(|_| WRITE)?
    }
}

fn portable(bytes: &[u8]) -> Check<provider::Manifest> {
    const ERR: &str =
        "Use a direct or extractor mobile source with exact HTTPS hosts and no program.";
    if bytes.len() > 65536 {
        return Err(ERR);
    }
    let mut m: provider::Manifest = serde_json::from_slice(bytes).map_err(|_| ERR)?;
    if !matches!(m.amp_runtime.as_deref(), Some("direct" | "extractor"))
        || !m.valid_fields()
        || m.name.len() > 40
        || !safe(&m.name)
        || !provider::direct::valid(bytes, &m)
    {
        return Err(ERR);
    }
    m.run.clear();
    Ok(m)
}

pub(super) fn validate_mobile(sources: &Value) -> Result<Vec<provider::Manifest>, ApiError> {
    let rows = sources.as_array().ok_or_else(bad)?;
    if rows.len() > 128 || serde_json::to_vec(sources).map_err(|_| bad())?.len() > 128 * 1024 {
        return Err(error("The source catalog exceeds 128 entries or 128 KiB."));
    }
    let mut names = HashSet::new();
    rows.iter()
        .map(|row| {
            let m = portable(&serde_json::to_vec(row).map_err(|_| bad())?).map_err(error)?;
            if !names.insert(m.name.to_ascii_lowercase()) {
                return Err(error("Duplicate mobile source name."));
            }
            Ok(m)
        })
        .collect()
}

// Legacy yt-dlp wrappers can supply routing rules without redistributing their Python code.
fn legacy_extractor(p: &provider::Provider) -> Option<Value> {
    let m = &p.manifest;
    if m.amp_runtime.as_deref() != Some("python") || p.dir.as_os_str().is_empty() {
        return None;
    }
    let name = m.run.get(1)?;
    if !name.ends_with(".py") || name.contains(['/', '\\', ':']) {
        return None;
    }
    let script = p.dir.join(name);
    if !metadata(&script).ok()?.is_file() {
        return None;
    }
    let mut source = String::new();
    File::open(script)
        .ok()?
        .take(262144)
        .read_to_string(&mut source)
        .ok()?;
    if !source.contains("yt_dlp") && !source.contains("yt-dlp") {
        return None;
    }
    let mut hosts = std::collections::BTreeSet::new();
    for h in &m.hosts {
        if let Some(domain) = h.strip_prefix("*.") {
            for sub in ["www", "m", "music"] {
                hosts.insert(format!("{sub}.{domain}"));
            }
        } else if !h.contains('*') {
            hosts.insert(h.clone());
        }
    }
    let row = json!({"name":m.name,"hosts":hosts,"path_prefixes":m.path_prefixes,"amp_runtime":"extractor"});
    portable(&serde_json::to_vec(&row).ok()?).ok()?;
    Some(row)
}
pub(super) fn export(registry: &provider::Registry) -> Result<Value, ApiError> {
    let mut rows = Vec::new();
    for p in registry.all() {
        let path = p.dir.join(if p.direct() {
            "provider.json"
        } else {
            "mobile.json"
        });
        if !path.try_exists().map_err(|_| failed())? {
            if let Some(row) = legacy_extractor(p) {
                rows.push(row);
            }
            continue;
        }
        if !metadata(&path).map_err(error)?.is_file() {
            return Err(error(UNSAFE));
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|f| f.take(65537).read_to_end(&mut bytes))
            .map_err(|_| failed())?;
        let m = portable(&bytes).map_err(error)?;
        if m.name != p.name() {
            return Err(error(MANIFEST));
        }
        // Only link matching fields cross devices. Never copy launch commands or descriptions.
        rows.push(json!({"name":m.name,"hosts":m.hosts,"path_prefixes":m.path_prefixes,"amp_runtime":m.amp_runtime}));
    }
    let snapshot = json!({"sources":rows});
    validate_mobile(&snapshot["sources"])?;
    Ok(snapshot)
}

pub(super) fn apply(ctx: &Ctx, p: Value) -> Result<Value, ApiError> {
    let count = validate_mobile(&p["sources"])?.len();
    let mut settings = ctx.settings().get();
    if settings["synced_sources"] != p["sources"] || settings["source_scope"] != p["scope"] {
        if !p["scope"].is_null() && p["scope"].as_str().is_none_or(|v| v.len() > 256) {
            return Err(bad());
        }
        settings["synced_sources"] = p["sources"].clone();
        settings["source_scope"] = p["scope"].clone();
        ctx.settings().set(settings)?;
        ctx.announce(
            "downloader.providers",
            json!({"action":"synced","count":count}),
        );
    }
    Ok(json!({"count":count}))
}

// Remove only a managed copy. Never follow links, recurse through unknown files,
// or remove a manually configured provider with the same display name.
pub(super) fn remove(dir: &Path, name: &str) -> Check<()> {
    if !safe(name)
        || name.contains('/')
        || name.len() > 40
        || name.trim() != name
        || !metadata(dir)?.is_dir()
    {
        return Err(UNSAFE);
    }
    let root = dir.join(name);
    let marker = root.join(RECEIPT);
    if !metadata(&root)?.is_dir() || !marker.exists() {
        return Err("This source was not imported by Downloader.");
    }
    let meta = metadata(&marker)?;
    if !meta.is_file() || meta.len() > 65536 {
        return Err(UNSAFE);
    }
    let names: Vec<String> =
        serde_json::from_reader(File::open(&marker).map_err(|_| WRITE)?.take(65536))
            .map_err(|_| UNSAFE)?;
    if names.is_empty() || names.len() > MAX_FILES || !names.iter().any(|n| n == "provider.json") {
        return Err(UNSAFE);
    }
    let mut expected = HashSet::from([RECEIPT.to_string()]);
    for n in names {
        if !safe(&n) || !expected.insert(n.clone()) {
            return Err(UNSAFE);
        }
        let mut path = n.as_str();
        while let Some((parent, _)) = path.rsplit_once('/') {
            expected.insert(parent.into());
            path = parent;
        }
    }
    fn check(folder: &Path, prefix: &str, expected: &mut HashSet<String>) -> Check<()> {
        for item in fs::read_dir(folder).map_err(|_| WRITE)? {
            let item = item.map_err(|_| WRITE)?;
            let key = format!("{}{}", prefix, item.file_name().to_str().ok_or(UNSAFE)?);
            if !expected.remove(&key) {
                return Err(
                    "This copy contains extra files. Move them before removing the source.",
                );
            }
            if metadata(&item.path())?.is_dir() {
                check(&item.path(), &format!("{key}/"), expected)?
            }
        }
        Ok(())
    }
    check(&root, "", &mut expected)?;
    let trash = tempfile::tempdir_in(dir.parent().ok_or(WRITE)?).map_err(|_| WRITE)?;
    fs::rename(root, trash.path().join("source")).map_err(|_| WRITE)?;
    trash.close().map_err(|_| WRITE)
}
