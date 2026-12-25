use super::*;
use rusqlite::{Connection, params};
use std::{collections::HashMap, path::Path};
use web_grants::{digest, secret};

const TTL: u64 = 34_560_000;
fn db(dir: &Path) -> Result<Connection> {
    let c = Connection::open(dir.join("browser.sqlite3")).map_err(|_| failed())?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS browsers(id TEXT PRIMARY KEY,name TEXT NOT NULL,token BLOB UNIQUE NOT NULL,paired INTEGER NOT NULL,seen INTEGER NOT NULL);").map_err(|_|failed())?;
    Ok(c)
}
pub(crate) fn browser_devices(dir: &Path) -> Result<Vec<Value>> {
    let c = db(dir)?;
    let mut stmt = c
        .prepare("SELECT id,name,paired,seen FROM browsers WHERE paired>?1 ORDER BY paired")
        .map_err(|_| failed())?;
    stmt.query_map([now().saturating_sub(TTL)],|row|{
        let seen=row.get::<_,u64>(3)?;
        Ok(json!({"id":row.get::<_,String>(0)?,"name":row.get::<_,String>(1)?,"paired_at":row.get::<_,u64>(2)?,"last_seen":seen,"last_sync":seen,"role":"member","kind":"browser","media_access":true,"revoked":false}))
    }).map_err(|_|failed())?.collect::<rusqlite::Result<_>>().map_err(|_|failed())
}
pub(crate) fn revoke_browser(dir: &Path, id: &str) -> Result<()> {
    if db(dir)?
        .execute("DELETE FROM browsers WHERE id=?1", [id])
        .map_err(|_| failed())?
        == 0
    {
        return Err(denied());
    }
    Ok(())
}

struct Entry {
    id: String,
    expires: u64,
    seen: u64,
}
struct Challenge {
    digest: [u8; 32],
    expires: Instant,
    tries: u8,
}
#[derive(Default)]
pub(super) struct Browsers {
    entries: HashMap<[u8; 32], Entry>,
    challenge: Option<Challenge>,
    limits: HashMap<IpAddr, (Instant, u8)>,
}
impl Browsers {
    pub(super) fn load(dir: &Path) -> Result<Self> {
        let c = db(dir)?;
        c.execute(
            "DELETE FROM browsers WHERE paired<=?1",
            [now().saturating_sub(TTL)],
        )
        .map_err(|_| failed())?;
        let mut stmt = c
            .prepare("SELECT token,id,paired,seen FROM browsers")
            .map_err(|_| failed())?;
        let entries = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    Entry {
                        id: r.get(1)?,
                        expires: r.get::<_, u64>(2)?.saturating_add(TTL),
                        seen: r.get(3)?,
                    },
                ))
            })
            .map_err(|_| failed())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|_| failed())?;
        Ok(Self {
            entries,
            ..Self::default()
        })
    }
    pub(super) fn revoke(&mut self, id: &str) {
        self.entries.retain(|_, e| e.id != id)
    }
    pub(super) fn get(&mut self, token: &str, dir: &Path) -> Option<String> {
        let entry = self.entries.get_mut(&digest(token))?;
        let t = now();
        if entry.expires <= t {
            return None;
        }
        if t.saturating_sub(entry.seen) >= 300 {
            if db(dir)
                .ok()?
                .execute(
                    "UPDATE browsers SET seen=?1 WHERE id=?2",
                    params![t, entry.id],
                )
                .ok()?
                != 1
            {
                return None;
            }
            entry.seen = t;
        }
        Some(entry.id.clone())
    }
    pub(super) fn code(&mut self) -> Value {
        use rand::Rng;
        let code = rand::thread_rng()
            .gen_range(10_000_000..100_000_000)
            .to_string();
        self.challenge = Some(Challenge {
            digest: digest(&code),
            expires: Instant::now() + Duration::from_secs(120),
            tries: 5,
        });
        json!({"code":code,"expires_at":now()+120,"expires_in":120})
    }
    fn consume(&mut self, code: &str) -> bool {
        let Some(c) = self.challenge.as_mut() else {
            return false;
        };
        if code.is_empty() || c.tries == 0 || c.expires <= Instant::now() {
            return false;
        }
        c.tries -= 1;
        if digest(code) != c.digest {
            return false;
        }
        self.challenge = None;
        true
    }
    fn admit(&mut self, ip: IpAddr) -> bool {
        self.limits
            .retain(|_, (start, _)| start.elapsed().as_secs() < 60);
        if self.limits.len() >= 1024 && !self.limits.contains_key(&ip) {
            return false;
        }
        let count = &mut self
            .limits
            .entry(ip)
            .or_insert_with(|| (Instant::now(), 0))
            .1;
        if *count >= 5 {
            return false;
        }
        *count += 1;
        true
    }
    fn enroll(&mut self, dir: &Path, pair: Pair, direct: bool) -> Result<String> {
        let name = pair.name.trim();
        if name.is_empty()
            || name.len() > 128
            || name.chars().any(char::is_control)
            || (!direct && !self.consume(pair.code.trim()))
        {
            return Err(denied());
        }
        let t = now();
        self.entries.retain(|_, e| e.expires > t);
        if self.entries.len() >= 512 {
            return Err(denied());
        }
        let token = secret();
        let id = format!("browser:{}", secret());
        let key = digest(&token);
        db(dir)?
            .execute(
                "INSERT INTO browsers VALUES(?1,?2,?3,?4,?4)",
                params![id, name, key, t],
            )
            .map_err(|_| failed())?;
        self.entries.insert(
            key,
            Entry {
                id,
                expires: t + TTL,
                seen: t,
            },
        );
        Ok(token)
    }
}
#[derive(serde::Deserialize)]
struct Pair {
    name: String,
    #[serde(default)]
    code: String,
}
pub(super) fn form(h: &HeaderMap, direct: bool) -> Response {
    let agent = header(h, "user-agent").unwrap_or("");
    let name = ["iPhone", "iPad", "Android", "Windows", "Macintosh", "Linux"]
        .into_iter()
        .find(|v| agent.contains(v))
        .unwrap_or("Web");
    let challenge = if direct {
        ""
    } else {
        r#"<label>Server pairing code <input name="code" inputmode="numeric" autocomplete="one-time-code" required></label>"#
    };
    axum::response::Html(format!(r#"<!doctype html><meta name="referrer" content="same-origin"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Pair this device</title><form method="post" action="/web/pair"><label>Device name <input name="name" value="{name} browser" required maxlength="80"></label>{challenge}<button>Pair this device</button></form>"#)).into_response()
}
pub(super) async fn pair(site: &Site, req: axum::extract::Request, ip: IpAddr) -> Response {
    use axum::extract::FromRequest;
    if !site.browsers.lock().is_ok_and(|mut b| b.admit(ip)) {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let (parts, body) = req.into_parts();
    let Ok(Ok(data)) = timeout(Duration::from_secs(5), axum::body::to_bytes(body, 4096)).await
    else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let json = header(&parts.headers, "content-type").and_then(|v| v.split(';').next())
        == Some("application/json");
    let pair = if json {
        serde_json::from_slice::<Pair>(&data).ok()
    } else {
        axum::Form::<Pair>::from_request(hyper::Request::from_parts(parts, data.into()), &())
            .await
            .ok()
            .map(|v| v.0)
    };
    let Some(pair) = pair else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let direct = discovery::easy_pair(&site.ctx, ip);
    let Some(token) = site
        .browsers
        .lock()
        .ok()
        .and_then(|mut b| b.enroll(&site.ctx.data_dir(), pair, direct).ok())
    else {
        return (
            StatusCode::FORBIDDEN,
            "Pairing failed. Check the device name and current server pairing code.",
        )
            .into_response();
    };
    let mut reply = if json {
        axum::Json(json!({"paired":true})).into_response()
    } else {
        axum::response::Redirect::to("/").into_response()
    };
    reply.headers_mut().insert(
        header::SET_COOKIE,
        format!("amp_device={token}; Secure; HttpOnly; SameSite=Strict; Path=/; Max-Age={TTL}")
            .parse()
            .unwrap(),
    );
    reply
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair_named(code: &str) -> Pair {
        Pair {
            name: "Phone".into(),
            code: code.into(),
        }
    }
    #[test]
    fn pairing_is_rate_limited_per_address_and_codes_expire() {
        let mut b = Browsers::default();
        let addr = "192.168.0.2".parse().unwrap();
        for _ in 0..5 {
            assert!(b.admit(addr))
        }
        assert!(!b.admit(addr));
        assert!(b.admit("192.168.0.3".parse().unwrap()));
        let code = b.code();
        b.challenge.as_mut().unwrap().expires = Instant::now();
        assert!(!b.consume(code["code"].as_str().unwrap()));
        let next = b.code();
        for _ in 0..5 {
            assert!(!b.consume("bad"))
        }
        assert!(!b.consume(next["code"].as_str().unwrap()));
    }
    #[test]
    fn direct_pair_survives_restart_and_revocation_removes_access() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut b = Browsers::load(path).unwrap();
        let token = b.enroll(path, pair_named(""), true).unwrap();
        assert_eq!(token.len(), 43);
        let list = browser_devices(path).unwrap();
        assert_eq!(list.len(), 1);
        assert!(!json!(list).to_string().contains(&token));
        let id = list[0]["id"].as_str().unwrap();
        assert!(id.starts_with("browser:"));
        let mut b = Browsers::load(path).unwrap();
        assert_eq!(b.get(&token, path).as_deref(), Some(id));
        revoke_browser(path, id).unwrap();
        b.revoke(id);
        assert!(b.get(&token, path).is_none());
        assert!(Browsers::load(path).unwrap().get(&token, path).is_none());
    }
    #[tokio::test]
    async fn routed_browser_requires_same_origin_and_single_use_code() {
        let profile = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_owned());
        std::fs::create_dir_all(ctx.data_dir()).unwrap();
        let site = Site {
            ctx,
            address: "192.168.1.2:18793".parse().unwrap(),
            hostname: "test.local:18793".into(),
            grants: Default::default(),
            browsers: Default::default(),
        };
        let ip = "192.0.2.1".parse().unwrap();
        let req = |path| {
            hyper::Request::get(path)
                .header("host", &site.hostname)
                .body(axum::body::Body::empty())
                .unwrap()
        };
        assert_eq!(
            site.handle(req("/"), ip).await.status(),
            StatusCode::SEE_OTHER
        );
        assert_eq!(
            site.handle(req("/media/5"), ip).await.status(),
            StatusCode::FORBIDDEN
        );
        let post = |origin: &str, code: &str| {
            hyper::Request::post("/web/pair")
                .header("host", &site.hostname)
                .header("origin", origin)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(axum::body::Body::from(format!("name=Tablet&code={code}")))
                .unwrap()
        };
        let origin = "https://test.local:18793";
        let value = site.browsers.lock().unwrap().code();
        let code = value["code"].as_str().unwrap();
        for req in [post(origin, ""), post("https://192.168.1.2:18793", code)] {
            assert_eq!(site.handle(req, ip).await.status(), StatusCode::FORBIDDEN)
        }
        let reply = site.handle(post(origin, code), ip).await;
        assert_eq!(reply.status(), StatusCode::SEE_OTHER);
        let cookie = header(reply.headers(), "set-cookie").unwrap();
        for attr in [
            "amp_device=",
            "Secure",
            "HttpOnly",
            "SameSite=Strict",
            "Path=/",
            "Max-Age=34560000",
        ] {
            assert!(cookie.contains(attr))
        }
        assert_eq!(
            site.handle(post(origin, code), ip).await.status(),
            StatusCode::FORBIDDEN
        );
        let token = cookie
            .split(';')
            .next()
            .unwrap()
            .strip_prefix("amp_device=")
            .unwrap();
        let auth = format!("browser:{token}");
        let session = site.session(&auth, ip).unwrap();
        assert!(!session.admin);
        let request = Request {
            id: 1,
            engine: "player".parse().unwrap(),
            method: "play".into(),
            params: Value::Null,
            origin: Origin::LocalUi,
        };
        assert!(matches!(
            site.dispatch(&session, request, ip).await,
            Outcome::Error(ApiError {
                code: ErrorCode::Denied,
                ..
            })
        ));
        assert!(fake.calls.lock().unwrap().is_empty());
        site.browsers.lock().unwrap().revoke(&session.device);
        assert!(site.session(&auth, ip).is_none());
    }
}
