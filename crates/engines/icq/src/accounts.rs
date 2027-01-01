use amp_engine_sdk::*;
use rand::rngs::OsRng;
use serde_json::{Value, json};
use std::{io::Write, net::IpAddr, path::Path};
type Result<T, E = ApiError> = std::result::Result<T, E>;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the request parameters.")
}
fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "The account operation could not be completed.",
    )
}
fn denied() -> ApiError {
    ApiError::new(
        ErrorCode::Denied,
        "This account action needs authorization.",
    )
}
fn parse<T: serde::de::DeserializeOwned>(p: Value) -> Result<T> {
    serde_json::from_value(p).map_err(|_| bad())
}
const PASSWORD_FILE: &str = "remote.phc"; // Legacy password hash filename, preserved during migration.
#[path = "../../password_guard.rs"]
mod access;
#[path = "profiles.rs"]
pub(crate) mod profiles;
#[path = "shares.rs"]
mod shares;
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn ok(o: Outcome) -> Result<Value> {
    match o {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
fn valid(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
fn atomic(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
    temp.write_all(data).map_err(|_| failed())?;
    temp.as_file().sync_all().map_err(|_| failed())?;
    temp.persist(dir.join(name)).map_err(|_| failed())?;
    Ok(())
}
fn lan(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_loopback() || a.is_private(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local(),
    }
}

// Copy password hashes first, then atomically publish the existing household.
// Never overwrite an existing ICQ household or delete the rollback source.
pub(super) fn migrate(ctx: &Ctx) -> Result<()> {
    let dir = ctx.data_dir();
    if dir
        .join("household.json")
        .try_exists()
        .map_err(|_| failed())?
    {
        return Ok(());
    }
    let legacy = dir.parent().ok_or_else(failed)?.join("remote");
    let data = match std::fs::read(legacy.join("household.json")) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(failed()),
    };
    let rows: Vec<Value> = serde_json::from_slice(&data).map_err(|_| failed())?;
    for row in rows {
        let id = row["id"]
            .as_str()
            .filter(|id| !id.is_empty() && !id.contains(['/', '\\']) && *id != "." && *id != "..")
            .ok_or_else(failed)?;
        match std::fs::read(legacy.join(id).join(PASSWORD_FILE)) {
            Ok(hash) => {
                let target = dir.join(id);
                std::fs::create_dir_all(&target).map_err(|_| failed())?;
                atomic(&target, PASSWORD_FILE, &hash)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(failed()),
        }
    }
    atomic(&dir, "household.json", &data)
}

#[derive(Default)]
pub(super) struct Accounts(access::Guard);
impl Accounts {
    pub(super) fn methods() -> impl Iterator<Item = MethodSpec> {
        profiles::METHODS.iter().map(|&name| {
            let mut spec = MethodSpec::local(name);
            if matches!(name, "profile_dispatch" | "share_register" | "share_check") {
                spec.allowed = vec![OriginKind::Engine];
            } else {
                spec.timeout_ms = 135_000;
                if name == "share_items" {
                    spec.allowed.push(OriginKind::Engine);
                }
            }
            spec
        })
    }
    pub(super) async fn handle(&mut self, ctx: &Ctx, req: Request) -> Outcome {
        match profiles::handle(ctx, &mut self.0, &req.origin, &req.method, req.params).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
}

#[cfg(test)]
#[test]
fn migrates_existing_accounts_without_replacing_new_data() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("remote");
    let new = tmp.path().join("icq");
    std::fs::create_dir_all(old.join("dad")).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    let snapshot =
        json!([{"id":"dad","devices":[{"id":"phone"}],"share_requests":[{"request":"kenny"}]}]);
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    std::fs::write(old.join("household.json"), &bytes).unwrap();
    std::fs::write(old.join("dad").join(PASSWORD_FILE), b"existing-hash").unwrap();
    let core = std::sync::Arc::new(FakeCore::default());
    let ctx = core.ctx("icq".parse().unwrap(), new.clone());
    migrate(&ctx).unwrap();
    assert_eq!(std::fs::read(new.join("household.json")).unwrap(), bytes);
    assert_eq!(
        std::fs::read(new.join("dad").join(PASSWORD_FILE)).unwrap(),
        b"existing-hash"
    );
    std::fs::write(new.join("household.json"), b"[]").unwrap();
    migrate(&ctx).unwrap();
    assert_eq!(std::fs::read(new.join("household.json")).unwrap(), b"[]");
}
