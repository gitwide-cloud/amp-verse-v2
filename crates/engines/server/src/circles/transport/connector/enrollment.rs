//! Local actor only. Never accept these arguments over Core, from a URL or
//! from a remote Circle member. Nothing schedules sync on enrollment.
use super::github::Repository;
use super::*;
use rusqlite::{Connection, OptionalExtension};

trait Vault {
    fn load(&self, account: &str) -> Result<Option<Vec<u8>>>;
    fn write(&self, account: &str, bytes: &[u8]) -> Result<()>;
    fn remove(&self, account: &str) -> Result<()>;
}

struct OsVault;
fn entry(account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("cloud.gitwide.ampverse.v2", account).map_err(|_| denied())
}
impl Vault for OsVault {
    fn load(&self, account: &str) -> Result<Option<Vec<u8>>> {
        match entry(account)?.get_secret() {
            Ok(data) => Ok(Some(data)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(denied()),
        }
    }
    fn write(&self, account: &str, bytes: &[u8]) -> Result<()> {
        entry(account)?.set_secret(bytes).map_err(|_| denied())
    }
    fn remove(&self, account: &str) -> Result<()> {
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(denied()),
        }
    }
}

fn account(repository: &str) -> String {
    format!("circle-{repository}")
}
fn schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS circle_enrollment(
        circle TEXT PRIMARY KEY REFERENCES circles(id) ON DELETE RESTRICT,
        repository TEXT NOT NULL UNIQUE, repository_id INTEGER NOT NULL UNIQUE,
        member TEXT NOT NULL, public_key BLOB NOT NULL, revoked INTEGER NOT NULL DEFAULT 0
    )",
    )
    .map_err(|_| denied())
}

struct Binding {
    repository: String,
    repository_id: i64,
    member: String,
    public_key: [u8; 32],
    revoked: bool,
}
fn binding(db: &Connection, circle: &str) -> Result<Option<Binding>> {
    schema(db)?;
    db.query_row("SELECT repository,repository_id,member,public_key,revoked FROM circle_enrollment WHERE circle=?",
        [circle],|row|Ok(Binding{repository:row.get(0)?,repository_id:row.get(1)?,member:row.get(2)?,public_key:row.get(3)?,revoked:row.get(4)?}))
        .optional().map_err(|_|denied())
}

// One vault item per private repo. Bind the credential to this exact local
// circle, member, repository identity and signing key before using or deleting it.
fn prefix(circle: &str, b: &Binding) -> Vec<u8> {
    format!(
        "amp-circle-v1\n{circle}\n{}\n{}\n{}\n",
        b.member, b.repository, b.repository_id
    )
    .into_bytes()
}
fn decode(circle: &str, b: &Binding, raw: &[u8]) -> Result<(SigningKey, String)> {
    let body = raw
        .strip_prefix(prefix(circle, b).as_slice())
        .ok_or_else(denied)?;
    let (secret, token) = body.split_at_checked(32).ok_or_else(denied)?;
    let key = SigningKey::from_bytes(secret.try_into().map_err(|_| denied())?);
    if key.verifying_key().to_bytes() != b.public_key {
        return Err(denied());
    }
    Ok((
        key,
        std::str::from_utf8(token).map_err(|_| denied())?.to_owned(),
    ))
}

fn store(
    db: &mut Connection,
    circle: &str,
    b: Binding,
    key: &SigningKey,
    token: &str,
    vault: &impl Vault,
) -> Result<()> {
    schema(db)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| denied())?;
    let account = account(&b.repository);
    if vault.load(&account)?.is_some() {
        return Err(denied());
    }
    let changed = tx
        .execute(
            "INSERT INTO circle_enrollment(circle,repository,repository_id,member,public_key)
        SELECT id,?1,?2,owner,?3 FROM circles WHERE id=?4 AND owner=?5",
            params![
                b.repository,
                b.repository_id,
                b.public_key,
                circle,
                b.member
            ],
        )
        .map_err(|_| denied())?;
    if changed != 1 {
        return Err(denied());
    }
    let mut bytes = prefix(circle, &b);
    bytes.extend_from_slice(&key.to_bytes());
    bytes.extend_from_slice(token.as_bytes());
    vault.write(&account, &bytes)?;
    if tx.commit().is_err() {
        vault.remove(&account)?;
        return Err(denied());
    }
    Ok(())
}

fn detach(db: &Connection, circle: &str, vault: &impl Vault) -> Result<()> {
    let Some(b) = binding(db, circle)? else {
        return Ok(());
    };
    db.execute(
        "UPDATE circle_enrollment SET revoked=1 WHERE circle=?",
        [circle],
    )
    .map_err(|_| denied())?;
    let account = account(&b.repository);
    if let Some(raw) = vault.load(&account)? {
        decode(circle, &b, &raw)?;
        vault.remove(&account)?;
    }
    db.execute("DELETE FROM circle_enrollment WHERE circle=?", [circle])
        .map_err(|_| denied())?;
    Ok(())
}
pub(crate) fn forget(db: &Connection, circle: &str) -> Result<()> {
    detach(db, circle, &OsVault)
}

pub(super) fn active(db: &Connection, circle: &str, repo: &str, id: i64) -> Result<()> {
    binding(db, circle)?
        .filter(|b| !b.revoked && b.repository == repo && b.repository_id == id)
        .map(|_| ())
        .ok_or_else(denied)
}
pub(super) fn load(db: &Connection, circle: &str) -> Result<(String, i64, SigningKey, String)> {
    restore(db, circle, &OsVault)
}
fn restore(
    db: &Connection,
    circle: &str,
    vault: &impl Vault,
) -> Result<(String, i64, SigningKey, String)> {
    let b = binding(db, circle)?
        .filter(|v| !v.revoked)
        .ok_or_else(denied)?;
    if super::super::super::get(db, circle)?["members"][0]["id"] != b.member {
        return Err(denied());
    }
    let raw = vault.load(&account(&b.repository))?.ok_or_else(denied)?;
    let (key, token) = decode(circle, &b, &raw)?;
    Ok((b.repository, b.repository_id, key, token))
}

async fn verify<T: SendRequest>(
    channel: &mut Channel<T>,
    member: String,
    key: &SigningKey,
) -> Result<Binding> {
    let data = channel
        .request("GET", "", Value::Null)
        .await?
        .ok_or_else(denied)?;
    if data["permissions"]["push"] != true
        || data["archived"] != false
        || data["default_branch"] != "main"
    {
        return Err(denied());
    }
    let repository_id = data["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(denied)?;
    Ok(Binding {
        repository: channel.repo.clone(),
        repository_id,
        member,
        public_key: key.verifying_key().to_bytes(),
        revoked: false,
    })
}

/// Local host only. The token must come straight from an explicit credential
/// prompt. No remote changes occur. A successful call returns the public key.
pub async fn enroll(
    ctx: &Ctx,
    circle: &str,
    repository: &str,
    token: String,
    consent: bool,
) -> Result<VerifyingKey> {
    if !consent || !identifier(circle) {
        return Err(denied());
    }
    let db = open(ctx)?;
    if binding(&db, circle)?.is_some() {
        return Err(denied());
    }
    let member = super::super::super::get(&db, circle)?["members"][0]["id"]
        .as_str()
        .filter(|s| identifier(s))
        .ok_or_else(denied)?
        .to_owned();
    let mut channel = Channel::new(
        repository,
        &token,
        Budget {
            db,
            circle: circle.into(),
        },
        client()?,
    )?;
    let key = crate::auth::device_key()?;
    let verified = verify(&mut channel, member, &key).await?;
    let public = key.verifying_key();
    let Budget { mut db, circle } = channel.budget;
    tokio::task::spawn_blocking(move || store(&mut db, &circle, verified, &key, &token, &OsVault))
        .await
        .map_err(|_| denied())??;
    Ok(public)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;
    use std::sync::Arc;
    #[derive(Default)]
    struct Fake {
        item: RefCell<Option<Vec<u8>>>,
        fail: bool,
    }
    impl Vault for Fake {
        fn load(&self, _: &str) -> Result<Option<Vec<u8>>> {
            Ok(self.item.borrow().clone())
        }
        fn write(&self, _: &str, data: &[u8]) -> Result<()> {
            if self.fail {
                return Err(denied());
            }
            self.item.replace(Some(data.to_vec()));
            Ok(())
        }
        fn remove(&self, _: &str) -> Result<()> {
            if self.fail {
                return Err(denied());
            }
            self.item.replace(None);
            Ok(())
        }
    }
    struct Probe(bool);
    #[async_trait::async_trait]
    impl SendRequest for Probe {
        async fn send(&mut self, request: Request) -> Result<Response> {
            assert_eq!(request.method(), "GET");
            let reply = json!({"id":45,"full_name":"owner/list","private":true,"archived":false,"default_branch":"main","permissions":{"push":self.0}});
            Ok(axum::http::Response::new(reqwest::Body::from(reply.to_string())).into())
        }
    }
    #[tokio::test]
    async fn enrollment_is_explicit_scoped_and_revocable() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(amp_engine_sdk::FakeCore::default());
        let ctx = core.ctx("circles".parse().unwrap(), dir.path().into());
        let card = crate::circles::run(&ctx, "create", json!({"name":"Test"}))
            .await
            .unwrap();
        let id = card["id"].as_str().unwrap();
        let member = card["members"][0]["id"].as_str().unwrap();
        let repo = "owner/list";
        let token = "test-only-value";
        assert!(enroll(&ctx, id, repo, token.into(), false).await.is_err());
        let mut channel = Channel::new(
            repo,
            token,
            Budget {
                db: open(&ctx).unwrap(),
                circle: id.into(),
            },
            Probe(false),
        )
        .unwrap();
        let key = SigningKey::from_bytes(&[5; 32]);
        assert!(verify(&mut channel, member.into(), &key).await.is_err());
        channel.sender = Probe(true);
        let mut db = open(&ctx).unwrap();
        let mut vault = Fake {
            fail: true,
            ..Default::default()
        };
        let b = verify(&mut channel, member.into(), &key).await.unwrap();
        assert!(store(&mut db, id, b, &key, token, &vault).is_err());
        assert!(binding(&db, id).unwrap().is_none());
        vault.fail = false;
        let b = verify(&mut channel, member.into(), &key).await.unwrap();
        store(&mut db, id, b, &key, token, &vault).unwrap();
        let db = open(&ctx).unwrap();
        let (_, rid, restored, credential) = restore(&db, id, &vault).unwrap();
        assert_eq!(rid, 45);
        assert!(active(&db, id, repo, 45).is_ok());
        assert!(active(&db, id, repo, 46).is_err());
        assert_eq!(restored.verifying_key(), key.verifying_key());
        assert!(credential == token);
        let file = std::fs::read(ctx.data_dir().join("circles.sqlite3")).unwrap();
        assert!(!file.windows(token.len()).any(|w| w == token.as_bytes()));
        vault.fail = true;
        assert!(detach(&db, id, &vault).is_err());
        assert!(restore(&db, id, &vault).is_err());
        assert!(active(&db, id, repo, 45).is_err());
        vault.fail = false;
        detach(&db, id, &vault).unwrap();
        assert!(vault.item.borrow().is_none());
        assert!(binding(&db, id).unwrap().is_none());
    }
}
