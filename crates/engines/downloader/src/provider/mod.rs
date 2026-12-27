pub(crate) mod direct;
pub mod process;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use url::Url;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no provider accepts {0}")]
    NoMatch(String),
    #[error("provider {provider}: {message}")]
    Provider { provider: String, message: String },
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("url: {0}")]
    Url(#[from] url::ParseError),
    #[error("{0}")]
    Msg(String),
}

pub type Result<T> = std::result::Result<T, Error>;

fn default_run() -> Vec<String> {
    vec!["./run".into()]
}

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Exact hosts or wildcards, e.g. "example.invalid" or "*.example.invalid".
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Optional path prefixes that must match, e.g. "/track/".
    #[serde(default)]
    pub path_prefixes: Vec<String>,
    /// argv, relative to the provider directory.
    #[serde(default = "default_run")]
    pub run: Vec<String>,
    /// Imported portable packages explicitly select the current bundled runtime.
    #[serde(default)]
    pub amp_runtime: Option<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub audio_streams: Vec<crate::AudioStream>,
}

#[derive(Debug, Clone)]
pub struct Provider {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Manifest {
    pub(crate) fn valid(&self) -> bool {
        matches!(
            self.amp_runtime.as_deref(),
            None | Some("python" | "direct")
        ) && self.valid_fields()
    }
    pub(crate) fn valid_fields(&self) -> bool {
        !(self.hosts.is_empty()
            || self.run.is_empty()
            || self.name.is_empty()
            || self.name.trim() != self.name
            || self.name.len() > 80
            || !self
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b' ')
            || !(1..=3600).contains(&self.timeout_secs.unwrap_or(180)))
    }
}
impl Provider {
    pub(crate) fn streams(&self) -> Vec<crate::AudioStream> {
        use crate::AudioStream::*;
        if self.extractor() {
            return vec![Auto, Opus];
        }
        let mut options = vec![Auto];
        if !self.direct() {
            options.extend(
                [Aac, Opus, Mp3]
                    .into_iter()
                    .filter(|s| self.manifest.audio_streams.contains(s)),
            );
        }
        options
    }
    pub(crate) fn extractor(&self) -> bool {
        self.manifest.amp_runtime.as_deref() == Some("extractor")
    }
    pub(crate) fn direct(&self) -> bool {
        self.manifest.amp_runtime.as_deref() == Some("direct")
    }
    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.manifest.timeout_secs.unwrap_or(180))
    }

    pub fn accepts(&self, url: &Url) -> bool {
        if self.direct() || self.extractor() {
            return direct::accepts(&self.manifest, url);
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let host = host.to_ascii_lowercase();
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        if !self.manifest.hosts.iter().any(|p| host_matches(p, &host)) {
            return false;
        }
        if self.manifest.path_prefixes.is_empty() {
            return true;
        }
        let path = url.path();
        self.manifest
            .path_prefixes
            .iter()
            .any(|p| path.starts_with(p.as_str()))
    }
}

fn host_matches(pattern: &str, host: &str) -> bool {
    let p = pattern.to_ascii_lowercase();
    if let Some(suffix) = p.strip_prefix("*.").or_else(|| p.strip_prefix('.')) {
        return host == suffix || host.ends_with(&format!(".{suffix}"));
    }
    p == "*" || p == host
}

pub struct Registry {
    providers: Vec<Provider>,
}

pub fn python_runtime() -> Result<PathBuf> {
    let path = if let Some(path) = std::env::var_os("AMPD_PYTHON") {
        PathBuf::from(path)
    } else {
        let exe = std::env::current_exe()?;
        let base = exe
            .parent()
            .ok_or_else(|| Error::Msg("Downloader runtime folder is missing".into()))?;
        base.join(if cfg!(windows) {
            "runtime/python/python.exe"
        } else {
            "runtime/python/bin/python3"
        })
    };
    if !path.is_file() {
        return Err(Error::Msg(
            "Bundled Python is missing. Install the complete Downloader add-on package.".into(),
        ));
    }
    Ok(path.canonicalize()?)
}

impl Registry {
    pub fn load(dir: &Path) -> Result<Self> {
        let mut providers = Vec::new();
        if !dir.is_dir() {
            return Ok(Self { providers });
        }
        for entry in std::fs::read_dir(dir)? {
            let provider = (|| -> Result<Option<Provider>> {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    return Ok(None);
                }
                let pdir = entry.path().canonicalize()?;
                let manifest_path = pdir.join("provider.json");
                if !manifest_path.is_file() {
                    return Ok(None);
                }
                use std::io::Read;
                let mut bytes = Vec::new();
                std::fs::File::open(&manifest_path)?
                    .take(65537)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > 65536 {
                    return Err(Error::Msg("manifest exceeds 64 KiB".into()));
                }
                let manifest: Manifest = serde_json::from_slice(&bytes)?;
                let direct = manifest.amp_runtime.as_deref() == Some("direct");
                if cfg!(target_os = "android") && !direct {
                    return Ok(None);
                }
                if !manifest.valid() || (direct && !direct::valid(&bytes, &manifest)) {
                    return Err(Error::Msg(format!(
                        "invalid manifest in {}",
                        pdir.display()
                    )));
                }
                Ok(Some(Provider {
                    dir: pdir,
                    manifest,
                }))
            })();
            match provider {
                Ok(Some(p)) => providers.push(p),
                Ok(None) => {}
                Err(_) => eprintln!("Skipping invalid download provider."),
            }
        }
        Ok(Self::sorted(providers))
    }
    pub(crate) fn sources(managed: &Path, trusted: Option<&Path>) -> Result<Self> {
        let mut entries = Self::load(managed)?.providers;
        if let Some(dir) = trusted.filter(|d| *d != managed) {
            for p in Self::load(dir)?.providers {
                if !entries
                    .iter()
                    .any(|r| r.name().eq_ignore_ascii_case(p.name()))
                {
                    entries.push(p)
                }
            }
        }
        Ok(Self::sorted(entries))
    }
    pub(crate) fn mirror(ctx: &amp_engine_sdk::Ctx) -> Result<Self> {
        let data = ctx.settings().get();
        let Some(rows) = data.get("synced_sources") else {
            return Ok(Self {
                providers: Vec::new(),
            });
        };
        let manifests = crate::source::validate_mobile(rows)
            .map_err(|_| Error::Msg("Sync your download sources again.".into()))?;
        // An empty directory marks a synced source. It never contains an executable.
        Ok(Self::sorted(
            manifests
                .into_iter()
                .filter(|m| {
                    cfg!(target_os = "android") || m.amp_runtime.as_deref() == Some("direct")
                })
                .map(|manifest| Provider {
                    dir: PathBuf::new(),
                    manifest,
                })
                .collect(),
        ))
    }
    pub(crate) fn include_mirror(&mut self, ctx: &amp_engine_sdk::Ctx) -> Result<()> {
        for provider in Self::mirror(ctx)?.providers {
            if !self
                .providers
                .iter()
                .any(|p| p.name().eq_ignore_ascii_case(provider.name()))
            {
                self.providers.push(provider);
            }
        }
        *self = Self::sorted(std::mem::take(&mut self.providers));
        Ok(())
    }
    fn sorted(mut providers: Vec<Provider>) -> Self {
        providers.sort_by(|a, b| {
            let catch_all = |p: &Provider| p.manifest.hosts.iter().any(|h| h == "*");
            catch_all(a)
                .cmp(&catch_all(b))
                .then_with(|| a.name().cmp(b.name()))
        });
        Self { providers }
    }

    pub fn find(&self, url: &Url) -> Result<&Provider> {
        self.providers
            .iter()
            .find(|p| p.accepts(url))
            .ok_or_else(|| Error::NoMatch(url.to_string()))
    }

    pub fn all(&self) -> &[Provider] {
        &self.providers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_boundaries_are_not_substring_matches() {
        assert!(host_matches("*.audio.invalid", "sub.audio.invalid"));
        assert!(host_matches("audio.invalid", "audio.invalid"));
        assert!(!host_matches("*.audio.invalid", "notaudio.invalid"));
        assert!(!host_matches("audio.invalid", "audio.invalid.other"));
        assert!(host_matches("*", "file.invalid"));
    }
    #[test]
    fn local_file_urls_are_not_provider_network_requests() {
        let provider = Provider {
            dir: PathBuf::new(),
            manifest: Manifest {
                amp_runtime: None,
                name: "fixture".into(),
                description: String::new(),
                hosts: vec!["*".into()],
                path_prefixes: vec![],
                run: vec!["unused".into()],
                timeout_secs: None,
                audio_streams: vec![],
            },
        };
        assert!(!provider.accepts(&Url::parse("file:///test.wav").unwrap()));
    }
}
