//! Only Android's external storage uses the Bookshelf UID's selected trees.
//! App-private downloads and other platforms retain ordinary filesystem I/O.
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

#[cfg(target_os = "android")]
type Bridge = fn(&str, &str) -> Option<String>;
#[cfg(target_os = "android")]
static BOOK_TREE: std::sync::OnceLock<Bridge> = std::sync::OnceLock::new();
#[cfg(target_os = "android")]
pub fn set_book_tree(callback: Bridge) {
    let _ = BOOK_TREE.set(callback);
}

#[cfg(target_os = "android")]
fn query(path: &Path, operation: &str) -> io::Result<Option<String>> {
    if !path.starts_with("/storage") {
        return Ok(None);
    }
    let path = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    let result = BOOK_TREE
        .get()
        .and_then(|callback| callback(path, operation))
        .ok_or(io::ErrorKind::PermissionDenied)?;
    Ok((!result.is_empty()).then_some(result))
}

#[cfg(target_os = "android")]
pub fn root(path: &Path) -> io::Result<PathBuf> {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
        || query(path, "check")?.is_none()
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(path.to_owned())
}

#[cfg(not(target_os = "android"))]
pub fn root(path: &Path) -> io::Result<PathBuf> {
    let root = path.canonicalize()?;
    if !root.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    Ok(root)
}

#[cfg(target_os = "android")]
pub fn release(path: &Path) {
    let _ = query(path, "release");
}

pub fn open(path: &Path) -> io::Result<File> {
    #[cfg(target_os = "android")]
    if let Some(value) = query(path, "open")? {
        use std::os::fd::FromRawFd;
        let fd = value
            .parse::<i32>()
            .ok()
            .filter(|n| *n >= 0)
            .ok_or(io::ErrorKind::InvalidData)?;
        // SAFETY: only the private BookFolderActivity.access callback returns
        // a fresh owned descriptor from ParcelFileDescriptor.detachFd().
        return Ok(unsafe { File::from_raw_fd(fd) });
    }
    File::open(path)
}

#[cfg(any(target_os = "android", test))]
fn children(dir: &Path, input: &str) -> io::Result<Vec<(PathBuf, bool)>> {
    let rows: Vec<(String, bool)> = serde_json::from_str(input)?;
    rows.into_iter()
        .map(|(name, folder)| {
            let child = Path::new(&name);
            if name.contains(['/', '\\', '\0']) || child.file_name() != Some(child.as_os_str()) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok((dir.join(child), folder))
        })
        .collect()
}

pub fn entries(dir: &Path) -> io::Result<Vec<(PathBuf, bool)>> {
    #[cfg(target_os = "android")]
    if let Some(rows) = query(dir, "list")? {
        return children(dir, &rows);
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() || ty.is_file() {
            out.push((entry.path(), ty.is_dir()));
        }
    }
    Ok(out)
}

#[cfg(test)]
#[test]
fn selected_folder_accepts_wrapped_audio_and_rejects_escape() {
    let root = Path::new("/storage/emulated/0/Books");
    let files = children(root, r#"[["One",true],["02.mp3.download",false]]"#).unwrap();
    assert_eq!(
        files,
        vec![
            (root.join("One"), true),
            (root.join("02.mp3.download"), false)
        ]
    );
    for bad in ["", ".", "..", "/other", "a/b", "x\\y", "x\0z"] {
        assert!(children(root, &serde_json::json!([[bad, false]]).to_string()).is_err());
    }
}
