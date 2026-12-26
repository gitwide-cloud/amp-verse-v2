use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
struct Memory(Arc<AtomicBool>);
impl Vault for Memory {
    fn store(&self, _: &str) -> Result<(), ApiError> {
        self.0.store(true, Ordering::Relaxed);
        Ok(())
    }
    fn clear(&self) -> Result<(), ApiError> {
        self.0.store(false, Ordering::Relaxed);
        Ok(())
    }
}
#[tokio::test]
async fn fake_gateway() {
    let core = Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let c = core.ctx("discord".parse().unwrap(), dir.path().into());
    let stored = Arc::new(AtomicBool::new(false));
    let mut bot = Discord {
        vault: Arc::new(Memory(stored.clone())),
        ..Default::default()
    };
    let invite = bot.run("pair_code", json!({}), &c).await.unwrap();
    let code = invite["code"].as_str().unwrap();
    let dummy = format!("fixture-{}", std::process::id());
    assert!(bot.pair(&c, "1", "", &dummy).is_err());
    bot.pair(&c, "1", code, &dummy).unwrap();
    assert!(bot.pair(&c, "1", code, &dummy).is_err());
    assert!(stored.load(Ordering::Relaxed));
    assert!(!c.settings().get().to_string().contains(&dummy));
    assert_eq!(
        bot.run("status", json!({}), &c).await.unwrap()["paired"],
        true
    );
    assert_eq!(
        bot.command(&c, "1", "2", &[], "request", Some("song"))
            .await
            .unwrap(),
        "Requests are off here"
    );
    core.replies
        .lock()
        .unwrap()
        .insert("remote.discord_command".into(), Outcome::Ok(json!("ok")));
    for cmd in COMMANDS {
        bot.run("set_roles", json!({"command":cmd,"roles":["7"]}), &c)
            .await
            .unwrap();
        assert!(bot.command(&c, "1", "2", &[], cmd, None).await.is_err());
        assert!(
            bot.command(&c, "9", "2", &["7".into()], cmd, None)
                .await
                .is_err()
        );
        assert_eq!(
            bot.command(&c, "1", "2", &["7".into()], cmd, None)
                .await
                .unwrap(),
            "ok"
        );
    }
    bot.run("unpair", json!({}), &c).await.unwrap();
    assert!(!stored.load(Ordering::Relaxed));
    assert!(
        bot.command(&c, "1", "2", &[], "request", None)
            .await
            .is_err()
    );
}

#[derive(Default)]
struct FakeSocket {
    frames: std::collections::VecDeque<Value>,
    sent: Vec<Value>,
    deferred: Vec<String>,
    edits: Vec<Value>,
}
#[async_trait::async_trait]
impl gateway::GatewayIo for FakeSocket {
    async fn receive(&mut self) -> Result<Value, ApiError> {
        self.frames.pop_front().ok_or_else(failed)
    }
    async fn send(&mut self, frame: Value) -> Result<(), ApiError> {
        self.sent.push(frame);
        Ok(())
    }
    async fn defer(&mut self, interaction: &str, _: &str, body: Value) -> Result<(), ApiError> {
        assert_eq!(body, json!({"type":5,"data":{"flags":64}}));
        self.deferred.push(interaction.into());
        Ok(())
    }
    async fn edit(&mut self, application: &str, _: &str, body: Value) -> Result<(), ApiError> {
        assert_eq!(application, "5");
        assert_eq!(body["allowed_mentions"]["parse"], json!([]));
        self.edits.push(body);
        Ok(())
    }
}
#[tokio::test]
async fn gateway_session_lifecycle() {
    let core = Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let c = core.ctx("discord".parse().unwrap(), dir.path().into());
    let stored = Arc::new(AtomicBool::new(false));
    let mut bot = Discord {
        vault: Arc::new(Memory(stored.clone())),
        ..Default::default()
    };
    let code = bot.run("pair_code", json!({}), &c).await.unwrap()["code"].clone();
    let dummy = format!("fixture-{}", std::process::id());
    let event = |s: u64, name: &str, options: Value| {
        json!({
            "op":0,"t":"INTERACTION_CREATE","s":s,"d":{
                "type":2,"id":s.to_string(),"token":dummy,"application_id":"5","guild_id":"1",
                "member":{"user":{"id":"3"},"roles":["4"]},
                "data":{"type":1,"name":name,"options":options}
            }
        })
    };
    let request = event(
        4,
        "request",
        json!([{"type":3,"name":"song","value":"track"}]),
    );
    let mut invalid = request.clone();
    invalid["s"] = json!(5);
    invalid["d"]["id"] = json!("5");
    invalid["d"]["guild_id"] = json!("9");
    let mut non_admin = FakeSocket::default();
    non_admin.frames.extend([
        json!({"op":10,"d":{"heartbeat_interval":45000}}),
        json!({"op":0,"t":"READY","s":1,"d":{"application":{"id":"5"}}}),
        event(2, "pair", json!([{"type":3,"name":"code","value":code}])),
        json!({"op":7}),
    ]);
    bot.serve_gateway(&c, &mut non_admin, &dummy).await.unwrap();
    assert!(!stored.load(Ordering::Relaxed));
    let mut admin = event(3, "pair", json!([{"type":3,"name":"code","value":code}]));
    admin["d"]["member"]["permissions"] = json!("8");
    let mut socket = FakeSocket::default();
    socket.frames.extend([
        json!({"op":10,"d":{"heartbeat_interval":45000}}),
        event(1, "skip", json!([])),
        json!({"op":0,"t":"READY","s":2,"d":{"application":{"id":"5"}}}),
        admin,
        request.clone(),
        request,
        invalid,
        json!({"op":1}),
        json!({"op":11}),
        json!({"op":7}),
    ]);
    bot.serve_gateway(&c, &mut socket, &dummy).await.unwrap();
    assert!(stored.load(Ordering::Relaxed));
    assert_eq!(socket.sent[0]["op"], 2);
    assert!(socket.sent.contains(&json!({"op":1,"d":5})));
    assert_eq!(socket.deferred, ["3", "4", "5"]);
    assert_eq!(socket.edits[0]["content"], "Paired.");
    assert_eq!(socket.edits[1]["content"], "Requests are off here");
    assert_eq!(
        socket.edits[2]["content"],
        "Command unavailable or not allowed."
    );
    assert!(!json!(socket.edits).to_string().contains(&dummy));
    core.replies.lock().unwrap().insert(
        "remote.discord_command".into(),
        Outcome::Ok(json!({"accepted":true})),
    );
    bot.run("set_roles", json!({"command":"skip","roles":["4"]}), &c)
        .await
        .unwrap();
    let mut reconnected = FakeSocket::default();
    reconnected.frames.extend([
        json!({"op":10,"d":{"heartbeat_interval":45000}}),
        json!({"op":0,"t":"READY","s":1,"d":{"application":{"id":"5"}}}),
        event(2, "skip", json!([])),
        json!({"op":9,"d":false}),
    ]);
    bot.serve_gateway(&c, &mut reconnected, &dummy)
        .await
        .unwrap();
    assert_eq!(reconnected.edits[0]["content"], "Accepted.");
    let calls = core.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].params["command"], "skip");
    assert_eq!(
        calls[0].params,
        json!({"command":"request","item":"track","guest":"discord-3"})
    );
}
