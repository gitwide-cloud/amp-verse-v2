//! Register only complete Lab output. No document parsing, speech jobs or remote reads.
use super::*;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
};
type ResultOf<T> = Result<T, ApiError>;

fn directory(path: &Path) -> ResultOf<PathBuf> {
    if let Err(e) = fs::create_dir(path)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(fail(e));
    }
    let m = path.symlink_metadata().map_err(fail)?;
    if !m.is_dir() || path.canonicalize().map_err(fail)? != path {
        return Err(bad());
    }
    Ok(path.to_owned())
}

fn regular(path: &Path, limit: u64) -> ResultOf<fs::File> {
    let m = path.symlink_metadata().map_err(fail)?;
    if !m.is_file() || m.len() == 0 || m.len() > limit || path.canonicalize().map_err(fail)? != path
    {
        return Err(bad());
    }
    let file = fs::File::open(path).map_err(fail)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata().map_err(fail)?.nlink() != 1 {
            return Err(bad());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the open file owns its handle and the output structure is writable.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
            || info.nNumberOfLinks != 1
            || info.dwFileAttributes & 0x400 != 0
        {
            return Err(bad());
        }
    }
    Ok(file)
}

// A partially encoded mdat may already contain a playable first frame. Require a
// finalized, bounded container before handing the file to the audio parser.
fn finalized(file: &mut (impl Read + Seek)) -> ResultOf<()> {
    let len = file.seek(SeekFrom::End(0)).map_err(fail)?;
    let (mut offset, mut movie, mut media) = (0u64, false, false);
    for _ in 0..4096 {
        if offset == len {
            break;
        }
        file.seek(SeekFrom::Start(offset)).map_err(fail)?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header).map_err(|_| bad())?;
        let mut size = u32::from_be_bytes(header[..4].try_into().unwrap()) as u64;
        let kind = &header[4..];
        let mut min = 8;
        if size == 1 {
            let mut ext = [0u8; 8];
            file.read_exact(&mut ext).map_err(|_| bad())?;
            size = u64::from_be_bytes(ext);
            min = 16;
        }
        if size < min || size > len - offset || (offset == 0 && kind != b"ftyp") {
            return Err(bad());
        }
        movie |= kind == b"moov" && size > min;
        media |= kind == b"mdat" && size > min;
        offset += size;
    }
    if offset != len || !movie || !media {
        return Err(bad());
    }
    file.rewind().map_err(fail)
}

fn valid_label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
}
fn validate_path(root: &Path, path: &Path) -> ResultOf<()> {
    let stem = path.file_stem().and_then(|s| s.to_str()).ok_or_else(bad)?;
    if !valid_label(stem)
        || stem.len() > 180
        || stem.ends_with(['.', ' '])
        || stem.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
    {
        return Err(bad());
    }
    let key = stem
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    if matches!(key.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            key.strip_prefix(prefix)
                .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
        })
    {
        return Err(bad());
    }
    let parent = root.join(stem);
    if path.as_os_str() != parent.join(format!("{stem}.m4b")).as_os_str()
        || !parent.symlink_metadata().is_ok_and(|m| m.is_dir())
        || parent.canonicalize().map_err(fail)? != parent
    {
        return Err(bad());
    }
    Ok(())
}

fn fields(mut p: V, path: &Path) -> ResultOf<V> {
    if p["sidecar"] == true {
        const LIMIT: u64 = 32 * 1024 * 1024;
        let mut bytes = Vec::new();
        regular(&path.with_extension("json"), LIMIT)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(fail)?;
        if bytes.len() as u64 > LIMIT {
            return Err(bad());
        }
        p = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    }
    if !p.is_object() {
        return Err(bad());
    }
    Ok(p)
}

fn aligned(p: &mut V, record: &mut V) -> ResultOf<V> {
    let duration = record["book"]["duration"].as_f64().ok_or_else(bad)?;
    let title = match p["title"].as_str() {
        Some(t) => t,
        None if p["title"].is_null() => record["book"]["title"].as_str().ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if !valid_label(title)
        || (!p["author"].is_null() && !p["author"].as_str().is_some_and(valid_label))
    {
        return Err(bad());
    }
    record["book"]["title"] = json!(title);
    if !p["author"].is_null() {
        record["book"]["author"] = p["author"].take();
    }
    record["book"]["kind"] = json!("tts");
    record["book"]["visibility"] = json!("private");
    let chapters = p["chapters"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 4096)
        .ok_or_else(bad)?;
    let mut end = 0.;
    let mut rows = vec![];
    for (index, ch) in chapters.iter().enumerate() {
        let title = ch["title"]
            .as_str()
            .filter(|s| valid_label(s))
            .ok_or_else(bad)?;
        let start = ch["start"]
            .as_f64()
            .filter(|t| *t >= 0. && (*t - end).abs() < 0.001)
            .ok_or_else(bad)?;
        end = ch["end"]
            .as_f64()
            .filter(|t| *t > start && *t <= duration + 0.1)
            .ok_or_else(bad)?;
        if index + 1 == chapters.len() {
            if (duration - end).abs() > 0.1 || duration <= start {
                return Err(bad());
            }
            end = duration;
        }
        rows.push(json!({"index":index,"title":title,"start":start,"end":end,"source":"file"}));
    }
    record["book"]["chapters"] = json!(rows.len());
    record["chapters"] = V::Array(rows);
    let mut segments = p["text"].take();
    let list = segments
        .as_array_mut()
        .filter(|s| !s.is_empty() && s.len() <= 100_000)
        .ok_or_else(bad)?;
    for s in list {
        let words = s["words"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 1024)
            .ok_or_else(bad)?;
        if words
            .iter()
            .any(|w| !w["w"].as_str().is_some_and(valid_label))
        {
            return Err(bad());
        }
    }
    Ok(json!({"aligned":true,"segments":segments}))
}

pub(super) fn run(ctx: &Ctx, method: &str, p: V) -> ResultOf<V> {
    let base = ctx.data_dir().canonicalize().map_err(fail)?;
    let root = directory(&base.join("made"))?;
    if method == "made_folder" {
        return Ok(json!({"path":root}));
    }
    let path = PathBuf::from(p["path"].as_str().ok_or_else(bad)?);
    validate_path(&root, &path)?;
    let mut audio = regular(&path, 4 * 1024 * 1024 * 1024)?;
    finalized(&mut audio)?;
    let mut p = fields(p, &path)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut audio, &mut hash).map_err(fail)?;
    hash.update(serde_json::to_vec(&p).map_err(fail)?);
    let fingerprint = format!("{:x}", hash.finalize());
    let mut decoded = false;
    let _ = amp_pcm::blocks(&path, 0., |samples, _| {
        decoded = !samples.is_empty();
        Err("Probe complete".into())
    });
    if !decoded {
        return Err(bad());
    }
    let (mut record, tracks) = scan::made_record(&path).ok_or_else(bad)?;
    let payload = aligned(&mut p, &mut record)?;
    let id = record["book"]["id"].as_str().ok_or_else(bad)?;
    let db = open(ctx)?;
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
        .map_err(fail)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS made_receipts(book TEXT PRIMARY KEY,fingerprint TEXT NOT NULL);
        CREATE TRIGGER IF NOT EXISTS made_cleanup AFTER DELETE ON books BEGIN DELETE FROM made_receipts WHERE book=OLD.id; END;").map_err(fail)?;
    if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM made_receipts WHERE book=? AND fingerprint=?)",
            [id, &fingerprint],
            |row| row.get::<_, bool>(0),
        )
        .map_err(fail)?
    {
        return Ok(json!({"id":id}));
    }
    if tx
        .execute(
            "INSERT OR IGNORE INTO books VALUES(?,?,?)",
            rusqlite::params![id, record.to_string(), tracks.to_string()],
        )
        .map_err(fail)?
        != 1
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "That audiobook already exists. Choose a new title.",
        ));
    }
    let folder = root.to_str().ok_or_else(bad)?;
    tx.execute(
        "INSERT OR IGNORE INTO folders VALUES(?,unixepoch())",
        [folder],
    )
    .map_err(fail)?;
    tx.execute("INSERT INTO book_folders VALUES(?,?)", [id, folder])
        .map_err(fail)?;
    tx.execute("INSERT INTO made_receipts VALUES(?,?)", [id, &fingerprint])
        .map_err(fail)?;
    let dir = directory(&base.join("transcripts"))?;
    let (txt, metadata) = transcript::stage(&tx, id, &payload, ctx)?;
    let text = dir.join(format!("{id}.txt"));
    let json = dir.join(format!("{id}.json"));
    txt.persist_noclobber(&text).map_err(fail)?;
    if let Err(e) = metadata.persist_noclobber(&json) {
        let _ = fs::remove_file(text);
        return Err(fail(e));
    }
    if let Err(e) = tx.commit() {
        let _ = fs::remove_file(text);
        let _ = fs::remove_file(json);
        return Err(fail(e));
    }
    ctx.announce("bookshelf.changed", json!({"id":id}));
    if let Ok(paths) = folders::list(&db) {
        ctx.announce("bookshelf.folders", json!({"paths":paths}));
    }
    Ok(json!({"id":id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    const AAC: &[u8] = include_bytes!("../../lab/src/voice-fixture.mp4");
    fn request(origin: Origin, method: &str, params: V) -> Request {
        Request {
            id: 1,
            engine: "bookshelf".parse().unwrap(),
            method: method.into(),
            params,
            origin,
        }
    }
    fn lab() -> Origin {
        Origin::Addon {
            id: "lab".parse().unwrap(),
        }
    }
    fn metadata() -> V {
        json!({"title":"Fixture","author":"Test","chapters":[{"title":"First","start":0,"end":1.5},{"title":"Second","start":1.5,"end":3.4}],
        "text":[{"start":0,"end":1,"text":"First","words":[{"w":"First","t":0.1}]},
        {"start":2,"end":3,"text":"Synthetic sentence","words":[{"w":"Synthetic","t":2.0},{"w":"sentence","t":2.5}]}]})
    }

    #[tokio::test]
    async fn made_registration_is_private_searchable_aligned_and_repeatable() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
        let mut engine = Bookshelf::default();
        engine.start(ctx.clone()).await.unwrap();
        for origin in [
            Origin::LocalUi,
            Origin::Engine {
                engine: "player".parse().unwrap(),
            },
            Origin::Addon {
                id: "community.test.fake".parse().unwrap(),
            },
        ] {
            for method in ["add_made", "made_folder"] {
                assert!(
                    matches!(engine.handle(request(origin.clone(),method,json!({})),&ctx).await,Outcome::Error(e) if e.code==ErrorCode::Denied)
                );
            }
        }
        let Outcome::Ok(folder) = engine
            .handle(request(lab(), "made_folder", json!({})), &ctx)
            .await
        else {
            panic!("missing output folder")
        };
        let dir = Path::new(folder["path"].as_str().unwrap()).join("Fixture");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("Fixture.m4b");
        fs::write(&path, AAC).unwrap();
        let args = json!({"path":path,"sidecar":true});
        let mut invalid = metadata();
        invalid["text"][1]["words"][0]["t"] = json!(8.);
        fs::write(path.with_extension("json"), invalid.to_string()).unwrap();
        assert!(run(&ctx, "add_made", args.clone()).is_err());
        assert_eq!(
            engine
                .db
                .as_ref()
                .unwrap()
                .query_row("SELECT count(*) FROM books", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        fs::write(path.with_extension("json"), metadata().to_string()).unwrap();
        let result = engine
            .handle(request(lab(), "add_made", args.clone()), &ctx)
            .await;
        let Outcome::Ok(ref registered) = result else {
            panic!("registration failed {result:?}")
        };
        let id = registered["id"].clone();
        let key = json!({"id":id});
        let data = engine.call("get", key.clone(), &ctx).unwrap();
        assert_eq!(data["book"]["visibility"], "private");
        assert_eq!(data["book"]["transcript"], "aligned");
        assert_eq!(data["book"]["kind"], "tts");
        assert_eq!(data["chapters"][1]["title"], "Second");
        let hits = engine
            .call(
                "search",
                json!({"id":id,"query":"Synthetic sentence"}),
                &ctx,
            )
            .unwrap();
        assert_eq!(hits[0]["at"], 2.);
        let bookmark = engine
            .call("bookmark", json!({"id":id,"at":2.2}), &ctx)
            .unwrap();
        assert_eq!(bookmark["quote"], "First Synthetic");
        let export = engine
            .call("export", json!({"id":id,"format":"srt"}), &ctx)
            .unwrap();
        assert!(
            fs::read_to_string(export["path"].as_str().unwrap())
                .unwrap()
                .contains("Synthetic sentence")
        );
        engine.stop().await;
        engine.start(ctx.clone()).await.unwrap();
        assert_eq!(
            engine
                .handle(request(lab(), "add_made", args.clone()), &ctx)
                .await,
            result
        );
        let after = engine.call("get", key, &ctx).unwrap();
        assert_eq!(after["bookmarks"][0]["quote"], bookmark["quote"]);
        fs::write(path.with_extension("json"), invalid.to_string()).unwrap();
        assert!(run(&ctx, "add_made", args).is_err());
        assert_eq!(fs::read(path).unwrap(), AAC);
        engine.stop().await;
    }

    #[test]
    fn made_rejects_path_escape_links_partial_output_and_malformed_timing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        assert!(finalized(&mut std::io::Cursor::new(AAC)).is_ok());
        assert!(finalized(&mut std::io::Cursor::new(&AAC[..AAC.len() - 1])).is_err());
        for bad_path in [
            "../Book/Book.m4b",
            "Book/Other.m4b",
            "Book/Book.m4b.part",
            "Book/Book.aac",
            "CON/CON.m4b",
            "Book/../Other/Other.m4b",
        ] {
            assert!(validate_path(&root, &root.join(bad_path)).is_err());
        }
        let original = root.join("original");
        fs::write(&original, AAC).unwrap();
        // Some SMB servers report one link even after a successful hard_link.
        // Run this assertion on local Windows volumes (including CI) and Unix.
        let remote = cfg!(windows) && root.to_string_lossy().starts_with(r"\\?\UNC\");
        if !remote {
            let copy = root.join("hardlink");
            fs::hard_link(&original, &copy).unwrap();
            assert!(regular(&copy, 100000).is_err());
        }
        #[cfg(unix)]
        {
            let link = root.join("link");
            std::os::unix::fs::symlink(&original, &link).unwrap();
            assert!(regular(&link, 100000).is_err());
        }
        let mut invalid = metadata();
        invalid["chapters"][1]["start"] = json!(0.3);
        let mut record = json!({"book":{"duration":3.4}});
        assert!(aligned(&mut invalid, &mut record).is_err());
        let mut invalid = metadata();
        invalid["text"][0]["words"] = json!([]);
        assert!(aligned(&mut invalid, &mut record).is_err());
    }
}
