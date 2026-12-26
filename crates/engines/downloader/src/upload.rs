use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};
use uuid::Uuid;

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UploadSource {
    name: String,
    size: u32,
    offset: u32,
    data: String,
    done: bool,
    #[ts(optional)]
    upload: Option<String>,
    #[serde(default)]
    #[ts(skip)]
    _device: String,
}
#[derive(Serialize, TS)]
pub struct UploadedSource {
    upload: String,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<PathBuf>,
}

fn prefix(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))[..32].to_owned()
}
// Only generated names ever enter the filesystem. Bind retries to the same device and declaration.
pub(super) fn append(root: &Path, c: UploadSource) -> Result<Value, ApiError> {
    const MB: usize = 1024 * 1024;
    if c.name.len() > 255
        || c.name.contains(['/', '\\', ':', '\0'])
        || c.name.contains("..")
        || !c.name.to_ascii_lowercase().ends_with(".zip")
        || c.name.len() == 4
        || u64::from(c.size) > source::MAX_PACKAGE
        || c.data.len() > MB.div_ceil(3) * 4
    {
        return Err(bad());
    }
    let bytes = STANDARD.decode(c.data).map_err(|_| bad())?;
    if c.offset > c.size {
        return Err(bad());
    }
    let end = c.offset as usize + bytes.len();
    if bytes.is_empty()
        || bytes.len() > MB
        || end > c.size as usize
        || c.done != (end == c.size as usize)
    {
        return Err(bad());
    }
    let owner = prefix(&c._device);
    let fresh = c.upload.is_none();
    let id = match c.upload {
        Some(s) => Uuid::parse_str(&s).map_err(|_| bad())?,
        None => {
            if c.offset != 0 || !bytes.starts_with(&b"PK\x03\x04"[..bytes.len().min(4)]) {
                return Err(bad());
            }
            fs::create_dir_all(root).map_err(|_| failed())?;
            if sweep(root, &owner) >= 3 {
                return Err(bad());
            }
            Uuid::new_v4()
        }
    };
    let part = root.join(format!("{owner}{id}-{}-{}.part", c.size, prefix(&c.name)));
    if !fresh
        && !fs::symlink_metadata(&part).is_ok_and(|m| m.is_file() && m.len() == u64::from(c.offset))
    {
        return Err(bad());
    }
    let mut f = fs::OpenOptions::new()
        .create_new(fresh)
        .read(true)
        .append(true)
        .open(&part)
        .map_err(|_| failed())?;
    if f.write_all(&bytes).is_err() {
        let _ = f.set_len(c.offset.into());
        return Err(failed());
    }
    let path = if c.done {
        let valid = source::count(&mut f).is_ok_and(|n| n > 0);
        drop(f);
        if !valid {
            let _ = fs::remove_file(part);
            return Err(bad());
        }
        let zip = part.with_extension("zip");
        fs::rename(part, &zip).map_err(|_| failed())?;
        Some(zip)
    } else {
        None
    };
    Ok(json!(UploadedSource {
        upload: id.to_string(),
        path
    }))
}
pub(super) fn sweep(root: &Path, owner: &str) -> usize {
    let mut pending = 0;
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        let ttl = match path.extension().and_then(|e| e.to_str()) {
            Some("part") => 3600,
            Some("zip") => 86400,
            _ => continue,
        };
        if entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() >= ttl))
        {
            let _ = fs::remove_file(path);
        } else if ttl == 3600 && entry.file_name().to_string_lossy().starts_with(owner) {
            pending += 1
        }
    }
    pending
}
pub(super) fn authorize(root: &Path, device: &str, path: &str) -> Result<(), ApiError> {
    let p = Path::new(path);
    let owner = prefix(device);
    if !device.is_empty()
        && p.parent() == Some(root)
        && p.extension().is_some_and(|e| e == "zip")
        && p.file_name()
            .is_some_and(|f| f.to_string_lossy().starts_with(&owner))
        && fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
    {
        return Ok(());
    }
    Err(ApiError::new(
        ErrorCode::Denied,
        "Upload a source from this device first.",
    ))
}
