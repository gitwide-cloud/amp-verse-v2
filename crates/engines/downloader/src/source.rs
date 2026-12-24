//! Import never runs code during inspection. A fresh validated copy passes
//! ping outside the registry before it becomes visible to queue workers.
use super::*;
use provider::{Provider, Registry};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read},
    path::{Component, Path},
};
use tempfile::TempDir;
type Result<T> = std::result::Result<T, ApiError>;
const LIMIT: u64 = 50 * 1024 * 1024;
const UNSAFE: &str =
    "A source must contain only ordinary files and folders with safe relative names.";
const LARGE: &str = "A source can contain at most 200 files and 50 MB.";
const INVALID: &str = "Choose a readable source folder or ZIP file.";
#[derive(Deserialize, TS)]
pub struct SourcePath {
    pub path: String,
}
#[derive(Deserialize, TS)]
pub struct SourceName {
    pub name: String,
}
#[derive(Serialize, TS)]
pub struct SourceInfo {
    pub name: String,
    pub description: String,
    pub hosts: Vec<String>,
    pub runtime: String,
    pub files: usize,
    pub size: usize,
}

pub(super) fn methods(m: &str) -> bool {
    matches!(m, "inspect_source" | "add_source" | "remove_source")
}
pub(super) fn root(ctx: &Ctx) -> PathBuf {
    let data = ctx.data_dir();
    if let Some(engines) = data.parent()
        && engines.ends_with("engines")
        && let Some(profile) = engines.parent()
    {
        return profile.join("downloader/providers");
    }
    data.join("providers")
}
fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::BadParams, message.into())
}
fn safe_path(path: &Path) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path).map_err(|_| invalid(INVALID))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid(UNSAFE));
        }
    }
    if !meta.is_file() && !meta.is_dir() {
        return Err(invalid(UNSAFE));
    }
    Ok(meta)
}

#[derive(Default)]
struct Budget {
    files: usize,
    size: u64,
    names: HashSet<String>,
}
impl Budget {
    fn destination(&mut self, base: &Path, name: &str) -> Result<PathBuf> {
        if self.names.len() >= 400
            || name.len() > 1024
            || name.split('/').count() > 32
            || !relative(name)
            || !self.names.insert(name.to_lowercase())
        {
            return Err(invalid(UNSAFE));
        }
        Ok(base.join(name))
    }
    fn copy(&mut self, src: impl Read, size: u64, to: &Path) -> Result<()> {
        self.files += 1;
        if self.files > 200 || size > LIMIT - self.size {
            return Err(invalid(LARGE));
        }
        let mut file = fs::File::create_new(to).map_err(|_| invalid(UNSAFE))?;
        let written = io::copy(&mut src.take(size + 1), &mut file).map_err(|_| invalid(INVALID))?;
        if written != size {
            return Err(invalid(INVALID));
        }
        self.size += written;
        Ok(())
    }
    fn folder(&mut self, dir: &Path, base: &Path, prefix: &str) -> Result<()> {
        for child in fs::read_dir(dir).map_err(|_| invalid(INVALID))? {
            let child = child.map_err(|_| invalid(INVALID))?;
            let path = child.path();
            let name = format!(
                "{prefix}{}",
                child.file_name().to_str().ok_or_else(|| invalid(UNSAFE))?
            );
            let target = self.destination(base, &name)?;
            let meta = safe_path(&path)?;
            if meta.is_dir() {
                fs::create_dir(&target).map_err(|_| invalid(UNSAFE))?;
                self.folder(&path, base, &format!("{name}/"))?;
            } else {
                self.copy(
                    fs::File::open(path).map_err(|_| invalid(INVALID))?,
                    meta.len(),
                    &target,
                )?;
            }
        }
        Ok(())
    }
    fn zip(&mut self, path: &Path, base: &Path) -> Result<()> {
        let file = fs::File::open(path).map_err(|_| invalid(INVALID))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|_| invalid("This is not a readable ZIP file."))?;
        if archive.len() > 400 {
            return Err(invalid(LARGE));
        }
        for index in 0..archive.len() {
            let item = archive.by_index(index).map_err(|_| invalid(INVALID))?;
            let is_dir = item.is_dir();
            let kind = item.unix_mode().unwrap_or_default() & 0o170000;
            if item.is_symlink() || !(kind == 0 || kind == if is_dir { 0o040000 } else { 0o100000 })
            {
                return Err(invalid(UNSAFE));
            }
            let raw = item.name().map_err(|_| invalid(UNSAFE))?;
            let name = raw.strip_suffix('/').unwrap_or(&raw);
            let target = self.destination(base, name)?;
            let parent = if is_dir {
                target.as_path()
            } else {
                target.parent().ok_or_else(|| invalid(UNSAFE))?
            };
            fs::create_dir_all(parent).map_err(|_| invalid(UNSAFE))?;
            if !is_dir {
                let size = item.size();
                self.copy(item, size, &target)?;
            }
        }
        Ok(())
    }
}

struct Stage {
    _temp: TempDir,
    source: Provider,
    info: SourceInfo,
}
fn stage(path: &Path, working: &Path) -> Result<Stage> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(invalid(UNSAFE));
    }
    let meta = safe_path(path)?;
    for ancestor in path.ancestors().skip(1) {
        if ancestor.file_name().is_some() {
            safe_path(ancestor)?;
        }
    }
    fs::create_dir_all(working).map_err(|_| failed())?;
    let temp = tempfile::tempdir_in(working).map_err(|_| failed())?;
    let base = temp.path().join("package");
    fs::create_dir(&base).map_err(|_| failed())?;
    let mut budget = Budget::default();
    let mut dir = base.clone();
    if meta.is_dir() {
        if base
            .canonicalize()
            .map_err(|_| failed())?
            .starts_with(path.canonicalize().map_err(|_| invalid(INVALID))?)
        {
            return Err(invalid(UNSAFE));
        }
        budget.folder(path, &base, "")?;
    } else {
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            return Err(invalid(INVALID));
        }
        if meta.len() > LIMIT {
            return Err(invalid(LARGE));
        }
        budget.zip(path, &base)?;
        if !base.join("provider.json").is_file() {
            let mut roots = fs::read_dir(&base).map_err(|_| failed())?;
            if let Some(Ok(only)) = roots.next()
                && roots.next().is_none()
                && only.path().is_dir()
            {
                dir = only.path();
            }
        }
    }
    let config = dir.join("provider.json");
    if !config.is_file() {
        return Err(invalid("This folder has no provider.json."));
    }
    if config.metadata().map_err(|_| failed())?.len() > 65536 {
        return Err(invalid("provider.json exceeds 64 KiB."));
    }
    let manifest: provider::Manifest =
        serde_json::from_slice(&fs::read(config).map_err(|_| failed())?)
            .map_err(|_| invalid("Check the JSON fields in provider.json."))?;
    if !manifest.valid() || manifest.name.len() > 40 || manifest.name.trim() != manifest.name {
        return Err(invalid(
            "Use a 1-40 character source name, a host and a valid run command.",
        ));
    }
    let python = manifest.amp_runtime.is_some();
    let raw = manifest
        .run
        .get(usize::from(python))
        .ok_or_else(|| invalid("Specify the provider script in run."))?;
    let entry = raw.strip_prefix("./").unwrap_or(raw);
    if !relative(entry)
        || manifest
            .run
            .iter()
            .any(|arg| arg.split(['/', '\\']).any(|p| p == ".."))
    {
        return Err(invalid(UNSAFE));
    }
    let mut executable = dir.join(entry);
    if !python && cfg!(windows) && executable.extension().is_none() {
        executable.set_extension("exe");
    }
    if !executable.is_file() || (python && executable.extension().is_none_or(|e| e != "py")) {
        return Err(invalid(
            "The source's run entry must point to a file inside its folder.",
        ));
    }
    #[cfg(unix)]
    if !python {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(executable, fs::Permissions::from_mode(0o700)).map_err(|_| failed())?;
    }
    let info = SourceInfo {
        name: manifest.name.clone(),
        description: manifest.description.clone(),
        hosts: manifest.hosts.clone(),
        runtime: if python { "python" } else { "program" }.into(),
        files: budget.files,
        size: budget.size as usize,
    };
    Ok(Stage {
        _temp: temp,
        source: Provider {
            dir: dir.canonicalize().map_err(|_| failed())?,
            manifest,
        },
        info,
    })
}

fn destination(root: &Path, name: &str) -> PathBuf {
    root.join(format!(
        "source-{}",
        name.to_ascii_lowercase().replace(' ', ".")
    ))
}

pub(super) async fn manage(
    method: &str,
    params: Value,
    ctx: &Ctx,
    root: PathBuf,
    registry: &Registry,
    queue: &plugin_queue::Queue,
) -> Result<Value> {
    if method == "remove_source" {
        let name = parse::<SourceName>(params)?.name;
        let selected = registry
            .all()
            .iter()
            .find(|p| p.name() == name)
            .ok_or_else(|| invalid("This source isn't installed."))?;
        let dir = destination(&root, &name);
        if !dir.is_dir() || dir.canonicalize().map_err(|_| failed())? != selected.dir {
            return Err(invalid("Only imported sources can be removed here."));
        }
        safe_path(&root)?;
        safe_path(&dir)?;
        if queue.jobs().iter().any(|job| {
            matches!(
                job.phase.as_str(),
                "Queued" | "Downloading" | "Converting" | "Canceling"
            )
        }) {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Wait for downloads to finish before removing a source.",
            ));
        }
        fs::remove_dir_all(dir).map_err(|_| failed())?;
        ctx.announce("downloader.providers", json!({"name":name,"added":false}));
        return Ok(Value::Null);
    }
    let path = parse::<SourcePath>(params)?.path;
    let working = ctx.data_dir();
    let mut staged = tokio::task::spawn_blocking(move || stage(Path::new(&path), &working))
        .await
        .map_err(|_| failed())??;
    let name = &staged.info.name;
    let target = destination(&root, name);
    if target.exists()
        || registry
            .all()
            .iter()
            .any(|p| p.name().eq_ignore_ascii_case(name))
    {
        return Err(invalid(format!("A source called {name} is already added.")));
    }
    if method == "add_source" {
        if staged.info.runtime == "python" && provider::python_runtime().is_err() {
            return Err(ApiError::new(
                ErrorCode::NotInstalled,
                "The Python runtime for this source is missing.",
            ));
        }
        staged.source.manifest.timeout_secs =
            Some(staged.source.manifest.timeout_secs.unwrap_or(10).min(10));
        provider::process::ping(&staged.source).await.map_err(|_| {
            ApiError::new(
                ErrorCode::Failed,
                "The source failed its ping check. It was not installed.",
            )
        })?;
        fs::create_dir_all(&root).map_err(|_| failed())?;
        safe_path(&root)?;
        fs::rename(&staged.source.dir, target).map_err(|_| failed())?;
        ctx.announce("downloader.providers", json!({"name":name,"added":true}));
    }
    Ok(json!(staged.info))
}

// Same portable path policy as amp-addons::package::relative.
fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && path.split('/').all(|part| {
            if part.is_empty() || part.ends_with([' ', '.']) || part.chars().any(char::is_control) {
                return false;
            }
            let stem = part
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            !matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) && !["COM", "LPT"].iter().any(|prefix| {
                stem.strip_prefix(prefix).is_some_and(|n| {
                    matches!(
                        n,
                        "0" | "1"
                            | "2"
                            | "3"
                            | "4"
                            | "5"
                            | "6"
                            | "7"
                            | "8"
                            | "9"
                            | "\u{b9}"
                            | "\u{b2}"
                            | "\u{b3}"
                    )
                })
            })
        })
}
