use serde::Deserialize;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u32; 5]);
pub fn version(value: &str) -> Result<Version, String> {
    let value = value.strip_prefix('v').unwrap_or(value);
    let (base, rank, sequence) = if let Some((base, tail)) = value.split_once('-') {
        let (channel, number) = tail.split_once('.').ok_or("Invalid release version")?;
        let rank = match channel {
            "alpha" => 0,
            "beta" => 1,
            "rc" => 2,
            _ => return Err("Unsupported release channel".into()),
        };
        if number.len() > 8 || !number.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Invalid release sequence".into());
        }
        let number = number
            .parse::<u32>()
            .map_err(|_| "Invalid release sequence")?;
        if number == 0 || !tail.ends_with(&format!(".{number}")) {
            return Err("Invalid release sequence".into());
        }
        (base, rank, number)
    } else {
        (value, 3, 0)
    };
    let pieces: Vec<_> = base.split('.').collect();
    if pieces.len() != 3 {
        return Err("Expected a three-part version".into());
    }
    let mut result = [0, 0, 0, rank, sequence];
    for (i, part) in pieces.iter().enumerate() {
        if part.is_empty()
            || part.len() > 8
            || !part.bytes().all(|b| b.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return Err("Invalid version".into());
        }
        result[i] = part.parse().map_err(|_| "Invalid version")?;
    }
    Ok(Version(result))
}
#[derive(Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub digest: Option<String>,
}
#[derive(Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub draft: bool,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
    pub body: Option<String>,
}
pub fn filename(tag: &str, lite: bool) -> String {
    asset_name(tag, lite, cfg!(target_os = "android"))
}
fn asset_name(tag: &str, lite: bool, android: bool) -> String {
    if android {
        return format!("amp-verse-{}-{tag}.apk", if lite { "lite" } else { "full" });
    }
    let edition = if lite { "-Lite" } else { "" };
    format!("AMP-Verse{edition}-{tag}-x64-setup.exe")
}

use super::Edition;
pub fn select(
    releases: &[Release],
    installed: &str,
    edition: Edition,
    alpha: bool,
) -> Result<Option<super::Update>, String> {
    let current = version(installed)?;
    Ok(releases
        .iter()
        .filter_map(|r| {
            let tag = &r.tag_name;
            let v = version(tag).ok()?;
            if r.draft
                || !tag.starts_with("v2.")
                || v <= current
                || r.prerelease != (v.0[3] < 3)
                || (r.prerelease && (!alpha || v.0[3] < current.0[3] && current.0[3] != 3))
            {
                return None;
            }
            let name = match edition {
                Edition::Server => match (std::env::consts::OS, std::env::consts::ARCH) {
                    ("windows", "x86_64") => format!("AMP-Verse-Server-{tag}-x64-setup.exe"),
                    ("linux", "x86_64") => format!("amp-server-{tag}-linux-x86_64.tar.gz"),
                    _ => return None,
                },
                Edition::Lite => filename(tag, true),
                Edition::Full => filename(tag, false),
            };
            let mut assets = r.assets.iter().filter(|a| a.name == name);
            let a = assets.next()?;
            let hash = a.digest.as_ref()?.strip_prefix("sha256:")?;
            if assets.next().is_some()
                || !(1..=super::MAX_INSTALLER).contains(&a.size)
                || hash.len() != 64
                || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            Some((
                v,
                super::Update {
                    tag: tag.clone(),
                    name,
                    size: a.size,
                    sha256: hash.to_ascii_lowercase(),
                    notes: r.body.clone().unwrap_or_default(),
                },
            ))
        })
        .max_by_key(|(v, _)| *v)
        .map(|(_, update)| update))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    fn server_ignores_desktop_packages() {
        let tag = "v2.0.0-alpha.39";
        let mut r = release(tag, true);
        let pick = |r: &Release| {
            super::select(
                std::slice::from_ref(r),
                "2.0.0-alpha.38",
                Edition::Server,
                true,
            )
            .unwrap()
        };
        assert!(pick(&r).is_none());
        let name = if cfg!(windows) {
            format!("AMP-Verse-Server-{tag}-x64-setup.exe")
        } else {
            format!("amp-server-{tag}-linux-x86_64.tar.gz")
        };
        r.assets.push(Asset {
            name: name.clone(),
            size: 100,
            digest: Some(format!("sha256:{}", "b".repeat(64))),
        });
        assert_eq!(pick(&r).unwrap().name, name);
    }
    #[test]
    fn mobile_uses_signed_edition_only() {
        for (lite, expected) in [
            (true, "amp-verse-lite-v2.0.0-alpha.19.apk"),
            (false, "amp-verse-full-v2.0.0-alpha.19.apk"),
        ] {
            assert_eq!(asset_name("v2.0.0-alpha.19", lite, true), expected);
        }
    }
    fn release(tag: &str, pre: bool) -> Release {
        Release {
            tag_name: tag.into(),
            body: None,
            draft: false,
            prerelease: pre,
            assets: vec![Asset {
                name: filename(tag, false),
                size: 42,
                digest: Some(format!("sha256:{}", "a".repeat(64))),
            }],
        }
    }
    fn select(
        releases: &[Release],
        installed: &str,
    ) -> Result<Option<super::super::Update>, String> {
        super::select(releases, installed, false.into(), true)
    }
    #[test]
    fn alpha_is_numeric_edition_specific_and_opt_in() {
        let mut r = release("v2.0.0-alpha.15", true);
        let list = std::slice::from_ref(&r);
        assert!(
            super::select(list, "2.0.0-alpha.9", false.into(), true)
                .unwrap()
                .is_some()
        );
        assert!(
            super::select(list, "2.0.0-alpha.9", false.into(), false)
                .unwrap()
                .is_none()
        );
        assert!(
            super::select(list, "2.0.0-alpha.9", true.into(), true)
                .unwrap()
                .is_none()
        );
        assert!(select(list, "2.0.0-alpha.15").unwrap().is_none());
        r.assets[0].name = filename(&r.tag_name, true);
        assert!(
            super::select(std::slice::from_ref(&r), "2.0.0-alpha.9", true.into(), true)
                .unwrap()
                .is_some()
        );
        r.assets[0].digest = None;
        assert!(
            super::select(&[r], "2.0.0-alpha.9", true.into(), true)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn rc_order_and_stable_promotion() {
        let releases = vec![
            release("v2.1.0-rc.9", true),
            release("v2.1.0-rc.11", true),
            release("v0.3.1", false),
        ];
        assert_eq!(
            select(&releases, "2.1.0-rc.10").unwrap().unwrap().tag,
            "v2.1.0-rc.11"
        );
        assert!(select(&releases, "2.1.0").unwrap().is_none());
        assert_eq!(
            select(&[release("v2.1.0", false)], "2.1.0-rc.11")
                .unwrap()
                .unwrap()
                .tag,
            "v2.1.0"
        );
        assert!(
            select(&[release("v2.2.0-beta.1", true)], "2.1.0-rc.10")
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn drafts_incomplete_and_mislabeled_are_rejected() {
        let mut r = release("v2.1.0-rc.12", true);
        r.draft = true;
        assert!(select(&[r.clone()], "2.1.0-rc.10").unwrap().is_none());
        r.draft = false;
        r.assets.clear();
        assert!(select(&[r], "2.1.0-rc.10").unwrap().is_none());
        assert!(
            select(&[release("v2.1.0-rc.12", false)], "2.1.0-rc.10")
                .unwrap()
                .is_none()
        );
        for s in [
            "../1.1.0",
            "2.1.0-rc.0",
            "2.1.0-rc.01",
            "2.1.0-preview.1",
            "1.01.0",
        ] {
            assert!(version(s).is_err(), "{s}");
        }
    }
}
