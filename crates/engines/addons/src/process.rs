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

async fn drain(mut pipe: tokio::process::ChildStderr, core: amp_core::Core, id: EngineId) {
    use tokio::io::AsyncReadExt;
    let mut buffer = [0; 8192];
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut bytes = 0u64;
    loop {
        tokio::select! {
            n=pipe.read(&mut buffer)=>match n{
                Ok(0)|Err(_)=>break,
                Ok(n)=>bytes=bytes.saturating_add(n as u64),
            },
            _=interval.tick(),if bytes>0=>{
                core.addon_stderr(&id,bytes);
                bytes=0;
            }
        }
    }
    if bytes > 0 {
        core.addon_stderr(&id, bytes);
    }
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
        let capture = core.is_some();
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
            let mut command = Command::new(exe);
            command
                .current_dir(root)
                .env_clear()
                .env("AMP_ADDON_ID", package.id.as_str())
                .env("AMP_ADDON_DATA", data)
                .env("AMP_ADDON_API", API.to_string())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(if capture {
                    Stdio::piped()
                } else {
                    Stdio::null()
                })
                .kill_on_drop(true);
            Ok((command, package.id))
        })
        .await
        .map_err(|_| START)??;
        let mut child = command.spawn().map_err(|_| START)?;
        let diagnostics = child
            .stderr
            .take()
            .zip(core)
            .map(|(pipe, core)| tokio::spawn(drain(pipe, core, id.clone())));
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
