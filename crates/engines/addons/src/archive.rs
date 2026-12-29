use crate::package::{MAX_ENTRIES, MAX_MANIFEST, MAX_PACKAGE, Package, parse_community, relative};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};
use zip::ZipArchive;

const INVALID: &str = "Choose a valid single-disk .ampaddon ZIP";
const MISMATCH: &str = "This add-on's files don't match";
const LARGE: &str = "Keep the package under 512 MiB and at most 4096 entries";
const ICON: &str = "Include a valid 256 by 256 PNG icon";
type Check<T> = Result<T, &'static str>;

// ZIP's name index collapses exact duplicates. Check the original count before opening entries.
fn count<R: Read + Seek>(r: &mut R) -> Check<usize> {
    let size = r.seek(SeekFrom::End(0)).map_err(|_| INVALID)?;
    if size > MAX_PACKAGE {
        return Err(LARGE);
    }
    let mut tail = vec![0; size.min(65535 + 22) as usize];
    r.seek(SeekFrom::End(-(tail.len() as i64)))
        .map_err(|_| INVALID)?;
    r.read_exact(&mut tail).map_err(|_| INVALID)?;
    let i = tail
        .windows(22)
        .rposition(|w| w.starts_with(b"PK\x05\x06"))
        .ok_or(INVALID)?;
    let end = &tail[i..];
    let word = |i| u16::from_le_bytes([end[i], end[i + 1]]) as usize;
    if word(20) + 22 != end.len() || word(4) != 0 || word(6) != 0 || word(8) != word(10) {
        return Err(INVALID);
    }
    if word(10) > MAX_ENTRIES {
        return Err(LARGE);
    }
    Ok(word(10))
}

fn icon(reader: impl Read) -> Check<()> {
    let mut data = tempfile::tempfile().map_err(|_| ICON)?;
    std::io::copy(&mut reader.take(MAX_PACKAGE + 1), &mut data).map_err(|_| ICON)?;
    data.rewind().map_err(|_| ICON)?;
    let mut png = png::Decoder::new(BufReader::new(data))
        .read_info()
        .map_err(|_| ICON)?;
    if png.info().width != 256 || png.info().height != 256 {
        return Err(ICON);
    }
    let mut buffer = vec![0; png.output_buffer_size().ok_or(ICON)?];
    png.next_frame(&mut buffer).map_err(|_| ICON)?;
    png.finish().map_err(|_| ICON)
}

pub fn inspect(path: &Path) -> Check<Package> {
    check_file(path, None)
}

#[cfg(not(target_os = "android"))]
pub fn check_catalog(path: &Path, id: &str) -> Check<Package> {
    if !crate::catalog::official_id(id) {
        return Err("Unknown catalog ID");
    }
    check_file(path, Some(id))
}

pub(crate) fn check_file(path: &Path, expected: Option<&str>) -> Check<Package> {
    let file = File::open(path).map_err(|_| "Cannot open the add-on file")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(INVALID);
    }
    process(BufReader::new(file), None, expected)
}

#[cfg(test)]
fn verify<R: Read + Seek>(input: R) -> Check<Package> {
    process(input, None, None)
}

const STAGE: &str = "Could not stage the add-on in the profile";

/// The caller supplies a trusted profile directory on the install filesystem.
/// Dropping the returned directory discards the staged version.
pub fn stage(path: &Path, parent: &Path) -> Check<(Package, tempfile::TempDir)> {
    let input = File::open(path).map_err(|_| "Cannot open the add-on file")?;
    if !input.metadata().is_ok_and(|m| m.is_file()) {
        return Err(INVALID);
    }
    stage_file(input, parent, None)
}

pub(crate) fn stage_file(
    input: File,
    parent: &Path,
    official: Option<&str>,
) -> Check<(Package, tempfile::TempDir)> {
    let dir = tempfile::Builder::new()
        .suffix(".staging")
        .tempdir_in(parent)
        .map_err(|_| STAGE)?;
    let package = process(BufReader::new(input), Some(dir.path()), official)?;
    Ok((package, dir))
}

fn create(root: &Path, name: &str) -> Check<File> {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().ok_or(STAGE)?).map_err(|_| STAGE)?;
    File::create_new(path).map_err(|_| STAGE)
}

#[cfg(not(target_os = "android"))]
pub(crate) fn inspect_verified(file: File, id: &str) -> Check<Package> {
    process(BufReader::new(file), None, Some(id))
}

fn process<R: Read + Seek>(
    mut input: R,
    staging: Option<&Path>,
    official: Option<&str>,
) -> Check<Package> {
    let entries = count(&mut input)?;
    let mut zip = ZipArchive::new(input).map_err(|_| INVALID)?;
    if entries != zip.len() {
        return Err("Remove duplicate ZIP entries");
    }
    if zip.has_overlapping_files().map_err(|_| INVALID)? {
        return Err(INVALID);
    }
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for i in 0..entries {
        let file = zip.by_index_raw(i).map_err(|_| INVALID)?;
        let full = file.name().map_err(|_| INVALID)?;
        let name = full.strip_suffix('/').unwrap_or(&full);
        let kind = file.unix_mode().unwrap_or(0) & 0o170000;
        if !relative(name)
            || file.name_raw() != full.as_bytes()
            || file.is_symlink()
            || (kind != 0 && kind != if file.is_dir() { 0o040000 } else { 0o100000 })
        {
            return Err("Remove unsafe paths, links or special files");
        }
        if !seen.insert(name.to_lowercase()) {
            return Err("Remove duplicate ZIP entries");
        }
        if file.is_dir() && file.size() != 0 {
            return Err(INVALID);
        }
        total = total
            .checked_add(file.size())
            .filter(|&n| n <= MAX_PACKAGE)
            .ok_or(LARGE)?;
    }
    let mut manifest = Vec::new();
    zip.by_name("addon.json")
        .map_err(|_| "Include addon.json at the root")?
        .take(MAX_MANIFEST as u64 + 1)
        .read_to_end(&mut manifest)
        .map_err(|_| INVALID)?;
    let mut package = match official {
        Some(id) => crate::package::parse_manifest(&manifest, Some(id))?,
        None => parse_community(&manifest)?,
    };
    let mut colours = 0;
    if total != package.size_bytes + manifest.len() as u64 {
        return Err(MISMATCH);
    }
    let mut verified = 0;
    for i in 0..entries {
        let mut file = zip.by_index(i).map_err(|_| INVALID)?;
        if file.is_dir() || file.name().map_err(|_| INVALID)? == "addon.json" {
            continue;
        }
        let name = file.name().map_err(|_| INVALID)?.into_owned();
        let expected = package
            .files
            .get(&name)
            .ok_or("Remove files not listed in addon.json")?;
        let mut output = staging.map(|root| create(root, &name)).transpose()?;
        let mut hash = Sha256::new();
        let size = file.size();
        let mut limited = file.by_ref().take(size + 1);
        let mut buffer = [0u8; 32768];
        let mut actual = 0;
        let scan = name.starts_with("web/") && name.to_ascii_lowercase().ends_with(".css");
        let mut css = ColourCount::default();
        loop {
            let n = limited.read(&mut buffer).map_err(|_| MISMATCH)?;
            if n == 0 {
                break;
            }
            if let Some(out) = &mut output {
                out.write_all(&buffer[..n]).map_err(|_| STAGE)?;
            }
            if scan && colours <= 10 {
                css.feed(&buffer[..n], &mut colours);
            }
            hash.update(&buffer[..n]);
            actual += n as u64;
        }
        if scan {
            css.feed(b";", &mut colours);
        }
        if actual != size
            || !expected.eq_ignore_ascii_case(&format!("sha256:{:x}", hash.finalize()))
        {
            return Err(MISMATCH);
        }
        if let Some(out) = output {
            #[cfg(unix)]
            if package.entry.values().any(|entry| entry == &name)
                || (package.id.as_str() == "lab"
                    && matches!(
                        name.as_str(),
                        "bin/linux-x64/amp-narrator"
                            | "bin/linux-x64/amp-separate"
                            | "assets/whisper-cli"
                    ))
            {
                use std::os::unix::fs::PermissionsExt;
                out.set_permissions(std::fs::Permissions::from_mode(0o700))
                    .map_err(|_| STAGE)?;
            }
            out.sync_all().map_err(|_| STAGE)?;
        }
        verified += 1;
    }
    if verified != package.files.len() {
        return Err(MISMATCH);
    }
    if let Some(root) = staging {
        icon(File::open(root.join("icon.png")).map_err(|_| ICON)?)?;
        let mut metadata = create(root, "addon.json")?;
        metadata.write_all(&manifest).map_err(|_| STAGE)?;
        metadata.sync_all().map_err(|_| STAGE)?;
    } else {
        icon(zip.by_name("icon.png").map_err(|_| ICON)?)?;
    }
    if colours > 10 {
        package.warnings.push("This screen uses more than 10 hard-coded colours. Use AMP Verse skin variables so it follows the user's skin.".into());
    }
    Ok(package)
}

// Advisory only. Keep constant memory even for a single very large CSS declaration.
#[derive(Default)]
struct ColourCount {
    token: [u8; 10],
    len: usize,
    declaration: bool,
    comment: bool,
    previous: u8,
    quote: u8,
}
impl ColourCount {
    fn feed(&mut self, bytes: &[u8], count: &mut usize) {
        for &b in bytes {
            if *count > 10 {
                break;
            }
            let prev = std::mem::replace(&mut self.previous, b);
            if self.comment {
                if prev == b'*' && b == b'/' {
                    self.comment = false;
                }
                continue;
            }
            if self.quote != 0 {
                if b == self.quote && prev != b'\\' {
                    self.quote = 0;
                }
                continue;
            }
            if prev == b'/' && b == b'*' {
                self.comment = true;
                continue;
            }
            if b.is_ascii_alphanumeric() || matches!(b, b'#' | b'-' | b'_') {
                if self.len < self.token.len() {
                    self.token[self.len] = b.to_ascii_lowercase();
                    self.len += 1;
                }
                continue;
            }
            let word = &self.token[..self.len];
            if self.declaration
                && ((matches!(word.len(), 4 | 5 | 7 | 9)
                    && word[0] == b'#'
                    && word[1..].iter().all(u8::is_ascii_hexdigit))
                    || (b == b'('
                        && matches!(
                            word,
                            b"rgb"
                                | b"rgba"
                                | b"hsl"
                                | b"hsla"
                                | b"hwb"
                                | b"lab"
                                | b"lch"
                                | b"oklab"
                                | b"oklch"
                        )))
            {
                *count += 1;
            }
            self.len = 0;
            match b {
                b':' => self.declaration = true,
                b';' | b'{' | b'}' => self.declaration = false,
                b'"' | 39 => self.quote = b,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};
    #[test]
    fn colour_warning_is_bounded_and_survives_chunk_boundaries() {
        let mut scanner = ColourCount::default();
        let mut count = 0;
        let css = "#fff{color:var(--amp-bg);content:'#123';/* color:#fff; */background:#12345678;outline:RGB(1,2,3)}".repeat(5);
        for chunk in css.as_bytes().chunks(3) {
            scanner.feed(chunk, &mut count);
        }
        assert_eq!(count, 10);
        scanner.feed(b"a{color:#abc;}b{color:#fff;}", &mut count);
        assert_eq!(count, 11);
    }
    fn fixture(extra: Option<&str>, bad_hash: bool, width: u32) -> Vec<u8> {
        version_fixture(extra, bad_hash, width, "1.0.0")
    }
    fn version_fixture(extra: Option<&str>, bad_hash: bool, width: u32, version: &str) -> Vec<u8> {
        named_fixture(extra, bad_hash, width, version, "community.acme.test")
    }
    fn named_fixture(
        extra: Option<&str>,
        bad_hash: bool,
        width: u32,
        version: &str,
        id: &str,
    ) -> Vec<u8> {
        let mut icon = Vec::new();
        let encoder = png::Encoder::new(&mut icon, width, 256);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&vec![0; width as usize * 256])
            .unwrap();
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        let mut manifest = crate::package::tests::fixture();
        manifest["version"] = json!(version);
        manifest["id"] = json!(id);
        let mut size = 0;
        for (name, data) in [
            ("README.md", b"read".as_slice()),
            ("icon.png", &icon),
            ("bin/linux-x64/test", b"fixture"),
            ("web/index.html", b"text"),
        ] {
            zip.start_file(name, opts).unwrap();
            zip.write_all(data).unwrap();
            size += data.len();
            manifest["files"][name] = json!(format!("sha256:{:x}", Sha256::digest(data)));
        }
        if bad_hash {
            manifest["files"]["README.md"] = json!(format!("sha256:{}", "0".repeat(64)))
        }
        if let Some(path) = extra {
            if path == "link" {
                zip.add_symlink("link", "README.md", opts).unwrap();
                size += "README.md".len();
            } else {
                zip.start_file(path, opts).unwrap();
            }
        }
        manifest["size_bytes"] = json!(size);
        zip.start_file("addon.json", opts).unwrap();
        zip.write_all(&serde_json::to_vec(&manifest).unwrap())
            .unwrap();
        zip.finish().unwrap().into_inner()
    }
    #[cfg(not(target_os = "android"))]
    #[test]
    fn official_stage_requires_matching_identity_and_installs_stopped() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("lab.ampaddon");
        std::fs::write(&path, named_fixture(None, false, 256, "1.0.0", "lab")).unwrap();
        assert!(inspect(&path).is_err());
        let stage_as = |id| stage_file(File::open(&path).unwrap(), profile.path(), Some(id));
        assert!(stage_as("cast").is_err());
        let (p, dir) = stage_as("lab").unwrap();
        let id = p.id.clone();
        let artifact = profile.path().join("packed.ampaddon");
        assert!(crate::pack::pack(dir.path(), &artifact).is_err());
        assert!(crate::pack::pack_catalog(dir.path(), &artifact, "cast").is_err());
        assert!(crate::pack::pack_catalog(dir.path(), &artifact, "core").is_err());
        assert!(!artifact.exists());
        #[cfg(unix)]
        for name in ["amp-narrator", "amp-separate", "kokoro.onnx"] {
            std::fs::write(dir.path().join("bin/linux-x64").join(name), b"fixture").unwrap();
        }
        #[cfg(unix)]
        {
            std::fs::create_dir_all(dir.path().join("assets")).unwrap();
            std::fs::write(dir.path().join("assets/whisper-cli"), b"fixture").unwrap();
        }
        crate::pack::pack_catalog(dir.path(), &artifact, "lab").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let (_, unpacked) =
                stage_file(File::open(&artifact).unwrap(), profile.path(), Some("lab")).unwrap();
            assert_eq!(
                unpacked
                    .path()
                    .join("assets/whisper-cli")
                    .metadata()
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            let mode = |name: &str| {
                unpacked
                    .path()
                    .join("bin/linux-x64")
                    .join(name)
                    .metadata()
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777
            };
            assert_eq!(mode("amp-narrator"), 0o700);
            assert_eq!(mode("amp-separate"), 0o700);
            assert_eq!(mode("kokoro.onnx") & 0o111, 0);
        }
        assert_eq!(check_catalog(&artifact, "lab").unwrap().id, id);
        assert!(check_catalog(&artifact, "cast").is_err());
        assert!(inspect(&artifact).is_err());
        crate::registry::commit(profile.path(), p, dir).unwrap();
        let records = crate::registry::load(profile.path()).unwrap();
        let item = &records[&id];
        assert_eq!(item.source, "official");
        assert!(!item.enabled && item.grants.is_empty());
        let (p, dir) = stage_as("lab").unwrap();
        assert!(crate::registry::commit(profile.path(), p, dir).is_err());
        let data = profile.path().join("addons/lab/data/example");
        std::fs::write(&data, b"keep").unwrap();
        std::fs::write(&path, named_fixture(None, false, 256, "1.1.0", "lab")).unwrap();
        let prepare = || {
            let (p, dir) = stage_as("lab").unwrap();
            crate::registry::Update::prepare(profile.path(), item, &p, dir).unwrap()
        };
        let candidate = profile.path().join("addons/lab/1.1.0");
        let update = prepare();
        assert!(candidate.exists());
        drop(update);
        assert!(!candidate.exists());
        assert_eq!(
            crate::registry::load(profile.path()).unwrap()[&id].version,
            "1.0.0"
        );
        prepare().publish().unwrap();
        assert_eq!(
            crate::registry::load(profile.path()).unwrap()[&id].version,
            "1.1.0"
        );
        assert_eq!(std::fs::read(data).unwrap(), b"keep");
        crate::registry::uninstall(profile.path(), &id, "1.1.0", true).unwrap();
        assert!(profile.path().join("addons/lab/data").is_dir());
    }
    #[test]
    fn checks_payload_without_launching() {
        let bytes = fixture(None, false, 256);
        assert_eq!(
            verify(Cursor::new(&bytes)).unwrap().id.as_str(),
            "community.acme.test"
        );
        assert_eq!(
            verify(Cursor::new(fixture(None, true, 256))).unwrap_err(),
            MISMATCH
        );
        assert_eq!(
            verify(Cursor::new(fixture(None, false, 128))).unwrap_err(),
            ICON
        );
        for extra in ["../escape", "link", "readme.MD", "extra", "aux.txt"] {
            assert!(
                verify(Cursor::new(fixture(Some(extra), false, 256))).is_err(),
                "{extra}"
            );
        }
    }
    #[test]
    fn stage_verifies_the_bytes_it_writes_and_cleans_up_failures() {
        let profile = tempfile::tempdir().unwrap();
        let input = profile.path().join("test.ampaddon");
        let parent = profile.path().join("addons");
        std::fs::create_dir(&parent).unwrap();
        let old = parent.join("current");
        std::fs::write(&old, b"unchanged").unwrap();
        std::fs::write(&input, fixture(None, false, 256)).unwrap();
        let (package, dir) = stage(&input, &parent).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("bin/linux-x64/test")).unwrap(),
            b"fixture"
        );
        let bytes = std::fs::read(dir.path().join("addon.json")).unwrap();
        assert_eq!(parse_community(&bytes).unwrap().files, package.files);
        drop(dir);
        for invalid in [
            fixture(None, true, 256),
            fixture(None, false, 128),
            fixture(Some("../escape"), false, 256),
            fixture(Some("link"), false, 256),
        ] {
            std::fs::write(&input, invalid).unwrap();
            assert!(stage(&input, &parent).is_err());
            assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 1);
            assert_eq!(std::fs::read(&old).unwrap(), b"unchanged");
        }
    }

    #[test]
    fn imports_stopped_and_preserves_registry_and_data_on_failure() {
        use crate::registry::import;
        use std::fs;
        let profile = tempfile::tempdir().unwrap();
        let input = profile.path().join("fixture.ampaddon");
        let root = profile.path().join("addons");
        let registry = root.join("registry.json");
        fs::write(&input, fixture(None, false, 256)).unwrap();
        assert!(import(profile.path(), &input, |_| Err("Missing engine")).is_err());
        assert!(!registry.exists());
        let package = import(profile.path(), &input, |_| Ok(())).unwrap();
        let home = root.join(package.id.as_str());
        let data = home.join("data/fixture");
        fs::write(&data, b"saved").unwrap();
        let before = fs::read(&registry).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&before).unwrap();
        let entry = &value[package.id.as_str()];
        assert_eq!(entry["enabled"], false);
        assert_eq!(entry["grants"], json!([]));
        assert_eq!(
            fs::read(home.join("1.0.0/bin/linux-x64/test")).unwrap(),
            b"fixture"
        );
        assert!(import(profile.path(), &input, |_| Ok(())).is_err());
        fs::write(&input, fixture(None, true, 256)).unwrap();
        assert!(import(profile.path(), &input, |_| Ok(())).is_err());
        assert_eq!(fs::read(&registry).unwrap(), before);
        assert_eq!(fs::read(&data).unwrap(), b"saved");
        let mut registry_value = value;
        registry_value[package.id.as_str()]["grants"] = json!(["player.read", "player.control"]);
        fs::write(&registry, serde_json::to_vec(&registry_value).unwrap()).unwrap();
        fs::write(&input, version_fixture(None, false, 256, "1.1.0")).unwrap();
        import(profile.path(), &input, |_| Ok(())).unwrap();
        let updated: serde_json::Value =
            serde_json::from_slice(&fs::read(registry).unwrap()).unwrap();
        assert_eq!(
            updated[package.id.as_str()]["grants"],
            json!(["player.read"])
        );
        assert_eq!(updated[package.id.as_str()]["version"], "1.1.0");
        assert_eq!(fs::read(data).unwrap(), b"saved");
    }

    #[test]
    fn limits_entries_before_opening() {
        let mut bytes = fixture(None, false, 256);
        let end = bytes.len() - 22;
        bytes[end + 8..end + 12].copy_from_slice(&[1, 16, 1, 16]);
        assert_eq!(verify(Cursor::new(bytes)).unwrap_err(), LARGE);
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    async fn manager_routes_import_grants_and_removal() {
        use crate::manager::Manager;
        use amp_api::*;
        use amp_core::Core;
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().to_owned();
        let file = profile.join("test.ampaddon");
        std::fs::write(&file, fixture(None, false, 256)).unwrap();
        let c = Core::with_edition(profile.clone(), Edition::Full).unwrap();
        let core = c.clone();
        let root = profile.clone();
        c.install(move || Manager::new(core.clone(), root.clone(), Edition::Full))
            .await
            .unwrap();
        let call = |method: &str, params| {
            c.request(
                Request {
                    id: 1,
                    engine: "addons".parse().unwrap(),
                    method: method.into(),
                    params,
                    origin: Origin::LocalUi,
                },
                Origin::LocalUi,
            )
        };
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let bytes = std::fs::read(&file).unwrap();
        let chunk = |offset: usize, end: usize, token: serde_json::Value| {
            call(
                "upload_package",
                json!({"offset":offset,"size":bytes.len(),"data":STANDARD.encode(&bytes[offset..end]),"upload":token}),
            )
        };
        let Outcome::Ok(first) = chunk(0, 10, serde_json::Value::Null).await.outcome else {
            panic!()
        };
        assert!(first["path"].is_null());
        assert!(matches!(
            chunk(10, 20, json!("../other")).await.outcome,
            Outcome::Error(_)
        ));
        assert!(matches!(
            chunk(9, 20, first["upload"].clone()).await.outcome,
            Outcome::Error(_)
        ));
        let Outcome::Ok(last) = chunk(10, bytes.len(), first["upload"].clone())
            .await
            .outcome
        else {
            panic!()
        };
        let Outcome::Ok(info) = call("inspect", json!({"path":last["path"]})).await.outcome else {
            panic!()
        };
        assert_eq!(info["needs"], json!(["player"]));
        assert_eq!(info["permissions"][0]["label"], "See what's playing");
        assert!(matches!(
            call("import", json!({"path":file})).await.outcome,
            Outcome::Error(_)
        ));
        assert_eq!(
            call("list", json!({})).await.outcome,
            Outcome::Ok(json!([]))
        );
        for method in ["disable", "remove", "update"] {
            assert_eq!(
                call(method, json!({"id":"music"})).await.outcome,
                Outcome::error(
                    ErrorCode::Denied,
                    "Part of AMP Verse Full; can't be removed"
                )
            );
        }
        let id = "community.acme.test";
        let saved = profile.join("addons").join(id).join("data/saved");
        for keep in [true, false] {
            // The fixture depends on Player. Seed the verified package without a running host.
            crate::registry::import(&profile, &file, |_| Ok(())).unwrap();
            std::fs::write(&saved, b"saved").unwrap();
            assert_eq!(
                call(
                    "grant",
                    json!({"id":id,"permission":"player.read","on":true})
                )
                .await
                .outcome,
                Outcome::Ok(json!(null))
            );
            let Outcome::Ok(items) = call("list", json!({})).await.outcome else {
                panic!()
            };
            assert_eq!(items[0]["permissions"][0]["granted"], true);
            assert_eq!(items[0]["enabled"], false);
            assert_eq!(
                call("remove", json!({"id":id,"keep_data":keep}))
                    .await
                    .outcome,
                Outcome::Ok(json!(null))
            );
            assert_eq!(saved.exists(), keep);
            assert_eq!(
                call("list", json!({})).await.outcome,
                Outcome::Ok(json!([]))
            );
        }
        c.stop().await;
    }
}
