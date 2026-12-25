//! Lab records a reference to a completed local set. Keep it out of song
//! tags, shared catalogues, portable analysis and normal scan paths.
use super::*;
use lofty::file::AudioFile;
use sha2::{Digest, Sha256};
use std::{fs, io::Read};

const PARTS: [&str; 4] = ["vocals", "drums", "bass", "melody"];
fn clean_dir(root: &Path, relative: &str) -> Result<PathBuf, ApiError> {
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        path.push(part);
        let meta = fs::symlink_metadata(&path).map_err(|_| bad())?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(bad());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(bad());
            }
        }
    }
    Ok(path)
}
fn paths(c: &Ctx, addon: bool, token: &str) -> Result<Value, ApiError> {
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let dir = c.data_dir();
    let profile = dir.parent().and_then(Path::parent).ok_or_else(bad)?;
    let root = clean_dir(
        profile,
        if addon {
            "addons/lab/data/engines/lab/four-stems"
        } else {
            "engines/lab/four-stems"
        },
    )?;
    let folder = clean_dir(&root, token)?;
    let mut result = json!({});
    let mut len = None;
    for part in PARTS {
        let file = folder.join(format!("{part}.wav"));
        let meta = fs::symlink_metadata(&file).map_err(|_| bad())?;
        if !meta.is_file()
            || meta.len() <= 44
            || !meta.len().is_multiple_of(4)
            || len.is_some_and(|n| n != meta.len())
        {
            return Err(bad());
        }
        let mut head = [0; 44];
        fs::File::open(&file)
            .and_then(|mut f| f.read_exact(&mut head))
            .map_err(|_| bad())?;
        // Only the canonical PCM16 stereo header written by Lab's WAV writer.
        if &head[0..4] != b"RIFF"
            || &head[8..24] != b"WAVEfmt \x10\0\0\0\x01\0\x02\0"
            || head[24..28] != 48000u32.to_le_bytes()
            || &head[32..40] != b"\x04\0\x10\0data"
            || head[40..44] != (meta.len() - 44).to_le_bytes()[..4]
        {
            return Err(bad());
        }
        len = Some(meta.len());
        result[part] = json!(file);
    }
    Ok(result)
}
fn revision(l: &Location) -> Result<String, ApiError> {
    let meta = fs::metadata(l.root.join(&l.relative)).map_err(|_| missing())?;
    let time = meta
        .modified()
        .map_err(|_| failed())?
        .duration_since(UNIX_EPOCH)
        .map_err(|_| failed())?;
    Ok(format!(
        "{:x}",
        Sha256::digest(format!("{}:{}:{}", l.id, meta.len(), time.as_nanos()))
    ))
}
fn record(c: &Ctx, id: &str) -> PathBuf {
    c.data_dir()
        .join("lab-parts")
        .join(format!("{:x}.json", Sha256::digest(id)))
}
pub(super) fn saved(c: &Ctx, l: &Location) -> Option<Value> {
    let file = fs::File::open(record(c, &l.id)).ok()?;
    let r: Value = serde_json::from_reader(file.take(512)).ok()?;
    if r["revision"] != revision(l).ok()? {
        return None;
    }
    paths(c, r["addon"].as_bool()?, r["token"].as_str()?).ok()
}
pub(super) fn run(index: &Index, c: &Ctx, req: &Request) -> Result<Value, ApiError> {
    if !matches!(&req.origin,Origin::Addon{id}|Origin::Engine{engine:id} if id.as_str()=="lab") {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only Lab can prepare stem files.",
        ));
    }
    let p = &req.params;
    let id = p["id"].as_str().ok_or_else(bad)?;
    let l = &index.locations[index.lookup(id)?];
    let revision = revision(l)?;
    if req.method == "stem_source" {
        let path = l.root.join(&l.relative);
        let duration_ms = lofty::read_from_path(&path)
            .map(|f| f.properties().duration().as_millis() as u64)
            .unwrap_or(0);
        return Ok(
            json!({"path":path,"duration_ms":duration_ms,"revision":revision,"stems":saved(c,l)}),
        );
    }
    if p["revision"] != revision {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "Song changed during stem preparation.",
        ));
    }
    let addon = matches!(req.origin, Origin::Addon { .. });
    let token = Path::new(p["stems"]["vocals"].as_str().ok_or_else(bad)?)
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .ok_or_else(bad)?;
    let expected = paths(c, addon, token)?;
    if p["stems"].as_object().map(|m| m.len()) != Some(PARTS.len())
        || PARTS.iter().any(|name| {
            expected[name].as_str().map(Path::new) != p["stems"][name].as_str().map(Path::new)
        })
    {
        return Err(bad());
    }
    let dest = record(c, id);
    let parent = dest.parent().ok_or_else(failed)?;
    fs::create_dir_all(parent).map_err(|_| failed())?;
    clean_dir(&c.data_dir(), "lab-parts")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|_| failed())?;
    serde_json::to_writer(
        &mut tmp,
        &json!({"revision":revision,"token":token,"addon":addon}),
    )
    .map_err(|_| failed())?;
    tmp.into_temp_path().persist(dest).map_err(|_| failed())?;
    Ok(json!({}))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{call, finish_scan, tone};
    #[tokio::test]
    async fn bindings_local_complete_and_revision_bound() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = std::sync::Arc::new(FakeCore::default()).ctx(
            "library".parse().unwrap(),
            tmp.path().join("engines/library"),
        );
        fs::create_dir_all(ctx.data_dir()).unwrap();
        let music = tmp.path().join("music");
        fs::create_dir(&music).unwrap();
        let original = music.join("a.wav");
        fs::write(&original, tone(440.)).unwrap();
        let mut e = LibraryEngine::default();
        e.start(ctx.clone()).await.unwrap();
        call(&mut e, &ctx, "add_folder", json!({"path":music})).await;
        finish_scan(&mut e, &ctx).await;
        let l = &e.index.locations[0];
        let mut req = Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: "stem_source".into(),
            origin: Origin::Addon {
                id: "community.example.lab".parse().unwrap(),
            },
            params: json!({"id":l.id}),
        };
        assert!(run(&e.index, &ctx, &req).is_err());
        req.origin = Origin::Addon {
            id: "lab".parse().unwrap(),
        };
        let source = run(&e.index, &ctx, &req).unwrap();
        assert_eq!(source["duration_ms"], 100);
        req.method = "register_stems".into();
        req.params["revision"] = source["revision"].clone();
        let root = tmp
            .path()
            .join("addons/lab/data/engines/lab/four-stems")
            .join("a".repeat(32));
        fs::create_dir_all(&root).unwrap();
        let mut wave = tone(120.);
        wave[22..24].copy_from_slice(&2u16.to_le_bytes());
        wave[24..28].copy_from_slice(&48000u32.to_le_bytes());
        wave[28..32].copy_from_slice(&192000u32.to_le_bytes());
        wave[32..34].copy_from_slice(&4u16.to_le_bytes());
        for part in PARTS {
            assert!(run(&e.index, &ctx, &req).is_err());
            let f = root.join(format!("{part}.wav"));
            fs::write(&f, &wave).unwrap();
            req.params["stems"][part] = json!(f);
        }
        run(&e.index, &ctx, &req).unwrap();
        let saved_paths = saved(&ctx, l).unwrap();
        for name in PARTS {
            assert_eq!(
                Path::new(saved_paths[name].as_str().unwrap()),
                Path::new(req.params["stems"][name].as_str().unwrap())
            );
        }
        req.params["stems"]["bass"] = json!(original);
        assert!(run(&e.index, &ctx, &req).is_err());
        fs::write(&original, [tone(550.), vec![0; 4]].concat()).unwrap();
        assert!(saved(&ctx, l).is_none());
    }
}
