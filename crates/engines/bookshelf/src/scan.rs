use super::*;
struct Track {
    path: PathBuf,
    title: String,
    album: Option<String>,
    author: Option<String>,
    narrator: Option<String>,
    series: Option<String>,
    movement: Option<f64>,
    synthetic: bool,
    rating: &'static str,
    cover: Option<String>,
    number: Option<u32>,
    seconds: f64,
    bytes: Option<u64>,
}
fn natural(name: &Path) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for ch in name.to_string_lossy().to_lowercase().chars().chain(['\0']) {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        if !digits.is_empty() {
            out.push_str(&format!("{digits:0>20}"));
            digits.clear();
        }
        out.push(ch);
    }
    out
}
fn read(path: PathBuf) -> Option<Track> {
    let input = storage::open(&path).ok()?;
    let bytes = input.metadata().ok().map(|m| m.len());
    let file = lofty::probe::Probe::new(std::io::BufReader::new(input))
        .guess_file_type()
        .ok()?
        .read()
        .ok()?;
    let seconds = file.properties().duration().as_secs_f64();
    if seconds <= 0. {
        return None;
    }
    let tag = file.primary_tag().or_else(|| file.first_tag());
    use lofty::tag::ItemKey;
    let field = |key| tag.and_then(|t| t.get_string(key)).map(str::to_owned);
    let rating = if tag
        .and_then(|t| t.genre())
        .is_some_and(|g| g.to_ascii_lowercase().contains("erotica"))
    {
        "adult"
    } else {
        match field(ItemKey::ParentalAdvisory).as_deref() {
            Some("1" | "4" | "explicit" | "Explicit") => "explicit",
            Some("2" | "clean" | "Clean") => "all",
            _ => "unrated",
        }
    };
    Some(Track {
        rating,
        narrator: field(ItemKey::Composer),
        series: field(ItemKey::ContentGroup),
        movement: field(ItemKey::MovementNumber).and_then(|v| v.split('/').next()?.parse().ok()),
        synthetic: [
            ItemKey::EncoderSoftware,
            ItemKey::EncodedBy,
            ItemKey::Comment,
        ]
        .into_iter()
        .filter_map(field)
        .any(|s| detect::tts(&s)),
        cover: tag
            .and_then(|t| t.pictures().first())
            .and_then(|p| super::cover::thumbnail(p.data())),
        title: tag
            .and_then(|t| t.title())
            .map(|t| t.into_owned())
            .unwrap_or_else(|| {
                amp_pcm::audio_name(&path)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }),
        album: tag.and_then(|t| t.album()).map(|v| v.into_owned()),
        author: tag
            .and_then(|t| t.artist())
            .map(|v| v.into_owned())
            .or_else(|| field(ItemKey::AlbumArtist)),
        number: tag.and_then(|t| t.track()),
        seconds,
        bytes,
        path,
    })
}
type Batch = (Vec<PathBuf>, Vec<(V, V)>, bool, Vec<String>);
fn has_audio(folder: &Path) -> bool {
    storage::entries(folder)
        .into_iter()
        .flatten()
        .any(|(path, is_dir)| {
            !is_dir
                && amp_pcm::audio_name(&path)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "mp3" | "wav" | "flac" | "ogg" | "opus"
                        )
                    })
        })
}
fn collect(
    dir: &Path,
    parent: Option<String>,
    organized: &std::collections::HashSet<PathBuf>,
) -> std::io::Result<Batch> {
    let mut children = vec![];
    let mut tracks = vec![];
    let mut records = vec![];
    let mut skipped = Vec::new();
    let entries = storage::entries(dir)?;
    let names = entries
        .iter()
        .filter_map(|(path, _)| path.file_name().map(|name| name.to_owned()))
        .collect::<std::collections::HashSet<_>>();
    for (path, is_dir) in entries {
        if is_dir {
            children.push(path);
            continue;
        }
        if organized.contains(&path) {
            continue;
        }
        let logical = amp_pcm::audio_name(&path);
        let wrapped = logical != path;
        if wrapped && names.contains(logical.as_os_str()) {
            continue;
        }
        let ext = logical
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        match ext.as_str() {
            "aax" | "aaxc" => records.push(record(&path, &[], true)),
            "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "m4b" => {
                if let Some(track) = read(path.clone()) {
                    if matches!(ext.as_str(), "m4a" | "m4b") {
                        records.push(record(&track.path, std::slice::from_ref(&track), false));
                    } else {
                        tracks.push(track)
                    }
                } else {
                    skipped.push(
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
            _ => {}
        }
    }
    if !tracks.is_empty() {
        tracks.sort_by_cached_key(|t| (t.number.unwrap_or(u32::MAX), natural(&t.path)));
        records.push(record(dir, &tracks, false));
    }
    let has_grouped = !tracks.is_empty();
    let grouped = records.len().checked_sub(1).filter(|_| has_grouped);
    let shared = records.len() - usize::from(has_grouped) >= 2;
    for (i, (data, _)) in records.iter_mut().enumerate() {
        let book = &mut data["book"];
        let group = if Some(i) == grouped {
            parent.as_deref()
        } else if shared {
            dir.file_name().and_then(|n| n.to_str())
        } else {
            None
        };
        let (series, index) = detect::infer(
            book["title"].as_str().unwrap_or_default(),
            dir,
            group,
            book["series"].as_str(),
            book["series_index"].as_f64(),
        );
        book["series"] = json!(series);
        book["series_index"] = json!(index);
    }
    let siblings =
        children.len() >= 2 && children.iter().filter(|p| has_audio(p)).take(2).count() == 2;
    Ok((children, records, siblings, skipped))
}
#[cfg(not(target_os = "android"))]
pub(super) fn made_record(path: &Path) -> Option<(V, V)> {
    let track = read(path.to_owned())?;
    Some(record(path, &[track], false))
}
fn record(path: &Path, tracks: &[Track], locked: bool) -> (V, V) {
    let id = format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()));
    let first = tracks.first();
    let title = first.and_then(|t| t.album.clone()).unwrap_or_else(|| {
        (if first.is_some_and(|t| t.path != path) {
            path.file_name()
        } else {
            amp_pcm::audio_name(path).file_stem()
        })
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
    });
    let mut duration = 0.;
    let mut chapters = vec![];
    let mut files = vec![];
    for track in tracks {
        let mut start = duration;
        files.push(json!({"path":track.path,"start":start,"bytes":track.bytes}));
        duration += track.seconds;
        while start < duration {
            let end = if tracks.len() == 1 {
                (start + 1200.).min(duration)
            } else {
                duration
            };
            let index = chapters.len();
            let label = if tracks.len() == 1 && duration > 1200. {
                format!("Chapter {}", index + 1)
            } else {
                track.title.clone()
            };
            chapters
                .push(json!({"index":index,"title":label,"start":start,"end":end,"source":"file"}));
            start = end;
        }
    }
    if let [track] = tracks {
        let logical = amp_pcm::audio_name(&track.path);
        let marks = if cfg!(target_os = "android") || logical != track.path {
            storage::open(&track.path)
                .map(|f| super::chapters::embedded_file(logical, duration, f))
                .unwrap_or_default()
        } else {
            super::chapters::embedded(&track.path, duration)
        };
        if !marks.is_empty() {
            chapters = marks
                .iter()
                .enumerate()
                .map(|(index, (start, title))| {
                    let end = marks.get(index + 1).map_or(duration, |m| m.0);
                    json!({"index":index,"title":title,"start":start,"end":end,"source":"file"})
                })
                .collect();
        }
    }
    let cover = tracks
        .iter()
        .find_map(|t| t.cover.clone())
        .or_else(|| first?.path.parent().and_then(super::cover::folder));
    // A clean chapter cannot clear an explicit or unclassified chapter.
    let rating = ["adult", "explicit", "unrated", "all"]
        .into_iter()
        .find(|r| tracks.iter().any(|t| t.rating == *r))
        .unwrap_or("unrated");
    let source = if rating == "unrated" {
        "default"
    } else {
        "tag"
    };
    let book = json!({"rating":rating,"rating_source":source,"id":id,"title":title,"kind":detect::kind(if locked {path.parent().unwrap_or(path)} else {first.and_then(|t|t.path.parent()).unwrap_or(path)},tracks.iter().any(|t|t.synthetic)),"author":first.and_then(|t|t.author.clone()),"series":first.and_then(|t|t.series.as_ref()),"series_index":first.and_then(|t|t.movement.or_else(||if tracks.len()==1{t.number.map(f64::from)}else{None})),"narrator":first.and_then(|t|t.narrator.as_ref()),"cover":cover,"duration":duration,"position":0,"last_played":null,"finished":false,"speed":1.0,"locked":locked,"visibility":"private","transcript":"none","files":tracks.len(),"added":now(),"chapters":chapters.len()});
    (
        json!({"book":book,"chapters":chapters,"bookmarks":[]}),
        json!(files),
    )
}
// A partially downloaded book may acquire more chapters on the next
// scan. Never shrink an existing shelf entry or re-time edited chapters.
fn extend_book(db: &Connection, id: &str, fresh: &V, tracks: &V) -> rusqlite::Result<()> {
    let Some(new) = tracks.as_array().filter(|v| v.len() > 1) else {
        return Ok(());
    };
    let (old_data, old_tracks): (String, String) =
        db.query_row("SELECT data,tracks FROM books WHERE id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let (Ok(mut data), Ok(V::Array(prev))) = (
        serde_json::from_str::<V>(&old_data),
        serde_json::from_str::<V>(&old_tracks),
    ) else {
        return Ok(());
    };
    if prev.is_empty()
        || prev.len() >= new.len()
        || data["book"]["transcript"] != "none"
        || !data["chapters"]
            .as_array()
            .is_some_and(|chapters| chapters.iter().all(|c| c["source"] == "file"))
        || !prev.iter().zip(new).all(|(a, b)| {
            a["path"] == b["path"] && a["bytes"] == b["bytes"] && a["start"] == b["start"]
        })
        || data["book"]["duration"] != new[prev.len()]["start"]
    {
        return Ok(());
    }
    for k in ["duration", "files", "chapters"] {
        data["book"][k] = fresh["book"][k].clone();
    }
    data["chapters"] = fresh["chapters"].clone();
    db.execute(
        "UPDATE books SET data=?,tracks=? WHERE id=?",
        rusqlite::params![data.to_string(), tracks.to_string(), id],
    )?;
    Ok(())
}

fn insert_folder(
    db: &Connection,
    owner: &str,
    books: Vec<(V, V)>,
    ctx: &Ctx,
) -> rusqlite::Result<usize> {
    let count = books.len();
    #[cfg(not(target_os = "android"))]
    let settings = ctx.settings().get();
    #[cfg(not(target_os = "android"))]
    let auto = settings["auto_transcribe"] == true;
    #[cfg(target_os = "android")]
    let _ = ctx;
    let tx = db.unchecked_transaction()?;
    {
        let mut insert =
            tx.prepare("INSERT INTO books VALUES(?,?,?) ON CONFLICT(id) DO NOTHING")?;
        let mut link = tx.prepare("INSERT OR IGNORE INTO book_folders VALUES(?,?)")?;
        for (data, tracks) in books {
            let id = data["book"]["id"].as_str();
            // The scanner normally derives IDs from paths. A sorted book keeps
            // its existing ID, even if its new folder would group it differently.
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM organized_paths WHERE book=?)",
                [id],
                |r| r.get::<_, bool>(0),
            )? {
                continue;
            }
            link.execute(rusqlite::params![id, owner])?;
            let added =
                insert.execute(rusqlite::params![id, data.to_string(), tracks.to_string()])?;
            if added == 0
                && let Some(id) = id
            {
                extend_book(&tx, id, &data, &tracks)?;
                tx.execute("UPDATE books SET data=json_set(data,'$.book.rating',?,'$.book.rating_source',?) WHERE id=? AND tracks=? AND CASE WHEN json_valid(data) THEN json_extract(data,'$.book.rating') IS NOT ? ELSE 0 END",
                    rusqlite::params![data["book"]["rating"].as_str(),data["book"]["rating_source"].as_str(),id,tracks.to_string(),data["book"]["rating"].as_str()])?;
            }
            #[cfg(not(target_os = "android"))]
            if added == 1 && auto && data["book"]["locked"] == false {
                let model = settings["model"].as_str().unwrap_or("base.en");
                tx.execute(
                    "INSERT INTO jobs VALUES(lower(hex(randomblob(16))),?,'queued',0,?,?)",
                    rusqlite::params![id, data["book"]["duration"].as_f64(), model],
                )?;
                tx.execute(
                    "UPDATE books SET data=json_set(data,'$.book.transcript','queued') WHERE id=?",
                    [id],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(count)
}

struct Issue {
    id: String,
    title: String,
    file: String,
    reason: &'static str,
}
impl Issue {
    fn new(dir: &Path, file: &str, reason: &'static str) -> Self {
        let key = dir.join(file);
        let title = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Selected folder");
        Self {
            id: format!("{:x}", Sha256::digest(key.as_os_str().as_encoded_bytes())),
            title: shelf::clean(title),
            file: shelf::clean(file),
            reason,
        }
    }
}

fn record_issues(db: &Connection, root: &Path, issues: Vec<Issue>) -> rusqlite::Result<()> {
    let root = root.to_string_lossy();
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM scan_issues WHERE root=?", [root.as_ref()])?;
    for item in issues {
        tx.execute(
            "INSERT OR REPLACE INTO scan_issues VALUES(?,?,?,?,?)",
            rusqlite::params![root.as_ref(), item.id, item.title, item.file, item.reason],
        )?;
    }
    tx.commit()
}

pub(super) async fn run(path: PathBuf, c: Ctx, job: String) {
    let mut found = 0;
    let mut dirs = vec![(path.clone(), None::<String>)];
    let (mut done, mut total) = (0usize, 1usize);
    let event = |state: &str, n: usize, done: usize, total: usize| {
        c.announce("bookshelf.scan",json!({"path":path,"state":state,"books_found":n,"job":job,"folders_done":done,"folders_total":total}))
    };
    event("running", 0, 0, total);
    let ctx = c.clone();
    let Ok(Ok(mut db)) = tokio::task::spawn_blocking(move || open(&ctx)).await else {
        event("failed", 0, 0, total);
        return;
    };
    let Ok(organized) = organize::tracked(&db) else {
        event("failed", 0, 0, total);
        return;
    };
    let organized = std::sync::Arc::new(organized);
    let mut failed = false;
    let mut issues = Vec::new();
    while let Some((dir, parent)) = dirs.pop() {
        let organized = organized.clone();
        let label = dir.file_name().and_then(|s| s.to_str()).map(str::to_owned);
        let scan_dir = dir.clone();
        let Ok(Ok((children, books, siblings, skipped))) =
            tokio::task::spawn_blocking(move || collect(&scan_dir, parent, &organized)).await
        else {
            failed = true;
            issues.push(Issue::new(&dir, "", "Could not read folder"));
            done += 1;
            event("running", found, done, total);
            continue;
        };
        for name in skipped {
            issues.push(Issue::new(&dir, &name, "Unreadable or incomplete audio"));
            c.announce("bookshelf.scan",json!({"job":job,"state":"running","books_found":found,"folders_done":done,"folders_total":total,"skipped":name,"reason":"Unreadable or incomplete audio"}));
        }
        total += children.len();
        let group = label.filter(|_| siblings);
        dirs.extend(children.into_iter().map(|p| (p, group.clone())));
        if !books.is_empty() {
            let owner = path.to_string_lossy().into_owned();
            let ctx = c.clone();
            let Ok((connection, result)) = tokio::task::spawn_blocking(move || {
                let result = insert_folder(&db, &owner, books, &ctx);
                (db, result)
            })
            .await
            else {
                event("failed", found, done, total);
                return;
            };
            db = connection;
            match result {
                Ok(count) => found += count,
                Err(error) => {
                    let _ = fail(error);
                    failed = true;
                }
            }
        }
        done += 1;
        event("running", found, done, total);
    }
    if record_issues(&db, &path, issues).is_err() {
        failed = true;
    }
    event(if failed { "failed" } else { "done" }, found, done, total);
}
