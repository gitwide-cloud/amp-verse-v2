use super::*;
use tokio_tungstenite::tungstenite::protocol::Role;

#[derive(Default)]
struct MockApi(Mutex<Vec<(Method, String, Value)>>);
#[async_trait::async_trait]
impl Api for MockApi {
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        auth: Option<&str>,
    ) -> Result<Value, ApiError> {
        if path.starts_with("/applications/") || path.starts_with("/oauth2/") {
            assert!(auth.is_some());
        } else {
            assert!(auth.is_none());
        }
        if path == "/oauth2/applications/@me" {
            return Ok(json!({"id":"12"}));
        }
        if method == Method::GET {
            assert_eq!(path, "/applications/12/guilds/45/commands");
            return Ok(json!([{"name":"playlists","type":1}]));
        }
        self.0
            .lock()
            .unwrap()
            .push((method, path.into(), body.unwrap()));
        Ok(Value::Null)
    }
}
#[tokio::test]
async fn registration_is_scoped_and_never_bulk_replaces_commands() {
    let api = MockApi::default();
    register(&api, "45", &format!("fixture-{}", std::process::id()))
        .await
        .unwrap();
    let calls = api.0.lock().unwrap();
    assert_eq!(calls.len(), 6);
    for (method, path, body) in calls.iter() {
        assert_eq!(method, Method::POST);
        assert_eq!(path, "/applications/12/guilds/45/commands");
        assert_ne!(body["name"], "playlists");
        if body["name"] == "request" {
            assert_eq!(body["options"][0]["autocomplete"], true);
        }
        if body["name"] == "pair" {
            assert_eq!(body["default_member_permissions"], "8");
            assert_eq!(body["options"][0]["name"], "code");
        }
    }
}
struct EmptyVault;
impl Vault for EmptyVault {
    fn store(&self, _: &str) -> Result<(), ApiError> {
        panic!("no credential should be persisted")
    }
    fn clear(&self) -> Result<(), ApiError> {
        Ok(())
    }
}
#[tokio::test]
async fn no_network_without_vault_and_no_token_in_wire_contract() {
    let core = Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let ctx = core.ctx("discord".parse().unwrap(), dir.path().into());
    let mut bot = Discord {
        vault: Arc::new(EmptyVault),
        ..Default::default()
    };
    for request in [
        json!({"guild":"1","token":"dummy"}),
        json!({"guild":"1","endpoint":"invalid"}),
        json!({"guild":"bad"}),
    ] {
        assert_eq!(
            bot.run("connect", request, &ctx).await.unwrap_err().code,
            ErrorCode::BadParams
        );
    }
    assert_eq!(
        bot.run("connect", json!({"guild":"1"}), &ctx)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert_eq!(bot.gateway_status()["state"], "stopped");
}
#[tokio::test]
async fn autocomplete_requires_request_role_and_projects_only_titles_and_ids() {
    let core = Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let ctx = core.ctx("discord".parse().unwrap(), dir.path().into());
    let bot = Discord {
        vault: Arc::new(EmptyVault),
        ..Default::default()
    };
    ctx.settings()
        .set(json!({"guild":"45","roles":{"request":["4"]}}))
        .unwrap();
    core.replies.lock().unwrap().insert(
        "remote.discord_command".into(),
        Outcome::Ok(
            json!({"songs":[{"id":"123","artist":"Synth","title":"Tone","path":"private"}]}),
        ),
    );
    let mut data = json!({"guild_id":"45","member":{"user":{"id":"6"},"roles":[]},"data":{"name":"request","options":[{"type":3,"name":"song","focused":true,"value":"tone"}]}});
    assert!(bot.autocomplete(&ctx, &data).await.is_err());
    data["member"]["roles"] = json!(["4"]);
    assert_eq!(
        bot.autocomplete(&ctx, &data).await.unwrap(),
        vec![json!({"name":"Tone Synth","value":"123"})]
    );
    assert_eq!(core.calls.lock().unwrap()[0].params["command"], "search");
}

#[tokio::test]
async fn websocket_only_accepts_bound_guild_and_routes_to_remote() {
    let core = Arc::new(FakeCore::default());
    let dir = tempfile::tempdir().unwrap();
    let ctx = core.ctx("discord".parse().unwrap(), dir.path().into());
    let mut bot = Discord {
        vault: Arc::new(EmptyVault),
        ..Default::default()
    };
    ctx.settings()
        .set(json!({"guild":"45","roles":{"skip":["4"]}}))
        .unwrap();
    core.replies.lock().unwrap().insert(
        "remote.discord_command".into(),
        Outcome::Ok(json!({"accepted":true})),
    );
    let (a, b) = tokio::io::duplex(8192);
    let mut peer = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (state, rx) = tokio::sync::watch::channel("connecting");
    let mut socket = Socket {
        api: MockApi::default(),
        guild: "45".into(),
        channel: WebSocketStream::from_raw_socket(a, Role::Client, None).await,
        state,
        fatal: false,
    };
    let event = |s: u64, guild: &str, role: &str| json!({"op":0,"s":s,"t":"INTERACTION_CREATE","d":{"application_id":"12","id":s.to_string(),"token":format!("fixture-{s}"),"guild_id":guild,"type":2,"member":{"user":{"id":"6"},"roles":[role]},"data":{"name":"skip","type":1}}});
    for frame in [
        json!({"op":10,"d":{"heartbeat_interval":45000}}),
        json!({"op":0,"t":"READY","s":1,"d":{"application":{"id":"12"}}}),
        event(2, "88", "4"),
        event(3, "45", "9"),
        event(4, "45", "4"),
        event(4, "45", "4"),
        json!({"op":7}),
    ] {
        peer.send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
    }
    bot.serve_gateway(
        &ctx,
        &mut socket,
        &format!("fixture-{}", std::process::id()),
    )
    .await
    .unwrap();
    assert_eq!(*rx.borrow(), "connected");
    let calls = socket.api.0.lock().unwrap();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0].1, "/interactions/3/fixture-3/callback");
    assert_eq!(calls[0].2["data"]["flags"], 64);
    assert_eq!(calls[1].2["content"], "Command unavailable or not allowed.");
    assert_eq!(calls[3].0, Method::PATCH);
    assert_eq!(calls[3].1, "/webhooks/12/fixture-4/messages/@original");
    assert_eq!(calls[3].2["content"], "Accepted.");
    assert_eq!(calls[3].2["allowed_mentions"]["parse"], json!([]));
    assert_eq!(core.calls.lock().unwrap().len(), 1);
}
