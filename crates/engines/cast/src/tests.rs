use super::*;
use std::sync::Arc;
fn context(dir: &std::path::Path) -> Ctx {
    Arc::new(FakeCore::default()).ctx("cast".parse().unwrap(), dir.to_path_buf())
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
