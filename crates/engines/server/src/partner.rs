//! Isolated server peers. Personal device grants, invitations and sessions never apply here.
use super::*;
use sha2::{Digest, Sha256};

fn key_id(key: &SigningKey) -> String {
    format!("{:x}", Sha256::digest(key.verifying_key().as_bytes()))
}

#[cfg(not(test))]
fn entry(id: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("cloud.gitwide.ampverse.partner", id).map_err(|_| failed())
}
fn save_key(_ctx: &Ctx, key: &SigningKey) -> Result<()> {
    let id = key_id(key);
    #[cfg(test)]
    std::fs::write(_ctx.data_dir().join(id), key.to_bytes()).map_err(|_| failed())?;
    #[cfg(not(test))]
    entry(&id)?
        .set_secret(&key.to_bytes())
        .map_err(|_| failed())?;
    Ok(())
}
fn load_key(_ctx: &Ctx, id: &str) -> Result<SigningKey> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(denied());
    }
    #[cfg(test)]
    let raw = std::fs::read(_ctx.data_dir().join(id)).map_err(|_| failed())?;
    #[cfg(not(test))]
    let raw = entry(id)?.get_secret().map_err(|_| failed())?;
    let key = SigningKey::from_bytes(&raw.try_into().map_err(|_| failed())?);
    if key_id(&key) != id {
        return Err(denied());
    }
    Ok(key)
}
fn forget_key(_ctx: &Ctx, id: &str) {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return;
    }
    #[cfg(test)]
    let _ = std::fs::remove_file(_ctx.data_dir().join(id));
    #[cfg(not(test))]
    if let Ok(entry) = entry(id) {
        let _ = entry.delete_credential();
    }
}

fn address(value: &Value) -> Result<SocketAddr> {
    let a: SocketAddr = parse(value.clone())?;
    let ip = a.ip().to_canonical();
    if a.port() == 0
        || ip.is_unspecified()
        || ip.is_multicast()
        || (!cfg!(test) && ip.is_loopback())
    {
        return Err(bad());
    }
    Ok(a)
}
fn endpoint(row: &Value) -> Result<Option<&str>> {
    if row["iroh_id"].is_null() {
        return Ok(None);
    }
    let id = row["iroh_id"].as_str().ok_or_else(bad)?;
    if id.len() != 64
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || id.parse::<iroh::EndpointId>().is_err()
    {
        return Err(bad());
    }
    Ok(Some(id))
}

fn local_endpoint(ctx: &Ctx) -> Option<String> {
    if ctx.settings().get()["remote"]["mode"] == "iroh" {
        transport::iroh_link::local_id(ctx)
    } else {
        None
    }
}

fn route<'a>(cfg: &Value, row: &'a Value) -> Result<Option<&'a str>> {
    if cfg["remote"]["mode"] == "iroh" {
        endpoint(row)
    } else {
        Ok(None)
    }
}

fn accepts_peer(cfg: &Value, peer: SocketAddr) -> bool {
    // The reserved transport marker is never a LAN address or a trusted VPN.
    if peer == IROH_PEER {
        return cfg["remote"]["mode"] == "iroh";
    }
    peer.ip().is_loopback()
        || discovery::same_lan(peer.ip())
        || discovery::trusted_vpn(cfg, peer.ip())
        || matches!(
            cfg["remote"]["mode"].as_str(),
            Some("direct" | "manual" | "tailscale")
        )
}

fn name(value: &Value) -> Result<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.len() <= 192 && !n.chars().any(char::is_control))
        .ok_or_else(bad)
}
fn capacity(ctx: &Ctx, cert: Option<&str>) -> Result<()> {
    let cfg = ctx.settings().get();
    if let Some(rows) = cfg["partners"].as_object() {
        if rows.len() >= 4 {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "This server already has 4 partners. Unpair one to add another.",
            ));
        }
        if cert.is_some_and(|c| rows.values().any(|p| p["certificate"] == c)) {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "This server is already paired.",
            ));
        }
    }
    Ok(())
}
fn persist(ctx: &Ctx, id: &str, remote: &Value, key: &SigningKey) -> Result<()> {
    let mut cfg = ctx.settings().get();
    cfg["partners"][id] = json!({"id":id,"role":"partner","name":name(&remote["name"])?,"address":address(&remote["address"])?,
        "certificate":remote["certificate"],"iroh_id":endpoint(remote)?,"local_id":key_id(key),"mode":"direct","sharing":"on",
        "sync":{"mode":"off","playlists":[],"folders":[],"every_days":7,"window":{"start":"01:00","end":"06:00"},"max_mbps":null,"disk_limit_gb":10},
        "stats":{"songs_copied":0,"bytes_copied":0,"last_run":null,"next_run":null}});
    ctx.settings().set(cfg)?;
    ctx.announce("server.partners", json!({"id":id}));
    Ok(())
}
fn allowed(m: &str) -> bool {
    matches!(
        m,
        "catalog"
            | "song_meta"
            | "fetch_file"
            | "public_piece"
            | "folder_list"
            | "folder_get"
            | "playlist_list"
            | "playlist_get"
            | "analysis_get"
            | "access_request"
    )
}
fn shared(row: &Value) -> Result<()> {
    if row["sharing"] == "paused" {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Partner sharing is paused.",
        ));
    }
    if row["sharing"] != "on" {
        return Err(denied());
    }
    Ok(())
}
pub(super) async fn request(ctx: &Ctx, id: &str, method: &str, params: Value) -> Result<Value> {
    let cfg = ctx.settings().get();
    let row = &cfg["partners"][id];
    if method != "unpair" {
        if !allowed(method) {
            return Err(denied());
        }
        shared(row)?;
    }
    let local = row["local_id"].as_str().ok_or_else(denied)?;
    let key = load_key(ctx, local)?;
    let packet = auth::sign(&key, local, &format!("partner_{method}"), params, now());
    let alternate = row
        .get("tailscale")
        .filter(|v| !v.is_null())
        .map(address)
        .transpose()?;
    let reply = transport::send_with_iroh(
        address(&row["address"])?,
        row["certificate"].as_str().ok_or_else(denied)?,
        alternate,
        packet,
        route(&cfg, row)?,
    )
    .await;
    // A pinned peer that was offline during unpair may report the revocation later.
    if matches!(&reply,Err(e) if e.code == ErrorCode::NotInstalled && e.message == UNPAIRED) {
        auth::Auth::open(&ctx.data_dir().join("partners"))?.revoke(id)?;
        remove(ctx, id).await?;
    }
    reply
}

const UNPAIRED: &str = "The other server removed this partnership.";

async fn stop_learning(ctx: &Ctx, id: &str) {
    let _ = ctx
        .ask(
            "library",
            "cue_receive",
            json!({"source":format!("partner:{id}"),"learn_from":false}),
        )
        .await;
}
async fn remove(ctx: &Ctx, id: &str) -> Result<Value> {
    let mut cfg = ctx.settings().get();
    let row = cfg["partners"]
        .as_object_mut()
        .and_then(|rows| rows.remove(id))
        .ok_or_else(denied)?;
    if let Some(grants) = cfg["partner_grants"].as_object_mut() {
        grants.remove(id);
    }
    if let Some(requests) = cfg["partner_access"].as_object_mut() {
        requests.retain(|_, v| v["partner"] != id);
    }
    ctx.settings().set(cfg)?;
    stop_learning(ctx, id).await;
    if let Some(local) = row["local_id"].as_str() {
        forget_key(ctx, local)
    }
    ctx.announce("server.partners", json!({"id":id}));
    Ok(Value::Null)
}

impl Server {
    fn partners_db(&mut self, ctx: &Ctx) -> Result<&mut auth::Auth> {
        if !self.host {
            return Err(denied());
        }
        if self.partners.is_none() {
            self.partners = Some(auth::Auth::open(&ctx.data_dir().join("partners"))?);
        }
        self.partners.as_mut().ok_or_else(failed)
    }
    async fn drop_partner(&mut self, ctx: &Ctx, id: &str) -> Result<Value> {
        self.partner_jobs.cancel_partner(ctx, id);
        self.partners_db(ctx)?.revoke(id)?;
        remove(ctx, id).await
    }
    pub(super) async fn partner_packet(
        &mut self,
        ctx: &Ctx,
        peer: SocketAddr,
        method: &str,
        packet: &Value,
    ) -> Result<Value> {
        let cfg = ctx.settings().get();
        if !accepts_peer(&cfg, peer) {
            return Err(denied());
        }
        let p = &packet["params"];
        if method == "join" {
            let cert = p["certificate"].as_str().ok_or_else(bad)?;
            transport::fingerprint(cert)?;
            capacity(ctx, Some(cert))?;
            name(&p["name"])?;
            address(&p["address"])?;
            endpoint(p)?;
            let local_iroh = local_endpoint(ctx);
            let listener = self.listener.as_ref().ok_or_else(denied)?;
            let fingerprint = transport::fingerprint(&listener.certificate)?;
            if listener.certificate == cert
                || (peer == IROH_PEER
                    && (local_iroh.is_none()
                        || p["target_fingerprint"].is_null()
                        || p["target_iroh_id"].is_null()))
                || (!p["target_iroh_id"].is_null() && p["target_iroh_id"] != json!(local_iroh))
                || (!p["target_fingerprint"].is_null() && p["target_fingerprint"] != fingerprint)
            {
                return Err(denied());
            }
            let id = self.partners_db(ctx)?.pair_finish(
                p["code"]
                    .as_str()
                    .and_then(|c| c.strip_prefix("P-"))
                    .ok_or_else(bad)?,
                p["device_key"].as_str().ok_or_else(bad)?,
                now(),
            )?;
            let key = auth::device_key()?;
            save_key(ctx, &key)?;
            if let Err(e) = persist(ctx, &id, p, &key) {
                forget_key(ctx, &key_id(&key));
                return Err(e);
            }
            return Ok(
                json!({"device":id,"device_key":STANDARD.encode(key.verifying_key().to_bytes()),"name":discovery::name(ctx),"iroh_id":local_iroh,"fingerprint":fingerprint}),
            );
        }
        if !allowed(method) && method != "unpair" {
            return Err(denied());
        }
        let db = self.partners_db(ctx)?;
        let id = match db.verify_partner(packet, now()) {
            Err(e)
                if e.code == ErrorCode::Denied
                    && db.revoked(packet["device"].as_str().unwrap_or_default())? =>
            {
                return Err(ApiError::new(ErrorCode::NotInstalled, UNPAIRED));
            }
            other => other?,
        };
        if method == "unpair" {
            return self.drop_partner(ctx, &id).await;
        }
        shared(&cfg["partners"][&id])?;
        super::partner_copy::serve(ctx, &id, method, p.clone()).await
    }
    async fn partner_view(&mut self, ctx: &Ctx, id: &str) -> Result<Value> {
        let devices = self.partners_db(ctx)?.devices();
        let seen = devices
            .as_array()
            .and_then(|d| d.iter().find(|r| r["id"] == id && r["revoked"] == false))
            .and_then(|r| r["last_seen"].as_u64())
            .ok_or_else(denied)?;
        super::partner_screen::view(ctx, id, seen).await
    }
    pub(super) async fn partner_local(
        &mut self,
        ctx: &Ctx,
        m: &str,
        mut p: Value,
    ) -> Result<Value> {
        if !self.host {
            return Err(denied());
        }
        let mut cfg = ctx.settings().get();
        if !cfg!(test) && matches!(m, "partner_invite" | "partner_connect") && cfg["lan"] != true {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Turn on server network access before pairing another server.",
            ));
        }
        match m {
            "access_requests" | "access_answer" | "access_ask" | "partner_catalog" => {
                super::partner_screen::local(ctx, m, p).await
            }
            "playlist_targets" => super::partner_send::targets(ctx).await,
            "send_playlist" => super::partner_send::send(ctx, p).await,
            "copy_estimate" => super::partner_plan::estimate(ctx, p).await,
            "copy" | "jobs" | "job_control" | "copy_pause" | "copy_resume" | "copy_cancel" => {
                self.partner_jobs.call(ctx, m, p)
            }
            "partners" => {
                let devices = self.partners_db(ctx)?.devices();
                let mut rows = Vec::new();
                for d in devices.as_array().ok_or_else(failed)? {
                    if d["revoked"] != false {
                        continue;
                    }
                    let Some(id) = d["id"].as_str() else { continue };
                    if cfg["partners"][id].is_object() {
                        rows.push(self.partner_view(ctx, id).await?);
                    }
                }
                Ok(json!(rows))
            }
            "partner_invite" => {
                capacity(ctx, None)?;
                let listener = self.listen(ctx).await?;
                let address = listener.address;
                let certificate = listener.certificate.clone();
                let fingerprint = transport::fingerprint(&certificate)?;
                let issued = now();
                let code = format!("P-{}", self.partners_db(ctx)?.partner_invite(issued)?);
                let iroh_id = local_endpoint(ctx);
                let payload = json!({"address":address,"certificate":certificate,"code":code,"iroh_id":iroh_id});
                let text = format!("AMP-PARTNER.{}", STANDARD.encode(payload.to_string()));
                let qr = qrcode::QrCode::new(&text)
                    .map_err(|_| failed())?
                    .render::<qrcode::render::svg::Color>()
                    .build();
                Ok(
                    json!({"role":"partner","address":address,"certificate":certificate,"iroh_id":iroh_id,"code":code,"fingerprint":fingerprint,"qr_svg":qr,"text":text,"expires_at":(issued+auth::PARTNER_INVITE_SECONDS)*1000}),
                )
            }
            "partner_connect" => {
                if p.get("code").is_none()
                    && p.get("certificate").is_none()
                    && p.get("address").is_none()
                {
                    let text = p["text"]
                        .as_str()
                        .map(str::trim)
                        .and_then(|s| s.strip_prefix("AMP-PARTNER."))
                        .filter(|s| s.len() <= 8192)
                        .ok_or_else(bad)?;
                    p = serde_json::from_slice(&STANDARD.decode(text).map_err(|_| bad())?)
                        .map_err(|_| bad())?;
                }
                if !p["code"].as_str().is_some_and(|c| c.starts_with("P-")) {
                    return Err(bad());
                }
                if p.get("name").is_some() {
                    name(&p["name"])?;
                }
                let addr = address(&p["address"])?;
                let cert = p["certificate"].as_str().ok_or_else(bad)?.to_owned();
                let fingerprint = transport::fingerprint(&cert)?;
                let invited_endpoint = endpoint(&p)?.map(str::to_owned);
                capacity(ctx, Some(&cert))?;
                let listener = self.listen(ctx).await?;
                if listener.certificate == cert {
                    return Err(denied());
                }
                let key = auth::device_key()?;
                let packet = json!({"method":"partner_join","params":{"address":listener.address,"certificate":listener.certificate,"device_key":STANDARD.encode(key.verifying_key().to_bytes()),"name":discovery::name(ctx),"code":p["code"],"iroh_id":local_endpoint(ctx),"target_fingerprint":fingerprint,"target_iroh_id":invited_endpoint}});
                let local = key_id(&key);
                save_key(ctx, &key)?;
                let result = async {
                    let reply =
                        transport::send_with_iroh(addr, &cert, None, packet, route(&cfg, &p)?)
                            .await?;
                    // A legacy link can learn an endpoint only via the pinned direct transport.
                    let confirmed = endpoint(&reply)?;
                    if invited_endpoint
                        .as_deref()
                        .is_some_and(|id| Some(id) != confirmed)
                        || (confirmed.is_some() && reply["fingerprint"] != fingerprint)
                    {
                        return Err(denied());
                    }
                    p["iroh_id"] = json!(confirmed);
                    if reply["device"] != local {
                        return Err(denied());
                    }
                    if p["name"].is_null() {
                        p["name"] = reply["name"].clone()
                    }
                    let id = self.partners_db(ctx)?.register(
                        reply["device_key"].as_str().ok_or_else(bad)?,
                        None,
                        now(),
                    )?;
                    persist(ctx, &id, &p, &key)?;
                    self.partner_view(ctx, &id).await
                }
                .await;
                if result.is_err() {
                    forget_key(ctx, &local)
                }
                result
            }
            _ => {
                let id = p["id"].as_str().ok_or_else(bad)?;
                if cfg["partners"][id].is_null() {
                    return Err(denied());
                }
                match m {
                    "partner_unpair" => {
                        let _ = tokio::time::timeout(
                            std::time::Duration::from_secs(4),
                            request(ctx, id, "unpair", json!({})),
                        )
                        .await;
                        if ctx.settings().get()["partners"][id].is_null() {
                            return Ok(json!({}));
                        }
                        self.drop_partner(ctx, id).await.map(|_| json!({}))
                    }
                    "partner_folders" => {
                        partner_plan::folders(request(ctx, id, "folder_list", json!({})).await?)
                    }
                    "partner_playlists" => request(ctx, id, "playlist_list", json!({}))
                        .await
                        .or_else(|_| Ok(json!([]))),
                    "partner_set" => {
                        let row = &mut cfg["partners"][id];
                        let previous = row["sync"].clone();
                        let sharing = row["sharing"].clone();
                        if p.get("name").is_some() {
                            row["name"] = json!(name(&p["name"])?)
                        }
                        if let Some(sharing) = p.get("sharing") {
                            if !matches!(sharing.as_str(), Some("on" | "paused")) {
                                return Err(bad());
                            }
                            row["sharing"] = sharing.clone();
                        }
                        if let Some(value) = p.get("tailscale") {
                            row["tailscale"] = if value.is_null() {
                                Value::Null
                            } else {
                                json!(address(value)?)
                            };
                        }
                        if let Some(v) = p.get("receive_playlists") {
                            row["receive_playlists"] = json!(v.as_bool().ok_or_else(bad)?);
                        }
                        if let Some(share) = p.get("share") {
                            if !share.is_object() {
                                return Err(bad());
                            }
                            for k in ["analysis", "learn_from"] {
                                if let Some(value) = share.get(k) {
                                    row["share"][k] = json!(value.as_bool().ok_or_else(bad)?);
                                }
                            }
                        }
                        if let Some(sync) = p.get("sync") {
                            super::partner_screen::validate_sync(sync)?;
                            row["sync"] = sync.clone();
                        }
                        let changed = row["sync"] != previous;
                        let paused = sharing != row["sharing"] && row["sharing"] == "paused";
                        if changed {
                            super::partner_mirror::changed(row, now() * 1000);
                        }
                        let disable = paused || row["share"]["learn_from"] != true;
                        ctx.settings().set(cfg)?;
                        if disable {
                            stop_learning(ctx, id).await;
                        }
                        if changed || paused {
                            self.partner_jobs.cancel_mirror(ctx, id);
                        }
                        ctx.announce("server.partners", json!({"id":id}));
                        self.partner_view(ctx, id).await
                    }
                    _ => Err(denied()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use amp_core::Core;
    #[test]
    fn partner_iroh_route_requires_valid_pinned_identity_and_explicit_mode() {
        let id = iroh::SecretKey::from_bytes(&[7; 32]).public().to_string();
        let pinned = json!({"iroh_id":id});
        let enabled = json!({"remote":{"mode":"iroh"}});
        assert!(accepts_peer(&enabled, IROH_PEER));
        assert_eq!(route(&enabled, &pinned).unwrap(), Some(id.as_str()));
        assert_eq!(route(&enabled, &json!({})).unwrap(), None);
        for mode in ["off", "direct", "manual", "tailscale"] {
            let disabled = json!({"remote":{"mode":mode}});
            assert!(!accepts_peer(&disabled, IROH_PEER));
            assert_eq!(route(&disabled, &pinned).unwrap(), None);
        }
        for invalid in [
            json!(true),
            json!(""),
            json!("not-an-endpoint"),
            json!("x".repeat(64)),
        ] {
            assert!(route(&enabled, &json!({"iroh_id":invalid})).is_err());
        }
        assert!(allowed("public_piece"));
        assert!(!allowed("pair_finish"));
    }

    async fn call(core: &Core, m: &str, params: Value) -> Result<Value> {
        ok(core
            .request(
                Request {
                    id: 1,
                    engine: if m == "settings.get" {
                        "core"
                    } else {
                        "server"
                    }
                    .parse()
                    .unwrap(),
                    method: m.into(),
                    params,
                    origin: Origin::LocalUi,
                },
                Origin::LocalUi,
            )
            .await
            .outcome)
    }
    async fn host(path: &Path) -> Core {
        let core = Core::new(path.to_owned()).unwrap();
        core.install(|| Server::new(true)).await.unwrap();
        core
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn partner_invites_are_one_use_pinned_bidirectional_and_isolated() {
        // Library coordination binds one profile for the lifetime of the process.
        if std::env::var_os("AMP_TEST_PARTNER_HOST").is_none() {
            let status = tokio::process::Command::from(amp_process::command(
                std::env::current_exe().unwrap(),
            ))
            .args([
                "--exact",
                "partner::tests::partner_invites_are_one_use_pinned_bidirectional_and_isolated",
            ])
            .env("AMP_TEST_PARTNER_HOST", "1")
            .status()
            .await
            .unwrap();
            assert!(status.success());
            return;
        }
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let a = host(one.path()).await;
        let b = host(two.path()).await;
        let invite = call(&a, "partner_invite", json!({})).await.unwrap();
        assert_eq!(invite["role"], "partner");
        assert!(invite["expires_at"].as_u64().unwrap() > now() * 1000);
        assert_eq!(
            call(&a, "device_invite", json!({})).await.unwrap_err().code,
            ErrorCode::NotImplemented
        );
        let ordinary = call(&a, "pair_start", json!({})).await.unwrap();
        let mut malformed = invite.clone();
        malformed["iroh_id"] = json!("not-an-endpoint");
        assert!(call(&b, "partner_connect", malformed).await.is_err());
        // A valid but unrelated endpoint cannot consume the real invitation.
        let mut mismatched = invite.clone();
        mismatched["iroh_id"] = json!(iroh::SecretKey::from_bytes(&[9; 32]).public().to_string());
        assert!(call(&b, "partner_connect", mismatched).await.is_err());
        let mut wrong = invite.clone();
        let third = tempfile::tempdir().unwrap();
        let other = host(third.path()).await;
        wrong["certificate"] =
            call(&other, "partner_invite", json!({})).await.unwrap()["certificate"].clone();
        other.stop().await;
        assert!(call(&b, "partner_connect", wrong).await.is_err());
        assert!(call(&b, "partner_connect", ordinary).await.is_err());
        let result = call(&b, "partner_connect", json!({"text":invite["text"]}))
            .await
            .unwrap();
        assert_eq!(result["revoked"], false);
        assert_eq!(result["fingerprint"].as_str().unwrap().len(), 12);
        assert!(result.get("certificate").is_none());
        let id = result["id"].as_str().unwrap();
        let left = call(&a, "partners", json!({})).await.unwrap();
        let right = call(&b, "partners", json!({})).await.unwrap();
        assert_eq!(left[0]["role"], "partner");
        assert_eq!(right[0]["id"], id);
        assert!(right[0].get("certificate").is_none());
        assert_eq!(call(&a, "devices", json!({})).await.unwrap(), json!([]));
        assert_eq!(call(&b, "devices", json!({})).await.unwrap(), json!([]));
        let remote_id = left[0]["id"].as_str().unwrap();
        let settings = call(&b, "settings.get", json!({"engine":"server"}))
            .await
            .unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), two.path().join("engines/server"));
        ctx.settings().set(settings).unwrap();
        a.install(amp_library::LibraryEngine::default)
            .await
            .unwrap();
        let tone = amp_pcm::tone();
        let source = two.path().join("tone.wav");
        std::fs::copy(tone.path(), &source).unwrap();
        {
            let mut replies = fake.replies.lock().unwrap();
            replies.insert(
                "playlists.get".into(),
                Outcome::Ok(json!({"playlist":{"name":"Test"},"song_ids":["one","one"],"total":2})),
            );
            replies.insert(
                "library.partner_song".into(),
                Outcome::Ok(json!({"title":"A","path":source})),
            );
        }
        assert_eq!(partner_send::targets(&ctx).await.unwrap(), json!([]));
        call(
            &a,
            "partner_set",
            json!({"id":remote_id,"receive_playlists":true}),
        )
        .await
        .unwrap();
        assert_eq!(partner_send::targets(&ctx).await.unwrap()[0]["id"], id);
        let mut params = json!({"partner":id,"playlist":"demo"});
        let preview = partner_send::send(&ctx, params.clone()).await.unwrap();
        assert_eq!(preview["missing"], 1);
        assert_eq!(preview["bytes"], std::fs::metadata(&source).unwrap().len());
        assert!(ctx.settings().get()["partners"][id]["outbox"].is_null());
        params["confirm"] = preview["confirm"].clone();
        call(
            &a,
            "partner_set",
            json!({"id":remote_id,"receive_playlists":false}),
        )
        .await
        .unwrap();
        assert!(partner_send::send(&ctx, params.clone()).await.is_err());
        call(
            &a,
            "partner_set",
            json!({"id":remote_id,"receive_playlists":true}),
        )
        .await
        .unwrap();
        let approved = partner_send::send(&ctx, params).await.unwrap();
        assert_eq!(approved["state"], "queued");
        let query = json!({"job":approved["id"]});
        let packet = partner_send::serve(&ctx, id, query.clone()).await.unwrap();
        assert_eq!(packet["tracks"].as_array().unwrap().len(), 2);
        assert!(packet["tracks"][0].get("path").is_none());
        std::fs::write(source, b"changed").unwrap();
        assert!(partner_send::serve(&ctx, id, query).await.is_err());
        // Exercise the actual pinned range protocol. Only the receiving Library
        // is fake here: the source owns this test process's Library profile.
        let folder = tempfile::tempdir().unwrap();
        std::fs::copy(tone.path(), folder.path().join("shared.wav")).unwrap();
        crate::tests::request(&a, "library", "add_folder", json!({"path":folder.path()}))
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while crate::tests::request(&a, "library", "scans", json!({}))
                .await
                .unwrap()
                != json!([])
            {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        let page = crate::tests::request(&a, "library", "songs", json!({"offset":0,"limit":1}))
            .await
            .unwrap();
        let track = &page["songs"][0]["id"];
        crate::tests::request(
            &a,
            "library",
            "set_visibility",
            json!({"ids":[track],"visibility":"public"}),
        )
        .await
        .unwrap();
        {
            let mut replies = fake.replies.lock().unwrap();
            for (m, v) in [
                ("library.songs", json!({"songs":[],"total":0})),
                ("library.partner_summary", json!(["no"])),
                ("library.add_folder", json!({})),
                ("library.register_upload", json!({"id":"copy"})),
                ("genius.analyze", json!({})),
            ] {
                replies.insert(m.into(), Outcome::Ok(v));
            }
        }
        let mut cfg = ctx.settings().get();
        cfg["partners"][id]["sync"]["mode"] = json!("all");
        cfg["partners"][id]["sync"]["window"] = json!({"start":"00:00","end":"00:00"});
        ctx.settings().set(cfg).unwrap();
        let mut jobs = partner_jobs::Jobs::default();
        partner_mirror::tick(&ctx, &mut jobs, json!({}), now() * 1000).unwrap();
        let result = tokio::time::timeout(std::time::Duration::from_secs(90), async {
            loop {
                let job = jobs.call(&ctx, "jobs", json!({})).unwrap()[0].clone();
                if matches!(job["state"].as_str(), Some("done" | "failed" | "cancelled")) {
                    break job;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(result["state"], "done", "{result}");
        assert_eq!(result["kind"], "mirror");
        assert_eq!(result["songs_done"], 1);
        let path = std::fs::read_dir(ctx.data_dir().join("received-music"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            std::fs::read(path).unwrap(),
            std::fs::read(tone.path()).unwrap()
        );
        let key = load_key(&ctx, remote_id).unwrap();
        let addr = address(&invite["address"]).unwrap();
        let cert = invite["certificate"].as_str().unwrap();
        for method in [
            "sync",
            "admin_claim",
            "control",
            "partner_admin",
            "partner_library.set_tags",
        ] {
            let packet = auth::sign(&key, remote_id, method, json!({}), now());
            assert_eq!(
                transport::send(addr, cert, packet).await.unwrap_err().code,
                ErrorCode::Denied
            );
        }
        assert_eq!(
            request(&ctx, id, "playlist_list", json!({})).await.unwrap(),
            json!([])
        );
        call(
            &a,
            "partner_set",
            json!({"id":remote_id,"sharing":"paused"}),
        )
        .await
        .unwrap();
        assert!(request(&ctx, id, "playlist_list", json!({})).await.is_err());
        call(&a, "partner_set", json!({"id":remote_id,"sharing":"on"}))
            .await
            .unwrap();
        call(&a, "partner_unpair", json!({"id":remote_id}))
            .await
            .unwrap();
        assert_eq!(call(&b, "partners", json!({})).await.unwrap(), json!([]));
        let packet = auth::sign(&key, remote_id, "partner_playlist_list", json!({}), now());
        assert_eq!(
            transport::send(addr, cert, packet).await.unwrap_err().code,
            ErrorCode::NotInstalled
        );
        assert!(call(&b, "partner_connect", invite).await.is_err());
        a.stop().await;
        b.stop().await;
    }
}
