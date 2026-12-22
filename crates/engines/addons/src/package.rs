use crate::permissions;
use amp_api::EngineId;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Component, Path},
};

pub const MAX_MANIFEST: usize = 64 * 1024;
pub const MAX_PACKAGE: u64 = 512 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 4096;
pub const API: u32 = 1;
pub const PLATFORMS: [&str; 3] = ["windows-x64", "linux-x64", "linux-arm64"];

#[derive(Deserialize, Serialize, Debug)]
pub struct Publisher {
    pub name: String,
    pub url: Option<String>,
}
#[derive(Deserialize, Serialize, Debug)]
pub struct PermissionRequest {
    pub name: String,
    pub why: String,
}
#[derive(Deserialize, Serialize, Debug)]
pub struct Export {
    pub name: String,
    pub params: serde_json::Value,
    pub reply: serde_json::Value,
    pub callers: Vec<EngineId>,
}
#[derive(Deserialize, Serialize, Debug)]
pub struct Package {
    pub api: u32,
    pub id: EngineId,
    pub name: String,
    pub title: String,
    pub version: String,
    pub publisher: Publisher,
    pub description: String,
    pub provides: Vec<String>,
    pub entry: BTreeMap<String, String>,
    pub web: Option<String>,
    pub uses: BTreeMap<EngineId, String>,
    pub exports: Vec<Export>,
    pub permissions: Vec<PermissionRequest>,
    pub min_app: String,
    pub size_bytes: u64,
    pub files: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defs: Option<serde_json::Value>,
}

// Apply the Windows restrictions on every host so the same package is portable.
pub fn relative(path: &str) -> bool {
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

pub fn parse_community(bytes: &[u8]) -> Result<Package, &'static str> {
    if bytes.len() > MAX_MANIFEST {
        return Err("Manifest exceeds 64 KiB");
    }
    let package: Package =
        serde_json::from_slice(bytes).map_err(|_| "Check the fields in addon.json")?;
    if !package.id.is_community() {
        return Err("Community add-ons need a community.publisher.name ID");
    }
    package.validate()?;
    Ok(package)
}

impl Package {
    fn validate(&self) -> Result<(), &'static str> {
        if self.api > API {
            return Err("This add-on needs a newer AMP Verse");
        }
        if self.api != API {
            return Err("Unsupported add-on API");
        }
        if Version::parse(&self.version).is_err() || Version::parse(&self.min_app).is_err() {
            return Err("Use semantic versions for version and min_app");
        }
        if self.name.trim().is_empty() || self.publisher.name.trim().is_empty() {
            return Err("Enter a name and publisher");
        }
        if self.size_bytes > MAX_PACKAGE || self.files.len() >= MAX_ENTRIES {
            return Err("Package exceeds 512 MiB or 4096 entries");
        }
        let mut paths = HashSet::new();
        for (path, hash) in &self.files {
            if !relative(path)
                || path.eq_ignore_ascii_case("addon.json")
                || !paths.insert(path.to_lowercase())
            {
                return Err("Package contains an unsafe or duplicate file path");
            }
            if !hash
                .strip_prefix("sha256:")
                .is_some_and(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                return Err("Each file needs a SHA-256 digest");
            }
        }
        for path in &paths {
            for (i, _) in path.match_indices('/') {
                if paths.contains(&path[..i]) {
                    return Err("A file cannot also be a directory");
                }
            }
        }
        if !self.files.contains_key("README.md") || !self.files.contains_key("icon.png") {
            return Err("Include README.md and icon.png");
        }
        if self.entry.is_empty()
            || self.entry.iter().any(|(platform, path)| {
                !PLATFORMS.contains(&platform.as_str())
                    || !path.starts_with(&format!("bin/{platform}/"))
                    || !self.files.contains_key(path)
            })
        {
            return Err("List an executable under bin for each supported platform");
        }
        if self.provides.is_empty()
            || self.provides.iter().any(|kind| {
                !matches!(
                    kind.as_str(),
                    "engine" | "screen" | "screen.web" | "downloader.source" | "cast.service"
                )
            })
        {
            return Err("Check the add-on kinds in provides");
        }
        if self.provides.iter().any(|k| k == "screen.web") != self.web.is_some()
            || self
                .web
                .as_ref()
                .is_some_and(|p| !p.starts_with("web/") || !self.files.contains_key(p))
        {
            return Err("List a web entry file for screen.web");
        }
        if self
            .uses
            .iter()
            .any(|(id, range)| id == &self.id || VersionReq::parse(range).is_err())
        {
            return Err("Check the engine IDs and version ranges in uses");
        }
        let mut names = HashSet::new();
        for grant in &self.permissions {
            if permissions::label(&grant.name).is_none() {
                return Err("Unknown permission");
            }
            if grant.why.trim().is_empty() || !names.insert(&grant.name) {
                return Err("List each permission once with a reason");
            }
        }
        names.clear();
        for method in &self.exports {
            if method.name.is_empty()
                || !names.insert(&method.name)
                || !method.params.is_object()
                || !method.reply.is_object()
            {
                return Err("Give each export a unique name and schemas");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};
    pub(crate) fn fixture() -> Value {
        let hash = format!("sha256:{}", "a".repeat(64));
        json!({"id":"community.acme.test","api":1,"name":"Sample","title":"SAMPLE","version":"1.0.0","publisher":{"name":"Acme"},"description":"Fixture","provides":["engine","screen.web"],"entry":{"linux-x64":"bin/linux-x64/test"},"web":"web/index.html","uses":{"player":">=1"},"exports":[],"permissions":[{"name":"player.read","why":"Display track"}],"min_app":"2.0.0","size_bytes":32,"files":{"README.md":hash,"icon.png":hash,"bin/linux-x64/test":hash,"web/index.html":hash}})
    }
    #[test]
    fn portable_paths() {
        for bad in [
            "",
            "..",
            "/etc",
            "C:/a",
            "a/../b",
            "a//b",
            "a/./b",
            "a\\b",
            "a:b",
            "a/aux.txt",
            "a/NUL .txt",
            "COM1.exe",
            "LPT\u{b2}",
            "a.",
            "a ",
            "a\0b",
            "a/*",
        ] {
            assert!(!relative(bad), "{bad:?}");
        }
        assert!(relative("bin/windows-x64/companion.exe"));
    }
    #[test]
    fn community_manifest() {
        let p = fixture();
        assert!(parse_community(&serde_json::to_vec(&p).unwrap()).is_ok());
        for (field, val) in [
            ("id", json!("cast")),
            ("api", json!(2)),
            ("size_bytes", json!(MAX_PACKAGE + 1)),
            ("uses", json!({"player":"bogus"})),
            ("web", json!("web/missing")),
            ("entry", json!({"linux-x64":"README.md"})),
            ("permissions", json!([{"name":"root","why":"no"}])),
            ("permissions", json!([{"name":"player.read","why":" "}])),
            ("provides", json!(["engine"])),
        ] {
            let mut invalid = p.clone();
            invalid[field] = val;
            assert!(
                parse_community(&serde_json::to_vec(&invalid).unwrap()).is_err(),
                "{field}"
            );
        }
        assert!(parse_community(&vec![b' '; MAX_MANIFEST + 1]).is_err());
    }
    #[test]
    fn file_conflicts() {
        for path in [
            "readme.MD",
            "README.md/child",
            "addon.json",
            "../oops",
            "bin",
            "web/con.exe",
        ] {
            let mut p = fixture();
            p["files"][path] = p["files"]["icon.png"].clone();
            assert!(
                parse_community(&serde_json::to_vec(&p).unwrap()).is_err(),
                "{path}"
            );
        }
    }
}
