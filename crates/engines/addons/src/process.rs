use crate::package::{API, MAX_MANIFEST, parse_manifest};
use amp_addon_runtime::{Reader, send};
use amp_api::{EngineId, Envelope, Origin, Outcome, Reply, Request};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, io::Read, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::BufReader,
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};

const INVALID: &str = "This add-on's files don't match";
const START: &str = "Cannot start the add-on";
const PROTOCOL: &str = "Invalid add-on handshake";

pub fn platform() -> Result<&'static str, &'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("windows-x64"),
        ("linux", "x86_64") => Ok("linux-x64"),
        ("linux", "aarch64") => Ok("linux-arm64"),
        _ => Err("No add-on runtime for this platform"),
    }
}

pub struct Process {
    child: Child,
    diagnostics: Option<tokio::task::JoinHandle<()>>,
    id: EngineId,
    pub input: ChildStdin,
    pub output: Reader<BufReader<ChildStdout>>,
}

fn request(id: &EngineId, number: u64, method: &str, params: Value) -> Envelope {
    Envelope::Request(Request {
        id: number,
        engine: id.clone(),
        method: method.into(),
        params,
        origin: Origin::Engine {
            engine: "addons".parse().unwrap(),
        },
    })
}

impl Drop for Process {
    fn drop(&mut self) {
        if let Some(task) = self.diagnostics.take() {
            task.abort();
        }
    }
}

async fn drain(mut pipe: tokio::process::ChildStderr, core: Option<amp_core::Core>, id: EngineId) {
    use tokio::io::AsyncReadExt;
    let mut buffer = [0; 8192];
    let mut line = Vec::new();
    let mut last = None::<std::time::Instant>;
    let mut bytes = 0u64;
    loop {
        let count = pipe.read(&mut buffer).await.unwrap_or_default();
        let mut lines = vec![];
        for &byte in &buffer[..count] {
            if byte == b'\n' {
                lines.push(std::mem::take(&mut line));
            } else if line.len() <= 1024 {
                line.push(byte);
            }
        }
        if count == 0 && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        bytes += count as u64;
        if let Some(core) = &core {
            let metric = if bytes > 0
                && (count == 0 || last.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)))
            {
                last = Some(std::time::Instant::now());
                std::mem::take(&mut bytes)
            } else {
                0
            };
            if metric > 0 || !lines.is_empty() {
                let core = core.clone();
                let id = id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if metric > 0 {
                        core.addon_stderr(&id, metric);
                    }
                    if !lines.is_empty() {
                        core.record_output(&id, lines);
                    }
                })
                .await;
            }
        }
        if count == 0 {
            break;
        }
    }
}

#[cfg(all(windows, debug_assertions))]
fn check_windows(pid: u32) -> Result<(), &'static str> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(callback: extern "system" fn(isize, isize) -> i32, data: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetClassNameW(hwnd: isize, name: *mut u16, len: i32) -> i32;
    }
    extern "system" fn inspect(hwnd: isize, target: isize) -> i32 {
        let mut owner = 0;
        let mut name = [0; 128];
        // SAFETY: EnumWindows supplies a window handle and both outputs live for the call.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut owner);
            if owner == target as u32 {
                let n = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
                if String::from_utf16_lossy(&name[..n as usize]) == "ConsoleWindowClass" {
                    return 0;
                }
            }
        }
        1
    }
    // SAFETY: synchronous enumeration, no borrowed callback data.
    if unsafe { EnumWindows(inspect, pid as isize) } == 0 {
        return Err("Unexpected console window");
    }
    Ok(())
}

// Only the official Lab can supply speech assets. Verify against the manifest
// approved at installation, never a path from a song, book, client or working directory.
fn speech_assets(root: &Path, lab: &crate::package::Package) -> Option<std::path::PathBuf> {
    if lab.id.as_str() != "lab" {
        return None;
    }
    let cli = if cfg!(windows) {
        "assets/whisper-cli.exe"
    } else {
        "assets/whisper-cli"
    };
    for key in [cli, "assets/models/ggml-base.en.bin"] {
        let expected = lab.files.get(key)?;
        let path = root.join(key).canonicalize().ok()?;
        if !path.starts_with(root) || !path.is_file() {
            return None;
        }
        let mut digest = Sha256::new();
        let file = std::fs::File::open(path).ok()?;
        let size = std::io::copy(&mut file.take(lab.size_bytes + 1), &mut digest).ok()?;
        if size > lab.size_bytes
            || !expected.eq_ignore_ascii_case(&format!("sha256:{:x}", digest.finalize()))
        {
            return None;
        }
    }
    Some(root.join("assets"))
}
fn active_lab_speech(shelf: &Path) -> Option<std::path::PathBuf> {
    let addons = shelf.parent()?.parent()?;
    let records = crate::registry::load(addons.parent()?).ok()?;
    let record = records.get(&EngineId::new("lab").ok()?)?;
    if !record.enabled || record.source != "official" {
        return None;
    }
    let lab = parse_manifest(&serde_json::to_vec(&record.approved).ok()?, Some("lab")).ok()?;
    if lab.version != record.version {
        return None;
    }
    let home = addons.join("lab").join(&lab.version).canonicalize().ok()?;
    if !home.starts_with(addons.join("lab")) {
        return None;
    }
    speech_assets(&home, &lab)
}

#[test]
fn lyric_assets_must_match_both_approved_hashes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("assets/models")).unwrap();
    let mut lab: crate::package::Package =
        serde_json::from_str(include_str!("../../../../addons/lab/addon.json")).unwrap();
    let cli = if cfg!(windows) {
        "assets/whisper-cli.exe"
    } else {
        "assets/whisper-cli"
    };
    lab.size_bytes = 32;
    for key in [cli, "assets/models/ggml-base.en.bin"] {
        std::fs::write(root.join(key), b"verified").unwrap();
        lab.files.insert(
            key.into(),
            format!("sha256:{:x}", Sha256::digest(b"verified")),
        );
    }
    assert_eq!(speech_assets(&root, &lab), Some(root.join("assets")));
    std::fs::write(root.join(cli), b"changed").unwrap();
    assert!(speech_assets(&root, &lab).is_none());
}
impl Process {
    /// Called only on explicit enable, with the manifest approved at installation.
    pub async fn start(
        install: &Path,
        data: &Path,
        approved: &Value,
        grants: &BTreeSet<String>,
    ) -> Result<Self, &'static str> {
        Self::launch(install, data, approved, grants, None, None).await
    }

    pub(crate) async fn launch(
        install: &Path,
        data: &Path,
        approved: &Value,
        grants: &BTreeSet<String>,
        core: Option<amp_core::Core>,
        official: Option<amp_api::EngineId>,
    ) -> Result<Self, &'static str> {
        let platform = platform()?;
        let install = install.to_owned();
        let data = data.to_owned();
        let approved_copy = approved.clone();
        let approved_grants = grants.clone();
        let (mut command, id) = tokio::task::spawn_blocking(move || {
            let root = install.canonicalize().map_err(|_| START)?;
            let data = data.canonicalize().map_err(|_| START)?;
            let mut raw = Vec::new();
            std::fs::File::open(root.join("addon.json"))
                .map_err(|_| INVALID)?
                .take(MAX_MANIFEST as u64 + 1)
                .read_to_end(&mut raw)
                .map_err(|_| INVALID)?;
            let package = parse_manifest(&raw, official.as_ref().map(|id| id.as_str()))?;
            if serde_json::from_slice::<Value>(&raw).map_err(|_| INVALID)? != approved_copy {
                return Err(INVALID);
            }
            if approved_grants
                .iter()
                .any(|g| !package.permissions.iter().any(|p| &p.name == g))
            {
                return Err("Undeclared add-on grant");
            }
            let entry = package
                .entry
                .get(platform)
                .ok_or("No executable for this platform")?;
            let exe = root.join(entry).canonicalize().map_err(|_| INVALID)?;
            if !exe.starts_with(&root) || !exe.is_file() {
                return Err(INVALID);
            }
            let mut digest = Sha256::new();
            let file = std::fs::File::open(&exe).map_err(|_| INVALID)?;
            let size = std::io::copy(&mut file.take(package.size_bytes + 1), &mut digest)
                .map_err(|_| INVALID)?;
            if size > package.size_bytes
                || !package.files[entry]
                    .eq_ignore_ascii_case(&format!("sha256:{:x}", digest.finalize()))
            {
                return Err(INVALID);
            }
            #[cfg(windows)]
            if !exe
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            {
                return Err(INVALID);
            }
            let speech = match official.as_ref().map(EngineId::as_str) {
                Some("lab") => speech_assets(&root, &package),
                Some("bookshelf") => active_lab_speech(&root),
                _ => None,
            };
            let mut command = Command::from(amp_core::process::command(exe));
            command
                .current_dir(root)
                .env_clear()
                .env("AMP_ADDON_ID", package.id.as_str())
                // SQLite spills large Bookshelf syncs to disk. Without TMP or TEMP,
                // Windows falls back to a system folder the add-on cannot write.
                .env("TMP", &data)
                .env("TEMP", &data)
                .env("AMP_ADDON_DATA", data)
                .env("AMP_ADDON_API", API.to_string())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            if let Some(dir) = speech {
                command.env("AMP_LAB_SPEECH_ASSETS", dir);
            }
            Ok((command, package.id))
        })
        .await
        .map_err(|_| START)??;
        let mut child = command.spawn().map_err(|_| START)?;
        let diagnostics = child
            .stderr
            .take()
            .map(|pipe| tokio::spawn(drain(pipe, core, id.clone())));
        let input = child.stdin.take().ok_or(START)?;
        let output = Reader::new(BufReader::new(child.stdout.take().ok_or(START)?));
        let hello = request(
            &id,
            0,
            "hello",
            json!({"api":API,"app_version":env!("CARGO_PKG_VERSION"),"platform":platform,"grants":grants}),
        );
        let mut process = Self {
            child,
            diagnostics,
            id,
            input,
            output,
        };
        let handshake = async {
            send(&mut process.input, &hello)
                .await
                .map_err(|_| PROTOCOL)?;
            match process.output.receive().await.map_err(|_| PROTOCOL)? {
                Envelope::Reply(Reply {
                    id: 0,
                    outcome: Outcome::Ok(result),
                }) if result.get("manifest") == Some(approved) => Ok(()),
                _ => Err(PROTOCOL),
            }
        };
        timeout(Duration::from_secs(5), handshake)
            .await
            .map_err(|_| "Add-on handshake timed out")??;
        #[cfg(all(windows, debug_assertions))]
        if std::env::var_os("AMP_CI_CHECK_CONSOLE").is_some() {
            check_windows(process.child.id().ok_or(START)?)?;
        }
        Ok(process)
    }

    pub async fn stop(mut self) -> std::io::Result<()> {
        let stop = request(&self.id, u64::MAX, "stop", json!({}));
        let shutdown = async {
            send(&mut self.input, &stop).await?;
            self.child.wait().await.map(|_| ())
        };
        if !matches!(timeout(Duration::from_secs(2), shutdown).await, Ok(Ok(()))) {
            self.child.kill().await?;
        }
        Ok(())
    }
}
