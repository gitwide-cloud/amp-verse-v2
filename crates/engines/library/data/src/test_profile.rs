//! Keeps test runs out of the real user profile.
//!
//! Settings, device identity, add-ons and work queues are found through the
//! user's profile folders. Tests that only use temporary music would otherwise
//! still read and write the owner's real ones. Each crate's tests call
//! [`isolate`] once at start-up (see `#[ctor::ctor]` in its root module).

/// Variables the apps read their state folders from, and where each points.
const FOLDERS: &[(&str, &str)] = &[
    ("AMP_DEVICE_CONFIG_DIR", "device"),
    ("AMP_VERSE_CONFIG_DIR", "settings"),
    ("AMP_CAST_CONFIG_DIR", "server"),
    ("APPDATA", "AppData/Roaming"),
    ("LOCALAPPDATA", "AppData/Local"),
    ("USERPROFILE", "home"),
    ("HOME", "home"),
    ("XDG_CONFIG_HOME", "home/.config"),
    ("XDG_DATA_HOME", "home/.local/share"),
    ("XDG_CACHE_HOME", "home/.cache"),
    ("XDG_STATE_HOME", "home/.local/state"),
];

/// Points every profile folder at a fresh temporary directory for this process.
#[doc(hidden)]
pub fn isolate() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        let root = std::env::temp_dir().join(format!(
            "amp-test-profile-{}-{}",
            std::process::id(),
            crate::coordination::now().unwrap_or_default()
        ));
        for (name, relative) in FOLDERS {
            let folder = root.join(relative);
            let _ = std::fs::create_dir_all(&folder);
            // SAFETY: runs once from a start-up hook, before any test thread exists.
            unsafe { std::env::set_var(name, folder) };
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn tests_never_see_the_real_profile() {
        let temp = std::env::temp_dir();
        for (name, _) in super::FOLDERS {
            let value = std::path::PathBuf::from(std::env::var_os(name).unwrap());
            assert!(value.starts_with(&temp), "{name} = {}", value.display());
        }
    }
}
