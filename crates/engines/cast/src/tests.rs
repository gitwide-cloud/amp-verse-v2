use super::*;
use std::sync::Arc;
fn context(dir: &std::path::Path) -> Ctx {
    Arc::new(FakeCore::default()).ctx("cast".parse().unwrap(), dir.to_path_buf())
}
#[tokio::test]
async fn google_primes_before_load_ack_without_consuming_audio() {
    let (tx, mut rx) = broadcast::channel(16);
    let (mut out, mut speaker) = tokio::io::duplex(8192);
    let receive = async {
        let mut frame = [1; 3840];
        speaker.read_exact(&mut frame).await.unwrap();
        assert_eq!(frame, [0; 3840]);
        tx.send((0, Arc::from([7u8; 4]))).unwrap();
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        let (result, ()) = tokio::join!(prime_google(&mut out, &rx), receive);
        result.unwrap();
    })
    .await
    .unwrap();
    assert_eq!(&*rx.recv().await.unwrap().1, &[7; 4]);
}

#[tokio::test]
async fn two_receivers_and_signed_offsets() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = context(tmp.path());
    let mut cast = Cast::default();
    cast.start(ctx.clone()).await.unwrap();
    assert_eq!(
        cast.run("outputs", json!({}), &ctx)
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    cast.run("start", json!({"outputs":["amp","obs"]}), &ctx)
        .await
        .unwrap();
    cast.run("set_delay", json!({"output":"amp","ms":-7}), &ctx)
        .await
        .unwrap();
    cast.run("set_volume", json!({"output":"amp","volume":0.25}), &ctx)
        .await
        .unwrap();
    assert_eq!(
        cast.run("set_volume", json!({"output":"amp","volume":2}), &ctx)
            .await
            .unwrap_err()
            .code,
        ErrorCode::BadParams
    );
    assert_eq!(
        cast.run("set_volume", json!({"output":"absent","volume":0}), &ctx)
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    let mut clients = Vec::new();
    for method in ["amp_feed_url", "obs_feed_url"] {
        let url = cast.run(method, json!({}), &ctx).await.unwrap();
        let u = url::Url::parse(url.as_str().unwrap()).unwrap();
        let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", u.port().unwrap()))
            .await
            .unwrap();
        tcp.write_all(format!("GET {} HTTP/1.1\r\nHost: localhost\r\n\r\n", u.path()).as_bytes())
            .await
            .unwrap();
        let mut buf = vec![];
        while !buf.ends_with(b"\r\n\r\n") {
            buf.push(tcp.read_u8().await.unwrap());
            assert!(buf.len() < 1000)
        }
        let mut wav = [0; 44];
        tcp.read_exact(&mut wav).await.unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        clients.push(tcp);
    }
    for _ in 0..2 {
        cast.run("push_pcm", json!({"samples":[1000,-1000]}), &ctx)
            .await
            .unwrap();
    }
    for (i, mut tcp) in clients.into_iter().enumerate() {
        let mut data = vec![0; i * 7 * 192 + 8];
        tokio::time::timeout(Duration::from_secs(3), tcp.read_exact(&mut data))
            .await
            .unwrap()
            .unwrap();
        assert!(data[..i * 7 * 192].iter().all(|v| *v == 0));
        let peak: i16 = if i == 0 { 250 } else { 1000 };
        assert_eq!(
            data[i * 7 * 192..],
            [peak, -peak, peak, -peak]
                .into_iter()
                .flat_map(i16::to_le_bytes)
                .collect::<Vec<_>>()
        );
    }
    cast.run("stop", json!({}), &ctx).await.unwrap();
    assert!(cast.active.is_empty());
    let mut next = Cast::default();
    next.start(ctx).await.unwrap();
    assert_eq!(next.delays["amp"], -7);
    assert_eq!(next.volumes["amp"], 0.25);
}
#[tokio::test]
async fn dlna_plays_stream() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = context(tmp.path());
    let mut cast = Cast::default();
    let control = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = control.local_addr().unwrap();
    let d=dlna::description(&format!("http://{addr}/desc"),"<device><friendlyName>Fixture</friendlyName><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/ctl</controlURL></service></device>").unwrap();
    cast.devices.insert("speaker".into(), d);
    let mock = tokio::spawn(async move {
        for op in ["SetAVTransportURI", "Play"] {
            let (mut s, _) = control.accept().await.unwrap();
            let mut buf = vec![];
            while !buf.ends_with(b"</s:Envelope>") {
                buf.push(s.read_u8().await.unwrap());
                assert!(buf.len() < 8192)
            }
            assert!(String::from_utf8_lossy(&buf).contains(&format!("<u:{op} ")));
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n<ok/>")
                .await
                .unwrap();
        }
    });
    cast.run("start", json!({"outputs":["speaker"]}), &ctx)
        .await
        .unwrap();
    mock.await.unwrap();
    assert!(cast.active.contains_key("speaker"));
}

#[test]
fn only_amp_accepts_other_private_peers() {
    let host = IpAddr::from([192, 168, 1, 20]);
    let peer = IpAddr::from([192, 168, 1, 21]);
    let local = IpAddr::from([127, 0, 0, 1]);
    assert!(accept_peer(true, host, local, peer));
    assert!(!accept_peer(
        true,
        host,
        local,
        IpAddr::from([203, 0, 113, 5])
    ));
    assert!(!accept_peer(false, local, local, peer));
    assert!(!accept_peer(false, host, host, peer));
}

#[tokio::test]
async fn speaker_groups_keep_their_pin_when_the_address_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = context(tmp.path());
    let mut cast = Cast::default();
    let group = |ip: &str, port: u16| {
        discovery::Speaker::parse(json!({
            "id":"AbC-1","fn":"Downstairs","md":"Google Cast Group","ca":"2052","ip":ip,"port":port
        }))
        .unwrap()
    };
    let id = "google-abc-1";
    let speaker = discovery::Speaker::parse(json!({
        "id":"1234","fn":"Hall","md":"Google Home","ca":"4","ip":"192.168.1.6","port":8009
    }))
    .unwrap();
    let rows = vec![group("192.168.1.6", 32201), speaker];
    assert!(cast.reconcile(rows.clone(), &ctx).unwrap());
    assert!(!cast.reconcile(rows, &ctx).unwrap());
    let outputs = cast.outputs();
    assert_eq!(outputs[2]["note"], "Google Home");
    assert_eq!(outputs[3]["id"], id);
    assert_eq!(outputs[3]["name"], "Downstairs");
    assert_eq!(outputs[3]["kind"], "chromecast");
    assert_eq!(outputs[3]["note"], "Speaker group");
    assert!(cast.google[id].pin.is_empty());
    assert_eq!(cast.google[id].port, 32201);
    assert!(ctx.settings().get()["google_pins"].is_null());
    let mut observed = cast.google[id].clone();
    observed.pin = "ab".repeat(32);
    cast.remember(id, &observed, &ctx).unwrap();
    let mut restored = Cast::default();
    restored.start(ctx.clone()).await.unwrap();
    restored
        .reconcile(vec![group("192.168.1.9", 32400)], &ctx)
        .unwrap();
    assert_eq!(restored.google[id].pin, observed.pin);
    assert_eq!(ctx.settings().get()["google_pins"][id]["ip"], "192.168.1.9");
    assert_eq!(ctx.settings().get()["google_pins"][id]["port"], 32400);
    observed.pin = "cd".repeat(32);
    assert_eq!(
        restored.remember(id, &observed, &ctx).unwrap_err().message,
        google::CHANGED
    );
    assert_eq!(
        ctx.settings().get()["google_pins"][id]["pin"],
        "ab".repeat(32)
    );
    restored
        .run("forget", json!({"output":id}), &ctx)
        .await
        .unwrap();
    assert!(restored.google[id].pin.is_empty());
    assert!(ctx.settings().get()["google_pins"][id].is_null());
}

#[tokio::test]
async fn invalid_advertisements_are_ignored_and_manual_pin_survives_scans() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = context(tmp.path());
    let mut cast = Cast::default();
    let pin = "ab".repeat(32);
    ctx.settings()
        .set(json!({"google":{"192.168.1.2":pin}}))
        .unwrap();
    cast.start(ctx.clone()).await.unwrap();
    let row = json!({"id":"1234","fn":"Bedroom","ip":"192.168.1.2","port":8009});
    for (k, v) in [
        ("ip", json!("203.0.113.9")),
        ("port", json!(0)),
        ("fn", json!("")),
        ("id", json!("192.168.1.2")),
        ("ca", json!("x")),
    ] {
        let mut invalid = row.clone();
        invalid[k] = v;
        assert!(discovery::Speaker::parse(invalid).is_none());
    }
    cast.reconcile(vec![discovery::Speaker::parse(row).unwrap()], &ctx)
        .unwrap();
    assert_eq!(cast.google["google-1234"].pin, pin);
    cast.reconcile(vec![], &ctx).unwrap();
    assert_eq!(cast.google["google-192.168.1.2"].pin, pin);
}

#[tokio::test]
async fn periodic_updates_and_player_tap_are_edge_triggered() {
    let tmp = tempfile::tempdir().unwrap();
    let core = Arc::new(FakeCore::default());
    let ctx = core.ctx("cast".parse().unwrap(), tmp.path().into());
    let mut cast = Cast::default();
    let rows = json!([discovery::Speaker::parse(
        json!({"fn":"Kitchen","id":"a","md":"Nest","ip":"10.0.0.9","port":8009})
    )
    .unwrap()]);
    for _ in 0..2 {
        cast.run("refresh_google", rows.clone(), &ctx)
            .await
            .unwrap();
    }
    assert_eq!(core.events.lock().unwrap().len(), 1);
    cast.run("refresh_google", json!([]), &ctx).await.unwrap();
    assert_eq!(core.events.lock().unwrap().len(), 2);
    for _ in 0..2 {
        cast.run("start", json!({"outputs":["obs"]}), &ctx)
            .await
            .unwrap();
    }
    cast.run("stop", json!({}), &ctx).await.unwrap();
    let calls = core.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|r| r.engine.as_str() == "player" && r.method == "cast_tap")
    );
    assert_eq!(calls[0].params["enabled"], true);
    assert_eq!(calls[1].params["enabled"], false);
}
