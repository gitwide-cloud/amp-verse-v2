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

#[derive(Clone, Deserialize, Serialize, Debug, ts_rs::TS)]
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
#[derive(Clone, Deserialize, Serialize, Debug, ts_rs::TS)]
pub struct SkinPart {
    pub name: String,
    pub about: String,
}
pub const SKIN_TOKENS: &str = include_str!("../../../../ui/api/skin-tokens.txt");

#[derive(Clone, Deserialize, Serialize, Debug, ts_rs::TS)]
pub struct SkinToken {
    pub name: String,
    pub from: String,
}
#[derive(Deserialize, Serialize, Debug)]
pub struct Package {
    #[serde(skip)]
    pub warnings: Vec<String>,
    pub api: u32,
    pub id: EngineId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_letter: Option<String>,
    pub title: String,
    pub version: String,
    pub publisher: Publisher,
    pub description: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub contributes: BTreeMap<String, Vec<serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skin_parts: Vec<SkinPart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skin_tokens: Vec<SkinToken>,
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

pub(crate) fn valid_letter(value: &str) -> bool {
    (1..=2).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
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
    parse_manifest(bytes, None)
}

pub(crate) fn parse_manifest(
    bytes: &[u8],
    official: Option<&str>,
) -> Result<Package, &'static str> {
    if bytes.len() > MAX_MANIFEST {
        return Err("Manifest exceeds 64 KiB");
    }
    let package: Package =
        serde_json::from_slice(bytes).map_err(|_| "Check the fields in addon.json")?;
    if let Some(expected) = official {
        if package.id.is_community() || package.id.as_str() != expected {
            return Err("This add-on's files don't match");
        }
    } else if !package.id.is_community() {
        return Err("Community add-ons need a community.publisher.name ID");
    }
    package.validate()?;
    Ok(package)
}

impl Package {
    fn validate(&self) -> Result<(), &'static str> {
        if self
            .icon_letter
            .as_deref()
            .is_some_and(|v| !valid_letter(v))
        {
            return Err("icon_letter must be one or two letters or digits");
        }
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
            || self
                .provides
                .iter()
                .any(|kind| !matches!(kind.as_str(), "engine" | "screen" | "screen.web"))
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
        let mut aliases = HashSet::new();
        for token in &self.skin_tokens {
            let source = token.from.strip_prefix("on:").unwrap_or(&token.from);
            if !SKIN_TOKENS.lines().any(|key| key == source)
                || token.name.starts_with("--amp-")
                || !token.name.strip_prefix("--").is_some_and(|suffix| {
                    !suffix.is_empty()
                        && suffix
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                })
                || !aliases.insert(&token.name)
            {
                return Err(
                    "Use a unique custom CSS variable outside --amp- and a listed skin token source",
                );
            }
        }
        let mut parts = HashSet::new();
        for part in &self.skin_parts {
            let name = &part.name;
            if name.len() > 31
                || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || part.about.trim().is_empty()
                || !parts.insert(name)
            {
                return Err("Give each skin part a unique lowercase name and description");
            }
        }
        self.validate_contributions()
    }

    fn validate_contributions(&self) -> Result<(), &'static str> {
        use amp_api::contributions::*;
        use serde_json::from_value;
        for (point, items) in &self.contributes {
            let owner = match point.as_str() {
                "dj.filters" | "dj.stems" => "dj",
                "library.actions" | "library.views" => "library",
                "player.outputs" | "music.views" => "player",
                "settings.sections" => "ui",
                "downloader.sources" => "downloader",
                "cast.services" => "cast",
                _ => return Err("Unknown extension point in contributes"),
            };
            let mut ids = HashSet::new();
            for item in items {
                let invalid = "Check contribution fields against the extension point schema";
                let (id, label, engine, methods) = match point.as_str() {
                    "dj.filters" => {
                        let f: FilterContribution =
                            from_value(item.clone()).map_err(|_| invalid)?;
                        let mut params = HashSet::new();
                        for p in &f.params {
                            if p.id.trim().is_empty()
                                || p.name.trim().is_empty()
                                || !params.insert(&p.id)
                                || !(p.min..=p.max).contains(&p.default)
                            {
                                return Err(
                                    "Use unique filter parameter IDs and defaults within range",
                                );
                            }
                        }
                        (f.id, f.name, f.engine, vec![f.method])
                    }
                    "dj.stems" => {
                        let s: StemContribution = from_value(item.clone()).map_err(|_| invalid)?;
                        let parts: HashSet<_> = s.parts.iter().collect();
                        if parts.len() < 2
                            || parts.len() != s.parts.len()
                            || s.parts.iter().any(|p| p.trim().is_empty())
                        {
                            return Err("List at least two distinct stem parts");
                        }
                        (s.id, s.name, s.engine, vec![s.method])
                    }
                    "library.actions" => {
                        let a: LibraryAction = from_value(item.clone()).map_err(|_| invalid)?;
                        (a.id, a.label, a.engine, vec![a.method])
                    }
                    "downloader.sources" | "cast.services" => {
                        let s: ServiceContribution =
                            from_value(item.clone()).map_err(|_| invalid)?;
                        let required: &[&str] = if owner == "cast" {
                            &[
                                "service.discover",
                                "service.start",
                                "service.stop",
                                "service.set_volume",
                                "service.set_delay",
                            ]
                        } else {
                            &["source.search", "source.resolve", "source.fetch"]
                        };
                        (
                            s.id,
                            s.name,
                            s.engine,
                            required.iter().map(|s| s.to_string()).collect(),
                        )
                    }
                    _ => {
                        let v: ViewContribution = from_value(item.clone()).map_err(|_| invalid)?;
                        (v.id, v.name, v.engine, vec![v.method])
                    }
                };
                if id.trim().is_empty() || label.trim().is_empty() || !ids.insert(id) {
                    return Err("Use a unique contribution ID and a visible name or label");
                }
                if engine != self.id {
                    return Err("Contributions must target this add-on's engine");
                }
                for method in methods {
                    if !self
                        .exports
                        .iter()
                        .any(|e| e.name == method && e.callers.iter().any(|c| c.as_str() == owner))
                    {
                        return Err(
                            "Export each contribution method and allow its owning engine as a caller",
                        );
                    }
                }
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

#[cfg(test)]
mod contribution_tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn skin_aliases_accept_only_contract_sources_and_safe_names() {
        let mut p = tests::fixture();
        let token = json!({"name":"--ink","from":"on:--amp-panel"});
        p["skin_tokens"] = json!([token,{"name":"--hot","from":"--amp-danger"}]);
        assert_eq!(check(&p).unwrap().skin_tokens.len(), 2);
        p["skin_tokens"] = json!([token, token]);
        assert!(check(&p).is_err());
        for bad in ["--amp-panel", "--", "--demo;", "color", "--x{}"] {
            p["skin_tokens"] = json!([{"name":bad,"from":"--amp-panel"}]);
            assert!(check(&p).is_err());
        }
        for bad in ["--amp-unknown", "on:on:--amp-panel", "--amp-hold-ms"] {
            p["skin_tokens"] = json!([{"name":"--custom","from":bad}]);
            assert!(check(&p).is_err());
        }
    }

    #[test]
    fn skin_parts_are_unique_and_safe_for_selectors() {
        let mut p = tests::fixture();
        assert!(
            serde_json::to_value(check(&p).unwrap())
                .unwrap()
                .get("skin_parts")
                .is_none()
        );
        let part = json!({"name":"clock-2","about":"Corner clock"});
        p["skin_parts"] = json!([part]);
        assert_eq!(check(&p).unwrap().skin_parts[0].name, "clock-2");
        p["skin_parts"] = json!([part, part]);
        assert!(check(&p).is_err());
        for bad in [
            "",
            "2face",
            "Clock",
            "a:b",
            "clock]",
            "a_b",
            &"x".repeat(32),
        ] {
            p["skin_parts"] = json!([{"name":bad,"about":"Clock"}]);
            assert!(check(&p).is_err());
        }
        p["skin_parts"] = json!([{"name":"clock","about":" "}]);
        assert!(check(&p).is_err());
    }

    #[test]
    fn launcher_letters() {
        let mut p = tests::fixture();
        for label in ["K", "DJ", "9A"] {
            p["icon_letter"] = json!(label);
            assert_eq!(check(&p).unwrap().icon_letter.as_deref(), Some(label));
        }
        for label in ["", "<b>", "ABC", "A!", " A"] {
            p["icon_letter"] = json!(label);
            assert_eq!(
                check(&p).unwrap_err(),
                "icon_letter must be one or two letters or digits"
            );
        }
    }

    fn check(p: &Value) -> Result<Package, &'static str> {
        parse_community(&serde_json::to_vec(p).unwrap())
    }

    #[test]
    fn contributions_are_scoped_to_the_provider_and_owner() {
        let mut p = tests::fixture();
        p["exports"] = json!([{"name":"apply","params":{},"reply":{},"callers":["dj"]}]);
        p["contributes"] = json!({"dj.filters":[{"id":"robot","name":"Robot","engine":p["id"],"method":"apply","group":"voice","momentary":true,"params":[{"id":"amount","name":"Amount","min":0,"max":100,"default":25,"unit":"%"}]}]});
        let valid = check(&p).unwrap();
        assert_eq!(
            serde_json::to_value(valid).unwrap()["contributes"],
            p["contributes"]
        );
        for (path, value) in [
            ("/exports/0/callers", json!(["library"])),
            ("/contributes/dj.filters/0/engine", json!("player")),
            ("/contributes/dj.filters/0/method", json!("hidden")),
            ("/contributes/dj.filters/0/group", json!("other")),
            ("/contributes/dj.filters/0/params/0/default", json!(101)),
            ("/contributes", json!({"unknown.actions":[]})),
        ] {
            let mut bad = p.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(check(&bad).is_err(), "{path}");
        }
        let duplicate = p["contributes"]["dj.filters"][0].clone();
        p["contributes"]["dj.filters"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        assert!(check(&p).is_err());
    }

    #[test]
    fn services_require_the_complete_owner_contract() {
        for (point, owner, methods) in [
            (
                "cast.services",
                "cast",
                &[
                    "service.discover",
                    "service.start",
                    "service.stop",
                    "service.set_volume",
                    "service.set_delay",
                ][..],
            ),
            (
                "downloader.sources",
                "downloader",
                &["source.search", "source.resolve", "source.fetch"][..],
            ),
        ] {
            let mut p = tests::fixture();
            p["contributes"] =
                json!({(point):[{"id":"service","name":"Fixture","engine":p["id"]}]});
            p["exports"] = methods
                .iter()
                .map(|m| json!({"name":m,"params":{},"reply":{},"callers":[owner]}))
                .collect();
            check(&p).unwrap();
            p["exports"].as_array_mut().unwrap().pop();
            assert!(check(&p).is_err());
        }
    }

    #[test]
    fn views_actions_outputs_and_stems_use_their_own_shapes() {
        let mut p = tests::fixture();
        p["exports"] = json!([{"name":"open","params":{},"reply":{},"callers":["player","library","ui","dj"]}]);
        let view = json!({"id":"extra","name":"Extra","engine":p["id"],"method":"open"});
        p["contributes"] = json!({
            "library.views":[view],"music.views":[view],"settings.sections":[view],"player.outputs":[view],
            "library.actions":[{"id":"open","label":"Open","engine":p["id"],"method":"open","applies_to":"song"}],
            "dj.stems":[{"id":"split","name":"Split","parts":["vocals","drums","bass","melody"],"engine":p["id"],"method":"open"}]
        });
        check(&p).unwrap();
        p["contributes"]["library.actions"][0]["applies_to"] = json!("device");
        assert!(check(&p).is_err());
        p["contributes"]["library.actions"] = json!([]);
        p["contributes"]["dj.stems"][0]["parts"] = json!(["vocals", "vocals"]);
        assert!(check(&p).is_err());
    }
}
