//! Local-only cold migration. Never expose the server's private identity through the API.
use age::secrecy::SecretString;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const ROOTS: [&str; 3] = ["settings.json", "engines", "secrets"];
const MARKER: &str = "restore-incomplete";
const MAGIC: &[u8] = b"AMP-SERVER-1\n";

pub fn lock(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("migration.lock"))?;
    file.try_lock()
        .map_err(|_| io::Error::other("Close the other AMP server first."))?;
    if dir.join(MARKER).try_exists()? {
        return Err(io::Error::other(
            "Incomplete restore. Check restore-incomplete before restarting.",
        ));
    }
    Ok(file)
}

fn valid(name: &str) -> bool {
    (name == "settings.json" || name.starts_with("engines/") || name.starts_with("secrets/"))
        && name.len() <= 4096
        && name.split('/').all(|s| {
            !s.is_empty()
                && !s.ends_with(['.', ' '])
                && !s.contains(['\\', ':', '\0'])
                && !s.chars().any(char::is_control)
        })
}

fn check(dir: &Path) -> io::Result<()> {
    for key in [
        "secrets/server-tls/identity.json",
        "engines/server/devices.sqlite3",
    ] {
        if !dir.join(key).is_file() || fs::metadata(dir.join(key))?.len() == 0 {
            return Err(io::Error::other(format!(
                "Missing {key}. Start and configure the server before backup."
            )));
        }
    }
    if !dir.join("engines/library").is_dir() {
        return Err(io::Error::other("Missing library data."));
    }
    Ok(())
}

fn pack(dir: &Path, name: &str, out: &mut impl Write) -> io::Result<()> {
    let path = dir.join(name);
    let m = fs::symlink_metadata(&path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("Cannot back up a junction or link."));
        }
    }
    if m.is_dir() {
        for item in fs::read_dir(path)? {
            let file = item?
                .file_name()
                .into_string()
                .map_err(|_| io::Error::other("Invalid file name"))?;
            if file.ends_with("-shm")
                || matches!(file.as_str(), "cache" | "tmp" | "stream-variants")
            {
                continue;
            }
            let child = format!("{name}/{file}");
            if !valid(&child) {
                return Err(io::Error::other("Invalid backup path"));
            }
            pack(dir, &child, out)?;
        }
    } else {
        if !m.is_file() || !valid(name) {
            return Err(io::Error::other("Unsupported backup entry"));
        }
        let mut file = File::open(path)?;
        out.write_all(&(name.len() as u32).to_le_bytes())?;
        out.write_all(name.as_bytes())?;
        out.write_all(&m.len().to_le_bytes())?;
        if io::copy(&mut file, out)? != m.len() {
            return Err(io::Error::other("Server data changed during backup"));
        }
    }
    Ok(())
}

pub fn backup_destination<'a>(dir: &Path, path: &'a Path) -> io::Result<&'a Path> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if parent.canonicalize()?.starts_with(dir.canonicalize()?) {
        return Err(io::Error::other(
            "Choose a location outside the server profile.",
        ));
    }
    if path.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Choose a new filename. AMP keeps existing backups.",
        ));
    }
    Ok(parent)
}

fn backup(dir: &Path, path: &Path, key: SecretString) -> io::Result<()> {
    check(dir)?;
    let parent = backup_destination(dir, path)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let mut out = age::Encryptor::with_user_passphrase(key).wrap_output(tmp.as_file_mut())?;
    out.write_all(MAGIC)?;
    for name in ROOTS {
        if dir.join(name).try_exists()? {
            pack(dir, name, &mut out)?
        }
    }
    out.write_all(&0u32.to_le_bytes())?;
    out.finish()?.sync_all()?;
    tmp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

fn unpack(mut input: impl Read, stage: &Path) -> io::Result<()> {
    let bad = || io::Error::other("Invalid or incomplete server backup.");
    let mut magic = [0; MAGIC.len()];
    input.read_exact(&mut magic)?;
    if magic != MAGIC {
        return Err(bad());
    }
    loop {
        let mut n = [0; 4];
        input.read_exact(&mut n)?;
        let len = u32::from_le_bytes(n);
        if len == 0 {
            break;
        }
        if len > 4096 {
            return Err(bad());
        }
        let mut name = vec![0; len as usize];
        input.read_exact(&mut name)?;
        let name = String::from_utf8(name).map_err(|_| bad())?;
        if !valid(&name) {
            return Err(bad());
        }
        let path = stage.join(name);
        let mut size = [0; 8];
        input.read_exact(&mut size)?;
        let size = u64::from_le_bytes(size);
        fs::create_dir_all(path.parent().ok_or_else(bad)?)?;
        let mut file = File::create_new(path)?;
        if io::copy(&mut input.by_ref().take(size), &mut file)? != size {
            return Err(bad());
        }
        file.sync_all()?;
    }
    if input.read(&mut [0])? != 0 {
        return Err(bad());
    }
    check(stage)
}

fn restore(dir: &Path, path: &Path, key: SecretString, maps: &str) -> io::Result<PathBuf> {
    let decryptor = age::Decryptor::new(File::open(path)?).map_err(io::Error::other)?;
    let identity = age::scrypt::Identity::new(key);
    let input = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|_| io::Error::other("Wrong passphrase or damaged backup."))?;
    let stage = tempfile::Builder::new()
        .prefix("restore-")
        .tempdir_in(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(stage.path(), fs::Permissions::from_mode(0o700))?;
    }
    unpack(input, stage.path())?;
    crate::remap::apply(stage.path(), maps).map_err(io::Error::other)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in ["engines", "secrets", "settings.json"] {
            let p = stage.path().join(name);
            if p.try_exists()? {
                fs::set_permissions(
                    &p,
                    fs::Permissions::from_mode(if p.is_dir() { 0o700 } else { 0o600 }),
                )?;
            }
        }
    }
    let old = tempfile::Builder::new()
        .prefix("previous-")
        .tempdir_in(dir)?
        .keep();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&old, fs::Permissions::from_mode(0o700))?;
    }
    let marker = dir.join(MARKER);
    fs::write(
        &marker,
        format!(
            "Previous data in {}\nIncoming data in {}",
            old.display(),
            stage.path().display()
        ),
    )?;
    let mut moves = Vec::new();
    for name in ROOTS {
        for (from, to) in [
            (dir.join(name), old.join(name)),
            (stage.path().join(name), dir.join(name)),
        ] {
            match fs::rename(&from, &to) {
                Ok(()) => moves.push((from, to)),
                Err(e)
                    if e.kind() == io::ErrorKind::NotFound
                        && (name == "settings.json" || from == dir.join(name)) =>
                {
                    continue;
                }
                Err(e) => {
                    for (src, dst) in moves.into_iter().rev() {
                        fs::rename(dst, src)?
                    }
                    fs::remove_file(marker)?;
                    return Err(e);
                }
            }
        }
    }
    fs::remove_file(marker)?;
    Ok(old)
}

pub fn run(
    dir: &Path,
    path: &Path,
    password: String,
    import: bool,
    maps: &str,
) -> io::Result<String> {
    if password.chars().count() < 12 {
        return Err(io::Error::other("Use at least 12 characters."));
    }
    let key = SecretString::from(password);
    if import {
        let old = restore(dir, path, key, maps)?;
        Ok(format!(
            "Restored. Previous data is in {}. Keep the old server stopped.",
            old.display()
        ))
    } else {
        backup(dir, path, key)?;
        Ok(format!(
            "Backup saved to {}. Keep the passphrase separately.",
            path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cold_move() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("test.age");
        let key = || "correct horse battery".to_string();
        let _guard = lock(a.path()).unwrap();
        assert!(lock(a.path()).is_err());
        for root in [a.path(), b.path()] {
            for name in [
                "secrets/server-tls/identity.json",
                "secrets/server-tls/iroh.seed",
                "engines/server/devices.sqlite3",
                "engines/library/music-index.sqlite",
                "engines/remote/household.json",
                "settings.json",
            ] {
                let p = root.join(name);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, if root == a.path() { name } else { "original" }).unwrap();
            }
        }
        assert!(backup_destination(a.path(), &a.path().join("inside.age")).is_err());
        assert_eq!(backup_destination(a.path(), &path).unwrap(), out.path());
        run(a.path(), &path, key(), false, "").unwrap();
        assert_eq!(
            backup_destination(a.path(), &path).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(run(b.path(), &path, "wrong passphrase".into(), true, "").is_err());
        assert_eq!(
            fs::read_to_string(b.path().join("settings.json")).unwrap(),
            "original"
        );
        run(b.path(), &path, key(), true, "").unwrap();
        for name in [
            "secrets/server-tls/identity.json",
            "secrets/server-tls/iroh.seed",
            "engines/server/devices.sqlite3",
            "engines/library/music-index.sqlite",
            "engines/remote/household.json",
            "settings.json",
        ] {
            assert_eq!(fs::read_to_string(b.path().join(name)).unwrap(), name);
        }
        let mut bytes = fs::read(&path).unwrap();
        bytes.pop();
        fs::write(&path, bytes).unwrap();
        fs::write(b.path().join("settings.json"), "keep").unwrap();
        assert!(run(b.path(), &path, key(), true, "").is_err());
        assert_eq!(
            fs::read_to_string(b.path().join("settings.json")).unwrap(),
            "keep"
        );
        assert!(!valid("engines/../escape"));
    }
}
