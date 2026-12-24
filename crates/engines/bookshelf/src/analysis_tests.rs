use super::*;
use std::io::Read;
use std::sync::Arc;

fn spoken(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let mut wav=b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\0\0".to_vec();
    for i in 0..40000 {
        let sample = if (8000..32000).contains(&i) {
            0i16
        } else {
            ((i as f32 * 0.2).sin() * 8000.) as i16
        };
        wav.extend(sample.to_le_bytes());
    }
    wav[4..8].copy_from_slice(&80036u32.to_le_bytes());
    wav[40..44].copy_from_slice(&80000u32.to_le_bytes());
    std::fs::write(dir.join("audio.wav"), wav).unwrap();
}
#[tokio::test]
async fn scan_detects_volumes_chapters_and_exports_notes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("Training").join("World Teacher Volume 2");
    spoken(&dir);
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
    let mut engine = Bookshelf::default();
    engine.start(ctx.clone()).await.unwrap();
    assert_eq!(
        engine.call("settings", json!({}), &ctx).unwrap()["auto_transcribe"],
        false
    );
    engine
        .call("add_folder", json!({"path":dir}), &ctx)
        .unwrap();
    engine.scan.take().unwrap().await.unwrap();
    let row = engine.call("list", json!({}), &ctx).unwrap()[0].clone();
    let id = &row["id"];
    assert_eq!(row["series"], "World Teacher");
    assert_eq!(row["series_index"].as_f64(), Some(2.));
    assert_eq!(row["kind"], "training");
    let done = fake
        .events
        .lock()
        .unwrap()
        .iter()
        .find(|e| e.topic == "bookshelf.scan" && e.data["state"] == "done")
        .unwrap()
        .data
        .clone();
    assert_eq!(done["folders_done"], 1);
    assert_eq!(done["folders_total"], 1);
    engine
        .call("find_chapters", json!({"id":id}), &ctx)
        .unwrap();
    engine.chapters.join_next().await.unwrap().unwrap();
    let book = engine.call("get", json!({"id":id}), &ctx).unwrap();
    assert_eq!(book["chapters"].as_array().unwrap().len(), 2);
    assert_eq!(book["chapters"][1]["source"], "silence");
    engine
        .call(
            "set_transcript",
            json!({"id":id,"segments":[{"start":0.,"end":1.,"text":"Sound & text"}]}),
            &ctx,
        )
        .unwrap();
    engine
        .call(
            "bookmark",
            json!({"id":id,"at":0.5,"note":"Reviewed"}),
            &ctx,
        )
        .unwrap();
    for format in ["txt", "md", "docx", "srt"] {
        let out = engine
            .call(
                "export",
                json!({"id":id,"format":format,"include":{"chapters":false}}),
                &ctx,
            )
            .unwrap();
        let path = Path::new(out["path"].as_str().unwrap());
        assert!(path.starts_with(ctx.data_dir()));
        let text = if format == "docx" {
            let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
            let mut xml = String::new();
            zip.by_name("word/document.xml")
                .unwrap()
                .read_to_string(&mut xml)
                .unwrap();
            assert!(xml.contains("Sound &amp; text"));
            xml
        } else {
            std::fs::read_to_string(path).unwrap()
        };
        if format == "srt" {
            assert_eq!(text, "1\n00:00:00,000 --> 00:00:01,000\nSound & text\n\n");
        } else {
            assert!(text.contains("Reviewed"));
            assert!(!text.contains("Chapter 1"))
        }
    }
    engine
        .call(
            "set",
            json!({"id":id,"series":"Custom","series_index":7,"kind":"speech"}),
            &ctx,
        )
        .unwrap();
    engine
        .call("set_auto_transcribe", json!({"on":true}), &ctx)
        .unwrap();
    engine
        .call("add_folder", json!({"path":dir}), &ctx)
        .unwrap();
    engine.scan.take().unwrap().await.unwrap();
    let after = engine.call("get", json!({"id":id}), &ctx).unwrap();
    assert_eq!(after["book"]["series"], "Custom");
    assert_eq!(after["book"]["kind"], "speech");
    assert_eq!(after["book"]["series_index"], 7);
    assert_eq!(engine.call("jobs", json!({}), &ctx).unwrap(), json!([]));
    engine.stop().await;
}
#[tokio::test]
async fn opt_in_queues_only_new_unlocked_books() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Talks");
    spoken(&root.join("Book 1"));
    spoken(&root.join("Book 2"));
    std::fs::write(root.join("locked.aax"), []).unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("bookshelf".parse().unwrap(), tmp.path().join("profile"));
    let mut engine = Bookshelf::default();
    engine.start(ctx.clone()).await.unwrap();
    engine.worker = None; // Inspect the queue without launching any model.
    engine
        .call("set_auto_transcribe", json!({"on":true}), &ctx)
        .unwrap();
    for _ in 0..2 {
        engine
            .call("add_folder", json!({"path":root}), &ctx)
            .unwrap();
        engine.scan.take().unwrap().await.unwrap();
    }
    let jobs = engine.call("jobs", json!({}), &ctx).unwrap();
    assert_eq!(jobs.as_array().unwrap().len(), 2);
    let rows = engine.call("list", json!({}), &ctx).unwrap();
    for book in rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["locked"] == false)
    {
        assert_eq!(book["kind"], "speech");
        assert_eq!(book["series"], "Talks");
        assert_eq!(book["transcript"], "queued");
    }
    engine.stop().await;
}
