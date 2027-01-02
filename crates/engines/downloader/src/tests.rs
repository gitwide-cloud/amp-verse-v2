use super::*;
use std::sync::Arc;
fn context(dir: &std::path::Path) -> Ctx {
    Arc::new(FakeCore::default()).ctx("downloader".parse().unwrap(), dir.to_path_buf())
}
#[tokio::test]
async fn provider_selection_and_cancel() {
    let d = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("downloader".parse().unwrap(), d.path().to_owned());
    let dir = d.path().join("providers");
    let fixture = dir.join("fixture");
    std::fs::create_dir_all(&fixture).unwrap();
    std::fs::write(
        fixture.join("provider.json"),
        json!({"name":"fixture","hosts":["audio.invalid"],"run":["unused"]}).to_string(),
    )
    .unwrap();
    let mut dl = Downloader::trusted(dir);
    dl.start(ctx.clone()).await.unwrap();
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!(["fixture"])
    );
    let url = "https://audio.invalid/fixture";
    let found = dl
        .run("search", json!({"provider":"fixture","query":url}), &ctx)
        .await
        .unwrap();
    assert_eq!(found[0]["item"], url);
    for bad in [
        "file:///test.wav",
        "https://audio.invalid.example/a",
        "https://user@audio.invalid/a",
    ] {
        assert!(
            dl.run("download", json!({"provider":"fixture","item":bad}), &ctx)
                .await
                .is_err()
        )
    }
    for params in [
        json!({"provider":"fixture","item":url,"destination":"folder"}),
        json!({"provider":"fixture","item":url,"destination":"lab","folder":"unwanted"}),
    ] {
        assert!(dl.run("download", params, &ctx).await.is_err());
    }
    let job = dl
        .run(
            "download",
            json!({"provider":"fixture","item":url,"destination":"folder","folder":"selected","title":"Real Song","artist":"Song Artist"}),
            &ctx,
        )
        .await
        .unwrap();
    assert_eq!(
        dl.run("queue", json!({}), &ctx).await.unwrap()[0]["job"],
        job["job"]
    );
    assert_eq!(
        dl.run("remove_source", json!({"name":"fixture"}), &ctx)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Busy
    );
    let row = dl.run("queue", json!({}), &ctx).await.unwrap();
    assert_eq!(row[0]["title"], "Real Song");
    assert_eq!(row[0]["artist"], "Song Artist");
    assert_eq!(row[0]["provider"], "fixture");
    assert_eq!(row[0]["destination"], "folder");
    assert_eq!(row[0]["folder"], "selected");
    dl.run("cancel", job.clone(), &ctx).await.unwrap();
    let events = fake.events.lock().unwrap();
    assert_eq!(events.len(), 2);
    for (event, phase) in events.iter().zip(["Queued", "Canceled"]) {
        assert_eq!(event.topic, "downloader.queue");
        assert_eq!(event.data, json!({"job":job["job"],"phase":phase}));
    }
}

#[tokio::test]
async fn packaged_detector_matches_music_subdomain_after_source_removal() {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../../../addons/downloader/addon.json")).unwrap();
    assert!(
        manifest["exports"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["name"] == "detect")
    );
    let d = tempfile::tempdir().unwrap();
    let ctx = context(d.path());
    let dir = d.path().join("providers");
    for (name, host) in [
        ("all", "*"),
        ("songs", "*.youtube.com"),
        ("other", "other.invalid"),
    ] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        std::fs::write(
            dir.join(name).join("provider.json"),
            json!({"name":name,"hosts":[host],"run":["unused"]}).to_string(),
        )
        .unwrap();
    }
    let mut dl = Downloader::trusted(dir.clone());
    for attempt in 0..2 {
        if attempt == 1 {
            std::fs::remove_file(dir.join("other/provider.json")).unwrap();
            std::fs::remove_dir(dir.join("other")).unwrap();
        }
        assert_eq!(
            dl.run(
                "detect",
                json!({"url":"https://music.youtube.com/watch?v=fixture&drli=1"}),
                &ctx
            )
            .await
            .unwrap()["provider"],
            "songs"
        );
    }
}

#[tokio::test]
async fn fake_fetch_and_search() {
    let d = tempfile::tempdir().unwrap();
    let ctx = context(d.path());
    let dir = d.path().join("providers");
    let fixture = dir.join("fixture");
    std::fs::create_dir_all(&fixture).unwrap();
    std::fs::write(
        fixture.join("provider.json"),
        json!({"name":"fixture","hosts":["audio.invalid"],"run":["unused"]}).to_string(),
    )
    .unwrap();
    let mut dl = Downloader::trusted(dir);
    assert_eq!(
        dl.run("providers", json!({"details":true}), &ctx)
            .await
            .unwrap(),
        json!([{"name":"fixture","audio_streams":["auto"],"removable":false}])
    );
    assert_eq!(
        dl.run(
            "detect",
            json!({"url":"https://audio.invalid/list/1"}),
            &ctx
        )
        .await
        .unwrap(),
        json!({"provider":"fixture"})
    );
    assert_eq!(
        dl.run("detect", json!({"url":"https://elsewhere.invalid/x"}), &ctx)
            .await
            .unwrap(),
        json!({"provider":null})
    );
    let url = "https://audio.invalid/opus";
    let req = json!({"provider":"fixture","item":url,"audio_stream":"opus"});
    assert_eq!(
        dl.run("download", req.clone(), &ctx)
            .await
            .unwrap_err()
            .code,
        ErrorCode::BadParams
    );
    std::fs::write(fixture.join("provider.json"),json!({"name":"fixture","hosts":["audio.invalid"],"run":["unused"],"audio_streams":["aac","opus"]}).to_string()).unwrap();
    assert_eq!(
        dl.run("providers", json!({"details":true}), &ctx)
            .await
            .unwrap()[0]["audio_streams"],
        json!(["auto", "aac", "opus"])
    );
    let v = dl
        .run(
            "search",
            json!({"provider":"fixture","query":"music"}),
            &ctx,
        )
        .await
        .unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1);
    dl.run(
        "download",
        json!({"provider":"fixture","item":v[0]["item"]}),
        &ctx,
    )
    .await
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let jobs = dl.jobs();
            assert_ne!(jobs[0].phase, "Failed");
            if jobs[0].phase == "Finished" {
                assert_eq!(jobs[0].title, "Fixture");
                assert_eq!(jobs[0].detail, "Ready in the output folder");
                assert_eq!(jobs[0].files, 1);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let job = dl.jobs().remove(0);
    let request = |offset: u64| json!({"job":job.job,"index":0,"offset":offset});
    let chunk = dl.run("read_completed", request(8), &ctx).await.unwrap();
    assert_eq!(chunk["transfer_id"], job.transfer_id);
    assert_eq!(chunk["name"], "audio_Fixture_01.wav");
    assert_eq!(chunk["length"], 19);
    assert_eq!(chunk["data"], "YXVkaW8gYnl0ZXM=");
    assert_eq!(
        dl.run("read_completed", request(19), &ctx).await.unwrap()["data"],
        ""
    );
    assert!(dl.run("read_completed", request(20), &ctx).await.is_err());
    assert!(
        dl.run(
            "read_completed",
            json!({"job":job.job,"index":1,"offset":0}),
            &ctx
        )
        .await
        .is_err()
    );
    assert!(
        dl.run(
            "read_completed",
            json!({"job":job.job,"index":0,"offset":0,"path":"outside"}),
            &ctx
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::read(ctx.data_dir().join("downloads/audio_Fixture_01.wav")).unwrap(),
        b"fixture audio bytes"
    );
    let id = dl.run("download", req, &ctx).await.unwrap()["job"]
        .as_u64()
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let j = dl
                .jobs()
                .into_iter()
                .find(|j| u64::from(j.job) == id)
                .unwrap();
            assert_ne!(j.phase, "Failed");
            if j.phase == "Finished" {
                assert_eq!(j.stream.as_deref(), Some("wav"));
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        ctx.data_dir()
            .join("downloads/audio_Fixture_01_opus.wav")
            .is_file()
    );
}

#[test]
fn preferred_stream_selects_advertised_codec_or_best() {
    use AudioStream::*;
    for (name, expected) in [("opus", Opus), ("m4a", Aac), ("mp3", Mp3)] {
        let d: Download =
            parse(json!({"provider":"fixture","item":"test","stream":name,"format":"MP3"}))
                .unwrap();
        assert_eq!(d.stream.unwrap().select(&[Auto, Aac, Opus, Mp3]), expected);
        assert_eq!(
            parse::<PreferredStream>(json!(name))
                .unwrap()
                .select(&[Auto]),
            Auto
        );
    }
}
fn source_manifest() -> String {
    json!({"name":"Direct link","description":"Fixture","hosts":["*"],"run":["python","test.py"],"amp_runtime":"python"}).to_string()
}

#[tokio::test]
async fn only_approved_unchanged_source_is_pinged_and_removable() {
    let temp = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("downloader".parse().unwrap(), temp.path().into());
    let input = temp.path().join("incoming");
    std::fs::create_dir(&input).unwrap();
    std::fs::write(input.join("provider.json"), source_manifest()).unwrap();
    let script = "# fake source";
    std::fs::write(input.join("test.py"), script).unwrap();
    let mut dl = Downloader::default();
    dl.start(ctx.clone()).await.unwrap();
    let p = json!({"path":input});
    assert!(dl.run("add_source", p.clone(), &ctx).await.is_err());
    let review = dl.run("inspect_source", p.clone(), &ctx).await.unwrap();
    assert_eq!(review["runtime"], "python");
    assert_eq!(review["files"], 2);
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!([])
    );
    std::fs::write(input.join("test.py"), "edited").unwrap();
    let err = dl.run("add_source", p.clone(), &ctx).await.unwrap_err();
    assert!(err.message.contains("changed"));
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!([])
    );
    assert!(!temp.path().join("fixture-pings").exists());
    std::fs::write(input.join("test.py"), "# reject").unwrap();
    dl.run("inspect_source", p.clone(), &ctx).await.unwrap();
    let err = dl.run("add_source", p.clone(), &ctx).await.unwrap_err();
    assert!(err.message.contains("declined"));
    assert_eq!(
        std::fs::read(temp.path().join("fixture-pings")).unwrap(),
        b"p"
    );
    assert!(!ctx.data_dir().join("providers/Direct link").exists());
    assert!(fake.events.lock().unwrap().is_empty());
    std::fs::write(input.join("test.py"), script).unwrap();
    dl.run("inspect_source", p.clone(), &ctx).await.unwrap();
    assert_eq!(dl.run("add_source", p.clone(), &ctx).await.unwrap(), review);
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!(["Direct link"])
    );
    assert_eq!(
        std::fs::read_to_string(ctx.data_dir().join("providers/Direct link/test.py")).unwrap(),
        script
    );
    let duplicate = dl.run("inspect_source", p.clone(), &ctx).await.unwrap();
    assert_eq!(duplicate["conflict"], true);
    assert_eq!(duplicate["can_replace"], true);
    assert!(dl.run("add_source", p, &ctx).await.is_err());
    assert_eq!(
        std::fs::read(temp.path().join("fixture-pings")).unwrap(),
        b"pp"
    );
    let extra = ctx.data_dir().join("providers/Direct link/extra.txt");
    std::fs::write(&extra, "unmanaged").unwrap();
    let remove = json!({"name":"Direct link"});
    assert!(dl.run("remove_source", remove.clone(), &ctx).await.is_err());
    assert!(extra.exists());
    std::fs::remove_file(extra).unwrap();
    for name in ["..", "../incoming", "/incoming", "a/b"] {
        assert!(
            dl.run("remove_source", json!({"name":name}), &ctx)
                .await
                .is_err()
        );
    }
    let downloads = temp.path().join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    std::fs::write(downloads.join("saved.mp3"), b"download").unwrap();
    assert_eq!(
        dl.run("providers", json!({"details":true}), &ctx)
            .await
            .unwrap()[0]["removable"],
        true
    );
    dl.run("remove_source", remove, &ctx).await.unwrap();
    assert_eq!(
        std::fs::read(downloads.join("saved.mp3")).unwrap(),
        b"download"
    );
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!([])
    );
    assert!(input.join("test.py").is_file());
    let events = fake.events.lock().unwrap();
    assert_eq!(events.len(), 2);
    for (event, action) in events.iter().zip(["added", "removed"]) {
        assert_eq!(event.topic, "downloader.providers");
        assert_eq!(event.data, json!({"name":"Direct link","action":action}));
    }
}

#[tokio::test]
async fn duplicate_source_requires_a_safe_choice_and_replaces_only_after_ping() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let ctx = context(tmp.path());
    let input = tmp.path().join("incoming");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("provider.json"), source_manifest()).unwrap();
    let mobile = json!({"name":"Direct link","hosts":["audio.invalid"],"amp_runtime":"direct"});
    fs::write(input.join("mobile.json"), mobile.to_string()).unwrap();
    let incoming = input.join("test.py");
    fs::write(&incoming, "# old").unwrap();
    let installed = tmp.path().join("providers/Direct link/test.py");
    let mut dl = Downloader::default();
    let inspect = json!({"path":input});
    let replace = json!({"path":input,"conflict":"replace"});
    dl.run("inspect_source", inspect.clone(), &ctx)
        .await
        .unwrap();
    dl.run("add_source", inspect.clone(), &ctx).await.unwrap();
    fs::write(&incoming, "# reject").unwrap();
    dl.run("inspect_source", inspect.clone(), &ctx)
        .await
        .unwrap();
    assert!(
        dl.run("add_source", replace.clone(), &ctx)
            .await
            .unwrap_err()
            .message
            .contains("declined")
    );
    assert_eq!(fs::read_to_string(&installed).unwrap(), "# old");
    fs::write(&incoming, "# new").unwrap();
    for name in ["../unsafe", "direct LINK", "NUL"] {
        dl.run("inspect_source", inspect.clone(), &ctx)
            .await
            .unwrap();
        assert!(
            dl.run(
                "add_source",
                json!({"path":input,"conflict":"rename","name":name}),
                &ctx
            )
            .await
            .is_err()
        );
    }
    dl.run("inspect_source", inspect.clone(), &ctx)
        .await
        .unwrap();
    dl.run(
        "add_source",
        json!({"path":input,"conflict":"rename","name":"Another"}),
        &ctx,
    )
    .await
    .unwrap();
    assert_eq!(fs::read_to_string(&installed).unwrap(), "# old");
    for file in ["provider.json", "mobile.json"] {
        let value: Value = serde_json::from_slice(
            &fs::read(tmp.path().join("providers/Another").join(file)).unwrap(),
        )
        .unwrap();
        assert_eq!(value["name"], "Another");
    }
    dl.run("inspect_source", inspect.clone(), &ctx)
        .await
        .unwrap();
    dl.run("add_source", replace.clone(), &ctx).await.unwrap();
    assert_eq!(fs::read_to_string(&installed).unwrap(), "# new");
    fs::write(installed.with_file_name("user.txt"), "do not remove").unwrap();
    let review = dl.run("inspect_source", inspect, &ctx).await.unwrap();
    assert_eq!(review["can_replace"], false);
    assert!(dl.run("add_source", replace, &ctx).await.is_err());
    assert!(installed.with_file_name("user.txt").exists());
}

#[tokio::test]
async fn zip_with_wrapper_and_bad_entries() {
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.zip");
    let build = |extra: &str| {
        let mut zip = ZipWriter::new(std::fs::File::create(&path).unwrap());
        let opt = SimpleFileOptions::default();
        zip.start_file("direct/provider.json", opt).unwrap();
        zip.write_all(source_manifest().as_bytes()).unwrap();
        zip.start_file("direct/test.py", opt).unwrap();
        zip.write_all(b"# fixture").unwrap();
        if extra == "symlink" {
            zip.add_symlink("direct/link", "test.py", opt).unwrap();
        } else if !extra.is_empty() {
            zip.start_file(extra, opt).unwrap();
        }
        zip.finish().unwrap();
        source::inspect(path.to_str().unwrap().to_string())
    };
    let package = build("").unwrap();
    assert_eq!(package.review.name, "Direct link");
    package
        .install(
            temp.path().join("providers"),
            None,
            SourcePath {
                path: path.to_string_lossy().to_string(),
                conflict: None,
                name: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(temp.path().join("fixture-pings")).unwrap(),
        b"p"
    );
    for bad in [
        "../outside",
        "direct/Test.py",
        "direct/CON.txt",
        "direct/file:ads",
        "direct/../bad",
        "symlink",
    ] {
        assert!(build(bad).is_err(), "{bad}");
    }
}

#[test]
fn invalid_run_and_oversize_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let inspect = || source::inspect(path.to_str().unwrap().to_string());
    std::fs::write(
        path.join("provider.json"),
        source_manifest().replace("test.py", "../test.py"),
    )
    .unwrap();
    assert!(inspect().is_err());
    std::fs::write(path.join("provider.json"), source_manifest()).unwrap();
    std::fs::File::create(path.join("test.py"))
        .unwrap()
        .set_len(50 * 1024 * 1024 + 1)
        .unwrap();
    assert!(inspect().is_err());
}

#[test]
fn human_errors_and_source_file_limits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let check = || source::inspect(root.to_string_lossy().into_owned());
    assert!(check().err().unwrap().contains("no provider.json"));
    std::fs::write(root.join("test.py"), "# fake fixture").unwrap();
    let manifest = |n| source_manifest().replace("Direct link", &"a".repeat(n));
    std::fs::write(root.join("provider.json"), manifest(41)).unwrap();
    assert!(check().err().unwrap().contains("40"));
    std::fs::write(root.join("provider.json"), manifest(40)).unwrap();
    assert!(check().is_ok());
    let zip = temp.path().join("many.zip");
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for i in 0..201 {
        writer.start_file(format!("part{i}.txt"), options).unwrap();
    }
    writer.finish().unwrap();
    assert!(
        source::inspect(zip.to_string_lossy().into_owned())
            .err()
            .unwrap()
            .contains("200 files")
    );
}

#[test]
fn source_review_and_install_remain_local_only() {
    for method in [
        "upload_source",
        "inspect_source",
        "add_source",
        "remove_source",
    ] {
        let spec = Downloader::default()
            .manifest()
            .methods
            .into_iter()
            .find(|s| s.name == method)
            .unwrap();
        assert_eq!(spec.allowed, vec![OriginKind::LocalUi]);
    }
}

#[tokio::test]
async fn trusted_and_unmanaged_sources_are_never_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = context(tmp.path());
    let trusted = tmp.path().join("trusted");
    for (dir, name) in [
        (trusted.clone(), "manual"),
        (tmp.path().join("providers"), "legacy"),
    ] {
        let root = dir.join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("provider.json"),
            source_manifest().replace("Direct link", name),
        )
        .unwrap();
        std::fs::write(root.join("test.py"), "# fake").unwrap();
    }
    let mut dl = Downloader::trusted(trusted.clone());
    dl.start(ctx.clone()).await.unwrap();
    for name in ["manual", "legacy"] {
        assert!(
            dl.run("remove_source", json!({"name":name}), &ctx)
                .await
                .is_err()
        );
    }
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!(["legacy", "manual"])
    );
    let input = tmp.path().join("incoming");
    std::fs::create_dir(&input).unwrap();
    std::fs::write(input.join("provider.json"), source_manifest()).unwrap();
    std::fs::write(input.join("test.py"), "# fake").unwrap();
    for name in ["manual", "legacy"] {
        std::fs::write(
            input.join("provider.json"),
            source_manifest().replace("Direct link", name),
        )
        .unwrap();
        let review = dl
            .run("inspect_source", json!({"path":input}), &ctx)
            .await
            .unwrap();
        assert_eq!(review["conflict"], true);
        assert_eq!(review["can_replace"], false);
        assert!(
            dl.run(
                "add_source",
                json!({"path":input,"conflict":"replace"}),
                &ctx
            )
            .await
            .is_err()
        );
    }
    std::fs::write(input.join("provider.json"), source_manifest()).unwrap();
    for method in ["inspect_source", "add_source"] {
        dl.run(method, json!({"path":input}), &ctx).await.unwrap();
    }
    assert!(!trusted.join("Direct link").exists());
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!(["Direct link", "legacy", "manual"])
    );
    dl.run("remove_source", json!({"name":"Direct link"}), &ctx)
        .await
        .unwrap();
    assert!(trusted.join("manual/test.py").is_file());
    assert!(ctx.data_dir().join("providers/legacy/test.py").is_file());
}

#[tokio::test]
async fn portable_source_review_queue_and_local_delivery() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let ctx = context(temp.path());
    let file = temp.path().join("source.zip");
    let manifest = json!({"name":"Portable","amp_runtime":"direct","hosts":["audio.invalid"],"path_prefixes":["/songs/"]});
    let zip = |m: &Value, extra: bool| {
        let mut w = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        let opt = zip::write::SimpleFileOptions::default();
        w.start_file("provider.json", opt).unwrap();
        w.write_all(m.to_string().as_bytes()).unwrap();
        if extra {
            w.start_file("unexpected.txt", opt).unwrap()
        }
        w.finish().unwrap();
    };
    let source = json!({"path":file});
    let mut dl = Downloader::default();
    dl.start(ctx.clone()).await.unwrap();
    for (key, value) in [
        ("run", json!(["unused"])),
        ("hosts", json!(["*"])),
        ("hosts", json!(["127.0.0.1"])),
        ("headers", json!({})),
        ("path_prefixes", json!(["/../"])),
    ] {
        let mut invalid = manifest.clone();
        invalid[key] = value;
        zip(&invalid, false);
        assert!(
            dl.run("inspect_source", source.clone(), &ctx)
                .await
                .is_err()
        );
    }
    zip(&manifest, true);
    assert!(
        dl.run("inspect_source", source.clone(), &ctx)
            .await
            .is_err()
    );
    zip(&manifest, false);
    let inspected = dl
        .run("inspect_source", source.clone(), &ctx)
        .await
        .unwrap();
    assert_eq!(inspected["runtime"], "direct");
    let mut changed = manifest.clone();
    changed["description"] = json!("changed");
    zip(&changed, false);
    assert!(dl.run("add_source", source.clone(), &ctx).await.is_err());
    zip(&manifest, false);
    assert!(dl.run("add_source", source.clone(), &ctx).await.is_err());
    dl.run("inspect_source", source.clone(), &ctx)
        .await
        .unwrap();
    dl.run("add_source", source, &ctx).await.unwrap();
    assert!(!temp.path().join("providers/fixture-pings").exists());
    assert_eq!(
        Downloader::default()
            .run("providers", json!({}), &ctx)
            .await
            .unwrap(),
        json!(["Portable"])
    );
    for url in [
        "https://audio.invalid/bad.wav",
        "https://other.invalid/songs/a.wav",
        "http://audio.invalid/songs/a.wav",
        "https://audio.invalid:444/songs/a.wav",
        "https://audio.invalid/songs/%2fother.wav",
        "https://audio.invalid/songs/index.html",
        "https://user@audio.invalid/songs/a.wav",
    ] {
        assert!(
            dl.run("resolve", json!({"provider":"Portable","url":url}), &ctx)
                .await
                .is_err()
        );
    }
    let url = "https://audio.invalid/songs/tone.wav";
    let list = dl
        .run("resolve", json!({"provider":"Portable","url":url}), &ctx)
        .await
        .unwrap();
    assert_eq!(list["tracks"][0]["item"], url);
    assert!(dl.jobs().is_empty());
    let job = dl
        .run(
            "download",
            json!({"provider":"Portable","item":url,"destination":"library"}),
            &ctx,
        )
        .await
        .unwrap()["job"]
        .clone();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let j = dl.jobs().remove(0);
            assert_ne!(j.phase, "Failed");
            if j.phase == "Finished" {
                assert_eq!(j.stream.as_deref(), Some("wav"));
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let chunk = dl
        .run(
            "read_completed",
            json!({"job":job,"index":0,"offset":0}),
            &ctx,
        )
        .await
        .unwrap();
    assert_eq!(
        STANDARD.decode(chunk["data"].as_str().unwrap()).unwrap(),
        provider::direct::tone()
    );
    assert!(chunk["source"].is_string());
    dl.run("remove_source", json!({"name":"Portable"}), &ctx)
        .await
        .unwrap();
}
#[tokio::test]
async fn staged_upload_review_and_install() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::io::{Cursor, Write};
    let tmp = tempfile::tempdir().unwrap();
    let ctx = context(tmp.path());
    let mut dl = Downloader::default();
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("provider.json", opts).unwrap();
    w.write_all(
        source_manifest()
            .replace("Direct link", "Portable")
            .as_bytes(),
    )
    .unwrap();
    w.start_file("test.py", opts).unwrap();
    w.write_all(b"# fake").unwrap();
    w.write_all(&vec![b' '; 5 * 512 * 1024]).unwrap();
    let data = w.finish().unwrap().into_inner();
    let mut result = Value::Null;
    for (i, part) in data.chunks(1024 * 1024).enumerate() {
        let req = json!({"name":"test.zip","size":data.len(),"offset":i*1024*1024,"data":STANDARD.encode(part),"upload":result["upload"],"done":i==2,"_device":"one"});
        result = dl.run("upload_source", req, &ctx).await.unwrap();
        assert_eq!(result["path"].is_string(), i == 2);
    }
    for method in ["inspect_source", "add_source"] {
        assert_eq!(
            dl.run(method, json!({"path":result["path"],"_device":"two"}), &ctx)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        dl.run(method, json!({"path":result["path"],"_device":"one"}), &ctx)
            .await
            .unwrap();
    }
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!(["Portable"])
    );
}
#[tokio::test]
async fn upload_limits_and_expiry() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let ctx = context(tmp.path());
    let mut dl = Downloader::default();
    let start = json!({"name":"test.zip","size":100,"offset":0,"data":"UEsDBA==","done":false});
    for patch in [
        json!({"name":"../evil.zip"}),
        json!({"name":"no.exe"}),
        json!({"size":52428801}),
        json!({"data":"YWJj"}),
        json!({"offset":1}),
        json!({"done":true}),
    ] {
        let mut req = start.clone();
        req.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert_eq!(
            dl.run("upload_source", req, &ctx).await.unwrap_err().code,
            ErrorCode::BadParams
        );
    }
    for _ in 0..3 {
        dl.run("upload_source", start.clone(), &ctx).await.unwrap();
    }
    assert!(dl.run("upload_source", start.clone(), &ctx).await.is_err());
    let root = ctx.data_dir().join("staging");
    fs::write(root.join("old.zip"), []).unwrap();
    for e in fs::read_dir(&root).unwrap() {
        fs::File::options()
            .write(true)
            .open(e.unwrap().path())
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
    }
    dl.run("upload_source", start, &ctx).await.unwrap();
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}
#[tokio::test]
async fn cached_import_is_immediate_and_never_rereads_provider() {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("downloader".parse().unwrap(), dir.path().into());
    core.replies.lock().unwrap().insert(
        "playlists.import_source".into(),
        Outcome::Ok(json!({"id":"playlist-77"})),
    );
    let mut dl = Downloader::default();
    let url = "https://audio.invalid/list";
    let list = json!({"provider":"Fixture","title":"Mix","tracks":(0..77).map(|i| json!({"title":format!("Track {i}"),"item":format!("https://audio.invalid/{i}")})).collect::<Vec<_>>()});
    dl.imports.remember("Fixture", url, &list);
    let job = dl
        .imports
        .begin(
            &ctx,
            "Fixture",
            url,
            async { panic!("resolved twice") },
            &mut dl.cleanup,
        )
        .unwrap();
    assert_eq!(job["name"], "Mix");
    assert!(core.calls.lock().unwrap().is_empty());
    dl.cleanup.join_next().await.unwrap().unwrap();
    let recent = dl.run("imports", json!({}), &ctx).await.unwrap();
    assert_eq!(recent[0]["playlist"], "playlist-77");
    assert_eq!(recent[0]["done"], 77);
    assert_eq!(
        core.events
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.data["step"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["reading", "matching", "saving", "done"]
    );
}
const EXTRACTOR: &str = r#"import json, sys
from yt_dlp import YoutubeDL
def handle(req):
    if req["verb"] == "fetch":
        with YoutubeDL({"outtmpl": req["out"], "format": "bestaudio"}) as client:
            client.download([req["url"]])
        return {"ok": True}
print(json.dumps(handle(json.load(sys.stdin))))
"#;

#[tokio::test]
async fn python_import_compiles_without_sidecar_and_downloads_locally() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::fs;
    let server = tempfile::tempdir().unwrap();
    let phone = tempfile::tempdir().unwrap();
    let origin = context(server.path());
    let device = context(phone.path());
    let src = server.path().join("incoming");
    fs::create_dir(&src).unwrap();
    let mut manifest = json!({"name":"Tones","description":"private","hosts":["audio.invalid"],
        "path_prefixes":["/songs/"],"run":["python","test.py"],"amp_runtime":"python"});
    fs::write(src.join("provider.json"), manifest.to_string()).unwrap();
    let script = include_str!("../../../../tools/fixtures/mobile-provider/test.py");
    fs::write(src.join("test.py"), script).unwrap();
    let mut host = Downloader::default();
    let request = json!({"path":src});
    let review = host
        .run("inspect_source", request.clone(), &origin)
        .await
        .unwrap();
    assert_eq!(review["mobile"], "Direct HTTPS audio links");
    assert!(!server.path().join("fixture-pings").exists());
    host.run("add_source", request.clone(), &origin)
        .await
        .unwrap();
    let rules = host
        .run("export_sources", json!({}), &origin)
        .await
        .unwrap();
    assert_eq!(
        rules,
        json!({"source_schema":1,"sources":[{"name":"Tones","hosts":["audio.invalid"],
        "path_prefixes":["/songs/"],"amp_runtime":"direct"}]})
    );
    let mut mobile = Downloader::default();
    mobile.start(device.clone()).await.unwrap();
    mobile
        .run("sync_sources", rules.clone(), &device)
        .await
        .unwrap();
    mobile.run("sync_sources", rules, &device).await.unwrap();
    let url = "https://audio.invalid/songs/tone.wav";
    let job = mobile
        .run(
            "download",
            json!({"provider":"Tones","item":url,"destination":"downloads"}),
            &device,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let row = mobile.jobs().remove(0);
            assert_ne!(row.phase, "Failed");
            if row.phase == "Finished" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let chunk = mobile
        .run(
            "read_completed",
            json!({"job":job["job"],"index":0,"offset":0}),
            &device,
        )
        .await
        .unwrap();
    assert_eq!(
        STANDARD.decode(chunk["data"].as_str().unwrap()).unwrap(),
        provider::direct::tone()
    );
    manifest["path_prefixes"] = json!(["/changed/"]);
    fs::write(src.join("provider.json"), manifest.to_string()).unwrap();
    host.run("inspect_source", request, &origin).await.unwrap();
    host.run(
        "add_source",
        json!({"path":src,"conflict":"replace"}),
        &origin,
    )
    .await
    .unwrap();
    let changed = host
        .run("export_sources", json!({}), &origin)
        .await
        .unwrap();
    mobile.run("sync_sources", changed, &device).await.unwrap();
    assert!(
        mobile
            .run("detect", json!({"url":url}), &device)
            .await
            .unwrap()["provider"]
            .is_null()
    );
    host.run("remove_source", json!({"name":"Tones"}), &origin)
        .await
        .unwrap();
    let revoked = host
        .run("export_sources", json!({}), &origin)
        .await
        .unwrap();
    mobile.run("sync_sources", revoked, &device).await.unwrap();
    assert_eq!(
        mobile.run("providers", json!({}), &device).await.unwrap(),
        json!([])
    );
}

#[tokio::test]
async fn unsupported_python_never_runs_or_leaks_during_conversion() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let dir = ctx.data_dir().join("providers/source");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("provider.json"),
        json!({"name":"Tones","hosts":["audio.invalid"],
        "run":["python","test.py"],"amp_runtime":"python"})
        .to_string(),
    )
    .unwrap();
    let mut dl = Downloader::default();
    for script in [
        "# import yt_dlp".to_owned(),
        "import yt_dlp".to_owned(),
        EXTRACTOR.replace("outtmpl", "cookiefile"),
        EXTRACTOR.replace("bestaudio", "bestvideo"),
        EXTRACTOR.replace("    if req", "    if not allowed(req): return {}\n    if req"),
        EXTRACTOR.replace("    if req", "    req['url'] = rewrite(req)\n    if req"),
        EXTRACTOR.replace("        with", "        if not allowed(req): return {}\n        with"),
        EXTRACTOR.replace("return {\"ok\": True}", "convert()"),
        EXTRACTOR.replace("req[\"url\"]", "'https://other.invalid/track'"),
        format!("import subprocess\n{EXTRACTOR}"),
        format!("exec('untrusted')\n{EXTRACTOR}"),
        "from urllib.request import urlretrieve\nif req['verb']=='fetch': urlretrieve(req['url'], '/tmp/test')".to_owned(),
    ] {
        std::fs::write(dir.join("test.py"), script).unwrap();
        assert_eq!(dl.run("export_sources", json!({}), &ctx).await.unwrap()["sources"],json!([]));
        let rows = dl.run("providers",json!({"details":true}),&ctx).await.unwrap();
        assert!(rows[0]["mobile"].as_str().unwrap().starts_with("Host only."));
    }
}

#[tokio::test]
async fn invalid_or_program_only_sources_do_not_hide_mobile_routes() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    for (name, hosts) in [
        ("video", json!(["video.example", "*.video.example"])),
        ("unsafe", json!(["unsafe.example"])),
        ("wildcard", json!(["*"])),
    ] {
        let dir = ctx.data_dir().join("providers").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let package =
            json!({"name":name,"hosts":hosts,"run":["python","./main.py"],"amp_runtime":"python"});
        std::fs::write(dir.join("provider.json"), package.to_string()).unwrap();
        std::fs::write(dir.join("main.py"), EXTRACTOR).unwrap();
        if name == "unsafe" {
            std::fs::write(dir.join("mobile.json"), package.to_string()).unwrap();
        }
    }
    let catalog = Downloader::default()
        .run("export_sources", json!({}), &ctx)
        .await
        .unwrap();
    assert_eq!(
        catalog["sources"],
        json!([{"name":"video","hosts":["m.video.example","music.video.example","video.example","www.video.example"],"path_prefixes":[],"amp_runtime":"extractor"}])
    );
}

#[tokio::test]
async fn portable_provider_catalog_mirrors_only_explicit_rules_and_survives_restart() {
    let server = tempfile::tempdir().unwrap();
    let client = tempfile::tempdir().unwrap();
    let origin = context(server.path());
    let ctx = context(client.path());
    let local = origin.data_dir().join("providers/fixture");
    std::fs::create_dir_all(&local).unwrap();
    let package = json!({"name":"fixture","hosts":["media.example"],"run":["python","fixture.py"],"amp_runtime":"python"});
    std::fs::write(local.join("provider.json"), package.to_string()).unwrap();
    let mut dl = Downloader::default();
    assert_eq!(
        dl.run("export_sources", json!({}), &origin).await.unwrap(),
        json!({"source_schema":1,"sources":[]})
    );
    let rules = json!({"name":"fixture","hosts":["media.example"],"path_prefixes":["/audio/"],"amp_runtime":"direct"});
    std::fs::write(local.join("fixture.py"), EXTRACTOR).unwrap();
    let legacy = dl.run("export_sources", json!({}), &origin).await.unwrap();
    assert_eq!(legacy["sources"][0]["amp_runtime"], "extractor");
    assert!(!legacy.to_string().contains("fixture.py"));
    std::fs::write(local.join("mobile.json"), rules.to_string()).unwrap();
    let export = dl.run("export_sources", json!({}), &origin).await.unwrap();
    assert_eq!(export, json!({"source_schema":1,"sources":[rules]}));
    let req = |origin| Request {
        id: 1,
        engine: "downloader".parse().unwrap(),
        method: "sync_sources".into(),
        origin,
        params: export.clone(),
    };
    assert!(matches!(
        dl.handle(req(Origin::LocalUi), &ctx).await,
        Outcome::Error(ApiError {
            code: ErrorCode::Denied,
            ..
        })
    ));
    assert!(matches!(
        dl.handle(
            req(Origin::Engine {
                engine: "server".parse().unwrap()
            }),
            &ctx
        )
        .await,
        Outcome::Ok(_)
    ));
    let mut dl = Downloader::default();
    let link = json!({"url":"https://media.example/audio/song.mp3"});
    assert_eq!(
        dl.run("detect", link.clone(), &ctx).await.unwrap()["provider"],
        "fixture"
    );
    assert_eq!(
        dl.run("providers", json!({"details":true}), &ctx)
            .await
            .unwrap()[0]["synced"],
        true
    );
    assert_eq!(
        dl.run("export_sources", json!({}), &ctx).await.unwrap(),
        json!({"source_schema":1,"sources":[]})
    );
    assert!(
        dl.run("sync_sources", json!({"sources":[package]}), &ctx)
            .await
            .is_err()
    );
    assert!(
        dl.run(
            "sync_sources",
            json!({"source_schema":2,"sources":[]}),
            &ctx
        )
        .await
        .is_err()
    );
    assert!(
        dl.run("sync_sources", json!({"sources":[rules,rules]}), &ctx)
            .await
            .is_err()
    );
    assert_eq!(
        dl.run("detect", link.clone(), &ctx).await.unwrap()["provider"],
        "fixture"
    );
    let mut update = rules.clone();
    update["hosts"] = json!(["new.example"]);
    dl.run("sync_sources", json!({"sources":[update]}), &ctx)
        .await
        .unwrap();
    assert!(dl.run("detect", link, &ctx).await.unwrap()["provider"].is_null());
    assert_eq!(
        dl.run(
            "detect",
            json!({"url":"https://new.example/audio/song.mp3"}),
            &ctx
        )
        .await
        .unwrap()["provider"],
        "fixture"
    );
    dl.run("sync_sources", json!({"sources":[]}), &ctx)
        .await
        .unwrap();
    assert_eq!(
        dl.run("providers", json!({}), &ctx).await.unwrap(),
        json!([])
    );
}

#[test]
fn portable_extractor_matches_only_approved_pages() {
    let mut row = json!({"name":"music","hosts":["media.example"],"path_prefixes":["/play"],"amp_runtime":"extractor"});
    let manifest = source::validate_mobile(&json!([row])).unwrap().remove(0);
    assert!(manifest.run.is_empty());
    let p = provider::Provider {
        dir: PathBuf::new(),
        manifest,
    };
    assert_eq!(p.streams(), [AudioStream::Auto, AudioStream::Opus]);
    for (url, accepted) in [
        ("https://media.example/play?id=42", true),
        ("https://media.example/admin", false),
        ("http://media.example/play", false),
        ("https://media.example.other/play", false),
        ("https://user@media.example/play", false),
    ] {
        assert_eq!(p.accepts(&url::Url::parse(url).unwrap()), accepted);
    }
    row["run"] = json!(["python", "fixture.py"]);
    assert!(source::validate_mobile(&json!([row])).is_err());
}
