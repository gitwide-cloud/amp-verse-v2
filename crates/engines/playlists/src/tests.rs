use super::*;
use std::{fs, sync::Arc};
#[ctor::ctor]
fn isolate() {
    data::test_profile::isolate();
    coordination::set_profile(std::env::var_os("AMP_DEVICE_CONFIG_DIR").unwrap().into()).unwrap();
}
async fn call(ctx: &Ctx, method: &str, params: Value) -> Value {
    let req = Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match Playlists::default().handle(req, ctx).await {
        Outcome::Ok(v) => v,
        Outcome::Error(e) => panic!("{method}: {e:?}"),
    }
}
fn fixture() -> (tempfile::TempDir, Arc<FakeCore>, Ctx) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for file in ["a.wav", "b.wav"] {
        fs::write(root.join(file), b"audio").unwrap()
    }
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("playlists".parse().unwrap(), root.clone());
    let mut r = core.replies.lock().unwrap();
    r.insert("library.folders".into(), Outcome::Ok(json!([root])));
    let rows = ["a.wav", "b.wav"].map(|name| {
        let path = root.join(name);
        json!({"id":data::song_registry::legacy_id(&path.to_string_lossy()),"path":path})
    });
    r.insert(
        "library.songs_by_ids".into(),
        Outcome::Ok(json!({"songs":rows,"missing":[]})),
    );
    for key in [
        "player.set_queue",
        "player.play",
        "player.set_shuffle",
        "player.set_repeat",
    ] {
        r.insert(key.into(), Outcome::Ok(json!({})));
    }
    drop(r);
    (dir, core, ctx)
}
#[tokio::test]
async fn partner_receipt_is_local_idempotent_and_preserves_order() {
    let (_dir, _core, ctx) = fixture();
    let params = json!({"id":"a".repeat(64),"name":"Snapshot","song_ids":["a","b","a"],"partner":"Peer","playlist":"original"});
    let saved = crates::receive(&ctx, params.clone()).unwrap();
    let arg = json!({"id":saved["id"]});
    assert_eq!(
        call(&ctx, "get", arg.clone()).await["song_ids"],
        json!(["a", "b", "a"])
    );
    assert_eq!(crates::receive(&ctx, params.clone()).unwrap(), saved);
    call(&ctx, "delete", arg).await;
    assert_eq!(crates::receive(&ctx, params).unwrap(), saved);
    assert!(
        call(&ctx, "list", json!({}))
            .await
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["id"] != saved["id"])
    );
}
#[tokio::test]
async fn search_ranks_exact_playlists_before_typos() {
    let (_dir, _core, ctx) = fixture();
    let existing = call(&ctx, "list", json!({}))
        .await
        .as_array()
        .unwrap()
        .len();
    for name in ["Lovels", "Levels", "Sunrise"] {
        call(&ctx, "create", json!({"name":name})).await;
    }
    let found = call(&ctx, "list", json!({"query":"levels"})).await;
    assert_eq!(found.as_array().unwrap().len(), 2);
    assert_eq!(found[0]["name"], "Levels");
    assert_eq!(found[1]["name"], "Lovels");
    assert_eq!(
        call(&ctx, "list", json!({"query":"levles"})).await[0]["name"],
        "Levels"
    );
    assert_eq!(
        call(&ctx, "list", json!({}))
            .await
            .as_array()
            .unwrap()
            .len(),
        existing + 3
    );
}
#[test]
fn first_private_write_can_delete_or_rename_demo() {
    for action in ["delete", "rename"] {
        let dir = tempfile::tempdir().unwrap();
        let root = Folder {
            music: dir.path().canonicalize().unwrap(),
            storage: dir.path().join("private"),
            paired_only: false,
        };
        let id = prefix(&root, true) + "demo";
        assert!(!root.storage.exists());
        let mut params = json!({"id":id});
        if action == "rename" {
            params["name"] = json!("Family");
        }
        run(action, params, vec![root.clone()], HashMap::new()).unwrap();
        let saved = settings(&root).unwrap();
        let demo = saved.playlists.iter().find(|p| p.id == "demo");
        if action == "delete" {
            assert!(demo.is_none());
        } else {
            assert_eq!(demo.unwrap().name, "Family");
        }
        assert!(!root.music.join("ampdj").exists());
    }
}

#[tokio::test]
async fn edit_play_and_learn() {
    let (dir, core, c) = fixture();
    let root = dir.path().canonicalize().unwrap();
    let id = call(&c, "create", json!({"name":"First"})).await["id"].clone();
    let key = json!({"id":id});
    call(&c, "rename", json!({"id":id,"name":"New"})).await;
    let ids: Vec<_> = scan(&root)
        .unwrap()
        .tracks
        .iter()
        .map(|t| track_id(&root, t).unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    call(&c, "add", json!({"id":id,"song_ids":ids})).await;
    core.replies.lock().unwrap().insert(
        "library.ids_for_paths".into(),
        Outcome::Ok(json!({"ids":ids})),
    );
    core.replies.lock().unwrap().insert(
        "library.songs_by_ids".into(),
        Outcome::Ok(json!({"songs":[{"id":ids[0]}],"missing":[]})),
    );
    let enriched = call(&c, "get", json!({"id":id,"with_songs":1})).await;
    assert_eq!(enriched["songs"], json!([{"id":ids[0]}]));
    assert_eq!(enriched["song_ids"], json!(ids));
    call(&c, "move", json!({"id":id,"from":0,"to":1})).await;
    call(&c, "remove", json!({"id":id,"positions":[1]})).await;
    core.replies.lock().unwrap().insert(
        "library.ids_for_paths".into(),
        Outcome::Ok(json!({"ids":[ids[1]]})),
    );
    let result = call(&c, "get", key.clone()).await;
    assert_eq!(result["playlist"]["name"], "New");
    assert_eq!(result["options"], json!({"shuffle":false,"repeat":"off"}));
    for style in ["basic", "mashup", "festival", "hype"] {
        call(&c, "set_options", json!({"id":id,"energy_style":style})).await;
        assert_eq!(
            call(&c, "get", key.clone()).await["options"]["energy_style"],
            style
        );
    }
    call(
        &c,
        "set_options",
        json!({"id":id,"shuffle":true,"repeat":"one"}),
    )
    .await;
    assert_eq!(
        call(&c, "get", key.clone()).await["options"],
        json!({"shuffle":true,"repeat":"one","energy_style":"hype"})
    );
    assert_eq!(result["song_ids"], json!([ids[1]]));
    call(&c, "play", key.clone()).await;
    {
        let calls = core.calls.lock().unwrap();
        let q = &calls[calls.len() - 2];
        assert_eq!(q.method, "set_queue");
        assert_eq!(
            q.params,
            json!({"ids":[ids[1]],"start":0,"list_id":id,"shuffle":true,"repeat":"one","smart":false})
        );
        assert!(matches!(q.origin, Origin::Engine { .. }));
    }
    call(
        &c,
        "play",
        json!({"id":id,"shuffle":false,"mood_skips":[ids[1]]}),
    )
    .await;
    {
        let calls = core.calls.lock().unwrap();
        assert_eq!(calls[calls.len() - 2].params["shuffle"], false);
        assert_eq!(calls[calls.len() - 2].params["mood_skips"], json!([ids[1]]));
    }
    assert_eq!(
        call(&c, "get", key.clone()).await["options"]["shuffle"],
        true
    );
    call(&c, "record_play", json!({"id":id,"song":ids[1],"minute":3})).await;
    let raw = id.as_str().unwrap().rsplit(':').next().unwrap();
    let v1_id = show::song_id(&scan(&root).unwrap().tracks[1]);
    assert_eq!(Learning::load(&root, raw).songs[&v1_id].played, 1);
    let path = root.join("out.m3u8");
    call(&c, "export", json!({"id":id,"format":"m3u8","path":path})).await;
    let copy = call(&c, "import", json!({"path":path})).await;
    assert_eq!(call(&c, "get", copy).await["song_ids"], result["song_ids"]);
    call(&c, "delete", key).await;
    assert!(!core.events.lock().unwrap().is_empty());
}
#[tokio::test]
async fn v1_smart_reads_and_preview() {
    let (dir, _core, c) = fixture();
    let root = dir.path();
    fs::create_dir_all(root.join("ampdj")).unwrap();
    let file = root.join("ampdj/smart-playlists.json");
    let bytes = br#"{"version":1,"playlists":[{"id":"original","name":"V1","style":"steady"}]}"#;
    fs::write(&file, bytes).unwrap();
    let list = call(&c, "list", json!({})).await;
    assert_eq!(list[0]["name"], "V1");
    _core.replies.lock().unwrap().insert(
        "library.match".into(),
        Outcome::Ok(json!({"song_ids":["a","b"],"total":2})),
    );
    let p = call(&c, "get", json!({"id":list[0]["id"]})).await;
    assert_eq!(p["song_ids"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read(file).unwrap(), bytes);
    _core.replies.lock().unwrap().insert(
        "library.match".into(),
        Outcome::Ok(json!({"song_ids":["a"],"total":2})),
    );
    let page = call(&c, "get", json!({"id":list[0]["id"],"offset":1,"limit":1})).await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["song_ids"], json!(["a"]));
    {
        let calls = _core.calls.lock().unwrap();
        let query = calls.iter().rev().find(|q| q.method == "match").unwrap();
        assert_eq!(query.params["offset"], 1);
        assert_eq!(query.params["limit"], 1);
    }
    let p = call(&c, "smart_preview", json!({"filters":[],"limit":1})).await;
    assert_eq!(p["song_ids"].as_array().unwrap().len(), 1);
    let config = json!({"kind":"genre","sources":[{"type":"All"}],"terms":"Dance"});
    let station = call(
        &c,
        "create_smart",
        json!({"name":"Night","filters":[],"station":config}),
    )
    .await;
    let detail = call(&c, "get", station.clone()).await;
    assert_eq!(detail["station"], config);
    call(&c,"update_smart",json!({"id":station["id"],"name":"Night","filters":[],"station":{"kind":"mood","mood":"calm","sources":[{"type":"All"}]}})).await;
    assert_eq!(
        call(&c, "get", station.clone()).await["station"]["kind"],
        "mood"
    );
    call(&c, "dislike", json!({"id":station["id"],"song":"song1"})).await;
    assert_eq!(
        call(&c, "get", station.clone()).await["station"]["excluded"],
        json!(["song1"])
    );
    call(
        &c,
        "update_smart",
        json!({"id":station["id"],"name":"Night","filters":[],"station":config}),
    )
    .await;
    assert_eq!(
        call(&c, "get", station.clone()).await["station"]["excluded"],
        json!(["song1"])
    );
    call(&c, "delete", station).await;
    let similar = json!({"name":"Song Station","filters":[],"reuse":true,
        "station":{"kind":"similar","sources":[{"type":"All"}],"seed":"track-a"}});
    let saved = call(&c, "create_smart", similar.clone()).await;
    assert_eq!(saved["id"], call(&c, "create_smart", similar).await["id"]);
    call(&c, "delete", saved).await;
    let key = call(&c, "create_smart", json!({"name":"Second","filters":[]})).await;
    assert_eq!(Settings::load(root).unwrap().playlists.len(), 2);
    call(&c, "delete", key).await;
    assert_eq!(Settings::load(root).unwrap().playlists.len(), 1);
}

#[tokio::test]
async fn private_storage_keeps_music_paths_and_playlists_separate() {
    let (dir, core, _) = fixture();
    let music = dir.path().canonicalize().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let ctx = core.ctx("playlists".parse().unwrap(), profile.path().into());
    let local = ctx
        .data_dir()
        .join(data::song_registry::legacy_id(&music.to_string_lossy()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&music, fs::Permissions::from_mode(0o555)).unwrap();
    }
    #[cfg(not(unix))]
    fs::create_dir_all(&local).unwrap();
    let id = call(&ctx, "create", json!({"name":"Worship"})).await["id"].clone();
    let ids: Vec<_> = scan(&music)
        .unwrap()
        .tracks
        .iter()
        .map(|t| track_id(&music, t).unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    call(&ctx, "add", json!({"id":id,"song_ids":ids})).await;
    call(&ctx, "rename", json!({"id":id,"name":"Updated"})).await;
    let rows = call(&ctx, "list", json!({})).await;
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(row["name"], "Updated");
    assert_eq!(row["folder"], json!(music));
    assert!(local.join("ampdj").exists());
    assert!(!music.join("ampdj").exists());
    call(&ctx, "delete", json!({"id":id})).await;
    let remaining = call(&ctx, "list", json!({})).await;
    assert!(
        !remaining
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == id)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&music, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[tokio::test]
async fn server_only_playlist_without_local_folders_can_play_after_restart() {
    let (_dir, core, ctx) = fixture();
    core.replies
        .lock()
        .unwrap()
        .insert("library.folders".into(), Outcome::Ok(json!([])));
    assert_eq!(call(&ctx, "list", json!({})).await, json!([]));
    let id = call(&ctx, "create", json!({"name":"Paired"})).await["id"].clone();
    let song = format!("server:{}:fixture", "a".repeat(64));
    call(&ctx, "add", json!({"id":id,"song_ids":[song,song]})).await;
    let other = format!("server:{}:other", "b".repeat(64));
    call(&ctx, "add", json!({"id":id,"song_ids":[song]})).await;
    call(
        &ctx,
        "replace_song",
        json!({"id":id,"position":1,"song_id":other}),
    )
    .await;
    assert_eq!(
        call(&ctx, "get", json!({"id":id})).await["song_ids"],
        json!([song, other, song])
    );
    for (position, replacement) in [(3, song.as_str()), (1, "server:invalid")] {
        let req = Request {
            id: 1,
            engine: "playlists".parse().unwrap(),
            method: "replace_song".into(),
            origin: Origin::LocalUi,
            params: json!({"id":id,"position":position,"song_id":replacement}),
        };
        assert!(dispatch(Playlists::default(), req, &ctx).await.is_err());
        assert_eq!(
            call(&ctx, "get", json!({"id":id})).await["song_ids"],
            json!([song, other, song])
        );
    }
    call(&ctx, "dislike", json!({"id":id,"song":other})).await;
    assert_eq!(
        call(&ctx, "get", json!({"id":id})).await["song_ids"],
        json!([song, song])
    );
    call(&ctx, "remove", json!({"id":id,"positions":[1]})).await;
    assert_eq!(
        call(&ctx, "get", json!({"id":id})).await["song_ids"],
        json!([song])
    );
    call(&ctx, "play", json!({"id":id})).await;
    let calls = core.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .find(|r| r.method == "set_queue")
            .unwrap()
            .params["ids"],
        json!([song])
    );
    assert!(!calls.iter().any(|r| r.method == "ids_for_paths"));
}

#[tokio::test]
async fn likes_accept_indexed_songs_from_another_root_and_server_without_losing_order() {
    let (dir, core, ctx) = fixture();
    let root = dir.path().canonicalize().unwrap();
    let other = tempfile::tempdir().unwrap();
    let other = other.path().canonicalize().unwrap();
    let path = other.join("elsewhere.wav");
    fs::write(&path, b"audio").unwrap();
    let local = data::song_registry::legacy_id(&path.to_string_lossy());
    let stream = format!("server:{}:fixture", "b".repeat(64));
    {
        let mut replies = core.replies.lock().unwrap();
        replies.insert("library.folders".into(), Outcome::Ok(json!([root, other])));
        replies.insert(
            "library.songs_by_ids".into(),
            Outcome::Ok(json!({"songs":[{"id":local,"path":path}]})),
        );
    }
    let id = call(&ctx, "create", json!({"name":"Likes"})).await["id"].clone();
    let mut ids = vec![local.clone(); 201];
    ids.insert(1, stream.clone());
    call(&ctx, "add", json!({"id":id,"song_ids":ids})).await;
    assert_eq!(
        call(&ctx, "get", json!({"id":id})).await["song_ids"],
        json!(ids)
    );
    call(&ctx, "remove", json!({"id":id,"positions":[0]})).await;
    assert_eq!(
        call(&ctx, "get", json!({"id":id,"limit":2})).await["song_ids"],
        json!([stream, local])
    );
    let req = Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        method: "add".into(),
        origin: Origin::LocalUi,
        params: json!({"id":id,"song_ids":[format!("song_{}", "d".repeat(64))]}),
    };
    assert!(dispatch(Playlists::default(), req, &ctx).await.is_err());
    assert_eq!(call(&ctx, "get", json!({"id":id})).await["total"], 201);
}

#[tokio::test]
async fn mixed_playlists_keep_server_order_and_local_path_identity() {
    let (dir, core, ctx) = fixture();
    let root = dir.path().canonicalize().unwrap();
    let local = track_id(&root, &scan(&root).unwrap().tracks[0]).unwrap();
    let song = format!("server:{}:fixture", "a".repeat(64));
    let id = call(&ctx, "create", json!({"name":"Mixed"})).await["id"].clone();
    call(&ctx, "add", json!({"id":id,"song_ids":[local,song]})).await;
    call(&ctx, "move", json!({"id":id,"from":1,"to":0})).await;
    core.replies.lock().unwrap().insert(
        "library.ids_for_paths".into(),
        Outcome::Ok(json!({"ids":[local]})),
    );
    assert_eq!(
        call(&ctx, "get", json!({"id":id})).await["song_ids"],
        json!([song, local])
    );
    assert_eq!(
        call(&ctx, "get", json!({"id":id,"offset":0,"limit":1})).await["song_ids"],
        json!([song])
    );
    assert_eq!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.method == "ids_for_paths")
            .unwrap()
            .params["paths"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    call(&ctx, "dislike", json!({"id":id,"song":local})).await;
    assert_eq!(
        call(&ctx, "get", json!({"id":id})).await["song_ids"],
        json!([song])
    );
    assert!(root.join("a.wav").exists() && root.join("b.wav").exists());
}

#[tokio::test]
async fn shared_smart_list_filters_before_paging_and_playback() {
    let (_dir, core, c) = fixture();
    let saved = call(&c, "create_smart", json!({"name":"Mix","filters":[]})).await;
    let id = saved["id"].clone();
    let request = |method: &str| Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        origin: Origin::Engine {
            engine: "remote".parse().unwrap(),
        },
        method: method.into(),
        params: json!({"id":id,"offset":1,"limit":1}),
    };
    {
        let mut replies = core.replies.lock().unwrap();
        replies.insert(
            "library.match".into(),
            Outcome::Ok(json!({"song_ids":["private","a","b"],"total":3})),
        );
        replies.insert(
            "library.playlist_access".into(),
            Outcome::Ok(json!({"lists":[id],"songs":["a","b"]})),
        );
    }
    let page = dispatch(Playlists::default(), request("get"), &c)
        .await
        .unwrap();
    assert_eq!(page["song_ids"], json!(["b"]));
    assert_eq!(page["playlist"]["folder"], "");
    assert_eq!(page["total"], 2);
    let played = dispatch(Playlists::default(), request("play"), &c)
        .await
        .unwrap();
    assert_eq!(played["song_ids"], json!(["a", "b"]));
    assert!(
        core.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "playlist_access" && r.params["public_only"] == true)
    );
    core.replies.lock().unwrap().insert(
        "library.playlist_access".into(),
        Outcome::Ok(json!({"lists":[],"songs":[]})),
    );
    assert_eq!(
        dispatch(Playlists::default(), request("get"), &c)
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
}
#[tokio::test]
async fn crates_expand_live_smart_lists_and_never_expose_hidden_entries() {
    let (_dir, core, c) = fixture();
    let list = call(&c, "create_smart", json!({"name":"Secret","filters":[]})).await;
    let saved = call(&c, "create_crate", json!({"name":"Party"})).await;
    let id = saved["id"].clone();
    assert_eq!(saved["kind"], "crate");
    call(&c, "add", json!({"id":id,"song_ids":["a","b","a"]})).await;
    call(
        &c,
        "crate_add_playlist",
        json!({"id":id,"playlist_id":list["id"]}),
    )
    .await;
    call(
        &c,
        "replace_song",
        json!({"id":id,"position":1,"song_id":"b"}),
    )
    .await;
    let request = |method: &str, origin| Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        method: method.into(),
        params: json!({"id":id,"playlist_id":id}),
        origin,
    };
    assert!(
        dispatch(
            Playlists::default(),
            request("crate_add_playlist", Origin::LocalUi),
            &c
        )
        .await
        .is_err()
    );
    for songs in [vec!["b", "c"], vec!["b", "c", "d"]] {
        core.replies.lock().unwrap().insert(
            "library.match".into(),
            Outcome::Ok(json!({"song_ids":songs,"total":songs.len()})),
        );
        let page = call(&c, "get", json!({"id":id})).await;
        assert_eq!(page["total"], songs.len() + 1);
        assert_eq!(page["song_ids"][1], "b");
    }
    core.replies.lock().unwrap().insert(
        "library.playlist_access".into(),
        Outcome::Ok(json!({"lists":[],"songs":[]})),
    );
    let remote = Origin::Engine {
        engine: "remote".parse().unwrap(),
    };
    assert_eq!(
        dispatch(Playlists::default(), request("get", remote), &c)
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn dj_lists_guard_edits_and_update_without_duplicates() {
    let (dir, core, ctx) = fixture();
    let root = dir.path().canonicalize().unwrap();
    let engine = Playlists::default();
    let request = |method: &str, p: Value, origin: Origin| Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        method: method.into(),
        params: p,
        origin,
    };
    let send = |method: &str, p: Value| {
        dj_import::dispatch(
            &engine,
            &ctx,
            request(
                method,
                p,
                Origin::Engine {
                    engine: "library".parse().unwrap(),
                },
            ),
        )
    };
    let apply = |delta: &Value, undo: bool| {
        let mut args = delta.clone();
        args["undo"] = json!(undo);
        send("dj_apply_list", args)
    };
    assert_eq!(
        dj_import::dispatch(
            &engine,
            &ctx,
            request("dj_plan_list", json!({}), Origin::LocalUi)
        )
        .unwrap_err()
        .code,
        ErrorCode::Denied
    );
    let baseline = call(&ctx, "list", json!({})).await;
    let mut empty = json!({"kind":"playlists","root":root,"key":"d".repeat(64),"name":"Play later","ids":[],"tracks":[]});
    assert!(send("dj_plan_list", empty.clone()).is_err());
    empty["empty_playlist"] = json!(true);
    let delta = send("dj_plan_list", empty.clone()).unwrap();
    assert_eq!(delta["after"]["tracks"], json!([]));
    apply(&delta, false).unwrap();
    assert_eq!(send("dj_plan_list", empty).unwrap(), Value::Null);
    assert!(
        call(&ctx, "list", json!({}))
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|list| list["name"] == "Play later")
    );
    apply(&delta, true).unwrap();
    assert_eq!(call(&ctx, "list", json!({})).await, baseline);
    for kind in ["crates", "playlists"] {
        let first = json!({"kind":kind,"root":root,"key":"a".repeat(64),"name":"Set","ids":["a","b","a"],"tracks":["a.wav","b.wav","a.wav"]});
        let delta = send("dj_plan_list", first.clone()).unwrap();
        assert!(delta["before"].is_null());
        apply(&delta, false).unwrap();
        apply(&delta, false).unwrap();
        assert_eq!(send("dj_plan_list", first.clone()).unwrap(), Value::Null);
        let mut second = first.clone();
        second["ids"] = json!(["b"]);
        second["tracks"] = json!(["b.wav"]);
        let update = send("dj_plan_list", second.clone()).unwrap();
        assert_eq!(update["before"], delta["after"]);
        apply(&update, false).unwrap();
        assert_eq!(apply(&delta, true).unwrap_err().code, ErrorCode::Busy);
        apply(&update, true).unwrap();
        assert_eq!(send("dj_plan_list", first.clone()).unwrap(), Value::Null);
        apply(&delta, true).unwrap();
        apply(&delta, true).unwrap();
        assert_eq!(call(&ctx, "list", json!({})).await, baseline);
        let again = send("dj_plan_list", first.clone()).unwrap();
        apply(&again, false).unwrap();
        let entries = call(&ctx, "list", json!({})).await;
        assert_eq!(
            entries.as_array().unwrap().len(),
            baseline.as_array().unwrap().len() + 1
        );
        let id = &entries
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == "Set")
            .unwrap()["id"];
        if kind == "crates" {
            assert_eq!(
                call(&ctx, "get", json!({"id":id})).await["song_ids"],
                json!(["a", "b", "a"])
            );
        } else {
            assert_eq!(again["after"]["tracks"], first["tracks"]);
        }
        call(&ctx, "rename", json!({"id":id,"name":"My changes"})).await;
        assert_eq!(apply(&again, true).unwrap_err().code, ErrorCode::Busy);
        assert_eq!(
            send("dj_plan_list", second).unwrap_err().code,
            ErrorCode::Busy
        );
        call(&ctx, "delete", json!({"id":id})).await;
    }
    drop(core);
}

#[tokio::test]
async fn playlist_backup_snapshot_uses_stable_ids_and_no_paths() {
    let (_dir, fake, ctx) = fixture();
    // A fresh profile also contains the built-in smart playlist.
    fake.replies.lock().unwrap().insert(
        "library.match".into(),
        Outcome::Ok(json!({"song_ids":[],"total":0})),
    );
    let saved=crates::receive(&ctx,json!({"id":"b".repeat(64),"name":"Mix","song_ids":["A","B","A"],"partner":"Peer","playlist":"Original"})).unwrap();
    fake.replies.lock().unwrap().insert(
        "library.playlist_access".into(),
        Outcome::Ok(json!({"lists":[saved["id"]],"songs":["A","A"]})),
    );
    let request = |origin| Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        method: "backup_snapshot".into(),
        params: json!({}),
        origin,
    };
    let mut engine = Playlists::default();
    assert!(matches!(
        engine.handle(request(Origin::LocalUi), &ctx).await,
        Outcome::Error(_)
    ));
    let reply = engine
        .handle(
            request(Origin::Engine {
                engine: "server".parse().unwrap(),
            }),
            &ctx,
        )
        .await;
    let Outcome::Ok(snapshot) = reply else {
        panic!("backup failed: {reply:?}")
    };
    let row = snapshot
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == saved["id"])
        .unwrap();
    assert!(row.get("folder").is_none());
    assert_eq!(row["song_ids"], json!(["A", "B", "A"]));
    assert_eq!(row["public_song_ids"], json!(["A", "A"]));
    assert_eq!(row["crate"]["entries"][1]["id"], "B");
}

#[tokio::test]
async fn source_list_with_no_matches_is_visible_and_fills_in_place() {
    let (_dir, fake, ctx) = fixture();
    fake.replies
        .lock()
        .unwrap()
        .insert("library.folders".into(), Outcome::Ok(json!([])));
    fake.replies.lock().unwrap().insert(
        "library.source_matches".into(),
        Outcome::Ok(json!(vec![json!({"status":"missing"}); 77])),
    );
    let mut body = String::from(
        "#EXTM3U\n#PLAYLIST:Offline mix\n#AMP-PLAYLIST:Fixture https://audio.invalid/list\n",
    );
    for n in 0..77 {
        body.push_str(&format!(
            "#EXTINF:2,Track {n}\n#AMP-SOURCE:Fixture https://audio.invalid/{n}\nTrack {n}\n"
        ));
    }
    let req = Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        method: "import_source".into(),
        params: json!({"body":body}),
        origin: Origin::Addon {
            id: "downloader".parse().unwrap(),
        },
    };
    let imported = dispatch(Playlists::default(), req, &ctx).await.unwrap();
    let id = &imported["id"];
    assert!(
        call(&ctx, "list", json!({}))
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == *id && s["kind"] == "playlist")
    );
    assert_eq!(
        call(&ctx, "get", json!({"id":id})).await["wanted"]
            .as_array()
            .unwrap()
            .len(),
        77
    );
    call(&ctx,"source_arrived",json!({"key":data::song_registry::legacy_id("Fixture https://audio.invalid/1"),"id":"track-1"})).await;
    let got = call(&ctx, "get", json!({"id":id})).await;
    assert_eq!(got["song_ids"], json!(["track-1"]));
    assert_eq!(got["wanted"].as_array().unwrap().len(), 76);
    fake.replies.lock().unwrap().insert(
        "library.source_matches".into(),
        Outcome::Ok(json!({"track-1":"rescanned"})),
    );
    let r = Request {
        id: 2,
        engine: "playlists".parse().unwrap(),
        method: "get".into(),
        params: json!({"id":id,"dj_scope":true}),
        origin: Origin::Engine {
            engine: "dj.ai".parse().unwrap(),
        },
    };
    let mix = dispatch(Playlists::default(), r, &ctx).await.unwrap();
    assert_eq!(mix["song_ids"], json!(["rescanned"]));
    assert_eq!(mix["crate"]["entries"][0]["id"], "track-1");
}

#[tokio::test]
async fn playlist_backup_edit_preserves_missing_slots_and_passes_expected_revision() {
    let (_dir, fake, ctx) = fixture();
    let req = |method: &str| Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        method: method.into(),
        params: json!({"as_profile":"dad","id":"phone:mix","profile_edit":true,"index":2,"revision":"v1"}),
        origin: Origin::LocalUi,
    };
    let items = json!([{"id":"phone:mix","device":"phone","kind":"playlist","name":"Mix","owner":"dad","can_copy":true}]);
    fake.replies
        .lock()
        .unwrap()
        .insert("icq.share_items".into(), Outcome::Ok(items));
    fake.replies.lock().unwrap().insert("server.device_playlists".into(),Outcome::Ok(json!({"device":"phone","id":"mix","name":"Mix","source":"abc","song_ids":["one",null,"one"],"total":3,"edit_revision":"v1"})));
    let list = dispatch(Playlists::default(), req("get"), &ctx)
        .await
        .unwrap();
    assert_eq!(
        list["song_ids"],
        json!(["server:abc:one", "", "server:abc:one"])
    );
    assert_eq!(list["revision"], "v1");
    let mut addon = req("remove");
    addon.origin = Origin::Addon {
        id: "dj".parse().unwrap(),
    };
    assert!(dispatch(Playlists::default(), addon, &ctx).await.is_err());
    assert!(
        dispatch(Playlists::default(), req("remove"), &ctx)
            .await
            .is_err()
    );
    fake.replies.lock().unwrap().insert(
        "server.device_playlists".into(),
        Outcome::Ok(json!({"saved":true})),
    );
    assert_eq!(
        dispatch(Playlists::default(), req("remove"), &ctx)
            .await
            .unwrap()["saved"],
        true
    );
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "device_playlists"
                && r.params["profile_edit"]["action"] == "remove"
                && r.params["profile_edit"]["revision"] == "v1"
                && r.params["profile_edit"]["index"] == 2)
    );
    let mut replacement = req("replace_song");
    replacement.params["position"] = json!(2);
    replacement.params["song_id"] = json!("server:abc:new");
    replacement.params.as_object_mut().unwrap().remove("index");
    dispatch(Playlists::default(), replacement, &ctx)
        .await
        .unwrap();
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "device_playlists"
                && r.params["profile_edit"]["action"] == "replace_song"
                && r.params["profile_edit"]["revision"] == "v1"
                && r.params["profile_edit"]["index"] == 2
                && r.params["profile_edit"]["ids"] == json!(["server:abc:new"]))
    );
}

#[tokio::test]
async fn people_playlist_play_and_copy_recheck_access_and_do_not_touch_owner() {
    let (_dir, fake, ctx) = fixture();
    let req = |method: &str| Request {
        id: 1,
        engine: "playlists".parse().unwrap(),
        method: method.into(),
        params: if method == "copy" {
            json!({"from_profile":"dad","id":"sender:mix"})
        } else {
            json!({"as_profile":"dad","id":"sender:mix"})
        },
        origin: Origin::LocalUi,
    };
    let items = json!([{"id":"sender:mix","device":"sender","kind":"playlist","name":"Mix","owner":"dad","can_copy":true}]);
    fake.replies
        .lock()
        .unwrap()
        .insert("icq.share_items".into(), Outcome::Ok(items.clone()));
    fake.replies.lock().unwrap().insert("server.device_playlists".into(),Outcome::Ok(json!({"device":"sender","id":"mix","source":"abc","song_ids":["one","two","one"],"total":3})));
    let expected = json!(["server:abc:one", "server:abc:two", "server:abc:one"]);
    let dj_get = || {
        let mut r = req("get");
        r.params["dj_scope"] = json!(true);
        r.origin = Origin::Addon {
            id: "dj".parse().unwrap(),
        };
        r
    };
    let cached = json!({"playlist":items[0],"song_ids":expected,"dj_scope":"user"});
    fake.replies
        .lock()
        .unwrap()
        .insert("server.dj_sources".into(), Outcome::Ok(cached.clone()));
    let hit = dispatch(Playlists::default(), dj_get(), &ctx)
        .await
        .unwrap();
    assert_eq!(hit, cached);
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    fake.replies
        .lock()
        .unwrap()
        .insert("server.dj_sources".into(), Outcome::Ok(Value::Null));
    let shared = dispatch(Playlists::default(), dj_get(), &ctx)
        .await
        .unwrap();
    assert_eq!(shared["song_ids"], expected);
    assert_eq!(shared["playlist"]["name"], "Mix");
    let page = json!({"device":"sender","id":"mix","source":"abc","kind":"smart","song_ids":["one",null,"two","one"],"total":4});
    let original = fake
        .replies
        .lock()
        .unwrap()
        .insert("server.device_playlists".into(), Outcome::Ok(page))
        .unwrap();
    let station = dispatch(Playlists::default(), dj_get(), &ctx)
        .await
        .unwrap();
    assert_eq!(station["playlist"]["kind"], "smart");
    assert_eq!(station["song_ids"], expected);
    fake.replies
        .lock()
        .unwrap()
        .insert("server.device_playlists".into(), original);
    assert!(
        !fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "set_queue")
    );
    let mut other = dj_get();
    other.origin = Origin::Addon {
        id: "downloader".parse().unwrap(),
    };
    assert_eq!(
        dispatch(Playlists::default(), other, &ctx)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    let play = dispatch(Playlists::default(), req("play"), &ctx)
        .await
        .unwrap();
    assert_eq!(play["song_ids"], expected);
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "set_queue" && r.params.get("list_id").is_none())
    );
    fake.replies.lock().unwrap().insert("server.device_playlists".into(), Outcome::Ok(json!({"device":"sender","id":"mix","source":"abc","kind":"smart","song_ids":["one","two","one"],"total":3})));
    dispatch(Playlists::default(), req("play"), &ctx)
        .await
        .unwrap();
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "set_queue"
                && r.params["smart"] == true
                && r.params.get("list_id").is_none())
    );
    let copy = dispatch(Playlists::default(), req("copy"), &ctx)
        .await
        .unwrap();
    assert_ne!(copy["id"], "sender:mix");
    assert_eq!(
        call(&ctx, "get", json!({"id":copy["id"]})).await["song_ids"],
        expected
    );
    for (rows, available, gaps) in [
        (
            json!([null, "one", null, "one", null]),
            json!(["server:abc:one", "server:abc:one"]),
            vec![0, 2, 4],
        ),
        (json!([null, null]), json!([]), vec![0, 1]),
        (json!([]), json!([]), vec![]),
    ] {
        let total = rows.as_array().unwrap().len();
        let keys = vec!["a".repeat(64); total];
        fake.replies.lock().unwrap().insert("server.device_playlists".into(),
            Outcome::Ok(json!({"device":"sender","id":"mix","source":"abc","song_ids":rows,"total":total,"slot_keys":keys})));
        let saved = dispatch(Playlists::default(), req("copy"), &ctx)
            .await
            .unwrap();
        assert_eq!(saved["missing"], json!(gaps.len()));
        let detail = call(&ctx, "get", json!({"id":saved["id"]})).await;
        assert_eq!(detail["song_ids"], available);
        for (i, gap) in gaps.iter().enumerate() {
            assert_eq!(detail["wanted"][i]["position"], *gap);
        }
        if total == 5 {
            assert_eq!(source::wanted(&ctx).unwrap().as_array().unwrap().len(), 1);
            call(&ctx, "remove", json!({"id":saved["id"],"positions":[0]})).await;
            let updated = call(&ctx, "get", json!({"id":saved["id"]})).await;
            assert_eq!(updated["wanted"][1]["position"], 1);
            assert_eq!(updated["wanted"][2]["position"], 3);
            assert_eq!(updated["song_ids"], json!(["server:abc:one"]));
        }
        if total > 0 && available == json!([]) {
            assert!(
                dispatch(Playlists::default(), req("play"), &ctx)
                    .await
                    .is_err()
            );
        }
    }
    for inaccessible in [
        json!([]),
        json!([{"id":"sender:mix","kind":"playlist","name":"Mix","requested":true}]),
    ] {
        fake.replies
            .lock()
            .unwrap()
            .insert("icq.share_items".into(), Outcome::Ok(inaccessible));
        assert_eq!(
            dispatch(Playlists::default(), dj_get(), &ctx)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        for method in ["play", "copy"] {
            assert_eq!(
                dispatch(Playlists::default(), req(method), &ctx)
                    .await
                    .unwrap_err()
                    .code,
                ErrorCode::Denied
            )
        }
    }
}

#[tokio::test]
async fn crate_generation_freezes_indexed_sources_until_update() {
    let (dir, core, ctx) = fixture();
    let root = dir.path().canonicalize().unwrap();
    let folder = root.join("mix");
    let saved = call(&ctx, "create_crate", json!({"name":"Party"})).await;
    let id = saved["id"].clone();
    let key = json!({"id":id});
    call(&ctx, "add", json!({"id":id,"song_ids":["one"]})).await;
    let list = call(&ctx, "create_smart", json!({"name":"Station","filters":[]})).await;
    call(
        &ctx,
        "crate_add_playlist",
        json!({"id":id,"playlist_id":list["id"]}),
    )
    .await;
    call(&ctx, "crate_add_folder", json!({"id":id,"folder":folder})).await;
    let update = |song: &str| {
        let mut r = core.replies.lock().unwrap();
        r.insert(
            "library.match".into(),
            Outcome::Ok(json!({"song_ids":["one",song],"total":2})),
        );
        r.insert("library.songs".into(),Outcome::Ok(json!({"songs":[{"id":"outside","path":root.join("mix-other/a.wav")},{"id":"folder","path":folder.join("sub/song.wav")}],"total":2})));
    };
    update("before");
    let result = call(&ctx, "crate_generate", key.clone()).await;
    assert_eq!(result["total"], 3);
    assert!(result["generated_at"].is_number());
    update("after");
    call(&ctx, "add", json!({"id":id,"song_ids":["later"]})).await;
    let page = call(&ctx, "get", key.clone()).await;
    assert_eq!(page["song_ids"], json!(["one", "before", "folder"]));
    assert_eq!(page["source_folders"], json!([folder]));
    assert_eq!(page["generation_pending"], true);
    assert_eq!(page["crate"]["entries"][1]["id"], list["id"]);
    assert_eq!(
        call(&ctx, "play", key.clone()).await["song_ids"],
        page["song_ids"]
    );
    let blocked = |method: &str, params: Value, origin: Origin| Request {
        id: 1,
        method: method.to_string(),
        engine: "playlists".parse().unwrap(),
        params,
        origin,
    };
    let remote = || Origin::Engine {
        engine: "remote".parse().unwrap(),
    };
    assert!(
        dispatch(
            Playlists::default(),
            blocked("crate_generate", key.clone(), remote()),
            &ctx
        )
        .await
        .is_err()
    );
    assert!(
        dispatch(
            Playlists::default(),
            blocked(
                "crate_add_folder",
                json!({"id":id,"folder":root.join("../other")}),
                Origin::LocalUi
            ),
            &ctx
        )
        .await
        .is_err()
    );
    core.replies.lock().unwrap().insert(
        "library.playlist_access".into(),
        Outcome::Ok(json!({"lists":[id],"songs":["one","folder"]})),
    );
    let visible = dispatch(
        Playlists::default(),
        blocked("get", key.clone(), remote()),
        &ctx,
    )
    .await
    .unwrap();
    assert_eq!(visible["song_ids"], json!(["one", "folder"]));
    assert!(visible.get("source_folders").is_none());
    assert!(!visible.to_string().contains("before"));
    call(
        &ctx,
        "crate_remove_folder",
        json!({"id":id,"folder":folder}),
    )
    .await;
    call(&ctx, "crate_generate", key.clone()).await;
    let page = call(&ctx, "get", key.clone()).await;
    assert_eq!(page["song_ids"], json!(["one", "after", "later"]));
    assert_eq!(page["generation_pending"], false);
    core.replies.lock().unwrap().remove("library.match");
    assert!(
        dispatch(
            Playlists::default(),
            blocked("crate_generate", key.clone(), Origin::LocalUi),
            &ctx
        )
        .await
        .is_err()
    );
    assert_eq!(call(&ctx, "get", key).await["song_ids"], page["song_ids"]);
}
