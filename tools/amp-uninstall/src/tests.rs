use super::*;
use std::cell::RefCell;
#[derive(Default)]
struct Fake(
    RefCell<Vec<String>>,
    RefCell<Vec<PathBuf>>,
    RefCell<Vec<String>>,
);
impl System for Fake {
    fn stop(&self, p: &Path, _: &Path, _: bool) -> io::Result<()> {
        self.1.borrow_mut().retain(|item| item != p);
        self.0.borrow_mut().push(p.display().to_string());
        Ok(())
    }
    fn startup(&self, _: bool) -> io::Result<()> {
        Ok(())
    }
    fn firewall(&self) -> io::Result<()> {
        Ok(())
    }
    fn secret(&self, name: &str) -> io::Result<()> {
        self.2.borrow_mut().retain(|item| item != name);
        self.0.borrow_mut().push(name.into());
        Ok(())
    }
    fn program(&self, _: &Path, _: bool, _: bool) -> io::Result<()> {
        panic!("unexpected program removal")
    }
    fn delete(&self, p: &Path) -> io::Result<()> {
        fs::remove_dir_all(p)
    }
}
fn setup() -> (tempfile::TempDir, Layout) {
    let t = tempfile::tempdir().unwrap();
    let l = Layout {
        data: t.path().join("data"),
        local: t.path().join("local"),
        cache: t.path().join("cache"),
        bin: t.path().join("bin"),
    };
    fs::create_dir_all(&l.profiles()[0]).unwrap();
    fs::create_dir(&l.bin).unwrap();
    (t, l)
}
fn options() -> Options {
    Options {
        desktop: true,
        remove: true,
        ..Default::default()
    }
}
#[test]
fn preview_keep_remove() {
    let (_t, l) = setup();
    let p = l.profiles()[0].clone();
    let other = p.with_file_name("AMP Verse v2 old");
    fs::create_dir(&other).unwrap();
    fs::write(p.join("settings.json"), "{}").unwrap();
    let fake = Fake::default();
    for (preview, remove) in [(true, true), (false, false), (false, true)] {
        let mut r = Report::default();
        run(
            &Options {
                preview,
                remove,
                ..options()
            },
            &l,
            &fake,
            &mut r,
        )
        .unwrap();
        assert_eq!(r.code(), 0);
        assert!(
            r.value(preview)[if remove { "remove" } else { "keep" }]
                .as_array()
                .unwrap()
                .contains(&json!(p))
        );
        if preview {
            assert!(fake.0.borrow().is_empty());
            assert!(r.removed.iter().any(|s| s.contains("acoustid")))
        }
        if preview || !remove {
            assert_eq!(fs::read(p.join("settings.json")).unwrap(), b"{}")
        }
    }
    assert!(!p.exists() && other.exists());
    assert!(fake.0.borrow().contains(&"acoustid".to_string()));
    assert!(
        !fake
            .0
            .borrow()
            .contains(&other.join("amp-desktop.exe").display().to_string())
    );
}
#[test]
fn refuse_before_changes() {
    let (_t, l) = setup();
    let p = l.profiles()[0].clone();
    let fake = Fake::default();
    for data in [
        json!({"library":{"folders":[p.join("Music")]}}).to_string(),
        "bad".to_owned(),
    ] {
        fs::write(p.join("settings.json"), data).unwrap();
        assert!(run(&options(), &l, &fake, &mut Report::default()).is_err());
        assert!(fake.0.borrow().is_empty() && p.exists());
    }
    fs::write(p.join("settings.json"), "{}").unwrap();
    fs::write(p.join("Music.MP3"), "test").unwrap();
    assert!(run(&options(), &l, &fake, &mut Report::default()).is_err());
}
#[test]
fn links_protect_audio() {
    let (t, l) = setup();
    let music = t.path().join("music");
    fs::create_dir(&music).unwrap();
    fs::write(music.join("track"), "test").unwrap();
    let link = l.profiles()[0].join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&music, link).unwrap();
    #[cfg(windows)]
    assert!(
        Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(&music)
            .status()
            .unwrap()
            .success()
    );
    assert!(run(&options(), &l, &Fake::default(), &mut Report::default()).is_err());
    assert!(music.join("track").exists());
}
#[test]
fn portable_with_music_is_kept() {
    let (_t, l) = setup();
    for name in ["amp-server", "amp-uninstall"] {
        fs::write(
            l.bin.join(name).with_extension(env::consts::EXE_EXTENSION),
            "test",
        )
        .unwrap()
    }
    fs::write(l.bin.join("song.mp3"), "test").unwrap();
    let mut r = Report::default();
    run(
        &Options {
            server: true,
            ..Default::default()
        },
        &l,
        &Fake::default(),
        &mut r,
    )
    .unwrap();
    assert_eq!(r.code(), 2);
    assert!(l.bin.join("song.mp3").exists());
}
#[test]
fn upgrade_is_guarded() {
    let hook = include_str!("../../../hosts/desktop/uninstall.nsh");
    assert!(hook.find("$UpdateMode <> 1").unwrap() < hook.find("nsExec::").unwrap());
    assert!(hook.contains("StrCpy $DeleteAppDataCheckboxState 0"));
    assert!(include_str!("../../../crates/amp-genius/src/vault.rs").contains("secrets::ACOUSTID"));
    assert!(secrets::ALL.contains(&secrets::ACOUSTID));
}

#[test]
fn only_matching_process_and_credentials_are_removed() {
    let (_t, l) = setup();
    let exe = l
        .bin
        .join("amp-desktop")
        .with_extension(env::consts::EXE_EXTENSION);
    let other = l.data.join(exe.file_name().unwrap());
    let fake = Fake::default();
    fake.1.borrow_mut().extend([exe, other.clone()]);
    fake.2
        .borrow_mut()
        .extend(secrets::ALL.iter().map(|v| v.to_string()));
    run(&options(), &l, &fake, &mut Report::default()).unwrap();
    assert_eq!(*fake.1.borrow(), vec![other]);
    assert!(fake.2.borrow().is_empty());
}

#[test]
fn server_inside_a_library_is_protected() {
    let (_t, l) = setup();
    for name in ["amp-server", "amp-uninstall"] {
        fs::write(
            l.bin.join(name).with_extension(env::consts::EXE_EXTENSION),
            "test",
        )
        .unwrap();
    }
    fs::write(
        l.profiles()[0].join("settings.json"),
        json!({"library":{"folders":[l.bin]}}).to_string(),
    )
    .unwrap();
    let fake = Fake::default();
    assert!(
        run(
            &Options {
                server: true,
                ..Default::default()
            },
            &l,
            &fake,
            &mut Report::default()
        )
        .is_err()
    );
    assert!(fake.0.borrow().is_empty());
}
