//! The standalone host intentionally clears PATH and the usual temp variables.
//! Only OS installation roots are eligible. Never search the package, book
//! directory, add-on data folder, working directory or a supplied search path.
use std::{
    fs,
    path::{Path, PathBuf},
};

#[cfg(windows)]
fn install_roots() -> Vec<PathBuf> {
    use winreg::{
        RegKey,
        enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY},
    };
    let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion",
        KEY_READ | KEY_WOW64_64KEY,
    ) else {
        return Vec::new();
    };
    ["ProgramFilesDir", "ProgramFilesDir (x86)"].into_iter()
        .filter_map(|name| key.get_value::<String, _>(name).ok().map(PathBuf::from))
        .filter(|root| {
            use std::path::{Component, Prefix};
            matches!(root.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        })
        .collect()
}

#[cfg(not(windows))]
fn install_roots() -> Vec<PathBuf> {
    let roots = [
        "/usr",
        "/usr/local",
        #[cfg(target_os = "macos")]
        "/opt/homebrew",
    ];
    roots.into_iter().map(PathBuf::from).collect()
}

#[cfg(windows)]
const BINARY: &str = r"Tesseract-OCR\tesseract.exe";
#[cfg(not(windows))]
const BINARY: &str = "bin/tesseract";

fn installed(root: &Path) -> Option<PathBuf> {
    if !root.is_absolute() {
        return None;
    }
    let candidate = root.join(BINARY);
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        for item in [root, candidate.parent()?, &candidate] {
            if fs::symlink_metadata(item).ok()?.file_attributes() & 0x400 != 0 {
                return None;
            }
        }
        candidate.is_file().then_some(candidate)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let root = root.canonicalize().ok()?;
        let path = candidate.canonicalize().ok()?;
        let meta = fs::metadata(&path).ok()?;
        if !path.starts_with(&root) || !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
            return None;
        }
        for entry in path
            .ancestors()
            .take_while(|entry| entry.starts_with(&root))
        {
            if fs::metadata(entry).ok()?.permissions().mode() & 0o002 != 0 {
                return None;
            }
        }
        Some(path)
    }
}

pub(super) fn find() -> Option<PathBuf> {
    install_roots()
        .into_iter()
        .find_map(|root| installed(&root))
}

pub(super) fn workspace(data: Option<PathBuf>) -> std::io::Result<tempfile::TempDir> {
    match data {
        Some(path) if path.is_absolute() && path.is_dir() => {
            tempfile::Builder::new().prefix("ocr-").tempdir_in(path)
        }
        Some(_) => Err(std::io::ErrorKind::InvalidInput.into()),
        None => tempfile::tempdir(),
    }
}

pub(super) fn command(exe: &Path, dir: &Path) -> std::process::Command {
    let mut cmd = amp_process::command(exe);
    cmd.env_clear()
        .current_dir(dir)
        .args(["page.png", "out"])
        .env("OMP_THREAD_LIMIT", "1")
        .env("TEMP", dir)
        .env("TMP", dir)
        .env("TMPDIR", dir);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let mut buf = [0u16; 32768];
        // SAFETY: the binding uses the full writable slice size.
        let len = unsafe {
            windows::Win32::System::SystemInformation::GetWindowsDirectoryW(Some(&mut buf))
        } as usize;
        if len > 0 && len < buf.len() {
            let root = std::ffi::OsString::from_wide(&buf[..len]);
            cmd.env("SystemRoot", &root).env("windir", root);
        }
        if let Some(folder) = exe.parent() {
            let data = folder.join("tessdata");
            if data.join("eng.traineddata").is_file() {
                cmd.arg("--tessdata-dir").arg(data);
            }
        }
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_with_cleared_environment() {
        if let Some(root) = std::env::var_os("AMP_OCR_FIXTURE") {
            assert!(std::env::var_os("PATH").is_none());
            let binary = installed(Path::new(&root)).unwrap();
            let dir = workspace(std::env::var_os("AMP_ADDON_DATA").map(Into::into)).unwrap();
            let cmd = command(&binary, dir.path());
            assert_eq!(cmd.get_program(), binary.as_os_str());
            assert_eq!(cmd.get_current_dir(), Some(dir.path()));
            assert!(
                cmd.get_envs()
                    .all(|(k, _)| k != "PATH" && k != "AMP_ADDON_DATA")
            );
            return;
        }
        let fixture = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let program = fixture.path().join(BINARY);
        fs::create_dir(program.parent().unwrap()).unwrap();
        fs::write(&program, b"fixture").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Launch only the Rust test harness. The dummy executable is never run.
        let output = amp_process::command(std::env::current_exe().unwrap())
            .env_clear()
            .env("AMP_ADDON_ID", "lab")
            .env("AMP_ADDON_API", "1")
            .env("AMP_ADDON_DATA", data.path())
            .env("AMP_OCR_FIXTURE", fixture.path())
            .args([
                "--exact",
                "document::ocr_tool::tests::discovery_with_cleared_environment",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed")
        );
        assert_eq!(fs::read_dir(data.path()).unwrap().count(), 0);
    }

    #[test]
    fn discovers_only_an_installed_program() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let binary = root.join(BINARY);
        fs::write(root.join(binary.file_name().unwrap()), b"decoy").unwrap();
        assert!(installed(root).is_none());
        assert!(installed(Path::new(".")).is_none());
        fs::create_dir(binary.parent().unwrap()).unwrap();
        fs::write(&binary, b"fixture").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(installed(root).is_none());
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(
            installed(root).unwrap().canonicalize().unwrap(),
            binary.canonicalize().unwrap()
        );
    }
    #[test]
    fn addon_workspace_is_private_to_one_job_and_removed() {
        let root = tempfile::tempdir().unwrap();
        let path = {
            let temp = workspace(Some(root.path().into())).unwrap();
            assert_eq!(temp.path().parent(), Some(root.path()));
            fs::write(temp.path().join("page.png"), b"fixture").unwrap();
            temp.path().to_path_buf()
        };
        assert!(!path.exists());
        assert!(workspace(Some(PathBuf::from("."))).is_err());
    }
}
