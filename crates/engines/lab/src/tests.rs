use super::*;
use std::sync::Arc;
fn context(dir: &std::path::Path) -> Ctx {
    Arc::new(FakeCore::default()).ctx("lab".parse().unwrap(), dir.to_path_buf())
}
#[tokio::test]
async fn tone() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    let samples: Vec<_> = (0..4800)
        .flat_map(|i| [(f32::sin(i as f32 * 0.05) * 15000.) as i16; 2])
        .collect();
    let id = lab.run("record_start", json!({}), &ctx).await.unwrap();
    lab.run("push_pcm", json!({"samples":samples}), &ctx)
        .await
        .unwrap();
    assert_eq!(lab.run("record_stop", json!({}), &ctx).await.unwrap(), id);
    let list = lab.run("recordings", json!({}), &ctx).await.unwrap();
    assert_eq!(list[0], id["recording"]);
    let data = hound::WavReader::open(
        dir.path()
            .join(format!("{}.wav", list[0].as_str().unwrap())),
    )
    .unwrap()
    .into_samples::<i16>()
    .collect::<Result<Vec<_>, _>>()
    .unwrap();
    assert_eq!(samples, data);
    assert_eq!(lab.run("timeline", id, &ctx).await.unwrap()["frames"], 4800);
    assert!(
        lab.run("timeline", json!({"recording":"../private"}), &ctx)
            .await
            .is_err()
    )
}
async fn sample(lab: &mut Lab, ctx: &Ctx) -> Value {
    lab.run("record_start", json!({}), ctx).await.unwrap();
    lab.run(
        "push_pcm",
        json!({"samples":[1000,1000,2000,2000,3000,3000,4000,4000,5000,5000]}),
        ctx,
    )
    .await
    .unwrap();
    lab.run("record_stop", json!({}), ctx).await.unwrap()["recording"].clone()
}
#[tokio::test]
async fn edit_mix_and_split_without_modifying_original() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    let rec = sample(&mut lab, &ctx).await;
    let mut p = lab.run("project_create", json!({}), &ctx).await.unwrap();
    p["clips"] = json!([
        {"recording":rec,"track":0,"start":1,"offset":1,"frames":4,"gain":1.,"fade_in":2,"fade_out":2},
        {"recording":rec,"track":1,"start":2,"offset":0,"frames":2,"gain":0.5,"fade_in":0,"fade_out":0}
    ]);
    lab.run("project_save", p.clone(), &ctx).await.unwrap();
    let split = lab
        .run(
            "project_split",
            json!({"project":p["project"],"index":0,"frame":3}),
            &ctx,
        )
        .await
        .unwrap();
    assert_eq!(split["clips"][1]["offset"], 3);
    let mut lab = Lab::default();
    assert_eq!(
        lab.run("project_get", p.clone(), &ctx).await.unwrap(),
        split
    );
    let out = lab.run("project_render", p.clone(), &ctx).await.unwrap();
    let data = lab.run("read_audio", out, &ctx).await.unwrap();
    assert_eq!(
        data["samples"],
        json!([0, 0, 0, 0, 3500, 3500, 5000, 5000, 0, 0])
    );
    let region = |start, end| json!({"project":p["project"], "start_frame":start, "end_frame":end});
    for (start, end) in [(0u32, 6u32), (2, 2), (4, 1), (0, u32::MAX)] {
        assert!(
            lab.run("project_render", region(start, end), &ctx)
                .await
                .is_err()
        );
    }
    let clip = lab.run("project_render", region(2, 4), &ctx).await.unwrap();
    let read = lab.run("read_audio", clip, &ctx).await.unwrap();
    assert_eq!(read["total"], 2);
    p["clips"][0]["frames"] = json!(1000);
    assert!(lab.run("project_save", p.clone(), &ctx).await.is_err());
    assert_eq!(lab.run("project_get", p, &ctx).await.unwrap(), split);
    assert_eq!(
        lab.run("read_audio", json!({"recording":rec,"offset":4}), &ctx)
            .await
            .unwrap()["samples"],
        json!([5000, 5000])
    );
}
#[cfg(windows)]
#[tokio::test]
async fn trial_replacement_survives_a_brief_windows_read_lock() {
    use std::{io::Write, os::windows::fs::OpenOptionsExt};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trial.json");
    fs::write(&path, b"old").unwrap();
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let mut tmp = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    tmp.write_all(b"new").unwrap();
    let replace = persist_trial(tmp.into_temp_path(), &path);
    let unlock = async {
        assert_eq!(fs::read(&path).unwrap(), b"old");
        drop(reader);
    };
    let (saved, ()) = tokio::join!(biased; replace, unlock);
    saved.unwrap();
    assert_eq!(fs::read(path).unwrap(), b"new");
}

#[tokio::test]
async fn blind() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    let rec = sample(&mut lab, &ctx).await;
    assert!(
        lab.run(
            "ab_test_create",
            json!({"transitions":["1"],"settings_a":{},"settings_b":{}}),
            &ctx
        )
        .await
        .is_err()
    );
    let mut p = lab
        .run(
            "ab_test_create",
            json!({"transitions":[rec,rec],"settings_a":{},"settings_b":{"filter":0.3}}),
            &ctx,
        )
        .await
        .unwrap();
    p["choice"] = json!("a");
    for _ in 0..2 {
        let v = lab.run("ab_test_results", p.clone(), &ctx).await.unwrap();
        assert!(v.get("votes").is_none() && v.get("settings_b").is_none());
        assert!(lab.run("ab_test_vote", p.clone(), &ctx).await.is_err());
        let a = lab.run("ab_test_audio", p.clone(), &ctx).await.unwrap();
        assert!(lab.run("ab_test_vote", p.clone(), &ctx).await.is_err());
        let b = lab
            .run(
                "ab_test_audio",
                json!({"test":p["test"],"choice":"b"}),
                &ctx,
            )
            .await
            .unwrap();
        assert_ne!(a["samples"], b["samples"]);
        assert!(a.get("settings").is_none());
        p["choice"] = json!(if a["samples"][0] == 1000 { "a" } else { "b" });
        lab.run("ab_test_vote", p.clone(), &ctx).await.unwrap();
        p["choice"] = json!("a");
    }
    let mut lab = Lab::default();
    assert_eq!(
        lab.run("ab_test_results", p.clone(), &ctx).await.unwrap()["votes"],
        json!(["a", "a"])
    );
    assert!(lab.run("ab_test_vote", p, &ctx).await.is_err())
}

#[tokio::test]
async fn stereo_crossfade_straddles_render_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    lab.run("record_start", json!({}), &ctx).await.unwrap();
    let samples = [[12000, -4000].repeat(5), [-4000, 12000].repeat(5)].concat();
    lab.run("push_pcm", json!({"samples": samples}), &ctx)
        .await
        .unwrap();
    let rec = lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let mut project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    project["clips"] = json!([
        {"recording":rec["recording"],"track":0,"start":4094,"offset":0,"frames":5,"gain":1,"fade_in":0,"fade_out":5},
        {"recording":rec["recording"],"track":1,"start":4094,"offset":5,"frames":5,"gain":1,"fade_in":5,"fade_out":0}
    ]);
    lab.run("project_save", project.clone(), &ctx)
        .await
        .unwrap();
    let before = lab.run("recordings", json!({}), &ctx).await.unwrap();
    let preview = lab
        .run(
            "project_read",
            json!({"project":project["project"],"offset":4093}),
            &ctx,
        )
        .await
        .unwrap();
    assert_eq!(
        before,
        lab.run("recordings", json!({}), &ctx).await.unwrap()
    );
    let mut out = lab.run("project_render", project, &ctx).await.unwrap();
    out["offset"] = json!(4093);
    let audio = lab.run("read_audio", out, &ctx).await.unwrap();
    assert_eq!(preview, audio);
    // Frame 4096 starts the second block at exactly half gain on both tracks.
    assert_eq!(
        audio["samples"],
        json!([
            0, 0, 12000, -4000, 8000, 0, 4000, 4000, 0, 8000, -4000, 12000
        ])
    );
}

#[tokio::test]
async fn projects_are_discoverable_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    let recording = sample(&mut lab, &ctx).await;
    let project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    fs::write(dir.path().join("unrelated.project"), b"{}").unwrap();
    fs::create_dir(dir.path().join(format!("{}.project", id()))).unwrap();
    let mut restarted = Lab::default();
    let ids = restarted.run("projects", json!({}), &ctx).await.unwrap();
    assert_eq!(ids, json!([project["project"]]));
    assert_eq!(
        restarted.run("recordings", json!({}), &ctx).await.unwrap(),
        json!([recording])
    );
    assert_eq!(
        restarted
            .run("project_get", json!({"project":ids[0]}), &ctx)
            .await
            .unwrap(),
        project
    );
}

#[tokio::test]
async fn project_render_applies_master_fx_across_blocks_without_changing_the_edit() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    lab.run("record_start", json!({}), &ctx).await.unwrap();
    let samples = [10000, 0].repeat(4200);
    lab.run("push_pcm", json!({"samples":samples}), &ctx)
        .await
        .unwrap();
    let rec = lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let mut project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    project["clips"] = json!([{"recording":rec["recording"],"track":0,"start":0,"offset":0,"frames":4200,"gain":1.0,"fade_in":0,"fade_out":0}]);
    lab.run("project_save", project.clone(), &ctx)
        .await
        .unwrap();
    let mut params = json!({"project":project["project"],"fx":{"filter":-1.0,"eq_db":[-6,0,0]}});
    let out = lab
        .run("project_render", params.clone(), &ctx)
        .await
        .unwrap();
    let data = lab.run("read_audio", out, &ctx).await.unwrap();
    let audio = data["samples"].as_array().unwrap();
    assert_eq!(audio.len(), 8400);
    let preview = lab
        .run(
            "project_read",
            json!({"project":project["project"],"offset":4096,"fx":params["fx"]}),
            &ctx,
        )
        .await
        .unwrap();
    assert_eq!(preview["samples"].as_array().unwrap(), &audio[8192..]);
    assert!(
        lab.run(
            "project_read",
            json!({"project":project["project"],"offset":4200}),
            &ctx
        )
        .await
        .is_err()
    );
    assert!(audio[0].as_i64().unwrap() < 200);
    for frame in [4095, 4096, 4199] {
        assert!((5009..=5015).contains(&audio[frame * 2].as_i64().unwrap()));
        assert_eq!(audio[frame * 2 + 1], 0);
    }
    assert_eq!(
        lab.run("project_get", project.clone(), &ctx).await.unwrap(),
        project
    );
    for invalid in [json!({"filter":2}), json!({"stems":[1,0,0]})] {
        params["fx"] = invalid;
        assert!(
            lab.run("project_render", params.clone(), &ctx)
                .await
                .is_err()
        );
    }
    assert_eq!(
        lab.run("recordings", json!({}), &ctx)
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn echo_preserves_stereo_and_renders_the_last_repeat() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    lab.run("record_start", json!({}), &ctx).await.unwrap();
    lab.run("push_pcm", json!({"samples":[16000,-8000]}), &ctx)
        .await
        .unwrap();
    let rec = lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let mut project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    project["clips"] = json!([{"recording":rec["recording"],"track":0,"start":0,"offset":0,"frames":1,"gain":1,"fade_in":0,"fade_out":0}]);
    lab.run("project_save", project.clone(), &ctx)
        .await
        .unwrap();
    let params =
        json!({"project":project["project"],"echo":{"delay_ms":100,"decay":0.5,"repeats":2}});
    let rendered = lab
        .run("project_render", params.clone(), &ctx)
        .await
        .unwrap();
    let data = lab.run("read_audio", rendered, &ctx).await.unwrap();
    let samples = data["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 9601 * 2);
    for (i, pair) in samples.as_chunks::<2>().0.iter().enumerate() {
        let expected = match i {
            0 => [16000, -8000],
            4800 => [8000, -4000],
            9600 => [4000, -2000],
            _ => [0, 0],
        };
        assert_eq!(pair, &expected, "frame {i}");
    }
    for (key, value) in [
        ("delay_ms", json!(0)),
        ("delay_ms", json!(2001)),
        ("decay", json!(1.1)),
        ("repeats", json!(9)),
    ] {
        let mut invalid = params.clone();
        invalid["echo"][key] = value;
        assert!(lab.run("project_render", invalid, &ctx).await.is_err());
    }
}

#[tokio::test]
async fn lofi_holds_quantized_stereo_frames_across_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    lab.run("record_start", json!({}), &ctx).await.unwrap();
    lab.run(
        "push_pcm",
        json!({"samples":[1000,-500,2000,0,3000,0,32767,-32768]}),
        &ctx,
    )
    .await
    .unwrap();
    let rec = lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let mut project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    project["clips"] = json!([{"recording":rec["recording"],"track":0,"start":4095,"offset":0,"frames":4,"gain":1,"fade_in":0,"fade_out":0}]);
    lab.run("project_save", project.clone(), &ctx)
        .await
        .unwrap();
    let params = json!({"project":project["project"],"lofi":{"bits":8,"hold_frames":3},"echo":{"delay_ms":1,"decay":0.5,"repeats":1}});
    let mut out = lab
        .run("project_render", params.clone(), &ctx)
        .await
        .unwrap();
    out["offset"] = json!(4095);
    let data = lab.run("read_audio", out, &ctx).await.unwrap();
    let audio = data["samples"].as_array().unwrap();
    assert_eq!(
        &audio[..8],
        &[1024, -512, 1024, -512, 1024, -512, 32512, -32768]
    );
    assert!(audio[8..96].iter().all(|x| x == 0));
    assert_eq!(
        &audio[96..],
        &[512, -256, 512, -256, 512, -256, 16256, -16384]
    );
    for (key, value) in [
        ("bits", 1),
        ("bits", 17),
        ("hold_frames", 0),
        ("hold_frames", 49),
    ] {
        let mut invalid = params.clone();
        invalid["lofi"][key] = json!(value);
        assert!(lab.run("project_render", invalid, &ctx).await.is_err());
    }
}

#[tokio::test]
async fn robot_modulation_shares_phase_across_channels_and_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    lab.run("record_start", json!({}), &ctx).await.unwrap();
    let samples = [12000, -6000].repeat(49);
    lab.run("push_pcm", json!({"samples":samples}), &ctx)
        .await
        .unwrap();
    let rec = lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let mut project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    project["clips"] = json!([{"recording":rec["recording"],"track":0,"start":4080,"offset":0,"frames":49,"gain":1,"fade_in":0,"fade_out":0}]);
    lab.run("project_save", project.clone(), &ctx)
        .await
        .unwrap();
    let params = json!({"project":project["project"],"robot":{"hz":1000,"mix":1.0}});
    let mut out = lab
        .run("project_render", params.clone(), &ctx)
        .await
        .unwrap();
    out["offset"] = json!(4080);
    let data = lab.run("read_audio", out, &ctx).await.unwrap();
    let audio = data["samples"].as_array().unwrap();
    for (i, scale) in [(0, 1), (12, 0), (24, -1), (36, 0), (48, 1)] {
        assert_eq!(audio[i * 2], 12000 * scale);
        assert_eq!(audio[i * 2 + 1], -6000 * scale);
    }
    for (key, value) in [("hz", 0), ("hz", 2001), ("mix", 2)] {
        let mut invalid = params.clone();
        invalid["robot"][key] = json!(value);
        assert!(lab.run("project_render", invalid, &ctx).await.is_err());
    }
}

#[tokio::test]
async fn reverb_has_a_decaying_stereo_tail_and_a_true_bypass() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    lab.run("record_start", json!({}), &ctx).await.unwrap();
    lab.run("push_pcm", json!({"samples":[24000,0]}), &ctx)
        .await
        .unwrap();
    let rec = lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let mut project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    project["clips"] = json!([{"recording":rec["recording"],"track":0,"start":0,"offset":0,"frames":1,"gain":1,"fade_in":0,"fade_out":0}]);
    lab.run("project_save", project.clone(), &ctx)
        .await
        .unwrap();
    let mut p = json!({"project":project["project"],"reverb":{"decay_ms":500,"mix":0.5}});
    let rec = lab.run("project_render", p.clone(), &ctx).await.unwrap();
    let data = lab.run("read_audio", rec, &ctx).await.unwrap();
    let samples = data["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 48002);
    assert_eq!(&samples[..2], &[12000, 0]);
    let energy = |slice: &[Value], ch| {
        slice
            .iter()
            .skip(ch)
            .step_by(2)
            .map(|s| s.as_i64().unwrap().pow(2))
            .sum::<i64>()
    };
    for ch in 0..2 {
        let early = energy(&samples[2..16002], ch);
        let late = energy(&samples[32002..], ch);
        assert!(late > 0 && early > late * 100);
    }
    p["reverb"]["mix"] = json!(0);
    let rec = lab.run("project_render", p.clone(), &ctx).await.unwrap();
    assert_eq!(
        lab.run("read_audio", rec, &ctx).await.unwrap()["samples"],
        json!([24000, 0])
    );
    for (key, value) in [("decay_ms", 99), ("decay_ms", 5001), ("mix", 2)] {
        let mut invalid = p.clone();
        invalid["reverb"][key] = json!(value);
        assert!(lab.run("project_render", invalid, &ctx).await.is_err());
    }
}

#[tokio::test]
async fn wav_export_reassembles_an_exact_recording_without_paths() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    lab.run("record_start", json!({}), &ctx).await.unwrap();
    let samples = [1234i16, -5678].repeat(17000);
    lab.run("push_pcm", json!({"samples":samples}), &ctx)
        .await
        .unwrap();
    let rec = lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let first = lab.run("export_wav", rec.clone(), &ctx).await.unwrap();
    assert_eq!(first["byte_offset"], 0);
    let mut bytes: Vec<u8> = serde_json::from_value(first["bytes"].clone()).unwrap();
    assert_eq!(bytes.len(), 65536);
    let mut next = rec.clone();
    next["byte_offset"] = json!(bytes.len());
    let last = lab.run("export_wav", next.clone(), &ctx).await.unwrap();
    assert_eq!(last["byte_offset"], 65536);
    bytes.extend(serde_json::from_value::<Vec<u8>>(last["bytes"].clone()).unwrap());
    assert_eq!(json!(bytes.len()), first["total_bytes"]);
    assert_eq!(
        bytes,
        fs::read(
            dir.path()
                .join(format!("{}.wav", rec["recording"].as_str().unwrap()))
        )
        .unwrap()
    );
    let decoded = hound::WavReader::new(bytes.as_slice())
        .unwrap()
        .into_samples::<i16>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(decoded, samples);
    next["byte_offset"] = json!(bytes.len());
    assert!(lab.run("export_wav", next, &ctx).await.is_err());
    assert!(
        lab.run("export_wav", json!({"recording":"../outside"}), &ctx)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn project_render_tunes_a_single_voice_to_the_selected_key() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    lab.run("record_start", json!({}), &ctx).await.unwrap();
    let samples: Vec<_> = (0..28800)
        .flat_map(|i| {
            let x = (12000. * (std::f32::consts::TAU * 460. * i as f32 / 48000.).sin()) as i16;
            [x, x]
        })
        .collect();
    lab.run("push_pcm", json!({"samples":samples}), &ctx)
        .await
        .unwrap();
    let rec = lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let mut project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    project["clips"] = json!([{"recording":rec["recording"],"track":0,"start":0,"offset":0,"frames":28800,"gain":1,"fade_in":0,"fade_out":0}]);
    lab.run("project_save", project.clone(), &ctx)
        .await
        .unwrap();
    let mut p = json!({"project":project["project"],"auto_tune":{"strength":1,"key":"8A"}});
    let mut rec = lab.run("project_render", p.clone(), &ctx).await.unwrap();
    rec["offset"] = json!(4800);
    let data = lab.run("read_audio", rec, &ctx).await.unwrap();
    let left: Vec<_> = data["samples"]
        .as_array()
        .unwrap()
        .iter()
        .step_by(2)
        .map(|x| x.as_i64().unwrap())
        .collect();
    assert_eq!(left.len(), 24000);
    let cycles = left.windows(2).filter(|p| p[0] <= 0 && p[1] > 0).count();
    assert!((219..=221).contains(&cycles), "{cycles}");
    p["auto_tune"]["key"] = json!("13A");
    assert!(lab.run("project_render", p, &ctx).await.is_err());
}

#[tokio::test]
async fn four_prepared_tracks_create_an_independent_lab_project() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    let mut p = json!({});
    for part in ["vocals", "drums", "bass", "melody"] {
        lab.run("record_start", json!({}), &ctx).await.unwrap();
        lab.run("push_pcm", json!({"samples":[10,20,30,40]}), &ctx)
            .await
            .unwrap();
        p[part] = lab.run("record_stop", json!({}), &ctx).await.unwrap()["recording"].clone();
    }
    let project = lab
        .run("project_from_stems", p.clone(), &ctx)
        .await
        .unwrap();
    for (i, part) in ["vocals", "drums", "bass", "melody"].iter().enumerate() {
        assert_eq!(project["clips"][i]["recording"], p[*part]);
        assert_eq!(project["clips"][i]["track"], i);
    }
    p["bass"] = p["drums"].clone();
    assert!(lab.run("project_from_stems", p, &ctx).await.is_err());
}

#[tokio::test]
async fn project_preview_paginates_across_silence_and_clip_offset() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    let recording = sample(&mut lab, &ctx).await;
    let mut project = lab.run("project_create", json!({}), &ctx).await.unwrap();
    project["clips"] = json!([{"recording":recording,"track":0,"start":47999,"offset":1,"frames":4,"gain":1,"fade_in":0,"fade_out":0}]);
    lab.run("project_save", project.clone(), &ctx)
        .await
        .unwrap();
    let read = |offset| json!({"project":project["project"],"offset":offset});
    let first = lab.run("project_read", read(0), &ctx).await.unwrap();
    assert_eq!(first["samples"].as_array().unwrap().len(), 96000);
    assert_eq!(first["samples"][95999], 2000);
    let last = lab.run("project_read", read(48000), &ctx).await.unwrap();
    assert_eq!(
        last,
        json!({"total":48003,"offset":48000,"samples":[3000,3000,4000,4000,5000,5000]})
    );
}

#[tokio::test]
async fn import_library_song() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("lab".parse().unwrap(), dir.path().to_owned());
    let mut lab = Lab::default();
    let input = json!({"song":"track"});
    let err = lab
        .run("import_song", input.clone(), &ctx)
        .await
        .unwrap_err();
    assert!(matches!(err.code, ErrorCode::NotInstalled));
    assert!(
        lab.run(
            "import_song",
            json!({"song":"track","path":"ignored"}),
            &ctx
        )
        .await
        .is_err()
    );
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    let path = dir.path().join("input.wav");
    let mut wav = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 24000,
            ..editor::spec()
        },
    )
    .unwrap();
    for i in 0..2400 {
        wav.write_sample(((i as f32 * 0.1).sin() * 12000.) as i16)
            .unwrap();
    }
    wav.finalize().unwrap();
    fake.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":path,"title":"Tone","tags":{"artist":"Tester"}})),
    );
    let before = fake.calls.lock().unwrap().len();
    let direct = lab
        .run("import_download", json!({"path":path}), &ctx)
        .await
        .unwrap();
    assert_eq!(fake.calls.lock().unwrap().len(), before);
    assert_eq!(
        lab.run("timeline", direct, &ctx).await.unwrap()["frames"],
        4800
    );
    let rec = lab.run("import_song", input, &ctx).await.unwrap();
    assert_eq!(fake.calls.lock().unwrap()[1].params, json!({"id":"track"}));
    let timeline = lab.run("timeline", rec, &ctx).await.unwrap();
    assert_eq!(timeline["frames"], 4800);
    let info = lab.run("recordings_info", json!({}), &ctx).await.unwrap();
    assert!(
        info.as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "Tone – Tester" && v["frames"] == 4800)
    );
    assert_eq!(info[0]["source"], "song");
    assert_eq!(timeline["rate"], 48000);
}

// Generated 3.4 s mono AAC tone in MP4. Track 0 is black video, followed
// by 48 kHz audio, a caption and timecode data. No user media.
#[tokio::test]
async fn phone_recording_with_extra_tracks_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("lab".parse().unwrap(), dir.path().join("recordings"));
    let path = dir.path().join("Phone recording.m4a");
    fs::write(&path, include_bytes!("voice-fixture.mp4")).unwrap();
    amp_pcm::decode(&path).expect("multi-track audio must decode");
    fake.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":path,"title":"Voice"})),
    );
    let mut lab = Lab::default();
    let rec = lab
        .run("import_song", json!({"song":"voice"}), &ctx)
        .await
        .unwrap();
    assert_eq!(
        lab.run("recordings", json!({}), &ctx).await.unwrap()[0],
        rec["recording"]
    );
    fs::remove_file(path).unwrap();
    drop(lab);
    let mut reopened = Lab::default();
    assert_eq!(
        reopened.run("recordings", json!({}), &ctx).await.unwrap()[0],
        rec["recording"]
    );
    let data = reopened.run("timeline", rec, &ctx).await.unwrap();
    assert_eq!(data["rate"], 48000);
    assert!((160000..=166000).contains(&data["frames"].as_u64().unwrap()));
    assert!(
        data["peaks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_u64().unwrap() > 1000)
    );
}

#[tokio::test]
async fn wav_clip_export_is_sample_exact_and_resumable() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    let rec = lab.run("record_start", json!({}), &ctx).await.unwrap();
    let samples: Vec<i16> = (0i16..18000).flat_map(|s| [s, -s]).collect();
    lab.run("push_pcm", json!({"samples":samples}), &ctx)
        .await
        .unwrap();
    lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let read = |start: Value, count: Value, offset: u32| json!({"recording":rec["recording"],"start_frame":start,"frames":count,"byte_offset":offset});
    let mut bytes = vec![];
    for offset in [0, 65536] {
        let chunk = lab
            .run("export_wav", read(json!(42), json!(17000), offset), &ctx)
            .await
            .unwrap();
        assert_eq!(chunk["start_frame"], 42);
        assert_eq!(chunk["frames"], 17000);
        assert_eq!(chunk["total_bytes"], 68044);
        // Android streams these exact replies through IAmpAddon.call with a 512 KiB cap.
        let envelope = Envelope::Reply(Reply {
            id: 1,
            outcome: Outcome::Ok(chunk.clone()),
        });
        let wire = serde_json::to_vec(&envelope).unwrap();
        assert!(wire.len() <= 512 * 1024);
        let reply: Value = serde_json::from_slice(&wire).unwrap();
        assert_eq!(reply["kind"], "reply");
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["ok"]["byte_offset"], offset);
        assert_eq!(
            reply["ok"]["bytes"].as_array().unwrap().len(),
            (68044 - offset as usize).min(65536)
        );
        bytes.extend(serde_json::from_value::<Vec<u8>>(chunk["bytes"].clone()).unwrap());
    }
    for offset in [5, 41, 45, 68043] {
        let chunk = lab
            .run("export_wav", read(json!(42), json!(17000), offset), &ctx)
            .await
            .unwrap();
        let resumed: Vec<u8> = serde_json::from_value(chunk["bytes"].clone()).unwrap();
        assert_eq!(
            resumed,
            bytes[offset as usize..]
                .iter()
                .copied()
                .take(65536)
                .collect::<Vec<_>>()
        );
    }
    let decoded = hound::WavReader::new(bytes.as_slice())
        .unwrap()
        .into_samples::<i16>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(decoded, &samples[84..34084]);
    for (start, count) in [
        (json!(1), Value::Null),
        (Value::Null, json!(1)),
        (json!(0), json!(0)),
        (json!(1), json!(18000)),
        (json!(1), json!(u32::MAX)),
    ] {
        assert!(
            lab.run("export_wav", read(start, count, 0), &ctx)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn recording_names_survive_restart_render_and_legacy_saves() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path());
    let mut lab = Lab::default();
    let rec = lab.run("record_start", json!({}), &ctx).await.unwrap()["recording"]
        .as_str()
        .unwrap()
        .to_owned();
    lab.run("push_pcm", json!({"samples":[1,-1,2,-2]}), &ctx)
        .await
        .unwrap();
    lab.run("record_stop", json!({}), &ctx).await.unwrap();
    let items = lab.run("recordings_info", json!({}), &ctx).await.unwrap();
    assert!(
        items[0]["name"]
            .as_str()
            .unwrap()
            .starts_with("Microphone ")
    );
    assert_eq!(items[0]["frames"], 2);
    let mut p = lab.run("project_create", json!({}), &ctx).await.unwrap();
    let id = p["project"].clone();
    for invalid in [
        json!({"name":"bad"}),
        json!({"recording":rec,"project":id,"name":"bad"}),
        json!({"recording":rec,"name":"   "}),
        json!({"recording":"../file","name":"bad"}),
    ] {
        assert!(lab.run("rename", invalid, &ctx).await.is_err());
    }
    lab.run("rename", json!({"recording":rec,"name":"Verse"}), &ctx)
        .await
        .unwrap();
    lab.run("rename", json!({"project":id,"name":"Sunset"}), &ctx)
        .await
        .unwrap();
    p["clips"] = json!([{"recording":rec,"track":0,"start":0,"offset":0,"frames":2,"gain":1.0,"fade_in":0,"fade_out":0}]);
    lab.run("project_save", p, &ctx).await.unwrap();
    let mut lab = Lab::default();
    let p = lab
        .run("project_get", json!({"project":id}), &ctx)
        .await
        .unwrap();
    assert_eq!(p["name"], "Sunset");
    lab.run("project_render", p, &ctx).await.unwrap();
    let items = lab.run("recordings_info", json!({}), &ctx).await.unwrap();
    assert!(
        items
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "Sunset mix" && v["source"] == "render")
    );
    assert!(
        items
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "Verse" && v["source"] == "mic")
    );
    let saved = dir.path().join(format!("{rec}.json"));
    fs::write(&saved, b"unrelated").unwrap();
    assert_eq!(
        lab.run("recordings_info", json!({}), &ctx)
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        lab.run("rename", json!({"recording":rec,"name":"bad"}), &ctx)
            .await
            .is_err()
    );
    assert_eq!(fs::read(&saved).unwrap(), b"unrelated");
    fs::remove_file(saved).unwrap();
    lab.run("rename", json!({"recording":rec,"name":"Legacy"}), &ctx)
        .await
        .unwrap();
}
