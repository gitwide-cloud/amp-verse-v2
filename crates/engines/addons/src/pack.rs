use crate::package::{MAX_ENTRIES, MAX_MANIFEST, MAX_PACKAGE, parse_manifest, relative};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn collect(dir: &Path, base: &Path, paths: &mut Vec<String>) -> Result<(), String> {
    for item in fs::read_dir(dir).map_err(|_| "Cannot read package directory")? {
        let item = item.map_err(|_| "Cannot list package entry")?;
        let path = item.path();
        let info = fs::symlink_metadata(&path).map_err(|_| "Cannot inspect package entry")?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if info.file_attributes() & 0x400 != 0 {
                return Err("Remove links and junctions before packing".into());
            }
        }
        if info.is_symlink() || !(info.is_file() || info.is_dir()) {
            return Err("Remove links and special files before packing".into());
        }
        let name = path
            .strip_prefix(base)
            .map_err(|_| "Invalid path")?
            .to_str()
            .ok_or("Use UTF-8 filenames")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if !relative(&name) || name.split('/').count() > 128 {
            return Err("Unsafe or excessively nested path".into());
        }
        if info.is_dir() {
            collect(&path, base, paths)?;
        } else {
            if paths.len() >= MAX_ENTRIES {
                return Err("Too many package entries".into());
            }
            paths.push(name);
        }
    }
    Ok(())
}

pub fn pack(folder: &Path, out: &Path) -> Result<(), String> {
    pack_as(folder, out, None)
}

/// Build-time validation only. The installer still requires a signed catalog entry.
#[cfg(not(target_os = "android"))]
pub fn pack_catalog(folder: &Path, out: &Path, id: &str) -> Result<(), String> {
    if !crate::catalog::official_id(id) {
        return Err("Unknown catalog ID".into());
    }
    pack_as(folder, out, Some(id))
}

fn pack_as(folder: &Path, out: &Path, expected: Option<&str>) -> Result<(), String> {
    let mut paths = Vec::new();
    collect(folder, folder, &mut paths)?;
    paths.sort();
    if !paths.iter().any(|p| p == "addon.json") {
        return Err("Include addon.json".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(folder.join("addon.json"))
        .map_err(|_| "Cannot open addon.json")?
        .take(MAX_MANIFEST as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read addon.json")?;
    if bytes.len() > MAX_MANIFEST {
        return Err("Manifest exceeds 64 KiB".into());
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid addon.json")?;
    if !manifest.is_object() {
        return Err("Expected a JSON object in addon.json".into());
    }
    manifest["files"] = serde_json::json!({});
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|_| "Cannot stage output")?;
    let mut zip = ZipWriter::new(tmp.as_file_mut());
    let mut size = 0u64;
    let mut buf = [0u8; 32768];
    for name in paths {
        if name == "addon.json" {
            continue;
        }
        let mut file = fs::File::open(folder.join(&name)).map_err(|_| "Cannot open input file")?;
        let mode = if name.starts_with("bin/") {
            0o755
        } else {
            0o644
        };
        zip.start_file(&name, SimpleFileOptions::default().unix_permissions(mode))
            .map_err(|_| "Cannot create ZIP entry")?;
        let mut hash = Sha256::new();
        loop {
            let n = file.read(&mut buf).map_err(|_| "Cannot read input file")?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > MAX_PACKAGE {
                return Err("Package exceeds 512 MiB".into());
            }
            hash.update(&buf[..n]);
            zip.write_all(&buf[..n])
                .map_err(|_| "Cannot write package")?;
        }
        manifest["files"][name] = format!("sha256:{:x}", hash.finalize()).into();
    }
    manifest["size_bytes"] = size.into();
    let bytes = serde_json::to_vec(&manifest).map_err(|_| "Cannot serialize manifest")?;
    parse_manifest(&bytes, expected)?;
    zip.start_file("addon.json", SimpleFileOptions::default())
        .map_err(|_| "Cannot add manifest")?;
    zip.write_all(&bytes).map_err(|_| "Cannot write manifest")?;
    zip.finish()
        .map_err(|_| "Cannot finish package")?
        .sync_all()
        .map_err(|_| "Cannot save package")?;
    crate::archive::check_file(tmp.path(), expected)?;
    tmp.persist_noclobber(out)
        .map_err(|_| "Choose an unused output filename")?;
    Ok(())
}
