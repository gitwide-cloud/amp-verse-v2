//! Where a server's music lives on the network, so clients that can reach the
//! same share can read it directly instead of streaming.
//!
//! A server advertises its locations as UNC paths (`\\nas\share\music`), from
//! its own root or from `AMP_SHARED_MUSIC_PATH`. A client turns each into
//! paths it can open (the UNC path itself, or a local mount of that share) and
//! only uses one whose library identity matches the server's.
use std::path::{Path, PathBuf};

/// Extra locations set by the server owner, separated by `;`.
pub const SHARED_PATH_ENV: &str = "AMP_SHARED_MUSIC_PATH";

/// Locations a server should advertise for `root`.
pub fn advertised(root: &Path) -> Vec<String> {
    let configured = std::env::var(SHARED_PATH_ENV).unwrap_or_default();
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    advertised_with(root, &configured, &mounts)
}

pub fn advertised_with(root: &Path, configured: &str, mounts: &str) -> Vec<String> {
    let mut out: Vec<String> = configured
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let text = root.to_string_lossy();
    if let Some(unc) = as_unc(&text) {
        out.push(unc);
    } else if let Some(unc) = mounted_share(&text, mounts) {
        out.push(unc);
    }
    out.dedup();
    out.truncate(8);
    out
}

/// Normalizes `\\host\share\...`, `\\?\UNC\host\share\...` and `//host/share/...`.
pub fn as_unc(path: &str) -> Option<String> {
    let rest = path
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| path.strip_prefix(r"\\"))
        .or_else(|| path.strip_prefix("//"))?;
    let parts: Vec<&str> = rest.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 || parts[0] == "?" || parts[0] == "." {
        return None;
    }
    Some(format!(r"\\{}", parts.join(r"\")))
}

/// For a Linux path under a CIFS/SMB mount, the UNC path of the same folder.
fn mounted_share(path: &str, mounts: &str) -> Option<String> {
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let source = fields.next()?;
            let point = unescape(fields.next()?);
            let kind = fields.next()?;
            matches!(kind, "cifs" | "smb3" | "smbfs").then_some((source, point))
        })
        .filter(|(_, point)| within(path, point))
        .max_by_key(|(_, point)| point.len())
        .and_then(|(source, point)| {
            let share = as_unc(&unescape(source))?;
            let rest = path[point.len()..].trim_start_matches('/');
            Some(if rest.is_empty() {
                share
            } else {
                format!(r"{share}\{}", rest.replace('/', r"\"))
            })
        })
}

/// Paths on this computer that may hold an advertised location.
pub fn candidates(advertised: &str) -> Vec<PathBuf> {
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    candidates_with(advertised, &mounts)
}

pub fn candidates_with(advertised: &str, mounts: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(unc) = as_unc(advertised) else {
        // A plain path the owner configured (for example a shared mount point).
        if !advertised.trim().is_empty() {
            out.push(PathBuf::from(advertised.trim()));
        }
        return out;
    };
    if cfg!(windows) {
        out.push(PathBuf::from(&unc));
    }
    let wanted = unc.to_ascii_lowercase();
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        let (Some(source), Some(point), Some(kind)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if !matches!(kind, "cifs" | "smb3" | "smbfs") {
            continue;
        }
        let Some(share) = as_unc(&unescape(source)) else {
            continue;
        };
        let share = share.to_ascii_lowercase();
        if wanted == share {
            out.push(PathBuf::from(unescape(point)));
        } else if let Some(rest) = wanted.strip_prefix(&format!(r"{share}\")) {
            // Keep the advertised letter case for the sub-folder.
            let rest = &unc[unc.len() - rest.len()..];
            out.push(PathBuf::from(unescape(point)).join(rest.replace('\\', "/")));
        }
    }
    out
}

/// The first candidate whose library identity matches `library_id`.
pub fn reachable(advertised: &[String], library_id: &str) -> Option<PathBuf> {
    advertised
        .iter()
        .flat_map(|location| candidates(location))
        .find(|path| {
            path.is_dir()
                && crate::coordination::existing_library_id(path).is_some_and(|id| id == library_id)
        })
}

fn within(path: &str, point: &str) -> bool {
    point == "/"
        || path == point
        || path
            .strip_prefix(point)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// /proc/mounts escapes spaces and a few other characters as octal.
fn unescape(field: &str) -> String {
    field
        .replace(r"\040", " ")
        .replace(r"\011", "\t")
        .replace(r"\134", r"\")
}

#[cfg(test)]
mod tests {
    use super::*;
    const MOUNTS: &str = "\
/dev/sda1 / ext4 rw 0 0
//nas/music /mnt/nas\\040music cifs rw 0 0
//nas/music/dj /mnt/dj cifs rw 0 0
nas:/export /mnt/nfs nfs4 rw 0 0
";

    #[test]
    fn unc_forms_normalize() {
        assert_eq!(as_unc(r"\\nas\music\A").as_deref(), Some(r"\\nas\music\A"));
        assert_eq!(
            as_unc(r"\\?\UNC\nas\music").as_deref(),
            Some(r"\\nas\music")
        );
        assert_eq!(as_unc("//nas/music/").as_deref(), Some(r"\\nas\music"));
        assert_eq!(as_unc(r"\\nas"), None);
        assert_eq!(as_unc(r"\\?\C:\music"), None);
        assert_eq!(as_unc("/mnt/music"), None);
    }

    #[test]
    fn server_advertises_its_share() {
        assert_eq!(
            advertised_with(Path::new(r"\\?\UNC\nas\music\Library"), "", ""),
            [r"\\nas\music\Library"]
        );
        assert_eq!(
            advertised_with(Path::new("/mnt/nas music/Library"), "", MOUNTS),
            [r"\\nas\music\Library"]
        );
        // The deepest mount wins.
        assert_eq!(
            advertised_with(Path::new("/mnt/dj/sets"), "", MOUNTS),
            [r"\\nas\music\dj\sets"]
        );
        assert!(advertised_with(Path::new("/home/me/music"), "", MOUNTS).is_empty());
        assert!(advertised_with(Path::new("/mnt/nfs/music"), "", MOUNTS).is_empty());
        assert_eq!(
            advertised_with(Path::new("/srv/music"), r"\\nas\music; /srv/music ", ""),
            [r"\\nas\music", "/srv/music"]
        );
    }

    #[test]
    fn client_finds_its_own_mount_of_the_share() {
        let found = candidates_with(r"\\NAS\Music\Library", MOUNTS);
        assert!(found.contains(&PathBuf::from("/mnt/nas music/Library")));
        assert!(
            candidates_with(r"\\other\music", MOUNTS)
                .iter()
                .all(|p| p.is_absolute() && cfg!(windows))
        );
        assert_eq!(
            candidates_with("/srv/music", ""),
            [PathBuf::from("/srv/music")]
        );
    }

    #[test]
    fn only_a_folder_with_the_same_library_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        let unknown = [empty.path().to_string_lossy().into_owned()];
        assert!(reachable(&unknown, "any").is_none());
        assert!(
            !empty.path().join("ampdj").exists(),
            "checking must not create a library"
        );
        let id = crate::coordination::library_id(dir.path()).unwrap();
        let location = [dir.path().to_string_lossy().into_owned()];
        assert_eq!(reachable(&location, &id).as_deref(), Some(dir.path()));
        assert!(reachable(&location, "another-library").is_none());
        assert!(reachable(&["/does/not/exist".into()], &id).is_none());
    }
}
