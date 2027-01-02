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
    #[ts(optional)]
    pub conflict: Option<String>,
    #[ts(optional)]
    pub name: Option<String>,
}
#[derive(Serialize, TS)]
pub struct SourceReview {
    pub name: String,
    pub description: String,
    pub hosts: Vec<String>,
    pub runtime: String,
    pub mobile: String,
    pub files: usize,
    pub size: usize,
    pub conflict: bool,
    pub can_replace: bool,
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
                mobile: DIRECT.into(),
                files: 1,
                size: files.size as usize,
                conflict: false,
                can_replace: false,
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
        mobile: String::new(),
        files: items.len(),
        size: files.size as usize,
        conflict: false,
        can_replace: false,
    };
    Ok(Snapshot {
        path,
        review,
        files: items,
        entry,
    })
}

impl Snapshot {
    fn occupied(&self, dir: &Path) -> Check<bool> {
        let target = dir.join(&self.review.name);
        if !dir.try_exists().map_err(|_| WRITE)? {
            return Ok(false);
        }
        if !metadata(dir)?.is_dir() {
            return Err(UNSAFE);
        }
        Ok(target.try_exists().map_err(|_| WRITE)?
            || provider::Registry::load(dir)
                .map_err(|_| WRITE)?
                .all()
                .iter()
                .any(|p| p.name().eq_ignore_ascii_case(&self.review.name)))
    }
    pub(super) fn inspect_conflict(&mut self, dir: &Path, trusted: Option<&Path>) -> Check<()> {
        let external = match trusted.filter(|p| *p != dir) {
            Some(p) => self.occupied(p)?,
            None => false,
        };
        self.review.conflict = external || self.occupied(dir)?;
        self.review.can_replace =
            self.review.conflict && !external && managed_root(dir, &self.review.name).is_ok();
        Ok(())
    }

    fn check_target(&self, dir: &Path, trusted: Option<&Path>, replace: bool) -> Check<()> {
        if let Some(p) = trusted.filter(|p| *p != dir)
            && self.occupied(p)?
        {
            return Err("This source is managed outside Downloader. Choose a new name.");
        }
        if replace {
            managed_root(dir, &self.review.name)?;
        } else if self.occupied(dir)? {
            return Err("A source with this name is already installed. Choose a new name.");
        }
        Ok(())
    }

    fn rename(&mut self, name: String) -> Check<()> {
        if name.is_empty()
            || name.len() > 40
            || name.trim() != name
            || !safe(&name)
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b' '))
        {
            return Err(
                "Use 1–40 letters, numbers, spaces, hyphens or underscores for the source name.",
            );
        }
        for filename in ["provider.json", "mobile.json"] {
            if let Some(data) = self.files.get_mut(filename) {
                let mut manifest: Value = serde_json::from_slice(data).map_err(|_| MANIFEST)?;
                manifest["name"] = json!(name);
                *data = serde_json::to_vec(&manifest).map_err(|_| MANIFEST)?;
            }
        }
        self.review.name = name;
        self.review.size = self.files.values().map(Vec::len).sum();
        Ok(())
    }

    fn stage(
        &mut self,
        dir: &Path,
        trusted: Option<&Path>,
        replace: bool,
        rename: Option<String>,
    ) -> Check<tempfile::TempDir> {
        let current = inspect(self.path.clone())?;
        if current.files != self.files {
            return Err("This source changed after inspection. Check it again.");
        }
        drop(current);
        fs::create_dir_all(dir).map_err(|_| WRITE)?;
        let renamed = rename.is_some();
        if let Some(name) = rename {
            self.rename(name)?;
        }
        self.check_target(dir, trusted, replace)?;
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
        if renamed {
            inspect(staged.path().to_str().ok_or(WRITE)?.to_owned())?;
        }
        Ok(staged)
    }

    // Called only by the explicit LocalUi approval, never inspection or enumeration.
    pub(super) async fn install(
        mut self,
        dir: PathBuf,
        trusted: Option<PathBuf>,
        request: SourcePath,
    ) -> Check<Value> {
        let replace = match (
            self.review.conflict,
            request.conflict.as_deref(),
            request.name.as_ref(),
        ) {
            (false, None, None) | (true, Some("rename"), Some(_)) => false,
            (true, Some("replace"), None) if self.review.can_replace => true,
            _ => return Err("Check this source again and choose Replace or Rename."),
        };
        let (staged, snapshot, dir, trusted) = tokio::task::spawn_blocking(move || {
            let staged = self.stage(&dir, trusted.as_deref(), replace, request.name)?;
            Ok::<_, &'static str>((staged, self, dir, trusted))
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
            snapshot.check_target(&dir, trusted.as_deref(), replace)?;
            let target = dir.join(&snapshot.review.name);
            let mut marker = File::create_new(staged.path().join(RECEIPT)).map_err(|_| WRITE)?;
            serde_json::to_writer(&mut marker, &snapshot.files.keys().collect::<Vec<_>>())
                .map_err(|_| WRITE)?;
            drop(marker);
            if replace {
                // Both moves stay on one volume. Keep the previous package recoverable
                // even if the platform refuses both publish and rollback.
                let rollback = tempfile::tempdir_in(dir.parent().ok_or(WRITE)?).map_err(|_| WRITE)?;
                let old = rollback.path().join("source");
                fs::rename(&target, &old).map_err(|_| WRITE)?;
                if fs::rename(staged.path(), &target).is_err() {
                    if fs::rename(old, target).is_err() {
                        let _ = rollback.keep();
                        return Err("Could not restore the previous source. Its backup remains in the Downloader profile.");
                    }
                    return Err(WRITE);
                }
            } else {
                fs::rename(staged.path(), target).map_err(|_| WRITE)?;
            }
            let mut review = snapshot.review;
            review.conflict = false;
            review.can_replace = false;
            Ok(json!(review))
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

const DIRECT: &str = "Direct HTTPS audio links";
const HOST_ONLY: &str = "Host only. This program has no supported mobile download operation.";
const INVALID_MOBILE: &str =
    "Host only. Check the mobile rule name, HTTPS hosts and path prefixes.";
const PYTHON: &str = "Host only. The isolated Python rule checker is unavailable.";
const SCRIPT_LIMIT: u64 = 256 * 1024;

#[derive(Default)]
pub(super) struct Mobile {
    // Cache the operation, never the host policy. A manifest edit takes effect immediately.
    operations: BTreeMap<[u8; 32], Check<&'static str>>,
}

async fn classify(bytes: &[u8]) -> Check<&'static str> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;

    #[cfg(not(test))]
    let python = provider::python_runtime().map_err(|_| PYTHON)?;
    #[cfg(test)]
    let python = std::env::var_os("AMPD_PYTHON")
        .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
    let mut command = tokio::process::Command::from(amp_process::command(python));
    command.env_clear();
    if let Some(system) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system);
    }
    let mut child = command
        .args(["-I", "-S", "-B", "-c", include_str!("mobile.py")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| PYTHON)?;
    let output = tokio::time::timeout(std::time::Duration::from_secs(2), async move {
        child
            .stdin
            .take()
            .ok_or(PYTHON)?
            .write_all(bytes)
            .await
            .map_err(|_| PYTHON)?;
        child.wait_with_output().await.map_err(|_| PYTHON)
    })
    .await
    .map_err(|_| PYTHON)??;
    match String::from_utf8_lossy(&output.stdout).trim() {
        "direct" if output.status.success() => Ok("direct"),
        "extractor" if output.status.success() => Ok("extractor"),
        _ => Err(HOST_ONLY),
    }
}

fn route(m: &provider::Manifest, runtime: &str) -> Check<Value> {
    let mut hosts = std::collections::BTreeSet::new();
    for h in &m.hosts {
        let h = h.to_ascii_lowercase();
        if let Some(domain) = h.strip_prefix("*.") {
            if runtime != "extractor" {
                return Err(INVALID_MOBILE);
            }
            for sub in ["www", "m", "music"] {
                hosts.insert(format!("{sub}.{domain}"));
            }
        } else {
            hosts.insert(h);
        }
    }
    let row =
        json!({"name":m.name,"hosts":hosts,"path_prefixes":m.path_prefixes,"amp_runtime":runtime});
    portable(&serde_json::to_vec(&row).map_err(|_| INVALID_MOBILE)?).map_err(|_| INVALID_MOBILE)?;
    Ok(row)
}

fn status(rule: &Check<Value>) -> &'static str {
    match rule {
        Ok(row) if row["amp_runtime"] == "direct" => DIRECT,
        Ok(_) => "Built-in mobile extractor",
        Err(reason) => reason,
    }
}

impl Mobile {
    async fn python(&mut self, m: &provider::Manifest, bytes: &[u8]) -> Check<Value> {
        use sha2::{Digest, Sha256};
        if cfg!(target_os = "android") || bytes.len() as u64 > SCRIPT_LIMIT || m.run.len() != 2 {
            return Err(HOST_ONLY);
        }
        let key = Sha256::digest(bytes).into();
        let op = if let Some(op) = self.operations.get(&key) {
            *op
        } else {
            let op = classify(bytes).await;
            if self.operations.len() >= 128 {
                self.operations.clear();
            }
            if op != Err(PYTHON) {
                self.operations.insert(key, op);
            }
            op
        };
        route(m, op?)
    }

    pub(super) async fn review(&mut self, snapshot: &mut Snapshot) -> Check<()> {
        if snapshot.review.runtime == "direct" {
            return Ok(());
        }
        let rule = if let Some(bytes) = snapshot.files.get("mobile.json") {
            serde_json::from_slice(bytes).map_err(|_| MANIFEST)
        } else if snapshot.review.runtime == "python" {
            let m =
                serde_json::from_slice(&snapshot.files["provider.json"]).map_err(|_| MANIFEST)?;
            self.python(&m, &snapshot.files[&snapshot.entry]).await
        } else {
            Err(HOST_ONLY)
        };
        snapshot.review.mobile = status(&rule).into();
        Ok(())
    }

    async fn rule(&mut self, p: &provider::Provider) -> Check<Value> {
        let m = &p.manifest;
        if p.dir.as_os_str().is_empty() {
            return Err(HOST_ONLY);
        }
        let path = p.dir.join(if p.direct() {
            "provider.json"
        } else {
            "mobile.json"
        });
        if path.try_exists().map_err(|_| INVALID_MOBILE)? {
            // Never infer a fallback when an explicit policy is present but invalid.
            if !metadata(&path)?.is_file() {
                return Err(INVALID_MOBILE);
            }
            let mut bytes = Vec::new();
            File::open(path)
                .and_then(|f| f.take(65537).read_to_end(&mut bytes))
                .map_err(|_| INVALID_MOBILE)?;
            let mobile = portable(&bytes).map_err(|_| INVALID_MOBILE)?;
            if mobile.name != p.name() {
                return Err(INVALID_MOBILE);
            }
            return Ok(
                json!({"name":mobile.name,"hosts":mobile.hosts,"path_prefixes":mobile.path_prefixes,"amp_runtime":mobile.amp_runtime}),
            );
        }
        if m.amp_runtime.as_deref() != Some("python") {
            return Err(HOST_ONLY);
        }
        let entry = m.run.get(1).ok_or(HOST_ONLY)?;
        let entry = entry.strip_prefix("./").unwrap_or(entry);
        if !entry.ends_with(".py") || !safe(entry) {
            return Err(HOST_ONLY);
        }
        let mut script = p.dir.clone();
        for part in entry.split('/') {
            script.push(part);
            metadata(&script)?;
        }
        if !script.is_file() {
            return Err(HOST_ONLY);
        }
        let mut bytes = Vec::new();
        File::open(script)
            .and_then(|f| f.take(SCRIPT_LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|_| HOST_ONLY)?;
        self.python(m, &bytes).await
    }

    pub(super) async fn description(&mut self, p: &provider::Provider) -> &'static str {
        status(&self.rule(p).await)
    }

    pub(super) async fn export(
        &mut self,
        registry: &provider::Registry,
    ) -> Result<Value, ApiError> {
        let mut rows = Vec::new();
        for p in registry.all() {
            if let Ok(rule) = self.rule(p).await {
                rows.push(rule);
            }
        }
        let snapshot = json!({"source_schema":1,"sources":rows});
        validate_mobile(&snapshot["sources"])?;
        Ok(snapshot)
    }
}

pub(super) fn apply(ctx: &Ctx, p: Value) -> Result<Value, ApiError> {
    if p.get("source_schema").is_some_and(|v| v != 1) {
        return Err(error("Update Downloader to read this source catalog."));
    }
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
pub(super) fn managed_root(dir: &Path, name: &str) -> Check<PathBuf> {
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
    Ok(root)
}
pub(super) fn remove(dir: &Path, name: &str) -> Check<()> {
    let root = managed_root(dir, name)?;
    let trash = tempfile::tempdir_in(dir.parent().ok_or(WRITE)?).map_err(|_| WRITE)?;
    fs::rename(root, trash.path().join("source")).map_err(|_| WRITE)?;
    trash.close().map_err(|_| WRITE)
}
