use crate::package::{MAX_ENTRIES, MAX_MANIFEST, MAX_PACKAGE, Package, parse_community, relative};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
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
    let file = File::open(path).map_err(|_| "Cannot open the add-on file")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(INVALID);
    }
    verify(BufReader::new(file))
}

fn verify<R: Read + Seek>(mut input: R) -> Check<Package> {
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
    let package = parse_community(&manifest)?;
    if total != package.size_bytes + manifest.len() as u64 {
        return Err(MISMATCH);
    }
    let mut verified = 0;
    for i in 0..entries {
        let mut file = zip.by_index(i).map_err(|_| INVALID)?;
        if file.is_dir() || file.name().map_err(|_| INVALID)? == "addon.json" {
            continue;
        }
        let expected = package
            .files
            .get(file.name().map_err(|_| INVALID)?.as_ref())
            .ok_or("Remove files not listed in addon.json")?;
        let mut hash = Sha256::new();
        let size = file.size();
        let mut limited = file.by_ref().take(size + 1);
        let mut buffer = [0u8; 32768];
        let mut actual = 0;
        loop {
            let n = limited.read(&mut buffer).map_err(|_| MISMATCH)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
            actual += n as u64;
        }
        if actual != size
            || !expected.eq_ignore_ascii_case(&format!("sha256:{:x}", hash.finalize()))
        {
            return Err(MISMATCH);
        }
        verified += 1;
    }
    if verified != package.files.len() {
        return Err(MISMATCH);
    }
    icon(zip.by_name("icon.png").map_err(|_| ICON)?)?;
    Ok(package)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};
    fn fixture(extra: Option<&str>, bad_hash: bool, width: u32) -> Vec<u8> {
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
    fn limits_entries_before_opening() {
        let mut bytes = fixture(None, false, 256);
        let end = bytes.len() - 22;
        bytes[end + 8..end + 12].copy_from_slice(&[1, 16, 1, 16]);
        assert_eq!(verify(Cursor::new(bytes)).unwrap_err(), LARGE);
    }
}
