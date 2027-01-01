//! An authorized AMP range can be served by the client's own Jellyfin account.
//! A handoff carries a mapped path digest, never a token, URL or filesystem path.
use super::*;
use reqwest::{Client, Url, header};
use std::time::Duration;

pub(super) struct Session {
    http: Client,
    base: String,
    authorization: header::HeaderValue,
    user: String,
    unavailable: std::collections::HashSet<String>,
    items: std::collections::HashMap<String, String>,
}

fn normalized(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let path = if let Some(rest) = path.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else if let Some(rest) = path.strip_prefix("//?/") {
        rest.to_owned()
    } else {
        path
    };
    let path = path.trim_end_matches('/');
    let absolute = path.starts_with('/')
        || (path.as_bytes().first()?.is_ascii_alphabetic() && path.get(1..3) == Some(":/"));
    if !absolute
        || path.is_empty()
        || path.len() > 4096
        || path.chars().any(char::is_control)
        || path
            .trim_start_matches('/')
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    Some(path.to_owned())
}

pub(super) fn ticket(mapping: &Value, song: &Value, offset: u64) -> Option<Value> {
    if !song["variant"].is_null() && song["variant"] != "original" {
        return None;
    }
    let root = normalized(mapping["amp_root"].as_str()?)?;
    let destination = normalized(mapping["jellyfin_root"].as_str()?)?;
    let path = normalized(song["path"].as_str()?)?;
    let prefix = path.get(..root.len())?;
    let windows = root.starts_with("//") || !root.starts_with('/');
    if prefix != root && !(windows && prefix.eq_ignore_ascii_case(&root)) {
        return None;
    }
    let relative = path.get(root.len()..)?.strip_prefix('/')?;
    let digest = dj_identity("jellyfin", &format!("{destination}/{relative}"));
    let length = song["size"].as_u64()?;
    let title = song["title"].as_str()?.trim();
    if length == 0 || offset > length || title.is_empty() || title.len() > 400 {
        return None;
    }
    Some(
        json!({"jellyfin":digest,"title":title,"length":length,"offset":offset,"variant":"original","data":""}),
    )
}

fn base_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url.as_str().trim_end_matches('/').to_owned())
}

fn identifier(id: &Value) -> Option<&str> {
    id.as_str().filter(|s| {
        (1..=96).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')
    })
}

async fn bounded(mut response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    if !response.status().is_success()
        || response.content_length().is_some_and(|n| n > limit as u64)
    {
        return None;
    }
    let mut data = Vec::new();
    while let Some(part) = response.chunk().await.ok()? {
        if part.len() > limit - data.len() {
            return None;
        }
        data.extend_from_slice(&part);
    }
    Some(data)
}

fn matching_item(rows: &Value, digest: &str) -> Option<String> {
    let mut items = rows["Items"].as_array()?.iter().filter(|row| {
        row["Type"] == "Audio"
            && row["Path"]
                .as_str()
                .and_then(normalized)
                .is_some_and(|path| dj_identity("jellyfin", &path) == digest)
    });
    let item = items.next()?;
    if items.next().is_some() {
        return None;
    }
    Some(identifier(&item["Id"])?.to_owned())
}

impl Session {
    async fn login(p: &Value, device: &str) -> Option<Self> {
        let base = base_url(p["url"].as_str()?)?;
        let username = p["username"].as_str()?.trim();
        let password = p["password"].as_str()?;
        if username.is_empty() || username.len() > 256 || password.len() > 4096 {
            return None;
        }
        let http = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(4));
        #[cfg(target_os = "android")]
        let http = {
            let roots = tokio::task::spawn_blocking(|| {
                for dir in [
                    "/apex/com.android.conscrypt/cacerts",
                    "/system/etc/security/cacerts",
                ] {
                    let Ok(files) = std::fs::read_dir(dir) else {
                        continue;
                    };
                    let certs: Vec<_> = files
                        .flatten()
                        .take(512)
                        .filter_map(|file| {
                            reqwest::Certificate::from_pem(&std::fs::read(file.path()).ok()?).ok()
                        })
                        .collect();
                    if !certs.is_empty() {
                        return Some(certs);
                    }
                }
                None
            })
            .await
            .ok()??;
            http.tls_certs_only(roots)
        };
        let http = http.build().ok()?;
        let auth = format!(
            r#"MediaBrowser Client="AMP Verse", Device="AMP Verse", DeviceId="{}", Version="2.0""#,
            dj_identity("device", device)
        );
        let response = http
            .post(format!("{base}/Users/AuthenticateByName"))
            .header(header::AUTHORIZATION, &auth)
            .header(header::CONTENT_TYPE, "application/json")
            .body(json!({"Username":username,"Pw":password}).to_string())
            .send()
            .await
            .ok()?;
        let data: Value = serde_json::from_slice(&bounded(response, 128 * 1024).await?).ok()?;
        let user = identifier(&data["User"]["Id"])?.to_owned();
        let token = identifier(&data["AccessToken"])?;
        let mut authorization =
            header::HeaderValue::from_str(&format!(r#"{auth}, Token="{token}""#)).ok()?;
        authorization.set_sensitive(true);
        Some(Self {
            http,
            base,
            user,
            authorization,
            items: Default::default(),
            unavailable: Default::default(),
        })
    }

    async fn read(&mut self, t: &Value, bytes: u64) -> Option<Value> {
        let key = t["jellyfin"].as_str()?;
        let offset = t["offset"].as_u64()?;
        let length = t["length"].as_u64()?;
        let count = length.checked_sub(offset)?.min(bytes.clamp(16384, 262144));
        if count == 0 {
            return Some(json!({"data":"","offset":offset,"length":length,"variant":"original"}));
        }
        let id = if let Some(id) = self.items.get(key) {
            id.clone()
        } else {
            let mut search = Url::parse(&format!("{}/Items", self.base)).ok()?;
            search.query_pairs_mut().extend_pairs([
                ("UserId", self.user.as_str()),
                ("Recursive", "true"),
                ("IncludeItemTypes", "Audio"),
                ("Fields", "Path"),
                ("SearchTerm", t["title"].as_str()?),
                ("Limit", "100"),
            ]);
            let response = self
                .http
                .get(search)
                .header(header::AUTHORIZATION, self.authorization.clone())
                .send()
                .await
                .ok()?;
            let data: Value =
                serde_json::from_slice(&bounded(response, 1024 * 1024).await?).ok()?;
            let id = matching_item(&data, key)?;
            if self.items.len() >= 256 {
                self.items.clear();
            }
            self.items.insert(key.to_owned(), id.clone());
            id
        };
        let end = offset + count - 1;
        let response = self
            .http
            .get(format!("{}/Audio/{id}/stream?static=true", self.base))
            .header(header::AUTHORIZATION, self.authorization.clone())
            .header(header::RANGE, format!("bytes={offset}-{end}"))
            .header(header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .ok()?;
        if response.status() != reqwest::StatusCode::PARTIAL_CONTENT
            || response
                .headers()
                .get(header::CONTENT_RANGE)?
                .to_str()
                .ok()?
                != format!("bytes {offset}-{end}/{length}")
        {
            return None;
        }
        let data = bounded(response, count as usize).await?;
        if data.len() != count as usize {
            return None;
        }
        Some(
            json!({"offset":offset,"length":length,"data":STANDARD.encode(data),"variant":"original"}),
        )
    }
}

impl Server {
    pub(super) async fn jellyfin_settings(
        &mut self,
        ctx: &Ctx,
        method: &str,
        p: Value,
    ) -> Result<Value> {
        match method {
            "jellyfin_mapping" if self.host => {
                let root = p["amp_root"].as_str().ok_or_else(bad)?;
                let destination = p["jellyfin_root"].as_str().ok_or_else(bad)?;
                let mut settings = ctx.settings().get();
                settings["jellyfin"] = if root.is_empty() && destination.is_empty() {
                    Value::Null
                } else {
                    json!({"amp_root":normalized(root).ok_or_else(bad)?,
                           "jellyfin_root":normalized(destination).ok_or_else(bad)?})
                };
                ctx.settings().set(settings)?;
            }
            "jellyfin_login" if !self.host => {
                let info = self.peer.as_ref().ok_or_else(denied)?;
                if ctx.settings().get()["metadata_revoked"] == true {
                    return Err(denied());
                }
                let session=Session::login(&p,&info.device).await.ok_or_else(||ApiError::new(
                    ErrorCode::Failed,"Could not sign in to Jellyfin. Check the HTTPS server address and account."))?;
                self.delivery.jellyfin = Some(session);
            }
            "jellyfin_logout" if !self.host => {
                if let Some(session) = self.delivery.jellyfin.take() {
                    let _ = session
                        .http
                        .post(format!("{}/Sessions/Logout", session.base))
                        .header(header::AUTHORIZATION, session.authorization)
                        .timeout(Duration::from_secs(2))
                        .send()
                        .await;
                }
            }
            "jellyfin_status" => {}
            _ => return Err(denied()),
        }
        let cfg = ctx.settings().get();
        let map = if self.host {
            &cfg["jellyfin"]
        } else {
            &Value::Null
        };
        Ok(json!({"host":self.host,"paired":self.peer.is_some(),
            "amp_root":map["amp_root"].as_str().unwrap_or_default(),
            "jellyfin_root":map["jellyfin_root"].as_str().unwrap_or_default(),
            "connected":self.delivery.jellyfin.is_some(),
            "url":self.delivery.jellyfin.as_ref().map_or("",|s|s.base.as_str())}))
    }

    async fn authorized_range(&mut self, ctx: &Ctx, params: Value) -> Result<Value> {
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        let key = self.key.as_ref().ok_or_else(denied)?;
        let packet = auth::sign(key, &peer.device, "stream", params.clone(), now());
        match self
            .delivery
            .media
            .read(peer.address, &peer.certificate, &packet)
            .await?
        {
            Some(reply) => Ok(reply),
            None => {
                let packet = auth::sign(key, &peer.device, "stream", params, now());
                transport::send_paired_preferred(
                    ctx,
                    peer,
                    packet,
                    &mut self.delivery.media.alternate,
                )
                .await
            }
        }
    }

    pub(super) async fn delivery(&mut self, ctx: &Ctx, mut params: Value) -> Result<Value> {
        if self.delivery.jellyfin.is_none()
            || params["require_opus"] == true
            || params["playback"] != true
            || (!params["variant"].is_null() && params["variant"] != "original")
        {
            return self.authorized_range(ctx, params).await;
        }
        let id = params["id"].as_str().ok_or_else(bad)?.to_owned();
        if let Some(session) = &mut self.delivery.jellyfin {
            if params["offset"] == 0 {
                session.unavailable.remove(&id);
            } else if session.unavailable.contains(&id) {
                return self.authorized_range(ctx, params).await;
            }
        }
        params["jellyfin"] = json!(true);
        let ticket = self.authorized_range(ctx, params.clone()).await?;
        if ticket.get("jellyfin").is_none() {
            return Ok(ticket);
        }
        if let Some(session) = &mut self.delivery.jellyfin
            && let Ok(Some(mut data)) = tokio::time::timeout(
                Duration::from_millis(2000),
                session.read(&ticket, params["bytes"].as_u64().unwrap_or(262144)),
            )
            .await
        {
            if ticket["track"].is_object() {
                data["track"] = ticket["track"].clone();
            }
            return Ok(data);
        }
        // Server rechecks authorization on fallback. Keep byte offsets pinned to the original.
        if let Some(session) = &mut self.delivery.jellyfin {
            if session.unavailable.len() >= 256 {
                session.unavailable.clear();
            }
            session.unavailable.insert(id);
            if let Some(key) = ticket["jellyfin"].as_str() {
                session.items.remove(key);
            }
        }
        params["jellyfin"] = json!(false);
        if params["offset"] != 0 {
            params["variant"] = json!("original");
        }
        self.authorized_range(ctx, params).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mapping() -> Value {
        json!({"amp_root":r"\\NAS\Public\Plex\Music","jellyfin_root":"/data/music"})
    }
    fn song() -> Value {
        json!({"path":r"\\nas\public\plex\music\Artist\Song.mp3","size":10,"title":"Song"})
    }
    #[test]
    fn mapped_track_requires_exact_path_with_no_path_disclosure() {
        let t = ticket(&mapping(), &song(), 2).unwrap();
        assert!(!t.to_string().contains("Artist"));
        let rows = json!({"Items":[{"Id":"ab","Type":"Audio","Path":"/data/music/Other/Song.mp3"},
            {"Id":"cd","Type":"Audio","Path":"/data/music/Artist/Song.mp3"}]});
        assert_eq!(
            matching_item(&rows, t["jellyfin"].as_str().unwrap()).as_deref(),
            Some("cd")
        );
        let mut v = song();
        v["path"] = json!(r"\\?\UNC\NAS\Public\Plex\Music\Artist\Song.mp3");
        assert_eq!(ticket(&mapping(), &v, 2).unwrap(), t);
        for p in [
            r"\\NAS\Public\Plex\MusicVideos\Song.mp3",
            r"\\NAS\Public\Plex\Music\..\Secret\Song.mp3",
        ] {
            v["path"] = json!(p);
            assert!(ticket(&mapping(), &v, 0).is_none());
        }
        assert!(ticket(&mapping(), &song(), 11).is_none());
        let mut compact = song();
        compact["variant"] = json!("mp3-abc");
        assert!(ticket(&mapping(), &compact, 0).is_none());
        for url in [
            "http://example.org",
            "https://user@example.org",
            "https://example.org/?token=bad",
            "https://example.org/#token",
        ] {
            assert!(base_url(url).is_none());
        }
        assert_eq!(
            base_url("https://example.org/jellyfin/").unwrap(),
            "https://example.org/jellyfin"
        );
    }

    #[tokio::test]
    async fn native_permissions_precede_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), dir.path().into());
        ctx.settings().set(json!({"jellyfin":mapping()})).unwrap();
        let request = json!({"id":"song","playback":true,"jellyfin":true,"offset":2});
        let limits = json!({"max_rating":"child"});
        fake.replies
            .lock()
            .unwrap()
            .insert("library.song".into(), Outcome::Error(denied()));
        assert_eq!(
            stream_for(&ctx, request.clone(), limits.clone())
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        assert_eq!(
            fake.calls.lock().unwrap().last().unwrap().params["_limits"],
            limits
        );
        fake.replies
            .lock()
            .unwrap()
            .insert("library.song".into(), Outcome::Ok(song()));
        let reply = stream_for(&ctx, request, limits).await.unwrap();
        assert!(reply["jellyfin"].is_string());
        assert_eq!(reply["data"], "");
    }

    #[tokio::test]
    async fn direct_route_reads_exact_original_byte_range() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut session = Session {
            base: format!("http://{}", listener.local_addr().unwrap()),
            http: Client::builder().no_proxy().build().unwrap(),
            authorization: header::HeaderValue::from_static("test"),
            user: "aa".into(),
            items: Default::default(),
            unavailable: Default::default(),
        };
        let server = tokio::spawn(async move {
            for body in [
                r#"{"Items":[{"Id":"cd","Type":"Audio","Path":"/data/music/Artist/Song.mp3"}]}"#,
                "23456789",
            ] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    assert!(stream.read_line(&mut request).await.unwrap() > 0);
                }
                assert!(request.to_lowercase().contains("authorization: test"));
                let status = if body.starts_with('{') {
                    assert!(request.starts_with("GET /Items?"));
                    "200 OK"
                } else {
                    assert!(request.starts_with("GET /Audio/cd/stream?static=true "));
                    assert!(request.to_lowercase().contains("range: bytes=2-9"));
                    "206 Partial Content\r\nContent-Range: bytes 2-9/10"
                };
                stream.get_mut().write_all(format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let t = ticket(&mapping(), &song(), 2).unwrap();
        let result = session.read(&t, 16384).await.unwrap();
        server.await.unwrap();
        assert_eq!(
            result,
            json!({"offset":2,"length":10,"data":STANDARD.encode(b"23456789"),"variant":"original"})
        );
    }
}
