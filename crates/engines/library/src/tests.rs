use super::*;
use std::{fs, sync::Arc, time::Instant};
#[path = "mirror_tests.rs"]
mod mirror_tests;

pub(super) fn tone(hz: f64) -> Vec<u8> {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend(1636u32.to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    for n in [1u16, 1] {
        bytes.extend(n.to_le_bytes())
    }
    for n in [8000u32, 16000] {
        bytes.extend(n.to_le_bytes())
    }
    for n in [2u16, 16] {
        bytes.extend(n.to_le_bytes())
    }
    bytes.extend(b"data");
    bytes.extend(1600u32.to_le_bytes());
    for i in 0..800 {
        bytes.extend(
            ((10000. * (std::f64::consts::TAU * hz * i as f64 / 8000.).sin()) as i16).to_le_bytes(),
        )
    }
    bytes
}
pub(super) async fn call(e: &mut LibraryEngine, c: &Ctx, method: &str, params: Value) -> Value {
    let req = Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match e.handle(req, c).await {
        Outcome::Ok(v) => v,
        Outcome::Error(err) => panic!("{method} {err:?}"),
    }
}
#[tokio::test]
async fn local_song_edit_preserves_audio_and_id_and_rejects_unsafe_names() {
    let profile = tempfile::tempdir().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let audio = root.join("old.wav");
    let bytes = tone(220.);
    fs::write(&audio, &bytes).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), profile.path().to_owned());
    let mut engine = LibraryEngine::default();
    engine.start(ctx.clone()).await.unwrap();
    call(&mut engine, &ctx, "add_folder", json!({"path":root})).await;
    finish_scan(&mut engine, &ctx).await;
    let id = engine.index.locations[0].id.clone();
    #[cfg(windows)]
    {
        let saved = PathBuf::from(browse::display(&root));
        let name = engine
            .folders
            .remove(&engine.index.locations[0].folder)
            .unwrap();
        engine.folders.insert(saved.clone(), name);
        engine.index.locations[0].folder = saved;
    }
    fs::write(root.join("taken.wav"), b"existing").unwrap();
    for (filename, tags) in [
        ("../escape.wav", json!({})),
        ("new.mp3", json!({})),
        ("taken.wav", json!({"title":"rejected"})),
        ("new.wav", json!({"artist":5})),
    ] {
        let req = Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: "set_tags".into(),
            params: json!({"id":id,"filename":filename,"tags":tags}),
            origin: Origin::LocalUi,
        };
        assert!(engine.run(req, &ctx).await.is_err());
        assert_eq!(fs::read(&audio).unwrap(), bytes);
    }
    assert_eq!(fs::read(root.join("taken.wav")).unwrap(), b"existing");
    call(
        &mut engine,
        &ctx,
        "set_tags",
        json!({"id":id,"filename":"new.wav","tags":{"title":"New title","artist":"Singer"}}),
    )
    .await;
    assert!(!audio.exists());
    assert_eq!(fs::read(root.join("new.wav")).unwrap(), bytes);
    let song = call(&mut engine, &ctx, "song", json!({"id":id})).await;
    assert_eq!(song["title"], "New title");
    assert_eq!(song["tags"]["artist"], "Singer");
    assert!(song["path"].as_str().unwrap().ends_with("new.wav"));
    assert_eq!(
        engine.undo_sorted(&ctx).await.unwrap().unwrap()["undone"],
        1
    );
    assert_eq!(fs::read(&audio).unwrap(), bytes);
}

pub(super) async fn finish_scan(e: &mut LibraryEngine, c: &Ctx) {
    tokio::time::timeout(std::time::Duration::from_secs(90), async {
        while !call(e, c, "scans", json!({}))
            .await
            .as_array()
            .unwrap()
            .is_empty()
        {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("scan did not finish");
}

#[tokio::test]
async fn partner_folder_handles_are_public_only_and_peer_bound() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("sensitive-folder-name");
    fs::create_dir(&root).unwrap();
    for i in 0..3 {
        fs::write(root.join(format!("test{i}.wav")), tone(220. + i as f64)).unwrap();
    }
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), dir.path().join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &c).await;
    let folder = e.index.locations[0].folder.clone();
    let song = e.index.locations[0].id.clone();
    e.index
        .privacy
        .folders
        .insert(folder.clone(), Visibility::Public);
    for (loc, level) in e.index.locations.iter().zip([
        Visibility::Public,
        Visibility::Unlisted,
        Visibility::Private,
    ]) {
        e.index.privacy.songs.insert(loc.id.clone(), level);
    }
    let list = json!({"folder_peer":"one"});
    let groups = e.partner_folders(&c, &list).unwrap();
    assert_eq!(groups[0]["songs"], 1);
    assert!(!groups.to_string().contains("sensitive-folder-name"));
    assert_eq!(e.partner_folders(&c, &list).unwrap(), groups);
    let handle = &groups[0]["id"];
    let page = json!({"folder_peer":"one","folder":handle,"offset":0});
    assert_eq!(e.partner_folders(&c, &page).unwrap()["ids"], json!([song]));
    assert!(
        e.partner_folders(&c, &json!({"folder_peer":"two","folder":handle}))
            .is_err()
    );
    e.index.privacy.folders.insert(folder, Visibility::Private);
    assert_eq!(e.partner_folders(&c, &list).unwrap(), json!([]));
    assert!(e.partner_folders(&c, &page).is_err());
}

#[tokio::test]
async fn circle_tracks_exclude_unlisted_private_books_and_unknowns() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("music");
    fs::create_dir(&root).unwrap();
    for i in 0..12 {
        fs::write(
            root.join(format!("generated{i}.wav")),
            tone(300. + i as f64),
        )
        .unwrap();
    }
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), dir.path().join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &c).await;
    let mut ids = vec![];
    for (i, t) in e.index.library.tracks.iter_mut().enumerate() {
        let id = e.index.locations[i].id.clone();
        ids.push(id.clone());
        e.index.privacy.songs.insert(
            id,
            match i {
                8 | 9 => Visibility::Unlisted,
                10 => Visibility::Private,
                _ => Visibility::Public,
            },
        );
        t.title = if i < 8 {
            format!("Public {i}")
        } else {
            "excluded".into()
        };
        let p = &mut t.preparation.extensions;
        p.insert("audio_hash".into(), json!(i + 100));
        p.insert("audio_id".into(), json!({"duration_ms":270000}));
        p.insert("embedded_art".into(), json!("excluded"));
        if i == 11 {
            p.insert("media_kind".into(), json!("audiobook"));
        }
    }
    assert_eq!(ids.len(), 12);
    ids.push("unknown".into());
    let p = json!({"playlist":"a","ids":ids});
    assert!(e.circle_tracks(p.clone()).is_err());
    e.index
        .privacy
        .playlists
        .insert("a".into(), Visibility::Public);
    let metadata = e.circle_tracks(p.clone()).unwrap();
    assert_eq!(metadata.as_array().unwrap().len(), 8);
    assert!(!metadata.to_string().contains("excluded"));
    let matched=e.circle_matches(json!({"songs":[metadata[0],metadata[1],metadata[0],{"title":metadata[0]["title"],"duration_ms":270000,"audio_hash":"ffffffffffffffff"}]})).unwrap();
    assert_eq!(matched, json!([ids[0], ids[1], ids[0], null]));
    e.index.library.tracks[1]
        .preparation
        .extensions
        .insert("audio_hash".into(), json!(100));
    assert_eq!(
        e.circle_matches(json!({"songs":[metadata[0]]})).unwrap(),
        json!([null])
    );
    for row in metadata.as_array().unwrap() {
        assert_eq!(row.as_object().unwrap().len(), 4);
    }
    e.index
        .privacy
        .playlists
        .insert("a".into(), Visibility::Private);
    assert!(e.circle_tracks(p).is_err());
}

#[tokio::test]
async fn catalog_refreshes_after_startup_scan() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::write(root.join("tone.wav"), tone(440.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), root.clone());
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    let (gate, wait) = std::sync::mpsc::channel();
    e.scans.before_end = Some(wait);
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    let request = || Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: "share_catalog".into(),
        params: json!({"offset":0}),
        origin: Origin::Engine {
            engine: "server".parse().unwrap(),
        },
    };
    let first = e.run(request(), &c).await.unwrap();
    assert!(
        first["revision"]
            .as_str()
            .unwrap()
            .starts_with(catalog::SCANNING)
    );
    gate.send(()).unwrap();
    finish_scan(&mut e, &c).await;
    let mut continuation = request();
    continuation.params["revision"] = first["revision"].clone();
    assert_eq!(e.run(continuation, &c).await.unwrap(), first);
    let latest = e.run(request(), &c).await.unwrap();
    assert_eq!(latest["total"], 1);
    assert!(
        !latest["revision"]
            .as_str()
            .unwrap()
            .starts_with(catalog::SCANNING)
    );
}

#[tokio::test]
async fn folder_scan_search_edit_and_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for i in 0..20 {
        fs::write(root.join(format!("Tone {i:02}.wav")), tone(220. + i as f64)).unwrap()
    }
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), root.clone());
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    let folder = json!({"path":root});
    call(&mut e, &c, "add_folder", folder.clone()).await;
    assert_eq!(call(&mut e, &c, "folders", json!({})).await, json!([root]));
    assert_eq!(
        call(&mut e, &c, "rescan", json!({"folder":root})).await["folders"],
        1
    );
    finish_scan(&mut e, &c).await;
    assert_eq!(e.stats()["songs"], 20);
    assert!(
        !fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.engine.as_str() == "genius")
    );
    assert!(
        fake.events
            .lock()
            .unwrap()
            .iter()
            .any(|event| event.topic == "library.scan"
                && event.data["state"] == "done"
                && event.data["added"] == 20
                && event.data["changed"] == 0)
    );
    assert_eq!(
        call(&mut e, &c, "stats", json!({})).await["total_size"],
        32880
    );
    assert_eq!(
        call(&mut e, &c, "default_visibility", json!({})).await,
        "unlisted"
    );
    call(
        &mut e,
        &c,
        "set_visibility",
        json!({"folder":root,"visibility":"private"}),
    )
    .await;
    let id = e.index.locations[0].id.clone();
    call(
        &mut e,
        &c,
        "set_visibility",
        json!({"ids":[id],"visibility":"public"}),
    )
    .await;
    assert_eq!(
        call(&mut e, &c, "visibility_summary", json!({})).await,
        json!({"private":19,"public":1,"unlisted":0})
    );
    let other = e.index.locations[1].id.clone();
    call(
        &mut e,
        &c,
        "set_visibility",
        json!({"ids":[other],"visibility":"unlisted"}),
    )
    .await;
    for (playlist, visibility) in [
        ("playlist", "public"),
        ("smart", "private"),
        ("crate", "public"),
    ] {
        call(
            &mut e,
            &c,
            "set_visibility",
            json!({"playlist":playlist,"visibility":visibility}),
        )
        .await;
    }
    let project = |public_only: bool| {
        e.playlist_access(json!({"public_only":public_only,"lists":["playlist","smart","crate","default"],"songs":[id,other,e.index.locations[2].id,"unknown",id]})).unwrap()
    };
    assert_eq!(
        project(true),
        json!({"lists":["playlist","crate"],"songs":[id,id]})
    );
    assert_eq!(
        project(false),
        json!({"lists":["playlist","crate","default"],"songs":[id,other,id]})
    );
    assert_eq!(
        visibility::Policy::load(&c).unwrap().playlists["smart"],
        Visibility::Private
    );
    let guest = |method: &str, params| Request {
        id: 2,
        engine: "library".parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::Engine {
            engine: "remote".parse().unwrap(),
        },
    };
    let search = e
        .run(guest("songs", json!({"offset":0,"limit":100})), &c)
        .await
        .unwrap();
    assert_eq!(search["total"], 1);
    assert_eq!(search["songs"][0]["path"], "");
    assert!(e.run(guest("song", json!({"id":other})), &c).await.is_err());
    for addon in ["remote", "discord"] {
        let standalone = |method: &str, params| Request {
            origin: Origin::Addon {
                id: addon.parse().unwrap(),
            },
            ..guest(method, params)
        };
        let page = e
            .run(standalone("songs", json!({"offset":0,"limit":100})), &c)
            .await
            .unwrap();
        assert_eq!(page, search);
        assert!(
            e.run(standalone("song", json!({"id":other})), &c)
                .await
                .is_err()
        );
        let detail = e
            .run(
                standalone("song", json!({"id":other,"controller":true})),
                &c,
            )
            .await;
        if addon == "remote" {
            assert!(detail.unwrap().get("path").is_none());
        } else {
            assert!(detail.is_err());
        }
    }
    let partner_song = |song: &str| Request {
        id: 3,
        engine: "library".parse().unwrap(),
        method: "partner_song".into(),
        params: json!({"id":song}),
        origin: Origin::Engine {
            engine: "server".parse().unwrap(),
        },
    };
    assert!(e.run(partner_song(&id), &c).await.unwrap()["path"].is_string());
    assert_eq!(
        e.run(partner_song(&other), &c).await.unwrap_err().code,
        ErrorCode::NotFound
    );
    let partner = e
        .audience_page(false, json!({"offset":0,"limit":10}))
        .unwrap();
    assert_eq!(partner["total"], 2);
    assert_eq!(partner["songs"][0]["path"], "");
    assert_eq!(partner["songs"][1]["access"], "request");
    assert_eq!(partner["songs"][1].as_object().unwrap().len(), 4);
    assert_eq!(
        e.audience_page(true, json!({"offset":0,"limit":10}))
            .unwrap()["total"],
        1
    );
    call(
        &mut e,
        &c,
        "set_visibility",
        json!({"folder":root,"visibility":null}),
    )
    .await;
    call(
        &mut e,
        &c,
        "set_visibility",
        json!({"ids":[id],"visibility":null}),
    )
    .await;
    let share = |caller: &str| Request {
        id: 2,
        engine: "library".parse().unwrap(),
        method: "share_catalog".into(),
        params: json!({"offset":19}),
        origin: Origin::Engine {
            engine: caller.parse().unwrap(),
        },
    };
    assert_eq!(
        e.run(share("remote"), &c).await.unwrap_err().code,
        ErrorCode::Denied
    );
    let shared = e.run(share("server"), &c).await.unwrap();
    let continuation = || {
        let mut req = share("server");
        req.params["revision"] = shared["revision"].clone();
        req
    };
    assert!(shared["revision"].is_string());
    assert_eq!(e.run(continuation(), &c).await.unwrap(), shared);
    let mut conditional = continuation();
    let tracks: Vec<CatalogTrack> = parse(shared["songs"].clone()).unwrap();
    conditional.params["digest"] = json!(catalog::digest(&tracks).unwrap());
    let reused = e.run(conditional, &c).await.unwrap();
    assert_eq!(reused["songs"], json!([]));
    assert!(reused["reused_digest"].is_string());
    assert_eq!(shared["total"], 20);
    let hidden: Vec<_> = e
        .index
        .locations
        .iter()
        .take(3)
        .map(|l| l.id.clone())
        .collect();
    assert_eq!(
        call(&mut e, &c, "visibility_default", json!({})).await["visibility"],
        "unlisted"
    );
    let change = call(
        &mut e,
        &c,
        "set_visibility",
        json!({"ids":hidden,"visibility":"private"}),
    )
    .await;
    assert_eq!(change["changed"], 3);
    assert_eq!(
        e.run(continuation(), &c).await.unwrap_err().code,
        ErrorCode::Busy
    );
    let mut first = share("server");
    first.params["offset"] = json!(0);
    let visible = e.run(first, &c).await.unwrap();
    assert_eq!(visible["total"], 17);
    let mut browse = share("server");
    browse.method = "songs".into();
    browse.params = json!({"offset":0,"limit":50});
    let page = e.run(browse, &c).await.unwrap();
    assert_eq!(page["total"], 17);
    assert!(
        page["songs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["path"] == "")
    );
    let mut stats = share("server");
    stats.method = "stats".into();
    stats.params = json!({});
    let totals = e.run(stats.clone(), &c).await.unwrap();
    assert_eq!(totals["songs"], 17);
    let public_size: u64 = e
        .index
        .locations
        .iter()
        .filter(|l| !hidden.contains(&l.id))
        .map(|l| l.size)
        .sum();
    assert_eq!(totals["total_size"], public_size);
    assert!(totals["last_scan"].is_null());
    assert_eq!(e.stats()["songs"], 20);
    let mut art = share("server");
    art.method = "artwork".into();
    art.params = json!({"id":hidden[0],"size":256});
    assert_eq!(e.run(art, &c).await.unwrap_err().code, ErrorCode::NotFound);
    let mut stream = share("server");
    stream.method = "song".into();
    stream.params = json!({"id":hidden[0]});
    assert_eq!(
        e.run(stream, &c).await.unwrap_err().code,
        ErrorCode::NotFound
    );
    assert!(
        visible["songs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| !hidden.iter().any(|id| s["id"] == *id))
    );
    assert_eq!(e.index.row(0).visibility, Some(Visibility::Private));
    let saved = visibility::Policy::load(&c).unwrap();
    assert!(!saved.shared(&e.index.locations[e.index.lookup(&hidden[0]).unwrap()]));
    call(
        &mut e,
        &c,
        "set_visibility",
        json!({"ids":hidden,"visibility":null}),
    )
    .await;
    assert_eq!(e.index.row(0).visibility, None);
    call(
        &mut e,
        &c,
        "set_visibility_default",
        json!({"visibility":"private"}),
    )
    .await;
    assert_eq!(e.run(share("server"), &c).await.unwrap()["total"], 0);
    let private = e.run(stats, &c).await.unwrap();
    for field in ["songs", "folders", "devices", "waiting", "total_size"] {
        assert_eq!(private[field], 0);
    }
    assert!(private["analysed"].is_null());
    call(
        &mut e,
        &c,
        "set_visibility_default",
        json!({"visibility":"unlisted"}),
    )
    .await;
    assert_eq!(shared["next_offset"], Value::Null);
    assert_eq!(shared["songs"].as_array().unwrap().len(), 1);
    for field in ["path", "art", "on", "cues"] {
        assert!(shared["songs"][0].get(field).is_none());
    }
    let page = call(
        &mut e,
        &c,
        "songs",
        json!({"query":"tone 09","sort":"title","offset":0,"limit":5}),
    )
    .await;
    assert_eq!(page["total"], 1);
    let id = &page["songs"][0]["id"];
    assert!(id.is_string());
    let params = json!({"id":id});
    call(
        &mut e,
        &c,
        "set_tags",
        json!({"id":id,"tags":{"artist":"Synth","rating":4}}),
    )
    .await;
    assert_eq!(
        e.run(continuation(), &c).await.unwrap_err().code,
        ErrorCode::Busy
    );
    call(
        &mut e,
        &c,
        "set_cues",
        json!({"id":id,"cues":[{"id":"intro","label":"Intro","kind":"hot_cue","seconds":0.01}]}),
    )
    .await;
    let typo = call(
        &mut e,
        &c,
        "songs",
        json!({"query":"synht","offset":0,"limit":5}),
    )
    .await;
    assert_eq!(typo["total"], 1);
    assert_eq!(typo["did_you_mean"], "synth");
    assert_eq!(typo["songs"][0]["match"], "fuzzy");
    let audio = root.join("Tone 09.wav");
    let mut saved = data::preparation::load(&audio).unwrap();
    assert_eq!(saved.extensions["artist"], "Synth");
    assert_eq!(saved.manual_cues[0].label, "Intro");
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(16, 16)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let key = data::artwork::save(&root, &png.into_inner()).unwrap();
    saved.bpm = Some(128.);
    saved.harmonic_key = Some("8A".into());
    saved.extensions.insert("energy".into(), json!(0.5));
    saved.extensions.insert("artwork_id".into(), json!(key));
    data::preparation::save(&root, Path::new("Tone 09.wav"), &saved).unwrap();
    let ids: Vec<_> = e
        .index
        .locations
        .iter()
        .filter(|l| l.id != *id)
        .take(2)
        .map(|l| l.id.clone())
        .chain([id.as_str().unwrap().to_owned()])
        .collect();
    let skip = json!({"ids":ids,"skip":true});
    assert_eq!(
        call(&mut e, &c, "set_skip", skip.clone()).await["changed"],
        3
    );
    assert_eq!(call(&mut e, &c, "set_skip", skip).await["changed"], 0);
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    finish_scan(&mut e, &c).await;
    let page = call(
        &mut e,
        &c,
        "songs",
        json!({"query":"tone 09","offset":0,"limit":5}),
    )
    .await;
    let row = &page["songs"][0];
    assert_eq!(row["skip"], true);
    let allowed = call(
        &mut e,
        &c,
        "songs",
        json!({"skip":false,"offset":0,"limit":20}),
    )
    .await;
    assert_eq!(allowed["total"], 17);
    assert!(
        allowed["songs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["skip"] == false)
    );
    assert_eq!(row["artist"], "Synth");
    assert_eq!(row["key"], "8A");
    assert_eq!(row["bpm"], 128.);
    assert_eq!(row["energy"], 5.5);
    assert_eq!(row["cues"], 1);
    assert_eq!(row["cues_yours"], true);
    assert_eq!(row["analysis"], "waiting");
    assert_eq!(row["on"], json!(["This PC"]));
    assert_eq!(row["match"], "exact");
    assert!(
        row["art"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert_eq!(page.get("did_you_mean"), Some(&Value::Null));
    let stats = call(&mut e, &c, "stats", json!({})).await;
    assert_eq!(stats["devices"], 1);
    assert_eq!(stats["waiting"], 20);
    assert_eq!(stats.get("analysed"), Some(&Value::Null));
    let song = call(&mut e, &c, "song", params).await;
    assert_eq!(song["tags"]["rating"], 4);
    assert_eq!(song["cues"][0]["id"], "intro");
    let url = call(&mut e, &c, "artwork", json!({"id":id,"size":8})).await;
    let bytes = STANDARD
        .decode(
            url.as_str()
                .unwrap()
                .strip_prefix("data:image/png;base64,")
                .unwrap(),
        )
        .unwrap();
    assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 8);
    call(&mut e, &c, "remove_folder", folder).await;
    assert_eq!(call(&mut e, &c, "stats", json!({})).await["songs"], 0);
    assert!(audio.exists());
    let events = fake.events.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.topic == "library.scan" && e.data["state"] == "done")
    );
    assert_eq!(
        events.last().unwrap().data["removed"]
            .as_array()
            .unwrap()
            .len(),
        20
    );
}
#[tokio::test]
async fn first_page_through_engine() {
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), PathBuf::new());
    let mut e = LibraryEngine::default();
    for i in 0..10_000 {
        let path = PathBuf::from(format!("{i}.wav"));
        e.index.insert(
            data::Track {
                title: format!("Tone {i:04}"),
                path: path.clone(),
                preparation: Default::default(),
            },
            Location {
                art: None,
                folder: PathBuf::new(),
                root: PathBuf::new(),
                relative: path,
                id: i.to_string(),
                size: 0,
                modified: None,
            },
        );
    }
    let start = Instant::now();
    let page = call(
        &mut e,
        &c,
        "songs",
        json!({"query":"tone","sort":"title","offset":0,"limit":50}),
    )
    .await;
    let elapsed = start.elapsed();
    assert_eq!(page["total"], 10000);
    assert_eq!(page["songs"][49]["title"], "Tone 0049");
    eprintln!("Indexed songs first page {elapsed:?}");
    let start = Instant::now();
    let page = call(
        &mut e,
        &c,
        "songs",
        json!({"query":"toen","sort":"title","offset":0,"limit":50}),
    )
    .await;
    let typo = start.elapsed();
    assert_eq!(page["total"], 10000);
    assert_eq!(page["did_you_mean"], "tone");
    assert_eq!(page["songs"][0]["match"], "fuzzy");
    eprintln!("Indexed typo first page {typo:?}");
    if !cfg!(debug_assertions) {
        assert!(typo.as_millis() < 150)
    }
    if !cfg!(debug_assertions) {
        assert!(elapsed.as_millis() < 150)
    }
}

#[tokio::test]
async fn genius_publication_preserves_manual_fields_and_survives_a_move() {
    let profile = tempfile::tempdir().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let audio = root.join("old.wav");
    let bytes = tone(220.);
    fs::write(&audio, &bytes).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), profile.path().to_owned());
    let mut engine = LibraryEngine::default();
    engine.start(ctx.clone()).await.unwrap();
    call(&mut engine, &ctx, "add_folder", json!({"path":root})).await;
    finish_scan(&mut engine, &ctx).await;
    assert_eq!(engine.stats()["songs"], 1);
    let id = engine.index.locations[0].id.clone();
    let request = |method: &str, params: Value| Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::Engine {
            engine: "genius".parse().unwrap(),
        },
    };
    let mut denied = request("apply_analysis", json!({"id":id,"state":"running"}));
    denied.origin = Origin::Engine {
        engine: "quick".parse().unwrap(),
    };
    assert!(matches!(
        engine.handle(denied, &ctx).await,
        Outcome::Error(ApiError {
            code: ErrorCode::Denied,
            ..
        })
    ));
    let fields = json!({
        "grid":{"value":{"bpm":124.,"beat_offset":0.02},"confidence":1.0,"source":"manual"},
        "key":{"value":"9A","confidence":0.9,"source":"quick"},
        "energy":{"value":5.5,"confidence":0.95,"source":"deep"}
    });
    engine
        .run(
            request(
                "apply_analysis",
                json!({"id":id,"state":"yours","fields":fields}),
            ),
            &ctx,
        )
        .await
        .unwrap();
    let saved = data::preparation::load(&audio).unwrap();
    assert_eq!(saved.harmonic_key.as_deref(), Some("9A"));
    assert_eq!(saved.extensions["energy"], 0.5);
    assert_eq!(saved.beat_offset, Some(0.02));
    assert_eq!(saved.extensions["genius"]["key"]["source"], "quick");
    assert!(saved.manual_override);
    assert_eq!(engine.stats()["analysed"], 1);
    assert_eq!(engine.stats()["waiting"], 0);
    call(
        &mut engine,
        &ctx,
        "set_organize_rules",
        json!({"music":{"mode":"sort","tags":"write","on":true}}),
    )
    .await;
    let moved=engine.run(request("apply_analysis",json!({"id":id,"state":"yours","fields":{"bpm":{"value":88.0,"confidence":0.5,"source":"deep"}},"tags":{"title":"Recorded","artist":"Example","album":"Demo","track":1},"organize":true,"write_tags":true})),&ctx).await.unwrap();
    assert_eq!(moved["id"], id);
    assert!(!audio.exists());
    call(&mut engine, &ctx, "rescan", json!({})).await;
    finish_scan(&mut engine, &ctx).await;
    let page = call(
        &mut engine,
        &ctx,
        "songs",
        json!({"query":"Recorded","offset":0,"limit":1}),
    )
    .await;
    assert_eq!(page["songs"][0]["id"], id);
    assert_eq!(page["songs"][0]["bpm"], 124.);
    assert_eq!(page["songs"][0]["analysis"], "yours");
    let result = engine
        .run(request("undo_analysis", json!({})), &ctx)
        .await
        .unwrap();
    assert_eq!(result["id"], id);
    assert_eq!(fs::read(audio).unwrap(), bytes);
}

#[tokio::test]
async fn paired_library_merges_audio_and_forgets_on_unpair() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), root.clone());
    let mut engine = LibraryEngine::default();
    let audio = tone(440.);
    fs::write(root.join("Local.wav"), &audio).unwrap();
    call(&mut engine, &ctx, "add_folder", json!({"path":root})).await;
    call(&mut engine, &ctx, "rescan", json!({"folder":root})).await;
    finish_scan(&mut engine, &ctx).await;
    let source = "b".repeat(64);
    fake.replies.lock().unwrap().extend([
        ("server.catalog_source".into(), Outcome::Ok(json!(source))),
        (
            "server.fetch_catalog".into(),
            Outcome::Ok(json!({"revision":"fixture","total":2,"songs":[
                {"id":"copy","title":"Same audio","size":audio.len()},
                {"id":"elsewhere","title":"Levels","artist":"Avicii","size":audio.len()+1}
            ]})),
        ),
    ]);
    engine.attach(&ctx, json!({"name":"OFFICECOMP"})).unwrap();
    engine.refresh.take().unwrap().await.unwrap();
    let publish = |name: &str| {
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.method == name)
            .unwrap()
            .clone()
    };
    fake.replies.lock().unwrap().insert(
        "server.fetch_catalog".into(),
        Outcome::Ok(json!(format!("{:x}", Sha256::digest(&audio)))),
    );
    engine.run(publish("publish_catalog"), &ctx).await.unwrap();
    engine.comparison.take().unwrap().await.unwrap();
    let remote_page = call(
        &mut engine,
        &ctx,
        "songs",
        json!({"device":"OFFICECOMP","offset":1,"limit":1}),
    )
    .await;
    assert_eq!(remote_page["total"], 2);
    assert_eq!(remote_page["songs"][0]["title"], "Levels");
    let single = call(&mut engine, &ctx, "songs", json!({"offset":2,"limit":1})).await;
    assert_eq!(single["total"], 3);
    assert_eq!(single["songs"][0]["title"], "Levels");
    engine.run(publish("publish_copies"), &ctx).await.unwrap();
    let local_page = call(
        &mut engine,
        &ctx,
        "songs",
        json!({"device":"This PC","offset":0,"limit":10}),
    )
    .await;
    assert_eq!(local_page["total"], 1);
    assert_eq!(local_page["songs"][0]["on"][1], "OFFICECOMP");
    assert_eq!(engine.stats()["devices"], 2);
    assert_eq!(engine.stats()["songs"], 2);
    let page = call(&mut engine, &ctx, "songs", json!({"offset":0,"limit":10})).await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["songs"][0]["on"][1], "OFFICECOMP");
    let page = call(
        &mut engine,
        &ctx,
        "songs",
        json!({"query":"levles","offset":0,"limit":1}),
    )
    .await;
    let remote = &page["songs"][0];
    assert_eq!(remote["id"], format!("server:{source}:elsewhere"));
    assert_eq!(remote["path"], "");
    assert_eq!(remote["on"], json!(["OFFICECOMP"]));
    let detail = call(&mut engine, &ctx, "song", json!({"id":remote["id"]})).await;
    assert_eq!(detail["title"], "Levels");
    assert_eq!(detail["tags"]["artist"], "Avicii");
    assert_eq!(detail["path"], "");
    assert_eq!(detail["cues"], json!([]));
    assert_eq!(detail["preparation"]["cue_in"], 0.0);
    engine.attach(&ctx, json!({})).unwrap();
    assert_eq!(engine.stats()["devices"], 1);
    assert_eq!(engine.stats()["songs"], 1);
}

#[tokio::test]
async fn manual_catalog_denial_hides_rows_but_keeps_paired_watcher() {
    let temp = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), temp.path().into());
    fake.replies.lock().unwrap().extend([
        (
            "server.catalog_source".into(),
            Outcome::Ok(json!("b".repeat(64))),
        ),
        (
            "server.fetch_catalog".into(),
            Outcome::Ok(
                json!({"revision":"v","total":1,"songs":[{"id":"x","title":"Tone","size":1}]}),
            ),
        ),
    ]);
    let mut e = LibraryEngine::default();
    call(&mut e, &ctx, "sync_catalog", json!({})).await;
    assert_eq!(e.stats()["songs"], 1);
    fake.replies.lock().unwrap().insert(
        "server.fetch_catalog".into(),
        Outcome::error(ErrorCode::Denied, "Revoked"),
    );
    let request = Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: "sync_catalog".into(),
        params: json!({}),
        origin: Origin::LocalUi,
    };
    assert_eq!(
        e.run(request, &ctx).await.unwrap_err().code,
        ErrorCode::Denied
    );
    assert_eq!(e.stats()["songs"], 0);
    assert!(e.catalog_denied);
    assert!(e.refresh.is_some());
    e.stop().await;
}

#[tokio::test]
async fn cached_catalog_survives_restart_and_incomplete_sync() {
    let temp = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), temp.path().to_owned());
    let mut e = LibraryEngine::default();
    let select = |id: &str| {
        fake.replies.lock().unwrap().insert(
            "server.catalog_source".into(),
            Outcome::Ok(json!(id.repeat(64))),
        );
    };
    select("a");
    let reply = |total: usize, next: Option<usize>| {
        fake.replies.lock().unwrap().insert("server.fetch_catalog".into(),Outcome::Ok(json!({"revision":"a","total":total,"next_offset":next,"songs":[{"id":"song","title":"Tone","size":1,"path":"excluded"}]})));
    };
    reply(1, None);
    assert_eq!(
        call(&mut e, &c, "sync_catalog", json!({})).await["total"],
        1
    );
    assert_eq!(e.stats()["devices"], 2);
    assert_eq!(e.stats()["songs"], 1);
    let cached = call(&mut e, &c, "cached_catalog", json!({"offset":0})).await;
    let wrong_profile = e
        .cached_pages
        .read(
            &c,
            ShareCatalog {
                digest: None,
                offset: 0,
                revision: None,
            },
            "different-viewer",
        )
        .await;
    assert_eq!(wrong_profile.unwrap_err().code, ErrorCode::Denied);
    let tracks: Vec<CatalogTrack> = parse(cached["songs"].clone()).unwrap();
    let digest = catalog::digest(&tracks).unwrap();
    let reuse = |tag: &str| {
        fake.replies.lock().unwrap().insert(
            "server.fetch_catalog".into(),
            Outcome::Ok(json!({"revision":"b","total":1,"songs":[],"reused_digest":tag})),
        );
    };
    reuse("wrong");
    assert!(catalog::sync(&c).await.is_err());
    reuse(&digest);
    assert_eq!(
        call(&mut e, &c, "sync_catalog", json!({})).await["revision"],
        "b"
    );
    assert_eq!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|r| r.method == "fetch_catalog")
            .unwrap()
            .params["catalog_digest"],
        digest
    );
    reply(2, Some(1));
    assert!(catalog::sync(&c).await.is_err());
    assert_eq!(
        fake.calls.lock().unwrap().last().unwrap().params["catalog_revision"],
        "a"
    );
    let mut fresh = LibraryEngine::default();
    fresh.start(c.clone()).await.unwrap();
    select("b");
    assert_eq!(
        fresh
            .cached_pages
            .read(
                &c,
                ShareCatalog {
                    digest: None,
                    offset: 0,
                    revision: None
                },
                "",
            )
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    select("a");
    let page = call(&mut fresh, &c, "cached_catalog", json!({"offset":0})).await;
    assert_eq!(page["songs"][0]["title"], "Tone");
    assert!(!page.to_string().contains("excluded"));
    assert_eq!(call(&mut fresh, &c, "stats", json!({})).await["songs"], 0);
}

#[test]
fn library_addon_access_is_read_only_except_lab_references() {
    let mut exposed = Vec::new();
    for spec in LibraryEngine::default().manifest().methods {
        if spec.allowed.contains(&OriginKind::Addon) {
            assert_eq!(spec.permission.as_deref(), Some("library.read"));
            let doc = spec.addon_doc.unwrap();
            assert!(doc.params.is_object() && doc.reply.is_object());
            exposed.push(spec.name);
        }
    }
    exposed.sort();
    assert_eq!(
        exposed,
        [
            "artwork",
            "register_stems",
            "song",
            "songs",
            "stats",
            "stem_source"
        ]
    );
    let tmp = tempfile::tempdir().unwrap();
    let ctx = Arc::new(FakeCore::default()).ctx("library".parse().unwrap(), tmp.path().into());
    for method in ["register_stems", "stem_source"] {
        let req = Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: method.into(),
            params: json!({}),
            origin: Origin::Addon {
                id: "community.other.test".parse().unwrap(),
            },
        };
        assert_eq!(
            lab_parts::run(&LibraryEngine::default().index, &ctx, &req)
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
    }
}

#[tokio::test]
async fn scan_keeps_the_actor_available_and_respects_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), dir.path().to_owned());
    let mut e = LibraryEngine::default();
    e.start(ctx.clone()).await.unwrap();
    let root = dir.path().canonicalize().unwrap();
    for n in 0..12 {
        fs::write(root.join(format!("{n}.wav")), tone(440.)).unwrap();
    }
    let first = call(
        &mut e,
        &ctx,
        "add_folder",
        json!({"path":root,"scan":false}),
    )
    .await;
    assert!(first["job"].is_null());
    // A fast worker can otherwise finish before the actor receives scan_cancel.
    let (resume, gate) = std::sync::mpsc::channel();
    e.scans.before_end = Some(gate);
    let start = Instant::now();
    let job = call(&mut e, &ctx, "rescan", json!({})).await["job"].clone();
    assert!(job.is_string() && start.elapsed().as_millis() < 100);
    let start = Instant::now();
    let _ = call(&mut e, &ctx, "stats", json!({})).await;
    let _ = call(&mut e, &ctx, "songs", json!({"offset":0,"limit":1})).await;
    assert!(start.elapsed().as_millis() < 200);
    call(&mut e, &ctx, "scan_cancel", json!({"job":job})).await;
    drop(resume);
    fs::write(other.path().join("test.wav"), tone(220.)).unwrap();
    let second = call(&mut e, &ctx, "add_folder", json!({"path":other.path()})).await;
    finish_scan(&mut e, &ctx).await;
    let events = fake.events.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|a| a.data["job"] == job && a.data["state"] == "cancelled")
    );
    assert!(events.iter().any(|a| a.data["job"] == second["job"]
        && a.data["state"] == "done"
        && a.data["added"] == 1));
}

#[tokio::test]
async fn visibility_batch_is_atomic_and_announces_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), dir.path().into());
    let mut engine = LibraryEngine::default();
    let ids: Vec<_> = (0..5000).map(|i| format!("song_{i:064x}")).collect();
    engine.index.ids.extend(ids.iter().cloned().zip(0..));
    let params = json!({"ids":ids,"visibility":"private"});
    let started = std::time::Instant::now();
    let response = call(&mut engine, &c, "set_visibility", params).await;
    let elapsed = started.elapsed();
    assert_eq!(response["changed"], 5000);
    if std::env::var_os("CI").is_some() {
        assert!(elapsed.as_secs_f32() < 1.0, "{elapsed:?}");
    }
    assert_eq!(fake.events.lock().unwrap().len(), 1);
    assert!(
        engine
            .change_visibility(
                &c,
                "set_visibility",
                json!({"ids":[ids[0],"missing"],"visibility":null})
            )
            .is_err()
    );
    assert_eq!(
        engine.index.privacy.songs.get(&ids[0]),
        Some(&Visibility::Private)
    );
}

#[cfg(not(target_os = "android"))]
#[tokio::test]
async fn reconcile_failed_retry_and_restart_preserve_completed_work() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("songs");
    fs::create_dir(&root).unwrap();
    for (name, hz) in [("prior.wav", 240.), ("new.wav", 340.)] {
        fs::write(root.join(name), tone(hz)).unwrap()
    }
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), base.join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &c).await;
    let id = |name: &str| {
        e.index
            .locations
            .iter()
            .find(|l| l.relative == Path::new(name))
            .unwrap()
            .id
            .clone()
    };
    let prior = id("prior.wav");
    let new = id("new.wav");
    let catalog = |revision: Value| Request {
        id: 2,
        engine: "library".parse().unwrap(),
        method: "share_catalog".into(),
        params: json!({"offset":0,"revision":revision}),
        origin: Origin::Engine {
            engine: "server".parse().unwrap(),
        },
    };
    let revision = e.run(catalog(Value::Null), &c).await.unwrap()["revision"].clone();
    let apply = |id: &str, state: &str, fields: Value| Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: "apply_analysis".into(),
        origin: Origin::Engine {
            engine: "genius".parse().unwrap(),
        },
        params: json!({"id":id,"state":state,"fields":fields}),
    };
    e.run(
        apply(
            &prior,
            "done",
            json!({"bpm":{"value":124.,"source":"deep"}}),
        ),
        &c,
    )
    .await
    .unwrap();
    for state in ["running", "running", "failed"] {
        e.run(apply(&prior, state, json!({})), &c).await.unwrap();
    }
    let updated = e.run(catalog(revision.clone()), &c).await.unwrap();
    assert_eq!(updated["revision"], revision);
    let mut delta = catalog(revision.clone());
    delta.params["offset"] = updated["total"].clone();
    delta.params["digest"] = json!(crate::catalog::DELTA);
    let patch = e.run(delta, &c).await.unwrap();
    assert_ne!(patch["revision"], revision);
    assert_eq!(patch["songs"].as_array().unwrap().len(), 1);
    assert_eq!(patch["songs"][0]["id"], prior);
    assert_eq!(patch["songs"][0]["bpm"], 124.);
    assert!(patch["songs"][0].get("path").is_none());
    assert!(
        updated["songs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == prior && s["bpm"] == 124.)
    );
    let i = e.index.lookup(&prior).unwrap();
    assert!(matches!(e.index.row(i).analysis, Analysis::Done));
    assert_eq!(e.index.row(i).bpm, Some(124.));
    let mut failure = apply(&new, "failed", json!({}));
    failure.params["analysis_error"] = json!("Could not decode this audio.");
    failure.params["analysis_error_code"] = json!("decode");
    e.run(failure, &c).await.unwrap();
    let detail = call(&mut e, &c, "song", json!({"id":new})).await;
    let page = call(&mut e, &c, "songs", json!({"offset":0,"limit":2})).await;
    let row = page["songs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == new)
        .unwrap();
    for song in [&detail, row] {
        assert_eq!(song["analysis_error"], "Could not decode this audio.");
        assert_eq!(song["analysis_error_code"], "decode");
    }
    assert!(matches!(
        e.index.row(e.index.lookup(&new).unwrap()).analysis,
        Analysis::Failed
    ));
    for id in [&prior, &new] {
        e.run(apply(id, "running", json!({})), &c).await.unwrap();
    }
    call(&mut e, &c, "rescan", json!({"folder":root})).await;
    finish_scan(&mut e, &c).await;
    assert!(matches!(
        e.index.row(e.index.lookup(&new).unwrap()).analysis,
        Analysis::Running
    ));
    e.stop().await;
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    finish_scan(&mut e, &c).await;
    assert!(matches!(
        e.index.row(e.index.lookup(&new).unwrap()).analysis,
        Analysis::Waiting
    ));
    assert!(matches!(
        e.index.row(e.index.lookup(&prior).unwrap()).analysis,
        Analysis::Done
    ));
    assert_eq!(e.stats()["waiting"], 1);
    assert_eq!(e.stats()["analysed"], 1);
    assert_eq!(fs::read(root.join("prior.wav")).unwrap(), tone(240.));
    assert_eq!(fs::read(root.join("new.wav")).unwrap(), tone(340.));
    e.run(
        apply(&new, "done", json!({"bpm":{"value":120.,"source":"quick"}})),
        &c,
    )
    .await
    .unwrap();
    let detail = call(&mut e, &c, "song", json!({"id":new})).await;
    for key in ["analysis_error", "analysis_error_code"] {
        assert_eq!(detail.get(key), Some(&Value::Null));
    }
    fs::remove_file(root.join("new.wav")).unwrap();
    let mut failure = apply(&new, "waiting", json!({}));
    failure.params["analysis_error"] = json!("Could not read this file.");
    failure.params["analysis_error_code"] = json!("unreadable");
    assert!(e.run(failure, &c).await.is_err());
    assert_eq!(
        call(&mut e, &c, "song", json!({"id":new})).await["analysis_error_code"],
        "unreadable"
    );
    e.stop().await;
}

#[tokio::test]
async fn shared_analysis_checkout_skips_busy_then_reuses_result() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("music");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("song.wav"), tone(220.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), base.join("profile"));
    let mut a = LibraryEngine::default();
    let mut b = LibraryEngine::default();
    for e in [&mut a, &mut b] {
        e.start(ctx.clone()).await.unwrap();
        call(e, &ctx, "add_folder", json!({"path":root})).await;
        finish_scan(e, &ctx).await;
    }
    let id = a.index.locations[0].id.clone();
    let request = |mut params: Value| {
        params["id"] = json!(id);
        Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: "apply_analysis".into(),
            origin: Origin::Engine {
                engine: "genius".parse().unwrap(),
            },
            params,
        }
    };
    let claim = || request(json!({"checkout":true}));
    assert_eq!(a.run(claim(), &ctx).await.unwrap()["checkout"], "owned");
    assert_eq!(b.run(claim(), &ctx).await.unwrap()["checkout"], "busy");
    a.run(
        request(json!({"state":"done","fields":{"bpm":{"value":120.0,"source":"deep"}}})),
        &ctx,
    )
    .await
    .unwrap();
    a.run(request(json!({"checkin":true})), &ctx).await.unwrap();
    let reused = b.run(claim(), &ctx).await.unwrap();
    assert_eq!(reused["checkout"], "complete");
    assert_eq!(reused["fields"]["bpm"]["value"], 120.0);
    assert_eq!(b.index.library.tracks[0].preparation.bpm, Some(120.0));
}

#[tokio::test]
async fn folder_visibility_controls_backup_page() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("mine");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("song.wav"), tone(220.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), base.join("profile/library"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &c).await;
    // Temp directories can be UNC shares on Windows. Explicit selection
    // makes the track eligible there but must never override privacy.
    let mut settings = c.settings().get();
    settings["backup_selection"]["a".repeat(64)][&e.index.locations[0].id] = json!(true);
    c.settings().set(settings).unwrap();
    let page = || Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: "backup_page".into(),
        params: json!({"offset":0,"source":"a".repeat(64)}),
        origin: Origin::Engine {
            engine: "library".parse().unwrap(),
        },
    };
    assert_eq!(
        call(&mut e, &c, "folder_visibility", json!({})).await,
        json!({"folders":[{"path":root,"visibility":null}]})
    );
    assert_eq!(
        e.run(page(), &c).await.unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    call(
        &mut e,
        &c,
        "set_visibility",
        json!({"folder":root,"visibility":"private"}),
    )
    .await;
    assert_eq!(
        call(&mut e, &c, "folder_visibility", json!({})).await,
        json!({"folders":[{"path":root,"visibility":"private"}]})
    );
    assert_eq!(e.run(page(), &c).await.unwrap()["rows"], json!([]));
    e.stop().await;
}

#[tokio::test]
async fn only_explicit_auto_setting_queues_new_songs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::write(root.join("tone.wav"), tone(220.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), root.clone());
    ctx.settings()
        .set(json!({"analyse_new_songs":"auto"}))
        .unwrap();
    let mut engine = LibraryEngine::default();
    call(&mut engine, &ctx, "add_folder", json!({"path":root})).await;
    call(&mut engine, &ctx, "rescan", json!({"folder":root})).await;
    finish_scan(&mut engine, &ctx).await;
    tokio::task::yield_now().await;
    let calls = fake.calls.lock().unwrap();
    let batch: Vec<_> = calls
        .iter()
        .filter(|r| r.engine.as_str() == "genius" && r.method == "analyze")
        .collect();
    assert_eq!(batch.len(), 1);
    assert_eq!(
        batch[0].params["ids"],
        json!([engine.index.locations[0].id])
    );
}

#[tokio::test]
async fn missing_root_reports_reason() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("removed");
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), temp.path().into());
    let mut e = LibraryEngine::default();
    e.folders.insert(root.clone(), root.display().to_string());
    e.enqueue(vec![root], &ctx);
    finish_scan(&mut e, &ctx).await;
    let events = fake.events.lock().unwrap();
    let failed = events
        .iter()
        .find(|e| e.topic == "library.scan" && e.data["state"] == "failed")
        .unwrap();
    assert_eq!(failed.data["code"], "not_found");
    assert_eq!(
        failed.data["message"],
        "That folder doesn't exist on the server."
    );
}

#[cfg(any(windows, unix))]
#[tokio::test]
async fn inaccessible_child_keeps_existing_rows() {
    // A real ACL change is confined to an isolated CI runner. The portable
    // injected test exercises the same walker without changing permissions.
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let child = root.join("denied");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("first.wav"), tone(220.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), root.into());
    let mut e = LibraryEngine::default();
    call(&mut e, &ctx, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &ctx).await;
    assert_eq!(e.stats()["songs"], 1);
    fs::write(root.join("second.wav"), tone(330.)).unwrap();
    #[cfg(unix)]
    let deny = |block: bool| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            &child,
            fs::Permissions::from_mode(if block { 0 } else { 0o700 }),
        )
        .unwrap()
    };
    #[cfg(windows)]
    let deny = |block: bool| {
        assert!(!root.to_string_lossy().starts_with(r"\\"));
        let acl = if block {
            ["/deny", "*S-1-1-0:(RD)"]
        } else {
            ["/remove:d", "*S-1-1-0"]
        };
        assert!(
            amp_process::command("icacls.exe")
                .arg(&child)
                .args(acl)
                .status()
                .unwrap()
                .success()
        );
    };
    deny(true);
    assert!(fs::read_dir(&child).is_err());
    call(&mut e, &ctx, "rescan", json!({})).await;
    finish_scan(&mut e, &ctx).await;
    deny(false);
    let events = fake.events.lock().unwrap();
    let last = events
        .iter()
        .rev()
        .find(|e| e.topic == "library.scan")
        .unwrap();
    assert_eq!(last.data["state"], "done");
    assert_eq!(last.data["skipped_folders"], 1);
    assert_eq!(last.data["skipped_paths"].as_array().unwrap().len(), 1);
    assert_eq!(last.data["added"], 1);
    assert_eq!(last.data["removed"], 0);
    assert_eq!(e.stats()["songs"], 2);
}

#[tokio::test]
async fn music_scan_excludes_spoken_audio_without_removing_the_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("Media");
    for folder in ["Albums", "Audio Books", "Speeches", "Podcasts", "Training"] {
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("fixture.wav"), tone(200.)).unwrap();
    }
    let c =
        Arc::new(FakeCore::default()).ctx("library".parse().unwrap(), temp.path().join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    call(&mut e, &c, "rescan", json!({"folder":root})).await;
    finish_scan(&mut e, &c).await;
    assert_eq!(e.stats()["songs"], 1);
    assert_eq!(
        e.index.locations[0].relative,
        PathBuf::from("Albums/fixture.wav")
    );
    assert!(root.join("Audio Books/fixture.wav").is_file());
    let review = call(&mut e, &c, "spoken_review", json!({})).await;
    assert_eq!(review["total"], 4);
    assert!(
        review["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["kind"] == "audiobook")
    );
    e.apply_roots(&c, vec![root.join("Audio Books")]).unwrap();
    assert_eq!(e.spoken_review(&json!({})).unwrap()["total"], 3);
    assert!(!data::media_kind::is_music(
        Path::new("Volume 2.M4B"),
        &Default::default()
    ));
}

#[tokio::test]
async fn book_roots_filter_library_and_phone_catalog_until_removed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("M");
    let books = root.join("Books");
    fs::create_dir_all(&books).unwrap();
    fs::write(books.join("b1.wav"), tone(200.)).unwrap();
    fs::write(root.join("song.wav"), tone(400.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), temp.path().join("profile"));
    let (bus, events) = tokio::sync::broadcast::channel(16);
    let mut e = LibraryEngine::with_events(events);
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    call(&mut e, &c, "rescan", json!({"folder":root})).await;
    finish_scan(&mut e, &c).await;
    let export = || Request {
        id: 2,
        engine: "library".parse().unwrap(),
        method: "share_catalog".into(),
        params: json!({"offset":0}),
        origin: Origin::Engine {
            engine: "server".parse().unwrap(),
        },
    };
    let before = e.run(export(), &c).await.unwrap();
    assert_eq!(before["total"], 2);
    let id = e.index.locations[0].id.clone();
    let mut ids = vec![id.clone(); 500];
    ids.push("unknown".into());
    let start = std::time::Instant::now();
    let batch = call(&mut e, &c, "songs_by_ids", json!({"ids":ids})).await;
    assert!(start.elapsed() < std::time::Duration::from_millis(200));
    assert_eq!(batch["songs"].as_array().unwrap().len(), 500);
    assert_eq!(batch["songs"][499]["id"], id);
    assert_eq!(batch["missing"], json!(["unknown"]));
    let client = Arc::new(FakeCore::default());
    let phone_ctx = client.ctx("library".parse().unwrap(), temp.path().join("phone"));
    let source = "a".repeat(64);
    client.replies.lock().unwrap().extend([
        ("server.catalog_source".into(), Outcome::Ok(json!(source))),
        ("server.fetch_catalog".into(), Outcome::Ok(before)),
    ]);
    let mut mobile = LibraryEngine::default();
    call(&mut mobile, &phone_ctx, "sync_catalog", json!({})).await;
    mobile.paired = paired::Paired::load(phone_ctx.data_dir(), source, "Home".into()).unwrap();
    assert_eq!(mobile.stats()["songs"], 2);
    let stats = call(&mut mobile, &phone_ctx, "stats", json!({})).await;
    assert_eq!(
        stats["device_names"],
        json!([mobile.index.device_label(), "Home"])
    );
    bus.send(Announcement {
        engine: "bookshelf".parse().unwrap(),
        topic: "bookshelf.folders".into(),
        seq: 1,
        data: json!({"paths":[books]}),
    })
    .unwrap();
    let change = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if let Some(req) = fake
                .calls
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.method == "book_roots")
                .cloned()
            {
                break req;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    e.run(change, &c).await.unwrap();
    let page = call(&mut e, &c, "songs", json!({"offset":0,"limit":10})).await;
    assert_eq!(page["total"], 1);
    assert_eq!(page["songs"][0]["title"], "song");
    let search = call(
        &mut e,
        &c,
        "songs",
        json!({"query":"b1","offset":0,"limit":10}),
    )
    .await;
    assert_eq!(search["total"], 0);
    let phone = e.run(export(), &c).await.unwrap();
    assert_eq!(phone["total"], 1);
    assert_eq!(phone["songs"][0]["title"], "song");
    client
        .replies
        .lock()
        .unwrap()
        .insert("server.fetch_catalog".into(), Outcome::Ok(phone));
    call(&mut mobile, &phone_ctx, "sync_catalog", json!({})).await;
    assert_eq!(mobile.stats()["songs"], 1);
    let rows = call(
        &mut mobile,
        &phone_ctx,
        "songs",
        json!({"offset":0,"limit":10}),
    )
    .await;
    assert_eq!(rows["songs"].as_array().unwrap().len(), 1);
    assert_eq!(rows["songs"][0]["title"], "song");
    let cached = call(
        &mut mobile,
        &phone_ctx,
        "cached_catalog",
        json!({"offset":0}),
    )
    .await;
    assert_eq!(cached["total"], 1);
    assert_eq!(cached["songs"][0]["title"], "song");
    assert_eq!(e.stats()["songs"], 1);
    let browse = call(&mut e, &c, "browse", json!({"path":root})).await;
    assert_eq!(browse["dirs"], json!([]));
    assert_eq!(browse["audio_here"], 1);
    let ids = e
        .index
        .lookup_members("ids_for_paths", json!({"paths":[books.join("b1.wav")]}))
        .unwrap();
    assert_eq!(ids["ids"], json!([null]));
    e.stop().await;
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    finish_scan(&mut e, &c).await;
    assert_eq!(e.run(export(), &c).await.unwrap()["total"], 1);
    e.apply_roots(&c, vec![]).unwrap();
    assert_eq!(e.run(export(), &c).await.unwrap()["total"], 2);
    assert!(books.join("b1.wav").is_file());
}

#[tokio::test]
async fn server_upload_uses_restored_folder_key_after_restart() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("server/received-music");
    fs::create_dir_all(&dir).unwrap();
    let saved = PathBuf::from(browse::display(&dir.canonicalize().unwrap()));
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), temp.path().join("library"));
    fs::create_dir_all(ctx.data_dir()).unwrap();
    ctx.settings().set(json!({"folders":[saved]})).unwrap();
    let mut engine = LibraryEngine::default();
    engine.start(ctx.clone()).await.unwrap();
    call(
        &mut engine,
        &ctx,
        "add_folder",
        json!({"path":saved,"scan":false}),
    )
    .await;
    fs::write(dir.join("tone.wav"), tone(440.)).unwrap();
    let params = json!({"file":"tone.wav"});
    let song = engine
        .upload_change(&ctx, "register_upload", &params)
        .unwrap();
    let i = engine.index.lookup(song["id"].as_str().unwrap()).unwrap();
    assert_eq!(engine.index.locations[i].folder, saved);
    assert_eq!(engine.folders.len(), 1);
    assert!(
        engine
            .upload_change(&ctx, "register_upload", &json!({"file":"../escape.wav"}))
            .is_err()
    );
    engine.stop().await;
}

#[tokio::test]
async fn watched_download_registers_once_only_in_a_music_folder() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("music");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("tone.wav"), tone(440.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), temp.path().to_owned());
    let mut engine = LibraryEngine::default();
    let params = json!({"path":"tone.wav","watched_folder":folder});
    assert!(engine.receive_download(&c, params.clone()).await.is_err());
    engine
        .folders
        .insert(folder.clone(), folder.to_string_lossy().into_owned());
    let first = engine.receive_download(&c, params.clone()).await.unwrap();
    assert_eq!(first, engine.receive_download(&c, params).await.unwrap());
    // A playlist title lookup must not reopen a temporarily unreachable share.
    fs::rename(folder.join("tone.wav"), folder.join("away.wav")).unwrap();
    let song = call(&mut engine, &c, "song", json!({"id": first["id"]})).await;
    assert_eq!(song["id"], first["id"]);
    assert!(song["title"].is_string());
    assert_eq!(engine.index.locations.len(), 1);
    assert_eq!(
        first["id"],
        data::song_registry::legacy_id(
            &folder
                .canonicalize()
                .unwrap()
                .join("tone.wav")
                .to_string_lossy()
        )
    );
}

#[tokio::test]
async fn staged_download_registers_and_is_pending_across_restart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let inbox = root.join("inbox");
    fs::create_dir(&inbox).unwrap();
    fs::write(inbox.join("tone.wav"), tone(440.)).unwrap();
    fs::write(inbox.join("junk.wav"), b"invalid").unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), root);
    let mut engine = LibraryEngine::default();
    engine.start(c.clone()).await.unwrap();
    engine.apply_roots(&c, vec![inbox.clone()]).unwrap();
    assert!(
        engine
            .receive_download(&c, json!({"path":"tone.wav"}))
            .await
            .is_err()
    );
    assert!(engine.index.locations.is_empty());
    assert!(!engine.folders.contains_key(&inbox));
    engine.apply_roots(&c, vec![]).unwrap();
    for name in ["../tone.wav", "junk.wav", "bad.exe"] {
        assert!(
            engine
                .receive_download(&c, json!({"path":name}))
                .await
                .is_err()
        );
    }
    let receipt = call(
        &mut engine,
        &c,
        "receive_download",
        json!({"path":"tone.wav","source":data::song_registry::legacy_id("Offline tones https://audio.invalid/1")}),
    )
    .await;
    let hit=engine.source_matches(&c,&json!({"rows":[{"key":data::song_registry::legacy_id("Offline tones https://audio.invalid/1"),"label":"Fixture - Different name"}]})).unwrap();
    assert_eq!(hit[0]["id"], receipt["id"]);
    assert_eq!(receipt["pending"], true);
    let id = receipt["id"].as_str().unwrap();
    let pending = c.settings().get()["download_inbox"][id].clone();
    assert_eq!(pending["file"], "tone.wav");
    assert_eq!(pending["sha256"].as_str().unwrap().len(), 64);
    engine.stop().await;
    let mut restarted = LibraryEngine::default();
    restarted.start(c.clone()).await.unwrap();
    finish_scan(&mut restarted, &c).await;
    assert_eq!(c.settings().get()["download_inbox"][id], pending);
    assert_eq!(
        call(&mut restarted, &c, "song", json!({"id":id})).await["id"],
        id
    );
    restarted.stop().await;
}

#[tokio::test]
async fn sort_run_verified_copy_keeps_identity_and_undo_restores_batch() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let root = base.join("HDD");
    let dest = base.join("NAS");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&dest).unwrap();
    for (i, name) in ["First", "Second"].into_iter().enumerate() {
        fs::write(
            root.join(format!("{name}.wav")),
            tone(220. + 100. * i as f64),
        )
        .unwrap();
    }
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), base.join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &c).await;
    let mut ids = vec![];
    for name in ["First", "Second"] {
        let file = root.join(format!("{name}.wav"));
        let key = data::song_registry::legacy_id(&file.to_string_lossy());
        let mut prep = data::preparation::load(&file).unwrap();
        prep.bpm = Some(123.);
        prep.cue_in = 0.01;
        data::preparation::save(&root, Path::new(&format!("{name}.wav")), &prep).unwrap();
        ids.push(key);
    }
    call(
        &mut e,
        &c,
        "set_organize_rules",
        json!({"music":{"root":dest,"pattern":"Sorted/{title}","mode":"sort","on":true}}),
    )
    .await;
    e.index
        .privacy
        .folders
        .insert(dest.clone(), Visibility::Public);
    e.index.library.tracks[0]
        .preparation
        .extensions
        .insert("genius_state".into(), json!("done"));
    let preview = call(
        &mut e,
        &c,
        "organize_plan",
        json!({"kind":"music","scope":"analysed","mode":"rename","pattern":"Clean {title}"}),
    )
    .await;
    assert_eq!(preview["moves"], 1);
    let example = &preview["examples"][0];
    assert!(Path::new(example["from"].as_str().unwrap()).is_file());
    let target = Path::new(example["to"].as_str().unwrap());
    assert_eq!(target.parent().unwrap(), root);
    assert!(!target.exists());
    assert!(call(&mut e, &c, "organize_status", json!({})).await["sort"].is_null());
    let changed = call(
        &mut e,
        &c,
        "organize_plan",
        json!({"kind":"music","scope":"all"}),
    )
    .await;
    assert_eq!(changed["moves"], 0);
    assert_eq!(changed["skipped"], 2);
    e.index.privacy.folders.remove(&dest);
    e.index
        .privacy
        .folders
        .insert(root.clone(), Visibility::Private);
    let private = call(
        &mut e,
        &c,
        "organize_plan",
        json!({"kind":"music","scope":"all"}),
    )
    .await;
    assert_eq!(private["moves"], 0);
    assert_eq!(private["skipped"], 2);
    e.index.privacy.folders.remove(&root);
    let preview = call(
        &mut e,
        &c,
        "organize_preview",
        json!({"kind":"music","pattern":"Sorted/{title}"}),
    )
    .await;
    assert_eq!(preview["examples"].as_array().unwrap().len(), 2);
    let plan = call(
        &mut e,
        &c,
        "organize_plan",
        json!({"kind":"music","scope":"all"}),
    )
    .await;
    assert_eq!(plan["moves"], 2);
    assert!(root.join("First.wav").is_file());
    let job = &plan["job"];
    fake.replies.lock().unwrap().insert(
        "player.state".into(),
        Outcome::error(ErrorCode::Timeout, "unavailable"),
    );
    call(&mut e, &c, "organize_run", json!({"job":job})).await;
    e.sort_task.take().unwrap().await.unwrap();
    let status = call(&mut e, &c, "organize_status", json!({})).await;
    assert_eq!(status["sort"]["done"], 2);
    assert_eq!(status["sort"]["job"], *job);
    assert_eq!(
        e.sort_step(&c, &json!({"job":job,"index":0}))
            .await
            .unwrap()["skipped"],
        true
    );
    fake.replies.lock().unwrap().extend([
        ("player.state".into(), Outcome::Ok(json!({"song":null}))),
        (
            "dj.state".into(),
            Outcome::Ok(json!({"a":{"song":null},"b":{"song":null}})),
        ),
    ]);
    for index in 0..2 {
        let v = e
            .sort_step(&c, &json!({"job":job,"index":index}))
            .await
            .unwrap();
        assert_eq!(v["moved"], true);
    }
    assert!(!root.join("First.wav").exists());
    let file = dest.join("Sorted/First.wav");
    assert_eq!(fs::read(&file).unwrap(), tone(220.));
    let prep = data::preparation::load(&file).unwrap();
    assert_eq!(prep.bpm, Some(123.));
    assert_eq!(prep.cue_in, 0.01);
    let links = e
        .index
        .lookup_members(
            "ids_for_paths",
            json!({"folder":root,"paths":["First.wav","Second.wav"]}),
        )
        .unwrap();
    assert_eq!(links["ids"], json!(ids));
    assert_eq!(e.undo_sorted(&c).await.unwrap().unwrap()["undone"], 2);
    assert_eq!(fs::read(root.join("First.wav")).unwrap(), tone(220.));
    assert_eq!(fs::read(root.join("Second.wav")).unwrap(), tone(320.));
    assert!(!file.exists());
    e.stop().await;
}

#[tokio::test]
async fn tag_rules_default_identification_is_library_only() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("songs");
    fs::create_dir(&root).unwrap();
    let original = root.join("untouched.wav");
    let bytes = tone(220.);
    fs::write(&original, &bytes).unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), base.join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &c).await;
    let id = e.index.locations[0].id.clone();
    let identify = |title: &str| Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: "apply_analysis".into(),
        origin: Origin::Engine {
            engine: "genius".parse().unwrap(),
        },
        params: json!({"id":id,"state":"yours","tags":{"title":title,"artist":"Band"},"write_tags":true,"organize":true}),
    };
    for kind in layout::KINDS {
        let rule = call(&mut e, &c, "organize_rules", json!({})).await;
        assert_eq!(rule[kind]["mode"], "leave");
        assert_eq!(rule[kind]["tags"], "library");
    }
    e.run(identify("Corrected"), &c).await.unwrap();
    let page = call(&mut e, &c, "songs", json!({"offset":0,"limit":10})).await;
    assert_eq!(page["songs"][0]["title"], "Corrected");
    e.stop().await;
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    finish_scan(&mut e, &c).await;
    call(&mut e, &c, "rescan", json!({"folder":root})).await;
    finish_scan(&mut e, &c).await;
    assert_eq!(e.index.library.tracks[0].title, "Corrected");
    call(
        &mut e,
        &c,
        "set_organize_rules",
        json!({"music":{"tags":"ask"}}),
    )
    .await;
    e.run(identify("Rejected"), &c).await.unwrap();
    let proposals = call(&mut e, &c, "tag_proposals", json!({})).await;
    assert_eq!(proposals[0]["to"], "Rejected");
    call(&mut e, &c, "tag_apply", json!({"all":true,"accept":false})).await;
    assert_eq!(e.index.library.tracks[0].title, "Corrected");
    e.run(identify("Accepted"), &c).await.unwrap();
    call(&mut e, &c, "tag_apply", json!({"ids":[id],"accept":true})).await;
    assert_eq!(e.index.library.tracks[0].title, "Accepted");
    call(
        &mut e,
        &c,
        "set_organize_rules",
        json!({"music":{"tags":"library","fill_missing":true}}),
    )
    .await;
    e.run(identify("Blocked"), &c).await.unwrap();
    assert_eq!(e.index.library.tracks[0].title, "Accepted");
    assert_eq!(
        e.index.locations[0]
            .root
            .join(&e.index.locations[0].relative),
        original
    );
    assert_eq!(fs::read(&original).unwrap(), bytes);
    for mode in ["rename", "copy"] {
        call(
            &mut e,
            &c,
            "set_organize_rules",
            json!({"music":{"mode":mode,"pattern":"Sorted/{title}"}}),
        )
        .await;
        let plan = call(
            &mut e,
            &c,
            "organize_plan",
            json!({"kind":"music","scope":"all"}),
        )
        .await;
        assert_eq!(plan["moves"], 1);
        let job = &plan["job"];
        call(&mut e, &c, "organize_run", json!({"job":job})).await;
        e.sort_task.take().unwrap().await.unwrap();
        let result = e
            .sort_step(&c, &json!({"job":job,"index":0}))
            .await
            .unwrap();
        assert_eq!(result["moved"], true);
        let expected = if mode == "rename" {
            root.join("Accepted.wav")
        } else {
            root.join("Sorted/Accepted.wav")
        };
        assert_eq!(fs::read(&expected).unwrap(), bytes);
        assert_eq!(original.exists(), mode == "copy");
        assert_eq!(e.undo_sorted(&c).await.unwrap().unwrap()["undone"], 1);
        assert_eq!(fs::read(&original).unwrap(), bytes);
    }
}

#[tokio::test]
async fn dj_preview_is_read_only_and_matches_the_recording() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let music = base.join("songs");
    let root = base.join("export");
    for dir in [&music, &root] {
        fs::create_dir(dir).unwrap()
    }
    let file = music.join("One.wav");
    let bytes = tone(300.);
    fs::write(&file, &bytes).unwrap();
    let path = file.to_string_lossy().replace('&', "&amp;");
    let source = format!(
        r#"<VirtualDJ_Database><Song FilePath="{path}"><Tags Title="One" Author="Band"/><Scan Bpm="0.5" Key="8A"/><Poi Type="cue" Pos="0.012" Num="1" Name="A &amp; B" Color="16711680"/><Poi Type="cue" Num="2" Pos="0.021"/><Poi Type="cue" Num="3" Pos="0.034"/><Poi Type="loop" Num="4" Pos="0.045" Size="0.025"/><Poi Type="beatgrid" Pos="0.003"/></Song><Song FilePath="missing.wav"><Tags Title="One"/></Song></VirtualDJ_Database>"#
    );
    fs::write(root.join("database.xml"), &source).unwrap();
    for folder in ["Playlists", "Folders", "MyLists"] {
        fs::create_dir(root.join(folder)).unwrap()
    }
    fs::write(
        root.join("Playlists/Set.m3u"),
        format!("#EXTM3U\n{}\nmissing.wav", file.display()),
    )
    .unwrap();
    fs::write(
        root.join("Folders/Mine.vdjfolder"),
        format!(r#"<VirtualFolder><Song FilePath="{path}"/></VirtualFolder>"#),
    )
    .unwrap();
    fs::write(
        root.join("MyLists/Set.vdjfolder"),
        format!(
            r#"<VirtualFolder><Song FilePath="{path}"/><Song FilePath="{path}"/></VirtualFolder>"#
        ),
    )
    .unwrap();
    fs::write(
        root.join("MyLists/Smart.vdjfolder"),
        r#"<VirtualFolder Filter="artist is Band"/>"#,
    )
    .unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), base.join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":music})).await;
    finish_scan(&mut e, &c).await;
    let before = call(&mut e, &c, "songs", json!({"offset":0,"limit":10})).await;
    let job = call(
        &mut e,
        &c,
        "dj_scan",
        json!({"app":"virtualdj","path":root}),
    )
    .await;
    let preview = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            let r = call(&mut e, &c, "dj_import_plan", job.clone()).await;
            if r["state"] == "ready" {
                break r;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await
        }
    })
    .await
    .unwrap();
    assert_eq!(preview["matched"], 1);
    assert_eq!(preview["unmatched"][0]["path"], "missing.wav");
    assert_eq!(preview["cues"]["total"], 4);
    let t = &preview["examples"][0];
    assert_eq!(t["cues"][0]["position"], 0.012);
    assert_eq!(t["cues"][0]["slot"], 1);
    assert_eq!(t["cues"][0]["name"], "A & B");
    assert_eq!(t["cues"][0]["color"], "#FF0000");
    assert_eq!(t["cues"][3]["kind"], "loop");
    assert_eq!(t["grids"][0], 0.003);
    assert_eq!(t["bpm"], 120.);
    assert_eq!(t["key"], "8A");
    assert_eq!(preview["playlists"][0]["matched"], 1);
    assert_eq!(preview["crates"][0]["matched"], 1);
    assert_eq!(preview["playlists"][1]["name"], "Set (2)");
    assert!(preview["playlists"][2]["note"].is_string());
    assert_eq!(
        call(&mut e, &c, "dj_import_plan", job.clone()).await,
        preview
    );
    assert_eq!(
        before,
        call(&mut e, &c, "songs", json!({"offset":0,"limit":10})).await
    );
    let collections = json!({"job":job["job"],"include":{"crates":true,"playlists":true}});
    assert_eq!(
        e.dj_write(&c, "dj_import", collections.clone())
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotInstalled
    );
    fake.calls.lock().unwrap().clear();
    fake.replies.lock().unwrap().insert(
        "playlists.dj_plan_list".into(),
        Outcome::Ok(json!({"kind":"crates","before":null,"after":{"name":"Mine"}})),
    );
    fake.replies
        .lock()
        .unwrap()
        .insert("playlists.dj_apply_list".into(), Outcome::Ok(Value::Null));
    call(&mut e, &c, "dj_import", collections).await;
    call(&mut e, &c, "dj_import_undo", job.clone()).await;
    {
        let calls = fake.calls.lock().unwrap();
        let lists = calls
            .iter()
            .filter(|r| r.method == "dj_plan_list")
            .collect::<Vec<_>>();
        assert_eq!(lists.len(), 3);
        assert_ne!(lists[1].params["key"], lists[2].params["key"]);
        assert_eq!(lists[2].params["tracks"], json!(["One.wav", "One.wav"]));
        assert!(
            lists
                .iter()
                .all(|r| matches!(&r.origin,Origin::Engine{engine} if engine.as_str()=="library"))
        );
        assert_eq!(lists[0].params["kind"], "crates");
        assert_eq!(lists[1].params["tracks"], json!(["One.wav"]));
        assert_eq!(lists[1].params["ids"], json!([t["song"]]));
        let applied = calls
            .iter()
            .filter(|r| r.method == "dj_apply_list")
            .map(|r| r.params["undo"].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            applied,
            json!([false, false, false, true, true, true])
                .as_array()
                .unwrap()
                .clone()
        );
    }
    // A cue deleted while the conflict dialog is open must not reappear on stale approval.
    let original_mine =
        json!([{"id":"user","number":1,"label":"Manual","seconds":0.011,"kind":"hot_cue"}]);
    call(
        &mut e,
        &c,
        "set_cues",
        json!({"id":t["song"],"cues":original_mine}),
    )
    .await;
    let review = json!({"job":job["job"],"include":{"cues":true},"on_conflict":"ask"});
    assert_eq!(
        call(&mut e, &c, "dj_import", review).await["state"],
        "conflicts"
    );
    let mut stale = call(&mut e, &c, "dj_conflicts", job.clone()).await;
    stale[0]["choice"] = json!("replace");
    call(&mut e, &c, "set_cues", json!({"id":t["song"],"cues":[]})).await;
    assert_eq!(
        call(
            &mut e,
            &c,
            "dj_resolve",
            json!({"job":job["job"],"choices":stale})
        )
        .await["state"],
        "conflicts"
    );
    let reconsider = call(&mut e, &c, "dj_conflicts", job.clone()).await;
    assert_eq!(reconsider.as_array().unwrap().len(), 1);
    assert!(reconsider[0]["mine"].is_null());
    assert!(
        data::preparation::load(&file)
            .unwrap()
            .manual_cues
            .is_empty()
    );
    let request = json!({"job":job["job"],"include":{"cues":true,"loops":true,"grids":true,"bpm_key":true,"colors":true},"on_conflict":"keep_mine"});
    assert_eq!(call(&mut e, &c, "dj_import", request.clone()).await, job);
    let first = data::preparation::load(&file).unwrap();
    assert_eq!(first.manual_cues.len(), 4);
    assert_eq!(first.manual_cues[0].seconds, 0.012);
    assert_eq!(first.manual_cues[0].extensions["locked"], true);
    assert_eq!(
        first.manual_cues[0].extensions["set_by"],
        "import:virtualdj"
    );
    assert_eq!(first.manual_cues[3].extensions["length"], 0.025);
    assert_eq!(first.beat_offset, Some(0.003));
    assert_eq!(first.bpm, Some(120.));
    call(&mut e, &c, "dj_import", request.clone()).await;
    assert_eq!(
        data::preparation::load(&file).unwrap().manual_cues,
        first.manual_cues
    );
    call(&mut e, &c, "dj_import_undo", job.clone()).await;
    let restored = data::preparation::load(&file).unwrap();
    assert!(restored.manual_cues.is_empty());
    assert_eq!(restored.bpm, None);
    let song = t["song"].clone();
    let mine = json!([{"id":"user","number":1,"label":"Drop","seconds":0.011,"kind":"hot_cue"}]);
    call(&mut e, &c, "set_cues", json!({"id":song,"cues":mine})).await;
    let mut ask = request.clone();
    ask["on_conflict"] = json!("ask");
    assert_eq!(
        call(&mut e, &c, "dj_import", ask).await["state"],
        "conflicts"
    );
    let mut choices = call(&mut e, &c, "dj_conflicts", job.clone()).await;
    assert_eq!(choices[0]["mine"]["label"], "Drop");
    assert_eq!(data::preparation::load(&file).unwrap().manual_cues.len(), 1);
    choices[0]["choice"] = json!("replace");
    call(
        &mut e,
        &c,
        "dj_resolve",
        json!({"job":job["job"],"choices":choices}),
    )
    .await;
    assert_eq!(
        data::preparation::load(&file).unwrap().manual_cues[0].seconds,
        0.012
    );
    call(&mut e, &c, "dj_import_undo", job.clone()).await;
    assert_eq!(
        data::preparation::load(&file).unwrap().manual_cues[0].label,
        "Drop"
    );
    call(&mut e, &c, "dj_import", request).await;
    let mut changed = data::preparation::load(&file).unwrap().manual_cues;
    assert_eq!(changed[0].label, "Drop");
    changed[1].seconds = 0.023;
    call(&mut e, &c, "set_cues", json!({"id":song,"cues":changed})).await;
    assert_eq!(
        e.dj_write(&c, "dj_import_undo", job)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Busy
    );
    assert_eq!(
        data::preparation::load(&file).unwrap().manual_cues[1].seconds,
        0.023
    );
    assert_eq!(fs::read(file).unwrap(), bytes);
    assert_eq!(
        fs::read_to_string(root.join("database.xml")).unwrap(),
        source
    );
    e.stop().await;
}

#[tokio::test]
async fn books_preview_plan_and_undo_use_bookshelf_without_touching_music() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let books = root.join("Books");
    let music = root.join("Music");
    fs::create_dir_all(books.join("Writer/Title")).unwrap();
    fs::create_dir(&music).unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), root.join("profile"));
    c.settings().set(json!({"home":music})).unwrap();
    let mut engine = LibraryEngine::default();
    let page = json!({"items":[{"id":"b","root":books,"from":"Unsorted","group":true,"bytes":100,"transfer":true,
        "tags":{"author":"Writer","title":"Title","series":null}}],"skipped":0});
    fake.replies
        .lock()
        .unwrap()
        .insert("bookshelf.organize_sources".into(), Outcome::Ok(page));
    let options = json!({"kind":"books","mode":"sort","pattern":"{author}/{series}/{title}"});
    let result = engine
        .organize(&c, "organize_preview", options)
        .await
        .unwrap();
    assert_eq!(result["conflicts"], 1);
    assert_eq!(
        result["examples"][0]["to_path"],
        json!(books.join("Writer/Title (2)"))
    );
    let plan = json!({"kind":"books","scope":"all"});
    assert_eq!(
        engine
            .organize(&c, "organize_plan", plan.clone())
            .await
            .unwrap()["unchanged"],
        1
    );
    engine
        .organize(
            &c,
            "set_organize_rules",
            json!({"books":{"mode":"sort","pattern":"{author}/{series}/{title}"}}),
        )
        .await
        .unwrap();
    let run = engine.organize(&c, "organize_plan", plan).await.unwrap();
    assert_eq!(run["moves"], 1);
    assert!(!books.join("Writer/Title (2)").exists());
    assert!(!music.join("Writer").exists());
    fake.replies.lock().unwrap().insert(
        "bookshelf.organize_transfer".into(),
        Outcome::Ok(json!({"moved":true})),
    );
    engine.run_sort(&c, &run).unwrap();
    engine
        .sort_step(&c, &json!({"job":run["job"],"index":0}))
        .await
        .unwrap();
    if let Some(task) = engine.sort_task.take() {
        task.await.unwrap();
    }
    let undone = engine.undo_sorted(&c).await.unwrap().unwrap();
    assert_eq!(undone["undone"], 1);
    let calls = fake.calls.lock().unwrap();
    let steps = calls
        .iter()
        .filter(|r| r.method == "organize_transfer")
        .collect::<Vec<_>>();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].params["entry"]["from"], "Unsorted");
    assert_eq!(steps[1].params["entry"]["to"], "Unsorted");
    assert_eq!(steps[1].params["undo"], true);
}

#[tokio::test]
async fn catalog_fresh_pair_previews_only_the_active_server_and_clears_denial() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), dir.path().into());
    let source = "a".repeat(64);
    fake.replies.lock().unwrap().extend([
        ("server.catalog_source".into(),Outcome::Ok(json!(source))),
        ("server.fetch_catalog".into(),Outcome::Ok(json!({"revision":"r","total":2,"next_offset":1,"songs":[{"id":"one","title":"Tone","size":1}]}))),
    ]);
    let mut e = LibraryEngine::default();
    let attach = Request {
        id: 1,
        engine: "library".parse().unwrap(),
        method: "attach_catalog".into(),
        params: json!({"name":"OfficeComp"}),
        origin: Origin::Engine {
            engine: "server".parse().unwrap(),
        },
    };
    e.run(attach, &ctx).await.unwrap();
    // FakeCore repeats page one instead of completing the second page.
    let preview = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(r) = fake
                .calls
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.method == "publish_catalog" && r.params["preview"].is_array())
                .cloned()
            {
                break r;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    e.run(preview.clone(), &ctx).await.unwrap();
    assert_eq!(e.stats()["devices"], 2);
    assert_eq!(e.stats()["songs"], 1);
    let page = call(&mut e, &ctx, "songs", json!({"offset":0,"limit":10})).await;
    assert_eq!(page["songs"][0]["on"][0], "OfficeComp");
    assert!(
        !ctx.data_dir()
            .join(format!("catalog-{source}.json"))
            .exists()
    );
    for (offset, revision) in [(1, "stale"), (3, "r")] {
        let mut late = preview.clone();
        late.params["offset"] = json!(offset);
        late.params["revision"] = json!(revision);
        late.params["preview"][0]["id"] = json!("unexpected");
        e.run(late, &ctx).await.unwrap();
        assert_eq!(e.stats()["songs"], 1);
    }
    let mut denied = preview.clone();
    denied.params = json!({"generation":e.generation,"source":source,"failed":true,"denied":true});
    e.run(denied, &ctx).await.unwrap();
    assert_eq!(e.stats()["songs"], 0);
    let cached = Request {
        id: 2,
        engine: "library".parse().unwrap(),
        method: "cached_catalog".into(),
        params: json!({"offset":0}),
        origin: Origin::LocalUi,
    };
    assert_eq!(
        e.run(cached, &ctx).await.unwrap_err().code,
        ErrorCode::Denied
    );
    fake.replies.lock().unwrap().insert(
        "server.catalog_source".into(),
        Outcome::Ok(json!("b".repeat(64))),
    );
    e.run(preview.clone(), &ctx).await.unwrap();
    assert_eq!(e.stats()["devices"], 1);
    e.attach(&ctx, json!({})).unwrap();
    fake.replies
        .lock()
        .unwrap()
        .insert("server.catalog_source".into(), Outcome::Ok(json!(source)));
    e.run(preview, &ctx).await.unwrap();
    assert_eq!(e.stats()["songs"], 0);
}

#[tokio::test]
async fn catalog_empty_phone_fetches_first_pair_without_any_local_files() {
    let temp = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), temp.path().into());
    fake.replies.lock().unwrap().extend([
        (
            "server.catalog_source".into(),
            Outcome::Ok(json!("a".repeat(64))),
        ),
        (
            "server.fetch_catalog".into(),
            Outcome::Ok(
                json!({"revision":"r","total":1,"songs":[{"id":"one","title":"Tone","size":1}]}),
            ),
        ),
    ]);
    let mut e = LibraryEngine::default();
    e.attach(&ctx, json!({"name":"OfficeComp"})).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), e.refresh.take().unwrap())
        .await
        .unwrap()
        .unwrap();
    let publish = fake
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.method == "publish_catalog")
        .unwrap()
        .clone();
    e.run(publish, &ctx).await.unwrap();
    assert_eq!(e.stats()["devices"], 2);
    assert_eq!(e.stats()["songs"], 1);
    assert!(e.index.locations.is_empty());
    assert!(e.comparison.is_none());
}

#[tokio::test]
async fn catalog_old_host_busy_keeps_preview_until_a_complete_retry() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Peer(AtomicUsize, tokio::sync::mpsc::UnboundedSender<Value>);
    #[async_trait]
    impl Backend for Peer {
        fn get(&self, _: &EngineId) -> Value {
            json!({})
        }
        fn set(&self, _: &EngineId, _: Value) -> Result<(), ApiError> {
            Ok(())
        }
        fn announce(&self, _: &EngineId, _: &str, _: Value) {}
        async fn ask(&self, _: &EngineId, _: EngineId, method: &str, p: Value) -> Outcome {
            match method {
                "catalog_source" => Outcome::Ok(json!("b".repeat(64))),
                "fetch_catalog" if p["catalog_offset"] == 0 => {
                    let n = self.0.fetch_add(1, Ordering::SeqCst);
                    Outcome::Ok(json!({"revision":n.to_string(),"total":3,"next_offset":1,
                        "songs":[{"id":"one","title":"First","size":4}]}))
                }
                "fetch_catalog" if p["catalog_revision"] == "0" => {
                    Outcome::error(ErrorCode::Busy, "Revision changed.")
                }
                "fetch_catalog" if p["catalog_offset"] == 1 => {
                    Outcome::Ok(json!({"revision":"1","total":3,"next_offset":2,
                    "songs":[{"id":"two","title":"Second","size":6}]}))
                }
                "fetch_catalog" => Outcome::Ok(json!({"revision":"1","total":3,
                    "songs":[{"id":"three","title":"Third","size":8}]})),
                "publish_catalog" => {
                    self.1.send(p).unwrap();
                    Outcome::Ok(Value::Null)
                }
                _ => panic!("Unexpected catalog request: {method}"),
            }
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let (send, mut recv) = tokio::sync::mpsc::unbounded_channel();
    let peer = Arc::new(Peer(AtomicUsize::new(0), send));
    let ctx = Ctx::new("library".parse().unwrap(), temp.path().into(), peer.clone());
    let mut e = LibraryEngine::default();
    e.attach(&ctx, json!({"name":"OfficeComp"})).unwrap();
    for total in [1, 1, 2, 3] {
        let params = tokio::time::timeout(std::time::Duration::from_secs(10), recv.recv())
            .await
            .unwrap()
            .unwrap();
        let publish = Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: "publish_catalog".into(),
            params,
            origin: Origin::Engine {
                engine: "library".parse().unwrap(),
            },
        };
        e.run(publish, &ctx).await.unwrap();
        assert_eq!(e.stats()["songs"], total);
    }
    e.refresh.take().unwrap().await.unwrap();
    assert_eq!(peer.0.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn nested_startup_source_does_not_reread_unchanged_parent_songs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("music");
    let child = root.join("downloads");
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join("tone.wav"), tone(220.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), tmp.path().join("profile"));
    ctx.settings().set(json!({"folders":[root,child]})).unwrap();
    let mut engine = LibraryEngine::default();
    engine.start(ctx.clone()).await.unwrap();
    finish_scan(&mut engine, &ctx).await;
    assert_eq!(engine.stats()["songs"], 1);
    assert_eq!(engine.index.locations[0].folder, root);
    assert!(
        fake.events
            .lock()
            .unwrap()
            .iter()
            .any(|event| event.topic == "library.scan"
                && event.data["state"] == "done"
                && event.data["folder"] == json!(child)
                && event.data["files_total"] == 0)
    );
    engine.stop().await;
}

#[cfg(windows)]
#[tokio::test]
async fn startup_root_and_verbatim_alias_share_one_registration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("music");
    fs::create_dir(&root).unwrap();
    let plain = browse::display(&root.canonicalize().unwrap());
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), tmp.path().join("profile"));
    ctx.settings().set(json!({"folders":[plain]})).unwrap();
    let mut engine = LibraryEngine::default();
    engine.start(ctx.clone()).await.unwrap();
    call(
        &mut engine,
        &ctx,
        "add_folder",
        json!({"path":plain,"scan":false}),
    )
    .await;
    assert_eq!(engine.folders.len(), 1);
    finish_scan(&mut engine, &ctx).await;
    engine.stop().await;
}

#[tokio::test]
async fn local_cache_survives_restart_then_scheduled_scan_reconciles_the_folder() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let folder = root.join("music");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("old.wav"), tone(220.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), root);
    let mut first = LibraryEngine::default();
    first.start(ctx.clone()).await.unwrap();
    call(&mut first, &ctx, "add_folder", json!({"path":folder})).await;
    finish_scan(&mut first, &ctx).await;
    let id = first.index.locations[0].id.clone();
    first.stop().await;
    drop(first);

    fs::remove_file(folder.join("old.wav")).unwrap();
    fs::write(folder.join("new.wav"), tone(440.)).unwrap();
    let mut second = LibraryEngine::default();
    second.start(ctx.clone()).await.unwrap();
    assert!(!second.scans.running());
    assert!(second.index.ids.contains_key(&id));
    let now = "2026-12-26T03:00:01".parse().unwrap();
    assert!(second.scheduled_scan(&ctx, now).unwrap()["job"].is_string());
    assert!(second.scheduled_scan(&ctx, now).unwrap().is_null());
    finish_scan(&mut second, &ctx).await;
    assert_eq!(second.index.locations.len(), 1);
    assert!(!second.index.ids.contains_key(&id));
    second.stop().await;
    drop(second);
    let mut third = LibraryEngine::default();
    third.start(ctx.clone()).await.unwrap();
    assert!(!third.scans.running());
    assert!(third.scheduled_scan(&ctx, now).unwrap().is_null());
    assert_eq!(third.index.locations.len(), 1);
    assert_eq!(third.index.locations[0].relative, Path::new("new.wav"));
    assert!(call(&mut third, &ctx, "rescan", json!({})).await["job"].is_string());
    finish_scan(&mut third, &ctx).await;
    third.stop().await;
}

#[tokio::test]
async fn watched_auto_download_queues_only_the_new_song() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let folder = root.join("music");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("tone.wav"), tone(220.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), root);
    ctx.settings()
        .set(json!({"analyse_new_songs":"auto"}))
        .unwrap();
    let mut e = LibraryEngine::default();
    e.folders
        .insert(folder.clone(), folder.to_string_lossy().into_owned());
    let p = json!({"watched_folder":folder,"path":"tone.wav"});
    let song = e.receive_download(&ctx, p.clone()).await.unwrap();
    assert_eq!(song, e.receive_download(&ctx, p).await.unwrap());
    tokio::task::yield_now().await;
    assert!(!e.scans.running());
    let calls = fake.calls.lock().unwrap();
    let jobs: Vec<_> = calls
        .iter()
        .filter(|r| r.engine.as_str() == "genius" && r.method == "analyze")
        .collect();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].params["ids"], json!([song["id"]]));
}

#[tokio::test]
async fn source_relinks_only_unique_provider_ids() {
    let profile = tempfile::tempdir().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::write(root.join("song_Lt2wjJlP2N4.wav"), tone(220.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("library".parse().unwrap(), profile.path().to_owned());
    let mut engine = LibraryEngine::default();
    engine.start(ctx.clone()).await.unwrap();
    call(&mut engine, &ctx, "add_folder", json!({"path":root})).await;
    finish_scan(&mut engine, &ctx).await;
    let key = data::song_registry::legacy_id("youtube https://www.youtube.com/watch?v=Lt2wjJlP2N4");
    let rows = json!([{"key":key,"id":"old"},{"key":key,"id":"server:a:b"},{"key":key,"id":"other","alternate":true}]);
    assert_eq!(
        engine.source_relinks(&rows).unwrap(),
        json!({"old":engine.index.locations[0].id})
    );
    engine.index.locations.push(serde_json::from_value(json!({"folder":root,"root":root,"id":"another","relative":"duplicate_Lt2wjJlP2N4.wav","size":1})).unwrap());
    assert!(engine.source_relinks(&rows).unwrap()["old"].is_null());
}

#[tokio::test]
async fn song_versions_separate_sound_and_title() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("music");
    fs::create_dir(&root).unwrap();
    for i in 0..4 {
        fs::write(root.join(format!("test{i}.wav")), tone(300. + i as f64)).unwrap();
    }
    let c =
        Arc::new(FakeCore::default()).ctx("library".parse().unwrap(), dir.path().join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &c).await;
    let mut words = vec![1, 0, 0, 200];
    words.resize(79, 0);
    for (i, t) in e.index.library.tracks.iter_mut().enumerate() {
        t.title = ["Signal", "Other name", "Signal (Live)", "Signal"][i].into();
        t.preparation.extensions.insert(
            "artist".into(),
            json!(if i == 3 { "Other" } else { "Band" }),
        );
        if i < 2 {
            t.preparation.extensions.insert(
                "audio_id".into(),
                json!({"fp":URL_SAFE_NO_PAD.encode(&words),"duration_ms":30000,"algo":2}),
            );
        }
    }
    let id = e.index.locations[0].id.clone();
    let result = call(&mut e, &c, "song_versions", json!({"id":id})).await;
    assert_eq!(result.as_array().unwrap().len(), 2);
    assert_eq!(result[0]["audio"], true);
    assert_eq!(result[1]["audio"], false);
    let review = call(&mut e, &c, "possible_duplicates", json!({})).await;
    assert_eq!(review["pairs"].as_array().unwrap().len(), 1);
    assert_eq!(review["checked"], 2);
}

#[tokio::test]
async fn bulk_editor_scopes_moves_and_undo_to_checked_ids() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("Music");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("First.wav"), tone(220.)).unwrap();
    fs::write(root.join("Second.wav"), tone(320.)).unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), base.join("profile"));
    let mut e = LibraryEngine::default();
    e.start(c.clone()).await.unwrap();
    call(&mut e, &c, "add_folder", json!({"path":root})).await;
    finish_scan(&mut e, &c).await;
    fake.replies.lock().unwrap().extend([
        ("player.state".into(), Outcome::Ok(json!({"song":null}))),
        (
            "dj.state".into(),
            Outcome::Ok(json!({"a":{"song":null},"b":{"song":null}})),
        ),
    ]);
    let id = data::song_registry::legacy_id(&root.join("First.wav").to_string_lossy());
    let i = e.index.lookup(&id).unwrap();
    let prior = organize::tags(&e.index.library.tracks[i]);
    let mut input = json!({"kind":"music","scope":"ids","ids":[id],"edit":{"artist":"First Artist","album":"Sample","genre":"Pop","media_kind":"speech"}});
    for (k, v) in [
        ("scope", json!("all")),
        ("edit", json!({"path":"bad"})),
        ("rename", json!("../{title}")),
    ] {
        let mut bad_plan = input.clone();
        bad_plan[k] = v;
        assert!(e.organize(&c, "organize_plan", bad_plan).await.is_err());
    }
    for n in 0..3 {
        if n == 1 {
            input["sort"] = json!("{type}/{artist}");
            input["root"] = json!(base);
            assert!(
                e.organize(&c, "organize_plan", input.clone())
                    .await
                    .is_err()
            );
            input["root"] = json!(root);
        }
        if n == 2 {
            input["rename"] = json!("{artist} - {title}");
        }
        let plan = call(&mut e, &c, "organize_plan", input.clone()).await;
        assert_eq!(plan["bulk_edit"], true);
        assert_eq!(plan["moves"], 1);
        assert_eq!(organize::tags(&e.index.library.tracks[i]), prior);
        let path = Path::new(plan["examples"][0]["to"].as_str().unwrap());
        let expected = [
            "First.wav",
            "Speech/First Artist/First.wav",
            "Speech/First Artist/First Artist - First.wav",
        ][n];
        assert_eq!(path, root.join(expected));
        let job = &plan["job"];
        call(&mut e, &c, "organize_run", json!({"job":job})).await;
        e.sort_task.take().unwrap().await.unwrap();
        let done = e
            .sort_step(&c, &json!({"job":job,"index":0}))
            .await
            .unwrap();
        assert_eq!(done["moved"], true);
        assert_eq!(fs::read(path).unwrap(), tone(220.));
        assert_eq!(e.index.row(i).media_kind.as_deref(), Some("speech"));
        assert_eq!(
            organize::tags(&e.index.library.tracks[i])["artist"],
            "First Artist"
        );
        assert_eq!(
            call(&mut e, &c, "organize_status", json!({"include_bulk":true})).await["bulk_job"],
            *job
        );
        assert_eq!(
            call(&mut e, &c, "organize_undo", json!({"job":job})).await["undone"],
            1
        );
        assert_eq!(organize::tags(&e.index.library.tracks[i]), prior);
        assert_eq!(fs::read(root.join("First.wav")).unwrap(), tone(220.));
        assert_eq!(fs::read(root.join("Second.wav")).unwrap(), tone(320.));
    }
    e.stop().await;
}

#[tokio::test]
async fn playlist_visibility_batch_is_atomic_idempotent_and_keeps_song_privacy() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let c = fake.ctx("library".parse().unwrap(), dir.path().into());
    let mut engine = LibraryEngine::default();
    engine
        .index
        .privacy
        .songs
        .insert("secret".into(), Visibility::Private);
    let p = json!({"playlists":["list:a","list:b","list:a"],"visibility":"public"});
    assert_eq!(
        call(&mut engine, &c, "set_visibility", p.clone()).await["changed"],
        2
    );
    assert_eq!(
        call(&mut engine, &c, "set_visibility", p).await["changed"],
        0
    );
    assert_eq!(fake.events.lock().unwrap().len(), 1);
    assert!(
        engine
            .change_visibility(
                &c,
                "set_visibility",
                json!({"playlists":["list:a",""],"visibility":"private"})
            )
            .is_err()
    );
    let saved = visibility::Policy::load(&c).unwrap();
    assert_eq!(saved.playlists["list:a"], Visibility::Public);
    assert_eq!(saved.playlists["list:b"], Visibility::Public);
    assert_eq!(saved.songs["secret"], Visibility::Private);
    assert_eq!(saved.default, Visibility::Unlisted);
}
