//! Find the per-user Secret Service bus without inheriting any desktop environment.
//! No credentials travel in the environment or over the engine protocol.
use std::{
    env, fs, io,
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        process::CommandExt,
    },
    path::Path,
    process::Command,
};

const BUS: &str = "DBUS_SESSION_BUS_ADDRESS";
const ALLOWED: [&str; 3] = ["AMP_ADDON_ID", "AMP_ADDON_DATA", "AMP_ADDON_API"];

fn bus_address(root: &Path, uid: u32) -> Option<String> {
    let dir = root.join(uid.to_string());
    let info = fs::symlink_metadata(&dir).ok()?;
    if !info.is_dir() || info.uid() != uid || info.mode() & 0o077 != 0 {
        return None;
    }
    let socket = dir.join("bus");
    let info = fs::symlink_metadata(&socket).ok()?;
    if !info.file_type().is_socket() || info.uid() != uid {
        return None;
    }
    Some(format!("unix:path={}", socket.display()))
}

fn command(address: &str) -> Command {
    // /proc/self/exe refers to the already verified binary even if it gets
    // renamed during an update. Keep stdin and stdout for the same handshake.
    let mut child = amp_process::command("/proc/self/exe");
    child.env_clear();
    for key in ALLOWED {
        if let Some(value) = env::var_os(key) {
            child.env(key, value);
        }
    }
    child.env(BUS, address);
    child
}

pub(super) fn prepare() -> io::Result<()> {
    if env::var("AMP_ADDON_ID").as_deref() != Ok("remote") {
        return Ok(());
    }
    let uid = rustix::process::geteuid().as_raw();
    let Some(address) = bus_address(Path::new("/run/user"), uid) else {
        // No private login bus. Keep non-Discord Remote features available.
        return Ok(());
    };
    if env::var(BUS).as_deref() == Ok(address.as_str()) {
        return Ok(());
    }
    // No mutation of the process environment. exec keeps the same PID.
    Err(command(&address).exec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{
        fs::{PermissionsExt, symlink},
        net::UnixListener,
    };

    // The parent runs this in an isolated test harness under the same
    // sanitized environment as the executable. Never probe a real vault.
    #[test]
    fn mock_bus_client() {
        if env::var("AMP_ADDON_ID").as_deref() != Ok("mock-local-bus") {
            return;
        }
        let dir = env::var("AMP_ADDON_DATA").unwrap();
        assert_eq!(env::var(BUS).unwrap(), format!("unix:path={dir}/bus"));
        assert!(env::var_os("HOME").is_none());
        assert!(env::var_os("DISPLAY").is_none());
        assert!(env::var_os("XDG_RUNTIME_DIR").is_none());
        // The fixture accepts and closes without sending any DBus replies.
        assert!(dbus::blocking::Connection::new_session().is_err());
    }

    #[test]
    fn sanitized_process_finds_mock_bus_through_libdbus() {
        let tmp = tempfile::tempdir().unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let dir = tmp.path().join(uid.to_string());
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(dir.join("bus")).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = bus_address(tmp.path(), uid).unwrap();
        let mut probe = command(&address)
            .env("AMP_ADDON_ID", "mock-local-bus")
            .env("AMP_ADDON_DATA", &dir)
            .args(["--exact", "linux_vault::tests::mock_bus_client"])
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut connected = false;
        loop {
            if let Ok((stream, _)) = listener.accept() {
                connected = true;
                drop(stream);
            }
            if let Some(status) = probe.try_wait().unwrap() {
                assert!(status.success() && connected);
                return;
            }
            if std::time::Instant::now() > deadline {
                let _ = probe.kill();
                let _ = probe.wait();
                panic!("Private D-Bus discovery timed out");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn only_current_user_private_socket_is_accepted() {
        let tmp = tempfile::tempdir().unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let dir = tmp.path().join(uid.to_string());
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let socket = dir.join("bus");
        assert_eq!(bus_address(tmp.path(), uid), None);
        fs::write(&socket, []).unwrap();
        assert_eq!(bus_address(tmp.path(), uid), None);
        fs::remove_file(&socket).unwrap();
        let _listener = UnixListener::bind(&socket).unwrap();
        let address = format!("unix:path={}", socket.display());
        assert_eq!(bus_address(tmp.path(), uid), Some(address.clone()));
        let launch = command(&address);
        assert_eq!(launch.get_program(), "/proc/self/exe");
        assert!(launch.get_args().next().is_none());
        let mut found = false;
        for (key, value) in launch.get_envs() {
            if key == BUS {
                assert_eq!(value, Some(std::ffi::OsStr::new(&address)));
                found = true;
            } else {
                assert!(ALLOWED.contains(&key.to_str().unwrap()));
            }
        }
        assert!(found);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(bus_address(tmp.path(), uid), None);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let moved = dir.join("another");
        fs::rename(&socket, &moved).unwrap();
        symlink(&moved, &socket).unwrap();
        assert_eq!(bus_address(tmp.path(), uid), None);
        assert_eq!(bus_address(tmp.path(), uid.wrapping_add(1)), None);
    }
}
