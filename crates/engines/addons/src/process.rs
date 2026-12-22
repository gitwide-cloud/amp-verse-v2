use crate::package::{API, MAX_MANIFEST, parse_community};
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

impl Process {
    /// Called only on explicit enable, with the manifest approved at installation.
    pub async fn start(
        install: &Path,
        data: &Path,
        approved: &Value,
        grants: &BTreeSet<String>,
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
            let package = parse_community(&raw)?;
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
                .stderr(Stdio::null())
                .kill_on_drop(true);
            Ok((command, package.id))
        })
        .await
        .map_err(|_| START)??;
        let mut child = command.spawn().map_err(|_| START)?;
        let mut input = child.stdin.take().ok_or(START)?;
        let mut output = Reader::new(BufReader::new(child.stdout.take().ok_or(START)?));
        let hello = request(
            &id,
            0,
            "hello",
            json!({"api":API,"app_version":env!("CARGO_PKG_VERSION"),"platform":platform,"grants":grants}),
        );
        let handshake = async {
            send(&mut input, &hello).await.map_err(|_| PROTOCOL)?;
            match output.receive().await.map_err(|_| PROTOCOL)? {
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
        Ok(Self {
            child,
            id,
            input,
            output,
        })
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
