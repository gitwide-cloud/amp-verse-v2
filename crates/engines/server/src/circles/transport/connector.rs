//! No startup or UI hooks. An enrolled Circles actor must explicitly opt in
//! and supply its existing local repository binding and member identity.
use super::{Ctx, Result, SigningKey, Value, VerifyingKey, bad, denied, github, identifier, open};
use reqwest::{
    Client, Request, Response,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue},
};
use rusqlite::params;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_RESPONSE: usize = 8 * 1024 * 1024;

fn repo_name(name: &str) -> Result<String> {
    let (owner, repo) = name.split_once('/').ok_or_else(bad)?;
    if owner.is_empty()
        || owner.len() > 39
        || owner.starts_with('-')
        || owner.ends_with('-')
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || repo.is_empty()
        || repo.len() > 100
        || repo.starts_with('.')
        || repo.ends_with('.')
        || !repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(bad());
    }
    Ok(name.to_ascii_lowercase())
}

fn route_allowed(method: &str, route: &str) -> bool {
    let hash = |s: &str| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit());
    match method {
        "GET" => {
            matches!(route, "" | "commits/main")
                || route.strip_prefix("git/blobs/").is_some_and(hash)
                || route
                    .strip_prefix("git/trees/")
                    .and_then(|s| s.strip_suffix("?recursive=1"))
                    .is_some_and(hash)
        }
        "POST" => matches!(route, "git/trees" | "git/commits"),
        "PATCH" => route == "git/refs/heads/main",
        _ => false,
    }
}

fn clock() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn limited() -> amp_engine_sdk::ApiError {
    amp_engine_sdk::ApiError::new(
        amp_engine_sdk::ErrorCode::RateLimited,
        "Circle sync is paused. Try again later.",
    )
}

struct Budget {
    db: rusqlite::Connection,
    circle: String,
}
impl Budget {
    fn reserve(&mut self, now: i64) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| denied())?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS circle_requests(circle TEXT NOT NULL, at INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS circle_backoff(circle TEXT PRIMARY KEY, until_time INTEGER NOT NULL);").map_err(|_|denied())?;
        tx.execute("DELETE FROM circle_requests WHERE at<=?", [now - 3600])
            .map_err(|_| denied())?;
        let paused:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM circle_backoff WHERE circle=?1 AND until_time>?2) OR (SELECT COUNT(*) FROM circle_requests WHERE circle=?1)>=600",params![self.circle,now],|r|r.get(0)).map_err(|_|denied())?;
        if paused {
            return Err(limited());
        }
        tx.execute(
            "INSERT INTO circle_requests VALUES(?,?)",
            params![self.circle, now],
        )
        .map_err(|_| denied())?;
        tx.commit().map_err(|_| denied())
    }
    fn pause(&self, now: i64, response: &Response) -> Result<()> {
        let seconds = |key: &str| {
            response
                .headers()
                .get(key)?
                .to_str()
                .ok()?
                .parse::<i64>()
                .ok()
        };
        let until = now
            .saturating_add(seconds("retry-after").unwrap_or(60).max(1))
            .max(seconds("x-ratelimit-reset").unwrap_or(0));
        self.db.execute("INSERT INTO circle_backoff VALUES(?,?) ON CONFLICT(circle) DO UPDATE SET until_time=MAX(until_time,excluded.until_time)",params![self.circle,until]).map_err(|_|denied())?;
        Ok(())
    }
}

#[async_trait::async_trait]
trait SendRequest: Send {
    async fn send(&mut self, r: Request) -> Result<Response>;
}
#[async_trait::async_trait]
impl SendRequest for Client {
    async fn send(&mut self, r: Request) -> Result<Response> {
        self.execute(r).await.map_err(|_| denied())
    }
}

struct Channel<T> {
    repo: String,
    authorization: HeaderValue,
    budget: Budget,
    sender: T,
}

impl<T> Channel<T> {
    fn new(repo: &str, token: &str, budget: Budget, sender: T) -> Result<Self> {
        if token.is_empty() || token.bytes().any(|b| !b.is_ascii_graphic()) {
            return Err(denied());
        }
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| denied())?;
        authorization.set_sensitive(true);
        Ok(Self {
            repo: repo_name(repo)?,
            authorization,
            budget,
            sender,
        })
    }
}

#[async_trait::async_trait]
impl<T: SendRequest> github::Repository for Channel<T> {
    async fn request(&mut self, method: &str, route: &str, body: Value) -> Result<Option<Value>> {
        if !route_allowed(method, route) {
            return Err(denied());
        }
        let suffix = if route.is_empty() {
            String::new()
        } else {
            format!("/{route}")
        };
        let url = reqwest::Url::parse(&format!(
            "https://api.github.com/repos/{}{suffix}",
            self.repo
        ))
        .map_err(|_| denied())?;
        let mut req = Request::new(method.parse().map_err(|_| bad())?, url);
        req.headers_mut()
            .insert(AUTHORIZATION, self.authorization.clone());
        if method != "GET" {
            req.headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            *req.body_mut() = Some(serde_json::to_vec(&body).map_err(|_| bad())?.into());
        }
        self.budget.reserve(clock())?;
        let mut response = self.sender.send(req).await?;
        match response.status().as_u16() {
            403 | 429 => {
                self.budget.pause(clock(), &response)?;
                return Err(limited());
            }
            409 | 422 if method == "PATCH" => return Ok(None),
            200 | 201 => {}
            _ => return Err(denied()),
        }
        let cap = if route.starts_with("git/blobs/") {
            2 * super::MAX_DOCUMENT
        } else {
            MAX_RESPONSE
        };
        if response.content_length().is_some_and(|n| n > cap as u64) {
            return Err(bad());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| denied())? {
            if chunk.len() > cap - bytes.len() {
                return Err(bad());
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
        if route.is_empty()
            && (value["private"] != true
                || value["full_name"]
                    .as_str()
                    .is_none_or(|s| !s.eq_ignore_ascii_case(&self.repo)))
        {
            return Err(denied());
        }
        Ok(Some(value))
    }
}

pub struct Connector(Channel<Client>);
impl Connector {
    /// Call only with a trusted local enrollment record. Never use a caller-supplied
    /// URL or reuse the host's personal GitHub login or partner credentials.
    pub async fn open_enrolled(
        ctx: &Ctx,
        circle: &str,
        repository: &str,
        enabled: bool,
    ) -> Result<Self> {
        if !enabled || !identifier(circle) {
            return Err(denied());
        }
        let repo = repo_name(repository)?;
        let db = open(ctx)?;
        super::super::get(&db, circle)?;
        let account = format!("circle-{repo}");
        let token = tokio::task::spawn_blocking(move || {
            keyring::Entry::new("cloud.gitwide.ampverse.v2", &account)
                .and_then(|entry| entry.get_password())
                .map_err(|_| denied())
        })
        .await
        .map_err(|_| denied())??;
        let client = Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("AMP-Verse-Circles")
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| denied())?;
        Ok(Self(Channel::new(
            &repo,
            &token,
            Budget {
                db,
                circle: circle.into(),
            },
            client,
        )?))
    }

    pub async fn read(&mut self, member: &str, pin: &VerifyingKey) -> Result<Vec<Value>> {
        let circle = self.0.budget.circle.clone();
        github::read(&mut self.0, &circle, member, pin).await
    }

    pub async fn publish(&mut self, ctx: &Ctx, key: &SigningKey) -> Result<()> {
        let circle = self.0.budget.circle.clone();
        github::publish(&mut self.0, ctx, &circle, key).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use github::Repository;
    struct Fake(u16);
    #[async_trait::async_trait]
    impl SendRequest for Fake {
        async fn send(&mut self, r: Request) -> Result<Response> {
            assert_eq!(
                r.url().as_str(),
                "https://api.github.com/repos/example/demo"
            );
            assert!(r.headers()[AUTHORIZATION].is_sensitive());
            Ok(axum::http::Response::builder()
                .status(self.0)
                .header("retry-after", "200")
                .body(reqwest::Body::from(
                    r#"{"private":true,"full_name":"Example/Demo"}"#,
                ))
                .unwrap()
                .into())
        }
    }
    fn budget() -> Budget {
        Budget {
            db: rusqlite::Connection::open_in_memory().unwrap(),
            circle: "test".into(),
        }
    }
    #[tokio::test]
    async fn only_pinned_repo_routes_and_no_redirects() {
        for name in [
            "test/a/b",
            "foo/..",
            "a/b?query",
            "user@host/repo",
            "https://github.com/test/demo",
        ] {
            assert!(repo_name(name).is_err());
        }
        let mut channel = Channel::new("Example/Demo", "fixture", budget(), Fake(200)).unwrap();
        assert!(
            channel
                .request("GET", "", Value::Null)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            channel
                .request("GET", "../secrets", Value::Null)
                .await
                .is_err()
        );
        assert!(
            channel
                .request("POST", "issues", Value::Null)
                .await
                .is_err()
        );
        channel.sender = Fake(302);
        assert!(channel.request("GET", "", Value::Null).await.is_err());
        channel.sender = Fake(429);
        assert!(channel.request("GET", "", Value::Null).await.is_err());
        channel.sender = Fake(200);
        assert!(channel.request("GET", "", Value::Null).await.is_err());
    }
    #[test]
    fn rolling_budget_survives_new_channel() {
        let mut b = budget();
        for _ in 0..600 {
            b.reserve(10000).unwrap();
        }
        assert!(b.reserve(13599).is_err());
        b.reserve(13600).unwrap();
    }
}
