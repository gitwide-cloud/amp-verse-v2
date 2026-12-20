//! Library-wide playback target. Reads never create files or change preparation.
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub version: u32,
    pub target_lufs: f64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            target_lufs: super::DEFAULT_TARGET_LUFS,
        }
    }
}
impl Settings {
    pub fn validate(self) -> Result<Self, String> {
        if self.version != 1
            || !self.target_lufs.is_finite()
            || !(-24. ..=-9.).contains(&self.target_lufs)
        {
            return Err("Playback loudness target must be between -24 and -9 LUFS".into());
        }
        Ok(self)
    }
}
pub fn load(root: &Path) -> Result<Settings, String> {
    let file = match std::fs::File::open(root.join("ampdj/playback.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return if root.is_dir() {
                Ok(Settings::default())
            } else {
                Err("Music library is unavailable".into())
            };
        }
        Err(error) => return Err(error.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(4097)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4096 {
        return Err("Playback settings exceed their size limit".into());
    }
    serde_json::from_slice::<Settings>(&bytes)
        .map_err(|e| e.to_string())?
        .validate()
}
/// An explicit user edit uses compare-and-swap, preserving another device's choice.
pub fn save(root: &Path, expected: Settings, next: Settings) -> Result<Settings, String> {
    expected.validate()?;
    next.validate()?;
    if !root.is_dir() {
        return Err("Music library is unavailable".into());
    }
    crate::storage::register(root);
    crate::coordination::directory(&root.join("ampdj"))?;
    let path = root.join("ampdj/playback.json");
    let _lock = crate::coordination::Lock::acquire(&path)?;
    if load(root)? != expected {
        return Err("Playback settings changed on another device. Refresh before saving".into());
    }
    crate::coordination::atomic_write(&path, &next)?;
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reading_default_does_not_create_library_metadata() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(load(root.path()).unwrap(), Settings::default());
        assert!(!root.path().join("ampdj").exists());
    }
    #[test]
    fn saved_target_survives_reopen_and_stale_edits_do_not_overwrite_it() {
        let root = tempfile::tempdir().unwrap();
        let before = Settings::default();
        let next = Settings {
            target_lufs: -16.,
            ..before
        };
        save(root.path(), before, next).unwrap();
        assert_eq!(load(root.path()).unwrap(), next);
        assert_eq!(
            crate::library_commits::kind(&root.path().join("ampdj/playback.json")),
            Some((root.path().into(), crate::library_commits::Kind::Library))
        );
        assert!(
            save(
                root.path(),
                before,
                Settings {
                    target_lufs: -18.,
                    ..before
                }
            )
            .is_err()
        );
        assert_eq!(load(root.path()).unwrap(), next);
    }
    #[test]
    fn invalid_existing_settings_do_not_get_replaced_with_defaults() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("ampdj")).unwrap();
        let path = root.path().join("ampdj/playback.json");
        for bytes in [
            b"{broken".to_vec(),
            br#"{"version":1,"target_lufs":-1}"#.to_vec(),
            vec![b' '; 4097],
        ] {
            std::fs::write(&path, &bytes).unwrap();
            assert!(load(root.path()).is_err());
            assert!(save(root.path(), Settings::default(), Settings::default()).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }
}
