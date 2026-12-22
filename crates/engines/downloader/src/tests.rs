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
    let job = dl
        .run("download", json!({"provider":"fixture","item":url}), &ctx)
        .await
        .unwrap();
    assert_eq!(
        dl.run("queue", json!({}), &ctx).await.unwrap()[0]["job"],
        job["job"]
    );
    dl.run("cancel", job.clone(), &ctx).await.unwrap();
    let events = fake.events.lock().unwrap();
    assert_eq!(events.len(), 2);
    for (event, phase) in events.iter().zip(["Queued", "Canceled"]) {
        assert_eq!(event.topic, "downloader.queue");
        assert_eq!(event.data, json!({"job":job["job"],"phase":phase}));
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
                assert!(
                    jobs[0]
                        .title
                        .starts_with("fixture — https://audio.invalid/")
                );
                assert_eq!(jobs[0].detail, "Ready in the output folder");
                assert_eq!(jobs[0].files, 1);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(ctx.data_dir().join("downloads/audio_Fixture_01.wav")).unwrap(),
        b"fixture audio bytes"
    );
}
