use super::*;
use url::Url;

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    immich: bool,
    origin: String,
    google: bool,
    allow_share: bool,
}

fn invalid() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Check the album title and HTTPS share link.",
    )
}

fn https(text: &str) -> Result<Url, ApiError> {
    if text.len() > 2048
        || !text.starts_with("https://")
        || text.contains(['\\', '@', '#'])
        || text.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid());
    }
    let url = Url::parse(text).map_err(|_| invalid())?;
    if !url.username().is_empty() || url.password().is_some() || url.host_str().is_none() {
        return Err(invalid());
    }
    Ok(url)
}

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl Settings {
    fn provider(&self, url: &Url) -> Result<&'static str, ApiError> {
        let shared = url.path().strip_prefix("/share/").is_some_and(token);
        if self.immich
            && url.origin().ascii_serialization() == self.origin
            && shared
            && url.query().is_none()
        {
            return Ok("immich");
        }
        if self.google && url.port().is_none() {
            let query_ok = url
                .query_pairs()
                .all(|(k, v)| matches!(k.as_ref(), "key" | "pli" | "usp") && token(&v));
            match url.host_str() {
                Some("photos.app.goo.gl") if query_ok && token(&url.path()[1..]) => {
                    return Ok("google");
                }
                Some("photos.google.com") if query_ok && shared => return Ok("google"),
                _ => {}
            }
        }
        Err(invalid())
    }
}

pub(super) fn handle(
    db: &Connection,
    actor: &Profile,
    method: &str,
    input: Value,
) -> Result<Value, ApiError> {
    if actor.child {
        return Err(denied());
    }
    if method == "integrations" && !input.is_null() && input != json!({}) {
        if !actor.admin {
            return Err(denied());
        }
        let mut s: Settings = serde_json::from_value(input).map_err(|_| invalid())?;
        if s.immich || !s.origin.is_empty() {
            let url = https(&s.origin)?;
            if url.path() != "/" || url.query().is_some() {
                return Err(invalid());
            }
            s.origin = url.origin().ascii_serialization();
        }
        db.execute(
            "UPDATE integrations SET immich=?,origin=?,google=?,allow_share=? WHERE id=1",
            params![s.immich, s.origin, s.google, s.allow_share],
        )
        .map_err(failed)?;
        return Ok(json!(s));
    }
    let s = db
        .query_row(
            "SELECT immich,origin,google,allow_share FROM integrations WHERE id=1",
            [],
            |row| {
                Ok(Settings {
                    immich: row.get(0)?,
                    origin: row.get(1)?,
                    google: row.get(2)?,
                    allow_share: row.get(3)?,
                })
            },
        )
        .map_err(failed)?;
    match method {
        "integrations" => Ok(json!(s)),
        "albums" => {
            let mut query=db.prepare(
                "SELECT id,title,url,provider,owner,created FROM albums
                 WHERE id>? AND ((? AND provider='immich' AND origin=?) OR (? AND provider='google'))
                 ORDER BY id LIMIT 100"
            ).map_err(failed)?;
            let after = input["after"].as_i64().unwrap_or(0);
            let albums = query
                .query_map(params![after, s.immich, s.origin, s.google], |row| {
                    Ok(json!({
                        "id":row.get::<_,i64>(0)?,
                        "title":row.get::<_,String>(1)?,
                        "url":row.get::<_,String>(2)?,
                        "provider":row.get::<_,String>(3)?,
                        "owner":row.get::<_,String>(4)?,
                        "created":row.get::<_,i64>(5)?
                    }))
                })
                .map_err(failed)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(failed)?;
            Ok(json!({"albums":albums}))
        }
        "album_add" if actor.admin || s.allow_share => {
            let title = input["title"].as_str().ok_or_else(invalid)?.trim();
            if title.is_empty() || title.len() > 200 || title.chars().any(char::is_control) {
                return Err(invalid());
            }
            let url = https(input["url"].as_str().ok_or_else(invalid)?)?;
            let provider = s.provider(&url)?;
            db.execute(
                "INSERT INTO albums(owner,title,url,provider,origin) VALUES(?,?,?,?,?)",
                params![
                    actor.id,
                    title,
                    url.as_str(),
                    provider,
                    url.origin().ascii_serialization()
                ],
            )
            .map_err(failed)?;
            Ok(json!({"id":db.last_insert_rowid()}))
        }
        "album_remove" => {
            let id = input["id"].as_i64().ok_or_else(invalid)?;
            let count = db
                .execute(
                    "DELETE FROM albums WHERE id=? AND (owner=? OR ?)",
                    params![id, actor.id, actor.admin],
                )
                .map_err(failed)?;
            if count == 0 {
                return Err(denied());
            }
            Ok(json!({"ok":true}))
        }
        _ => Err(denied()),
    }
}
