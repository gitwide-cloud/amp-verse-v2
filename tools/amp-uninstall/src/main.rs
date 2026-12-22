use amp_api::secrets;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};
mod platform;

#[derive(Default)]
struct Options {
    desktop: bool,
    server: bool,
    remove: bool,
    preview: bool,
    json: bool,
    quiet: bool,
    hook: bool,
}
impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut o = Self::default();
        let mut keep = false;
        for a in args {
            match a.as_str() {
                "--desktop" => o.desktop = true,
                "--server" => o.server = true,
                "--remove-data" => o.remove = true,
                "--keep-data" => keep = true,
                "--quiet" => o.quiet = true,
                "--dry-run" => o.preview = true,
                "--json" => o.json = true,
                "--from-nsis" => o.hook = true,
                _ => return Err(format!("Unknown option {a}")),
            }
        }
        if keep && o.remove {
            return Err("Choose either --keep-data or --remove-data".into());
        }
        if !o.server && !o.desktop {
            o.server = true;
            o.desktop = true
        }
        Ok(o)
    }
}
#[derive(Default)]
struct Report {
    removed: Vec<String>,
    keep: Vec<String>,
    skipped: Vec<String>,
    refused: bool,
}
impl Report {
    fn code(&self) -> u8 {
        if self.refused {
            3
        } else if !self.skipped.is_empty() {
            2
        } else if self.removed.is_empty() {
            1
        } else {
            0
        }
    }
    fn value(&self, preview: bool) -> Value {
        json!({"dry_run":preview,"exit_code":self.code(),"remove":self.removed,"keep":self.keep,"skipped":self.skipped})
    }
    fn step(&mut self, action: String, result: io::Result<()>) {
        match result {
            Ok(()) => self.removed.push(action),
            Err(e) => self.skipped.push(format!("{action}: {e}")),
        }
    }
}
fn unsafe_path(p: &Path) -> io::Error {
    io::Error::other(format!("Protected or unexpected path: {}", p.display()))
}
fn check(p: &Path) -> io::Result<bool> {
    if !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(unsafe_path(p));
    }
    for a in p.ancestors() {
        let meta = match fs::symlink_metadata(a) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(unsafe_path(a));
            }
        }
        if meta.is_symlink() || !(meta.is_file() || meta.is_dir()) {
            return Err(unsafe_path(a));
        }
    }
    p.try_exists()
}
fn inspect(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        check(&p)?;
        if p.is_dir() {
            inspect(&p)?
        } else if matches!(
            p.extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "mp3"
                | "flac"
                | "wav"
                | "wave"
                | "m4a"
                | "m4b"
                | "ogg"
                | "oga"
                | "aac"
                | "aif"
                | "aiff"
                | "wma"
                | "alac"
                | "opus"
                | "mp4"
                | "webm"
                | "mka"
                | "ape"
                | "wv"
                | "cue"
                | "m3u"
                | "m3u8"
                | "pls"
                | "xspf"
        ) {
            return Err(unsafe_path(&p));
        }
    }
    Ok(())
}
fn guard(roots: &[PathBuf], profiles: &[PathBuf]) -> io::Result<()> {
    for root in roots {
        if check(root)? {
            inspect(root)?
        }
    }
    if roots.is_empty() {
        return Ok(());
    }
    for profile in profiles {
        let settings = profile.join("settings.json");
        if !check(&settings)? {
            continue;
        }
        let v: Value = serde_json::from_reader(fs::File::open(&settings)?)?;
        if !v.is_object() {
            return Err(unsafe_path(&settings));
        }
        if let Some(lib) = v.get("library") {
            if !lib.is_object() {
                return Err(unsafe_path(&settings));
            }
            if let Some(folders) = lib.get("folders") {
                for f in folders.as_array().ok_or_else(|| unsafe_path(&settings))? {
                    let path = Path::new(f.as_str().ok_or_else(|| unsafe_path(&settings))?);
                    check(path)?;
                    for r in roots {
                        if path.starts_with(r)
                            || (cfg!(windows)
                                && Path::new(&path.to_string_lossy().to_lowercase())
                                    .starts_with(r.to_string_lossy().to_lowercase().as_str()))
                            || (path.exists()
                                && r.exists()
                                && path.canonicalize()?.starts_with(r.canonicalize()?))
                        {
                            return Err(unsafe_path(path));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
struct Layout {
    bin: PathBuf,
    data: PathBuf,
    local: PathBuf,
    cache: PathBuf,
}
impl Layout {
    fn profiles(&self) -> [PathBuf; 2] {
        if cfg!(windows) {
            ["AMP Verse v2", "AMP Verse v2 Server"]
        } else {
            ["amp-verse-v2", "amp-verse-v2-server"]
        }
        .map(|s| self.data.join(s))
    }
}
trait System {
    fn stop(&self, exe: &Path, profile: &Path, server: bool) -> io::Result<()>;
    fn startup(&self, server: bool) -> io::Result<()>;
    fn firewall(&self) -> io::Result<()>;
    fn secret(&self, name: &str) -> io::Result<()>;
    fn program(&self, dir: &Path, server: bool, remove: bool) -> io::Result<()>;
    fn delete(&self, root: &Path) -> io::Result<()>;
}
fn run(o: &Options, l: &Layout, sys: &impl System, r: &mut Report) -> io::Result<()> {
    let profiles = l.profiles();
    let mut roots = vec![];
    let mut hosts = vec![];
    let mut portable = false;
    for (i, profile) in profiles.iter().enumerate() {
        let server = i == 1;
        if !(if server { o.server } else { o.desktop }) {
            continue;
        }
        let mut folders = vec![profile.clone()];
        if !server {
            folders.extend([
                l.data.join(secrets::SERVICE),
                l.local.join(secrets::SERVICE),
                l.cache.join("AMP Verse v2"),
            ]);
        }
        folders.sort();
        folders.dedup();
        let exe = l
            .bin
            .join(if server { "amp-server" } else { "amp-desktop" })
            .with_extension(env::consts::EXE_EXTENSION);
        let marker = if server {
            exe.clone()
        } else {
            l.bin.join("uninstall.exe")
        };
        let installed = check(&marker)?
            && marker.is_file()
            && (server || (cfg!(windows) && check(&exe)? && exe.is_file()));
        let mut present = installed;
        if !installed
            && (o.hook
                || (o.desktop
                    && o.server
                    && !l
                        .bin
                        .join(if server { "amp-server" } else { "amp-desktop" })
                        .with_extension(env::consts::EXE_EXTENSION)
                        .is_file()))
        {
            continue;
        }
        for path in folders {
            if check(&path)? {
                present = true;
                if o.remove {
                    roots.push(path)
                } else {
                    r.keep.push(path.display().to_string())
                }
            }
        }
        if !present {
            continue;
        }
        if installed
            && server
            && !l
                .bin
                .join("amp-uninstall")
                .with_extension(env::consts::EXE_EXTENSION)
                .is_file()
        {
            return Err(unsafe_path(&l.bin));
        }
        if installed && server {
            portable = true;
            for entry in fs::read_dir(&l.bin)? {
                let path = entry?.path();
                if !check(&path)?
                    || !path.is_file()
                    || !(path == exe
                        || path
                            == l.bin
                                .join("amp-uninstall")
                                .with_extension(env::consts::EXE_EXTENSION))
                {
                    portable = false;
                    r.skipped.push(format!(
                        "Kept {} because it contains {}",
                        l.bin.display(),
                        path.display()
                    ));
                    break;
                }
            }
        }
        hosts.push((server, profile, exe, installed));
    }
    if hosts.is_empty() {
        return Ok(());
    }
    if portable {
        guard(std::slice::from_ref(&l.bin), &profiles)?;
    }
    guard(&roots, &profiles)?;
    for (server, p, exe, _) in &hosts {
        if !o.preview {
            sys.stop(exe, p, *server)?
        }
    }
    if portable {
        guard(std::slice::from_ref(&l.bin), &profiles)?;
    }
    guard(&roots, &profiles)?;
    for (server, _, _, _) in &hosts {
        let name = if *server {
            "AMP Verse v2 Server"
        } else {
            "AMP Verse v2"
        };
        let unit = if *server {
            "amp-verse-v2-server"
        } else {
            "amp-verse-v2"
        };
        let startup = if cfg!(windows) {
            format!("HKCU Run and scheduled task \\AMP Verse\\{name} ({name})")
        } else {
            format!("autostart/{unit}.desktop and systemd/user/{unit}.service")
        };
        r.step(
            startup,
            if o.preview {
                Ok(())
            } else {
                sys.startup(*server)
            },
        );
        if *server {
            if cfg!(windows) {
                r.step(
                    "Firewall group AMP Verse (v2 server only)".into(),
                    if o.preview { Ok(()) } else { sys.firewall() },
                );
            }
            r.keep.push("Phones and computers paired with this server will show it as offline. Remove it from their Settings → Devices.".into());
        }
    }
    if hosts.iter().any(|h| !h.0) {
        for &name in secrets::ALL {
            r.step(
                format!("Keychain {}/{name}", secrets::SERVICE),
                if o.preview { Ok(()) } else { sys.secret(name) },
            );
        }
    }
    for p in roots {
        r.step(
            p.display().to_string(),
            if o.preview { Ok(()) } else { sys.delete(&p) },
        );
    }
    for (server, _, _, installed) in hosts {
        if installed && (!server || portable) {
            r.step(
                format!(
                    "{} program in {}",
                    if server { "Server" } else { "Desktop" },
                    l.bin.display()
                ),
                if o.preview || o.hook {
                    Ok(())
                } else {
                    sys.program(&l.bin, server, o.remove)
                },
            );
        }
    }
    Ok(())
}
fn main() -> std::process::ExitCode {
    let o = match Options::parse(env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return 3.into();
        }
    };
    let mut r = Report::default();
    let result = (|| {
        let missing = || io::Error::other("Cannot find user folders");
        let layout = Layout {
            bin: env::current_exe()?.parent().ok_or_else(missing)?.to_owned(),
            data: dirs::data_dir().ok_or_else(missing)?,
            local: dirs::data_local_dir().ok_or_else(missing)?,
            cache: dirs::cache_dir().ok_or_else(missing)?,
        };
        run(&o, &layout, &platform::Native, &mut r)
    })();
    if let Err(e) = result {
        r.refused = true;
        r.skipped.push(e.to_string())
    }
    let summary = serde_json::to_string_pretty(&r.value(o.preview)).unwrap();
    if !o.preview {
        let log = (|| -> io::Result<PathBuf> {
            let mut f = tempfile::Builder::new()
                .prefix(&format!(
                    "amp-uninstall-{}-",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs()
                ))
                .suffix(".txt")
                .tempfile()?;
            f.write_all(summary.as_bytes())?;
            Ok(f.keep()?.1)
        })();
        match log {
            Ok(p) if !o.quiet => eprintln!("Report: {}", p.display()),
            Err(e) => eprintln!("Could not save report: {e}"),
            _ => (),
        }
    }
    if o.json || !o.quiet {
        println!("{summary}")
    }
    r.code().into()
}
#[cfg(test)]
mod tests;
