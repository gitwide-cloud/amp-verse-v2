use crate::provider::{self, Error, Registry, Result};
use crate::transcode;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Copy, Clone, Debug)]
pub enum Format {
    Keep,
    Mp3,
    M4a,
    Opus,
    Flac,
}
pub struct Options {
    pub track: std::sync::OnceLock<(String, Option<String>)>,
    pub input_container: std::sync::OnceLock<String>,
    pub audio_stream: crate::AudioStream,
    pub completed: Option<std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>>,
    pub errors: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
    pub quiet: bool,
    pub converter: PathBuf,
    pub out: PathBuf,
    pub format: Format,
    pub bitrate: String,
    pub json: bool,
    pub force: bool,
    pub dry_run: bool,
}
fn sanitize(name: &str) -> String {
    let value: String = name
        .chars()
        .take(100)
        .map(|c| {
            if c.is_control() || "/\\<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let value = value.trim().trim_matches(['.', ' ']);
    if value.is_empty() {
        "untitled".into()
    } else {
        value.into()
    }
}
fn suffix(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(ending);
    path.with_file_name(name)
}
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct Workspace {
    path: PathBuf,
    lock: std::fs::File,
}
fn workspace(out: &Path) -> Result<Workspace> {
    for _ in 0..100 {
        let path = out.join(format!(
            ".amp-work-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                use std::io::Write;
                let mut lock = std::fs::File::create_new(path.join(".amp-downloader-work"))?;
                lock.lock()?;
                lock.write_all(b"amp-downloader-work-v1\n")?;
                lock.flush()?;
                return Ok(Workspace { path, lock });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Msg("cannot reserve download workspace".into()))
}
async fn publish(source: &Path, target: &Path, force: bool) -> Result<()> {
    if force {
        tokio::fs::rename(source, target).await?;
    } else {
        tokio::fs::hard_link(source, target).await?;
        tokio::fs::remove_file(source).await?;
    }
    Ok(())
}
async fn one(raw: &str, opts: &Options, registry: &Registry, out: &Path) -> Result<()> {
    let url = url::Url::parse(raw)?;
    let provider = registry.find(&url)?;
    let resolved = provider::process::resolve(provider, raw, opts.audio_stream).await?;
    let _ = opts
        .track
        .set((resolved.title.clone(), resolved.artist.clone()));
    let id = sanitize(&resolved.id.chars().take(24).collect::<String>());
    let stream_suffix = match opts.audio_stream {
        crate::AudioStream::Auto => "",
        crate::AudioStream::Aac => "_aac",
        crate::AudioStream::Opus => "_opus",
        crate::AudioStream::Mp3 => "_mp3",
    };
    let base = format!("audio_{}_{}{stream_suffix}", sanitize(&resolved.title), id);
    let container: String = resolved
        .container
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    if !matches!(
        container.as_str(),
        "wav" | "flac" | "mp3" | "m4a" | "aac" | "opus" | "ogg" | "webm" | "mp4"
    ) || container.len() > 12
        || !container.bytes().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(Error::Msg(
            "invalid audio container in provider response".into(),
        ));
    }
    let _ = opts.input_container.set(container.clone());
    let extension = match opts.format {
        Format::Keep => container.as_str(),
        Format::Mp3 => "mp3",
        Format::M4a => "m4a",
        Format::Opus => "opus",
        Format::Flac => "flac",
    };
    let target = out.join(format!("{base}.{extension}"));
    if target.exists() && !opts.force {
        if let Some(files) = &opts.completed
            && let Ok(mut files) = files.lock()
        {
            files.push(target.clone());
        }
        if !opts.quiet {
            println!("exists, skipped: {}", target.display());
        }
        return Ok(());
    }
    if opts.dry_run {
        if !opts.quiet {
            println!("{} [{}]", resolved.title, provider.name());
        }
        return Ok(());
    }
    let workspace = workspace(out)?;
    let work = &workspace.path;
    let operation=async {
        let raw_path=work.join(format!("source.{container}"));
        provider::process::fetch(provider,raw,&resolved.id,&raw_path,opts.audio_stream).await?;
        let prepared=match opts.format {
            Format::Keep=>raw_path,
            Format::Opus if container=="opus"=>raw_path,
            Format::Flac if container=="flac"=>raw_path,
            Format::Mp3|Format::M4a|Format::Opus|Format::Flac=>{
                let converted=work.join(format!("converted.{extension}"));
                transcode::convert(&opts.converter, &raw_path,&converted,&opts.bitrate,opts.format).await?;
                converted
            }
        };
        publish(&prepared,&target,opts.force).await?;
        if let Some(files) = &opts.completed && let Ok(mut files) = files.lock() { files.push(target.clone()); }
        if opts.json {
            let meta=serde_json::json!({"provider":provider.name(),"id":resolved.id,"title":resolved.title,
                "artist":resolved.artist,"source_url":raw,"file":target.file_name().and_then(|s|s.to_str())});
            use tokio::io::AsyncWriteExt;
            let mut options=tokio::fs::OpenOptions::new();options.write(true);
            if opts.force {options.create(true).truncate(true);}else{options.create_new(true);}
            let mut sidecar=options.open(suffix(&target,".json")).await?;
            sidecar.write_all(&serde_json::to_vec_pretty(&meta)?).await?;
        }
        if !opts.quiet { println!("saved {}",target.display()); }
        Ok::<_,Error>(())
    }.await;
    let Workspace { path, lock } = workspace;
    drop(lock);
    if let Err(error) = tokio::fs::remove_dir_all(&path).await {
        let _ = error;
    }
    operation
}
/// Convert a user-selected local source without moving or rewriting it.
pub async fn convert_local(source: &Path, opts: &Options) -> Result<PathBuf> {
    let source = tokio::fs::canonicalize(source).await?;
    if !source.is_file() {
        return Err(Error::Msg("Choose an audio file".into()));
    }
    let extension = match opts.format {
        Format::Mp3 => "mp3",
        Format::M4a => "m4a",
        Format::Opus => "opus",
        Format::Flac => "flac",
        Format::Keep => return Err(Error::Msg("Choose an audio format for conversion".into())),
    };
    tokio::fs::create_dir_all(&opts.out).await?;
    let out = tokio::fs::canonicalize(&opts.out).await?;
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let target = if matches!(opts.format, Format::Flac) {
        out.join(format!("{}_converted.flac", sanitize(&stem)))
    } else {
        out.join(format!(
            "{}_{}k.{extension}",
            sanitize(&stem),
            opts.bitrate.trim_end_matches('k')
        ))
    };
    if target.exists() {
        return Err(Error::Msg(
            "Destination already exists. Choose another output folder or bitrate.".into(),
        ));
    }
    let workspace = workspace(&out)?;
    let converted = workspace.path.join(format!("converted.{extension}"));
    let operation = async {
        transcode::convert(
            &opts.converter,
            &source,
            &converted,
            &opts.bitrate,
            opts.format,
        )
        .await?;
        publish(&converted, &target, false).await?;
        Ok(target)
    }
    .await;
    let Workspace { path, lock } = workspace;
    drop(lock);
    if let Err(error) = tokio::fs::remove_dir_all(&path).await {
        let _ = error;
    }
    operation
}
/// Only tagged, unlocked workspaces are ours to clean. Never glob arbitrary partial files.
fn sweep_owned_workspaces(out: &Path) -> Result<()> {
    use std::io::Read;
    for entry in std::fs::read_dir(out)? {
        let Ok(entry) = entry else { continue };
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(".amp-work-")
        {
            continue;
        }
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let path = entry.path();
        let marker = path.join(".amp-downloader-work");
        if !std::fs::symlink_metadata(&marker).is_ok_and(|m| m.file_type().is_file()) {
            continue;
        }
        let Ok(mut lock) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&marker)
        else {
            continue;
        };
        if lock.try_lock().is_err() {
            continue;
        }
        let mut magic = String::new();
        if (&mut lock).take(64).read_to_string(&mut magic).is_err()
            || magic != "amp-downloader-work-v1\n"
        {
            continue;
        }
        drop(lock);
        if let Err(error) = std::fs::remove_dir_all(&path) {
            let _ = error;
        }
    }
    Ok(())
}

pub async fn run(urls: &[String], opts: &Options, registry: &Registry) -> Result<u32> {
    tokio::fs::create_dir_all(&opts.out).await?;
    let out = opts.out.canonicalize()?;
    sweep_owned_workspaces(&out)?;
    let mut failures = 0;
    for raw in urls {
        if let Err(e) = one(raw, opts, registry, &out).await {
            if let Some(errors) = &opts.errors
                && let Ok(mut errors) = errors.lock()
                && errors.len() < 100
            {
                errors.push(e.to_string().chars().take(2000).collect());
            }

            failures += 1;
        }
    }
    Ok(failures)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opaque_identity_cannot_escape_output() {
        assert_eq!(sanitize("../../folder\\file:bad"), "_.._folder_file_bad");
        assert_eq!(sanitize("..."), "untitled");
    }
}
