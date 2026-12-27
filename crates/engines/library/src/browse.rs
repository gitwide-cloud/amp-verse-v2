use super::*;
use std::{
    cmp::Ordering,
    fs, io,
    time::{Duration, Instant},
};

const LIMIT: usize = 2000;
fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "AMP Verse can't open that folder.")
}
fn error(e: io::Error) -> ApiError {
    match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
            ApiError::new(ErrorCode::NotFound, "That folder doesn't exist any more.")
        }
        io::ErrorKind::TimedOut => timeout(),
        _ => denied(),
    }
}
fn timeout() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "That drive didn't answer. Try again, or type the path.",
    )
}

fn natural(mut a: &str, mut b: &str) -> Ordering {
    while !a.is_empty() && !b.is_empty() {
        let digits = a.as_bytes()[0].is_ascii_digit() && b.as_bytes()[0].is_ascii_digit();
        let split = |text: &str| {
            if digits {
                text.bytes().take_while(u8::is_ascii_digit).count()
            } else {
                text.chars().next().unwrap().len_utf8()
            }
        };
        let (x, y) = (split(a), split(b));
        let c = if digits {
            let (l, r) = (
                a[..x].trim_start_matches('0'),
                b[..y].trim_start_matches('0'),
            );
            l.len().cmp(&r.len()).then_with(|| l.cmp(r))
        } else {
            a[..x].cmp(&b[..y])
        };
        if c != Ordering::Equal {
            return c;
        }
        a = &a[x..];
        b = &b[y..];
    }
    a.len().cmp(&b.len())
}
fn audio(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg" | "opus" | "aiff" | "alac" | "wma"
        )
    })
}

fn link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.is_symlink()
    }
}

fn hidden(name: &str, _m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if _m.file_attributes() & 6 != 0 {
            return true;
        }
    }
    name.starts_with('.')
        || [
            "$RECYCLE.BIN",
            "System Volume Information",
            "AMP Verse v2",
            "AMP Verse v2 Server",
            "amp-verse-v2",
            "amp-verse-v2-server",
        ]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}

fn excluded(path: &Path, profile: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    path == profile
        || name.starts_with("program files")
        || matches!(name.as_str(), "windows" | "appdata" | "proc" | "sys")
        || (matches!(name.as_str(), "data" | "obb")
            && path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|p| p.eq_ignore_ascii_case("android")))
}

fn tally(root: &Path, depth: u8, end: Instant, profile: &Path, books: &books::Roots) -> u32 {
    if books.contains(root) {
        return 0;
    }
    let mut n = 0;
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        if Instant::now() >= end || n >= 999 {
            break;
        }
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if link(&meta) || hidden(&entry.file_name().to_string_lossy(), &meta) {
            continue;
        }
        if meta.is_file() && audio(&path) {
            n += 1
        } else if depth < 4 && meta.is_dir() && !excluded(&path, profile) {
            n += tally(&path, depth + 1, end, profile, books);
        }
    }
    n.min(999)
}

fn discover(
    roots: Vec<Place>,
    added: &Folders,
    profile: &Path,
    end: Instant,
    books: &books::Roots,
) -> MusicSearch {
    let mut folders = Vec::<MusicCandidate>::new();
    let network: Vec<_> = roots
        .iter()
        .filter(|r| matches!(r.kind, PlaceKind::Network))
        .map(|r| PathBuf::from(&r.path))
        .collect();
    let registered: Vec<_> = added.keys().map(|p| PathBuf::from(display(p))).collect();
    let mut consider = |path: PathBuf, songs: Option<u32>| {
        if books.contains(&path)
            || songs.is_some_and(|n| n < 20)
            || folders.iter().any(|f| path.starts_with(&f.path))
        {
            return;
        }
        folders.retain(|f| !Path::new(&f.path).starts_with(&path));
        folders.push(MusicCandidate {
            added: registered.iter().any(|p| path.starts_with(p)),
            path: display(&path),
            songs,
        });
    };
    for p in &network {
        consider(p.clone(), None)
    }
    for r in roots {
        if Instant::now() >= end {
            break;
        }
        let path = PathBuf::from(&r.path);
        if matches!(r.kind, PlaceKind::Root | PlaceKind::Network)
            || network.iter().any(|p| path.starts_with(p))
        {
            continue;
        }
        if cfg!(windows) && r.path.starts_with(r"\\") {
            consider(path, None);
            continue;
        }
        let Ok(m) = path.symlink_metadata() else {
            continue;
        };
        if link(&m) || excluded(&path, profile) {
            continue;
        }
        if matches!(r.kind, PlaceKind::Home | PlaceKind::Drive) {
            for e in fs::read_dir(&path).into_iter().flatten().flatten() {
                if Instant::now() >= end {
                    break;
                }
                let Ok(meta) = e.metadata() else { continue };
                if !meta.is_dir()
                    || link(&meta)
                    || hidden(&e.file_name().to_string_lossy(), &meta)
                    || excluded(&e.path(), profile)
                {
                    continue;
                }
                consider(e.path(), Some(tally(&e.path(), 1, end, profile, books)));
            }
        } else {
            let n = tally(&path, 1, end, profile, books);
            consider(path, Some(n));
        }
    }
    folders.sort_by_key(|f| std::cmp::Reverse(f.songs));
    folders.truncate(20);
    MusicSearch {
        folders,
        partial: Instant::now() >= end,
    }
}

pub(super) async fn find_music(
    added: Folders,
    data: PathBuf,
    books: books::Roots,
) -> Result<Value, ApiError> {
    let end = Instant::now() + Duration::from_secs(30);
    tokio::task::spawn_blocking(move || {
        let profile = data.ancestors().nth(2).unwrap_or(&data);
        json!(discover(
            places(&Folders::new(), dirs::audio_dir()),
            &added,
            profile,
            end,
            &books
        ))
    })
    .await
    .map_err(|_| timeout())
}

#[test]
fn find_music_filters_and_counts() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    for (folder, n) in [
        ("Music/a", 12),
        ("Music/b", 13),
        (".hidden", 25),
        ("Docs", 0),
        ("deep/a/b/c/d", 25),
        ("profile", 25),
    ] {
        let path = home.join(folder);
        fs::create_dir_all(&path).unwrap();
        for i in 0..n {
            fs::write(path.join(format!("{i}.mp3")), []).unwrap();
        }
    }
    let roots = || {
        vec![Place {
            name: "Home".into(),
            kind: PlaceKind::Home,
            path: display(home),
            added: false,
        }]
    };
    let added = Folders::from([(home.join("Music"), String::new())]);
    let result = discover(
        roots(),
        &added,
        &home.join("profile"),
        Instant::now() + Duration::from_secs(10),
        &books::Roots::default(),
    );
    assert_eq!(result.folders.len(), 1);
    assert_eq!(result.folders[0].songs, Some(25));
    assert!(result.folders[0].added);
    assert!(
        discover(
            roots(),
            &added,
            home,
            Instant::now(),
            &books::Roots::default()
        )
        .partial
    );
}

fn count(path: &Path, end: Instant) -> Option<u32> {
    if Instant::now() >= end || link(&path.symlink_metadata().ok()?) {
        return None;
    }

    let mut n = 0;
    for entry in fs::read_dir(path).ok()? {
        if Instant::now() >= end {
            return None;
        }
        let entry = entry.ok()?;
        if audio(&entry.path()) && entry.file_type().ok()?.is_file() {
            n += 1;
            if n == 999 {
                break;
            }
        }
    }
    (Instant::now() < end).then_some(n)
}
pub(super) fn display(path: &Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = text.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return rest.to_owned();
        }
    }
    text.into_owned()
}

#[cfg(windows)]
fn drives() -> Vec<(String, PathBuf, PlaceKind)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    // These Win32 calls only query the drive mask and the type of each root.
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter(|c| mask & (1u32 << (c - b'A')) != 0)
        .map(|c| {
            let root = [c as u16, 58, 92, 0];
            let remote = unsafe { GetDriveTypeW(root.as_ptr()) } == 4;
            let label = if remote {
                "Network Drive"
            } else {
                "Local Disk"
            };
            (
                format!("{label} ({}:)", c as char),
                PathBuf::from(format!("{}:\\", c as char)),
                if remote {
                    PlaceKind::Network
                } else {
                    PlaceKind::Drive
                },
            )
        })
        .collect()
}
#[cfg(any(target_os = "android", test))]
fn phone_roots(primary: PathBuf) -> Vec<(String, PathBuf, PlaceKind)> {
    vec![
        ("Music".into(), primary.join("Music"), PlaceKind::Music),
        (
            "Downloads".into(),
            primary.join("Download"),
            PlaceKind::Downloads,
        ),
        ("Phone storage".into(), primary, PlaceKind::Drive),
    ]
}

#[test]
fn phone_folders_follow_the_active_user() {
    let primary = PathBuf::from("/storage/emulated/11");
    let roots = phone_roots(primary.clone());
    assert_eq!(roots[0].1, primary.join("Music"));
    assert_eq!(roots[1].1, primary.join("Download"));
    assert_eq!(roots[2].1, primary);
}

#[cfg(target_os = "android")]
fn drives() -> Vec<(String, PathBuf, PlaceKind)> {
    let primary = fs::canonicalize("/storage/self/primary")
        .unwrap_or_else(|_| PathBuf::from("/storage/self/primary"));
    let mut roots = phone_roots(primary);
    for e in fs::read_dir("/storage").into_iter().flatten().flatten() {
        if !matches!(e.file_name().to_str(), Some("self" | "emulated"))
            && e.file_type().is_ok_and(|t| t.is_dir())
        {
            roots.push(("SD card".into(), e.path(), PlaceKind::Drive));
        }
    }
    roots
}
#[cfg(not(any(windows, target_os = "android")))]
fn drives() -> Vec<(String, PathBuf, PlaceKind)> {
    let mut roots = vec![("/".into(), PathBuf::from("/"), PlaceKind::Root)];
    #[cfg(target_os = "linux")]
    {
        let mut parents = vec![PathBuf::from("/mnt")];
        if let Some(home) = dirs::home_dir()
            && let Some(user) = home.file_name()
        {
            parents.push(Path::new("/media").join(user));
        }
        for parent in parents {
            for e in fs::read_dir(parent).into_iter().flatten().flatten() {
                if e.file_type().is_ok_and(|f| f.is_dir())
                    && !e.file_name().to_string_lossy().starts_with('.')
                {
                    roots.push((
                        e.file_name().to_string_lossy().into_owned(),
                        e.path(),
                        PlaceKind::Drive,
                    ));
                }
            }
        }
    }
    roots
}
type Folders = BTreeMap<PathBuf, String>;
fn places(folders: &Folders, music: Option<PathBuf>) -> Vec<Place> {
    let mut out = Vec::new();
    let mut add = |name: String, path: PathBuf, kind, added| {
        let path = display(&path);
        if !out.iter().any(|p: &Place| p.path == path) {
            out.push(Place {
                name,
                path,
                kind,
                added,
            })
        }
    };
    for path in folders.keys() {
        add(
            path.file_name()
                .map(|v| v.to_string_lossy().into_owned())
                .unwrap_or_else(|| display(path)),
            path.clone(),
            if network::network(&display(path)) {
                PlaceKind::Network
            } else {
                PlaceKind::Music
            },
            true,
        )
    }
    #[cfg(target_os = "android")]
    let _ = music;
    #[cfg(not(target_os = "android"))]
    for (name, path, kind) in [
        ("Music", music, PlaceKind::Music),
        ("Home", dirs::home_dir(), PlaceKind::Home),
        ("Desktop", dirs::desktop_dir(), PlaceKind::Desktop),
        ("Downloads", dirs::download_dir(), PlaceKind::Downloads),
    ] {
        if let Some(path) = path {
            add(name.into(), path, kind, false)
        }
    }
    for (name, path, kind) in drives() {
        add(name, path, kind, false)
    }
    out
}

#[cfg(test)]
fn list(input: &str, folders: &Folders, profile: &Path) -> Result<BrowseResult, ApiError> {
    list_music(input, folders, profile, &books::Roots::default())
}
fn list_music(
    input: &str,
    folders: &Folders,
    profile: &Path,
    books: &books::Roots,
) -> Result<BrowseResult, ApiError> {
    let mut result = BrowseResult::default();
    if input.is_empty() {
        result.places = places(folders, dirs::audio_dir());
        result
            .places
            .retain(|p| !books.contains(Path::new(&p.path)));
        return Ok(result);
    }
    let path = Path::new(input);
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(bad());
    }
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if link(
            &part
                .symlink_metadata()
                .map_err(|e| network::error(input, e, error))?,
        ) {
            return Err(denied());
        }
    }
    let path = path
        .canonicalize()
        .map_err(|e| network::error(input, e, error))?;
    let protected = profile
        .canonicalize()
        .unwrap_or_else(|_| profile.to_owned());
    if books.contains(&path)
        || path.starts_with(&protected)
        || path.ancestors().filter_map(Path::file_name).any(|s| {
            matches!(
                s.to_string_lossy().to_ascii_lowercase().as_str(),
                "amp verse v2" | "amp verse v2 server" | "amp-verse-v2" | "amp-verse-v2-server"
            )
        })
    {
        return Err(denied());
    }
    result.path = Some(display(&path));
    result.parent = path.parent().map(display);
    let mut rows = Vec::new();
    for entry in fs::read_dir(&path).map_err(|e| network::error(input, e, error))? {
        let entry = entry.map_err(error)?;
        let child = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if books.contains(&child) || hidden(&name, &meta) || child == protected {
            continue;
        }
        if meta.is_dir() || link(&meta) {
            rows.push((name.to_lowercase(), name, child, link(&meta)));
        } else if meta.is_file() && audio(&child) {
            result.audio_here += 1
        }
    }
    rows.sort_unstable_by(|a, b| natural(&a.0, &b.0).then_with(|| a.1.cmp(&b.1)));
    result.truncated = rows.len() > LIMIT;
    let end = Instant::now() + Duration::from_millis(300);
    result.dirs = rows
        .into_iter()
        .take(LIMIT)
        .map(|(_, name, p, linked)| BrowseDir {
            name,
            path: display(&p),
            songs: if linked { None } else { count(&p, end) },
            added: folders.contains_key(&p),
        })
        .collect();
    Ok(result)
}
pub(super) async fn browse(
    params: BrowseParams,
    books: books::Roots,
    folders: Folders,
    ctx: &Ctx,
) -> Result<Value, ApiError> {
    let dir = ctx.data_dir();
    let profile = dir
        .parent()
        .filter(|p| p.ends_with("engines"))
        .and_then(Path::parent)
        .unwrap_or(&dir)
        .to_owned();
    let task = tokio::task::spawn_blocking(move || {
        list_music(&params.path.unwrap_or_default(), &folders, &profile, &books)
    });
    let result = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .map_err(|_| timeout())?
        .map_err(|_| failed())??;
    Ok(json!(result))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn places_and_listing() {
        assert_eq!(natural("disc 002", "disc 10"), Ordering::Less);
        assert_eq!(natural("disc 0", "disc !"), Ordering::Greater);
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let music = root.join("Disc 2");
        for n in ["Disc 10", "Disc 2", ".hidden", "profile"] {
            fs::create_dir(root.join(n)).unwrap()
        }
        fs::write(music.join("a.MP3"), []).unwrap();
        fs::write(root.join("tone.flac"), []).unwrap();
        let folders = BTreeMap::from([(music.clone(), display(&music))]);
        let starts = places(&folders, Some(root.clone()));
        assert!(starts[0].added);
        assert_eq!(starts[0].path, display(&music));
        assert_eq!(starts[1].path, display(&root));
        #[cfg(windows)]
        assert!(
            starts
                .iter()
                .any(|p| matches!(p.kind, PlaceKind::Drive | PlaceKind::Network))
        );
        let r = list(&display(&root), &folders, &root.join("profile")).unwrap();
        assert_eq!(r.audio_here, 1);
        assert_eq!(r.dirs.len(), 2);
        assert_eq!(r.dirs[0].name, "Disc 2");
        assert!(r.dirs[0].added);
        assert_eq!(r.dirs[0].songs, Some(1));
        assert_eq!(r.dirs[1].name, "Disc 10");
        assert_eq!(count(&music, Instant::now()), None);
        assert!(
            list(
                &display(&root.join("missing")),
                &folders,
                &root.join("profile")
            )
            .is_err()
        );
    }
    #[cfg(unix)]
    #[test]
    fn does_not_follow_links() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let linked = root.path().join("link");
        std::os::unix::fs::symlink(other.path(), &linked).unwrap();
        fs::write(other.path().join("outside.wav"), []).unwrap();
        let folders = Folders::new();
        let profile = root.path().join("profile");
        let r = list(&display(root.path()), &folders, &profile).unwrap();
        assert_eq!(r.dirs[0].songs, None);
        assert!(list(&display(&linked), &folders, &profile).is_err());
    }
    #[test]
    fn caps_large_list() {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..2500 {
            fs::create_dir(tmp.path().join(i.to_string())).unwrap()
        }
        let r = list(
            &display(tmp.path()),
            &Folders::new(),
            &tmp.path().join("profile"),
        )
        .unwrap();
        assert_eq!(r.dirs.len(), 2000);
        assert!(r.truncated);
    }
    #[test]
    fn restricted_to_local_ui() {
        let m = LibraryEngine::default().manifest();
        let spec = m.methods.iter().find(|m| m.name == "browse").unwrap();
        assert_eq!(spec.allowed, vec![OriginKind::LocalUi]);
    }
}
