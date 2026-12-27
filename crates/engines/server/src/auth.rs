//! Device pairing and authenticated requests. The server never receives signing keys.
use amp_engine_sdk::{ApiError, ErrorCode};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::{Rng, RngCore, rngs::OsRng};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_SKEW_SECONDS: u64 = 300;
const DAY: u64 = 24 * 3600;
pub(super) const DEFAULT_AWAY_DAYS: u64 = 7;
pub(super) fn away_days(cfg: &Value) -> u64 {
    cfg["away_days"]
        .as_u64()
        .filter(|days| *days <= 365)
        .unwrap_or(DEFAULT_AWAY_DAYS)
}
const INVITE_SECONDS: u64 = 300;
#[cfg(not(target_os = "android"))]
pub(super) const PARTNER_INVITE_SECONDS: u64 = 900;
type Result<T> = std::result::Result<T, ApiError>;

pub(crate) fn device_key() -> Result<SigningKey> {
    let mut bytes = ed25519_dalek::SecretKey::default();
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| ApiError::new(ErrorCode::Failed, "Device identity creation failed."))?;
    Ok(SigningKey::from_bytes(&bytes))
}

fn denied() -> ApiError {
    ApiError::new(
        ErrorCode::Denied,
        "The device or pairing request was not accepted.",
    )
}
fn unavailable(_: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Failed, "The device registry is unavailable.")
}
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Provide a valid device public key.")
}

fn public(raw: &[u8]) -> Result<VerifyingKey> {
    let key = VerifyingKey::from_bytes(raw.try_into().map_err(|_| bad())?).map_err(|_| bad())?;
    if key.is_weak() {
        return Err(bad());
    }
    Ok(key)
}

pub(super) fn public_id(device_key: &str) -> Result<String> {
    if device_key.len() != 44 {
        return Err(bad());
    }
    let raw = STANDARD.decode(device_key).map_err(|_| bad())?;
    let key = public(&raw)?;
    Ok(format!("{:x}", Sha256::digest(key.as_bytes())))
}

fn message(device: &str, method: &str, params: &Value, time: u64, nonce: &str) -> Vec<u8> {
    // Domain-separated array with fixed field order. Sort nested maps as well,
    // since serde_json's preserve_order feature can differ by host.
    let mut body = json!(["AMP-DEVICE-2", device, time, nonce, method, params]);
    body.sort_all_objects();
    body.to_string().into_bytes()
}

pub fn sign(key: &SigningKey, device: &str, method: &str, params: Value, now: u64) -> Value {
    let mut random = [0; 24];
    OsRng.fill_bytes(&mut random);
    let nonce = STANDARD.encode(random);
    let signature = key.sign(&message(device, method, &params, now, &nonce));
    json!({"device":device,"time":now,"nonce":nonce,"method":method,"params":params,
        "signature":STANDARD.encode(signature.to_bytes())})
}

struct Invite {
    ttl: u64,
    controller: bool,
    code: String,
    issued: u64,
    attempts: u8,
}
pub struct Auth {
    path: PathBuf,
    invite: Option<Invite>,
}
impl Auth {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(unavailable)?;
        let auth = Self {
            path: dir.join("devices.sqlite3"),
            invite: None,
        };
        auth.connect()?
            .execute_batch(
                "
            CREATE TABLE IF NOT EXISTS connections(
                id INTEGER PRIMARY KEY, time INTEGER NOT NULL, peer TEXT NOT NULL,
                allowed INTEGER NOT NULL, operation TEXT NOT NULL);
            CREATE TRIGGER IF NOT EXISTS trim_connections AFTER INSERT ON connections
            BEGIN DELETE FROM connections WHERE id <= NEW.id - 500; END;
            CREATE TABLE IF NOT EXISTS devices(
                id TEXT PRIMARY KEY, public BLOB NOT NULL UNIQUE,
                paired_at INTEGER NOT NULL, last_sync INTEGER NOT NULL,
                last_seen INTEGER NOT NULL, revoked INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS controllers(id TEXT PRIMARY KEY,name TEXT NOT NULL,role TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS controller_media(id TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS desktop_keys(id TEXT PRIMARY KEY, allowed INTEGER NOT NULL DEFAULT 0);
            CREATE TRIGGER IF NOT EXISTS clear_controller_media AFTER UPDATE OF revoked ON devices
            WHEN NEW.revoked=1 BEGIN DELETE FROM controller_media WHERE id=NEW.id; END;
            CREATE TABLE IF NOT EXISTS renewals(device TEXT PRIMARY KEY,token TEXT NOT NULL,expires INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS used(
                device TEXT NOT NULL,nonce TEXT NOT NULL,expires INTEGER NOT NULL,
                PRIMARY KEY(device,nonce));
            CREATE INDEX IF NOT EXISTS used_expiration ON used(device,expires);
        ",
            )
            .map_err(unavailable)?;
        Ok(auth)
    }

    pub fn record(&self, entry: super::wire::Connection) -> Result<()> {
        self.connect()?
            .execute(
                "INSERT INTO connections(time,peer,allowed,operation) VALUES(?,?,?,?)",
                params![entry.time, entry.peer, entry.allowed, entry.operation],
            )
            .map_err(unavailable)?;
        Ok(())
    }

    pub fn history(&self, limit: u32) -> Result<Vec<super::wire::Connection>> {
        let db = self.connect()?;
        let mut stmt = db
            .prepare("SELECT time,peer,allowed,operation FROM connections ORDER BY id DESC LIMIT ?")
            .map_err(unavailable)?;
        stmt.query_map([limit.min(500)], |row| {
            Ok(super::wire::Connection {
                time: row.get(0)?,
                peer: row.get(1)?,
                allowed: row.get(2)?,
                operation: row.get(3)?,
            })
        })
        .map_err(unavailable)?
        .collect::<rusqlite::Result<_>>()
        .map_err(unavailable)
    }

    fn connect(&self) -> Result<Connection> {
        let db = Connection::open(&self.path).map_err(unavailable)?;
        db.busy_timeout(Duration::from_secs(2))
            .map_err(unavailable)?;
        Ok(db)
    }

    pub fn pair_start(&mut self, now: u64) -> Result<String> {
        self.issue(now, false)
    }
    #[cfg(not(target_os = "android"))]
    pub(super) fn partner_invite(&mut self, now: u64) -> Result<String> {
        let code = self.issue(now, false)?;
        self.invite.as_mut().ok_or_else(denied)?.ttl = PARTNER_INVITE_SECONDS;
        Ok(code)
    }
    pub(super) fn issue(&mut self, now: u64, controller: bool) -> Result<String> {
        let code = format!("{:08}", OsRng.gen_range(0..100_000_000u32));
        self.invite = Some(Invite {
            ttl: INVITE_SECONDS,
            code: code.clone(),
            issued: now,
            controller,
            attempts: 5,
        });
        Ok(code)
    }

    pub fn pair_finish(&mut self, code: &str, device_key: &str, now: u64) -> Result<String> {
        self.redeem(code, device_key, now, None)
    }
    pub(super) fn redeem(
        &mut self,
        code: &str,
        device_key: &str,
        now: u64,
        name: Option<&str>,
    ) -> Result<String> {
        let mut invite = self.invite.take().ok_or_else(denied)?;
        if now < invite.issued || now - invite.issued >= invite.ttl {
            return Err(denied());
        }
        if invite.controller != name.is_some() || invite.code != code {
            invite.attempts -= 1;
            if invite.attempts > 0 {
                self.invite = Some(invite);
            }
            return Err(denied());
        }
        self.register(device_key, name, now)
    }
    pub(super) fn controller(&self, id: &str) -> Result<Option<String>> {
        self.connect()?
            .query_row("SELECT role FROM controllers WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(unavailable)
    }
    pub(super) fn set_role(&self, id: &str, role: &str) -> Result<()> {
        if !matches!(role, "control" | "admin") {
            return Err(bad());
        }
        if self.connect()?.execute("UPDATE controllers SET role=?1 WHERE id=?2 AND EXISTS(SELECT 1 FROM devices WHERE id=?2 AND revoked=0)",params![role,id]).map_err(unavailable)? != 1{return Err(denied())}
        Ok(())
    }
    // A signed capability report only makes this desktop visible to the owner.
    // Only the local server admin can grant access, separately from media or control.
    pub(super) fn note_desktop(&self, id: &str) -> Result<()> {
        self.connect()?.execute("INSERT OR IGNORE INTO desktop_keys(id) SELECT id FROM devices WHERE id=?1 AND revoked=0",[id]).map_err(unavailable)?;
        Ok(())
    }
    pub(super) fn set_desktop_keys(&self, id: &str, on: bool) -> Result<()> {
        let changed=self.connect()?.execute("UPDATE desktop_keys SET allowed=?2 WHERE id=?1 AND EXISTS (SELECT 1 FROM devices WHERE id=?1 AND revoked=0)",params![id,on]).map_err(unavailable)?;
        if changed != 1 {
            return Err(denied());
        }
        Ok(())
    }
    pub(super) fn desktop_keys(&self, id: &str) -> Result<bool> {
        self.connect()?.query_row("SELECT EXISTS(SELECT 1 FROM desktop_keys JOIN devices USING(id) WHERE id=?1 AND allowed=1 AND revoked=0)",[id],|row|row.get(0)).map_err(unavailable)
    }
    pub(super) fn set_controller_media(&self, id: &str, on: bool) -> Result<()> {
        // The same statement verifies eligibility and writes the grant.
        let changed = self
            .connect()?
            .execute(
                "INSERT INTO controller_media(id,enabled)
             SELECT id,?2 FROM devices JOIN controllers USING(id) WHERE id=?1 AND revoked=0
             ON CONFLICT(id) DO UPDATE SET enabled=excluded.enabled",
                params![id, on],
            )
            .map_err(unavailable)?;
        if changed != 1 {
            return Err(denied());
        }
        Ok(())
    }
    pub(super) fn controller_media(&self, id: &str) -> Result<bool> {
        self.connect()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM devices JOIN controllers USING(id)
             LEFT JOIN controller_media USING(id) WHERE id=?1 AND COALESCE(enabled,1)=1 AND revoked=0)",
                [id],
                |row| row.get(0),
            )
            .map_err(unavailable)
    }
    pub(super) fn register(
        &self,
        device_key: &str,
        name: Option<&str>,
        now: u64,
    ) -> Result<String> {
        let id = public_id(device_key)?;
        let raw = STANDARD.decode(device_key).map_err(|_| bad())?;
        // Retain revoked rows so a new invitation cannot resurrect a lost device.
        let mut db = self.connect()?;
        let tx = db.transaction().map_err(unavailable)?;
        let inserted=tx.execute(
            "INSERT OR IGNORE INTO devices(id,public,paired_at,last_sync,last_seen) VALUES(?1,?2,?3,?3,?3)",
            params![&id,&raw,now]
        ).map_err(unavailable)?;
        if inserted != 1 {
            return Err(denied());
        }
        if let Some(name) = name {
            if name.is_empty() || name.len() > 192 || name.chars().any(char::is_control) {
                return Err(bad());
            }
            tx.execute(
                "INSERT INTO controllers VALUES(?1,?2,'control')",
                params![id, name],
            )
            .map_err(unavailable)?;
        }
        tx.commit().map_err(unavailable)?;
        Ok(id)
    }

    fn list(&self) -> Result<Vec<Value>> {
        let db = self.connect()?;
        let mut stmt = db
            .prepare("SELECT id,paired_at,last_sync,revoked,last_seen,COALESCE(name,''),COALESCE(role,'partner'),(controllers.id IS NOT NULL AND revoked=0 AND COALESCE(enabled,1)=1),desktop_keys.id IS NOT NULL,COALESCE(allowed,0) AND revoked=0 FROM devices LEFT JOIN controllers USING(id) LEFT JOIN controller_media USING(id) LEFT JOIN desktop_keys USING(id) ORDER BY paired_at,id")
            .map_err(unavailable)?;
        let rows = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let paired: u64 = row.get(1)?;
                let sync: u64 = row.get(2)?;
                let revoked: bool = row.get(3)?;
                let last:u64=row.get(4)?;
                let name:String=row.get(5)?;
                let role:String=row.get(6)?;
                let media_access:bool=row.get(7)?;
                let desktop:bool=row.get(8)?;
                let key_access:bool=row.get(9)?;
                Ok(json!({"id":id,"paired_at":paired,"last_sync":sync,"revoked":revoked,"name":name,"role":role,"last_seen":last,"media_access":media_access,"desktop":desktop,"key_access":key_access}))
            })
            .map_err(unavailable)?;
        rows.collect::<rusqlite::Result<_>>().map_err(unavailable)
    }

    pub(super) fn device_name(&self, id: &str) -> Result<String> {
        self.connect()?.query_row(
            "SELECT COALESCE(name,'') FROM devices LEFT JOIN controllers USING(id) WHERE id=?1 AND revoked=0",
            [id],|row|row.get(0)
        ).map_err(unavailable)
    }

    pub fn devices(&self) -> Value {
        self.list().map(Value::Array).unwrap_or(Value::Null)
    }

    #[cfg(not(target_os = "android"))]
    pub(super) fn revoked(&self, id: &str) -> Result<bool> {
        self.connect()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM devices WHERE id=?1 AND revoked=1)",
                [id],
                |r| r.get(0),
            )
            .map_err(unavailable)
    }
    pub(super) fn renew(&self, id: &str, response: Option<&str>, now: u64) -> Result<Value> {
        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let value = if let Some(token) = response {
            if token.len() != 32
                || tx
                    .execute(
                        "DELETE FROM renewals WHERE device=?1 AND token=?2 AND expires>?3",
                        params![id, token, now],
                    )
                    .map_err(unavailable)?
                    != 1
            {
                return Err(denied());
            }
            if tx
                .execute(
                    "UPDATE devices SET last_sync=?2 WHERE id=?1 AND revoked=0 AND last_seen<=?2",
                    params![id, now],
                )
                .map_err(unavailable)?
                != 1
            {
                return Err(denied());
            }
            json!({"renewed":true})
        } else {
            let mut bytes = [0u8; 24];
            OsRng.try_fill_bytes(&mut bytes).map_err(unavailable)?;
            let token = STANDARD.encode(bytes);
            tx.execute(
                "INSERT OR REPLACE INTO renewals(device,token,expires) VALUES(?1,?2,?3)",
                params![id, token, now + 60],
            )
            .map_err(unavailable)?;
            json!({"challenge":token})
        };
        tx.commit().map_err(unavailable)?;
        Ok(value)
    }

    pub fn revoke(&mut self, id: &str) -> Result<()> {
        let updated = self
            .connect()?
            .execute("UPDATE devices SET revoked=1 WHERE id=?1", [id])
            .map_err(unavailable)?;
        if updated == 0 {
            return Err(ApiError::new(ErrorCode::NotFound, "Unknown device."));
        }
        Ok(())
    }

    #[cfg(test)]
    fn verify(&mut self, packet: &Value, lan: bool, now: u64) -> Result<String> {
        self.verify_request(packet, lan, now, DEFAULT_AWAY_DAYS)
    }

    pub(super) fn verify_request(
        &mut self,
        packet: &Value,
        lan: bool,
        now: u64,
        away_days: u64,
    ) -> Result<String> {
        self.verify_signed(packet, now, Some((lan, away_days)))
    }

    #[cfg(not(target_os = "android"))]
    pub(super) fn verify_partner(&mut self, packet: &Value, now: u64) -> Result<String> {
        if !packet["method"]
            .as_str()
            .is_some_and(|m| m.starts_with("partner_"))
        {
            return Err(denied());
        }
        self.verify_signed(packet, now, None)
    }

    fn verify_signed(
        &mut self,
        packet: &Value,
        now: u64,
        client: Option<(bool, u64)>,
    ) -> Result<String> {
        if packet.as_object().is_none_or(|o| o.len() != 6) {
            return Err(denied());
        }
        let device = packet["device"].as_str().ok_or_else(denied)?;
        let time = packet["time"].as_u64().ok_or_else(denied)?;
        let nonce = packet["nonce"].as_str().ok_or_else(denied)?;
        let method = packet["method"].as_str().ok_or_else(denied)?;
        let body = packet.get("params").ok_or_else(denied)?;
        let encoded = packet["signature"].as_str().ok_or_else(denied)?;
        if time.abs_diff(now) > MAX_SKEW_SECONDS
            || device.len() != 64
            || encoded.len() != 88
            || nonce.len() != 32
            || STANDARD.decode(nonce).is_err()
            || method.is_empty()
            || method.len() > 128
        {
            return Err(denied());
        }
        let signature = Signature::from_slice(&STANDARD.decode(encoded).map_err(|_| denied())?)
            .map_err(|_| denied())?;
        // Serialize nonce insertion, revocation checks and sync renewal even across processes.
        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let (raw, sync, last): (Vec<u8>, u64, u64) = tx
            .query_row(
                "SELECT public,last_sync,last_seen FROM devices WHERE id=?1 AND revoked=0",
                [device],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(unavailable)?
            .ok_or_else(denied)?;
        // Don't resurrect expired nonces or extend away access through clock rollback.
        if now < last
            || client.is_some_and(|(lan, days)| {
                !lan && days != 0 && now.saturating_sub(sync) >= days * DAY
            })
        {
            return Err(denied());
        }
        public(&raw)?
            .verify_strict(&message(device, method, body, time, nonce), &signature)
            .map_err(|_| denied())?;
        tx.execute(
            "DELETE FROM used WHERE device=?1 AND expires<?2",
            params![device, now],
        )
        .map_err(unavailable)?;
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO used(device,nonce,expires) VALUES(?1,?2,?3)",
                params![device, nonce, time.saturating_add(MAX_SKEW_SECONDS)],
            )
            .map_err(unavailable)?;
        if inserted != 1 {
            return Err(denied());
        }
        let renewal = if matches!(
            (client, method),
            (Some((true, _)), "sync") | (None, "partner_catalog")
        ) {
            now
        } else {
            sync
        };
        tx.execute(
            "UPDATE devices SET last_sync=?1,last_seen=?2 WHERE id=?3",
            params![renewal, now, device],
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)?;
        Ok(device.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const START: u64 = 1_000_000;
    // Deterministic test-only identities. No private material is persisted.
    fn dummy(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }
    fn encoded(key: &SigningKey) -> String {
        STANDARD.encode(key.verifying_key().as_bytes())
    }
    fn pair(auth: &mut Auth, key: &SigningKey) -> String {
        let invite = auth.pair_start(START).unwrap();
        auth.pair_finish(&invite, &encoded(key), START).unwrap()
    }
    #[cfg(not(target_os = "android"))]
    #[test]
    fn partner_invites_only_live_for_fifteen_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let mut auth = Auth::open(dir.path()).unwrap();
        let code = auth.partner_invite(START).unwrap();
        let key = encoded(&dummy(3));
        assert!(auth.pair_finish(&code, &key, START + 900).is_err());
        let code = auth.partner_invite(START).unwrap();
        assert!(auth.pair_finish(&code, &key, START + 899).is_ok());
    }
    #[test]
    fn one_use_invite_expires_and_limits_attempts() {
        let dir = tempfile::tempdir().unwrap();
        let mut auth = Auth::open(dir.path()).unwrap();
        let key = encoded(&dummy(1));
        let invite = auth.pair_start(START).unwrap();
        assert!(
            auth.pair_finish(&invite, &key, START + INVITE_SECONDS)
                .is_err()
        );
        let invite = auth.pair_start(START).unwrap();
        for _ in 0..5 {
            assert!(auth.pair_finish("invalid", &key, START).is_err());
        }
        assert!(auth.pair_finish(&invite, &key, START).is_err());
        let invite = auth.pair_start(START).unwrap();
        assert!(auth.pair_finish(&invite, "invalid", START).is_err());
        let invite = auth.pair_start(START).unwrap();
        assert!(
            auth.pair_finish(&invite, &STANDARD.encode([0; 32]), START)
                .is_err()
        );
        let invite = auth.pair_start(START).unwrap();
        auth.pair_finish(&invite, &key, START).unwrap();
        assert!(
            auth.pair_finish(&invite, &encoded(&dummy(2)), START)
                .is_err()
        );
        assert_eq!(auth.devices().as_array().unwrap().len(), 1);
    }
    #[test]
    fn signed_requests_verify_and_tampering_fails() {
        let dir = tempfile::tempdir().unwrap();
        let mut auth = Auth::open(dir.path()).unwrap();
        let key = dummy(1);
        let id = pair(&mut auth, &key);
        let payload = json!({"since":12,"nested":{"z":true,"a":"song"}});
        let packet = sign(&key, &id, "sync", payload.clone(), START);
        for (field, replacement) in [
            ("time", json!(START + 1)),
            ("nonce", json!(STANDARD.encode([0; 24]))),
            ("method", json!("backup_now")),
            ("params", json!({"since":13})),
            ("extra", json!(true)),
        ] {
            let mut altered = packet.clone();
            altered[field] = replacement;
            assert!(auth.verify(&altered, true, START).is_err());
        }
        assert!(
            auth.verify(&sign(&dummy(2), &id, "sync", payload, START), true, START)
                .is_err()
        );
        assert_eq!(auth.verify(&packet, true, START).unwrap(), id);
        let mut reopened = Auth::open(dir.path()).unwrap();
        assert!(reopened.verify(&packet, true, START).is_err());
        assert!(
            reopened
                .verify(&packet, true, START + MAX_SKEW_SECONDS + 1)
                .is_err()
        );
        reopened.revoke(&id).unwrap();
        assert!(
            auth.verify(
                &sign(&key, &id, "sync", json!({}), START + 1),
                true,
                START + 1
            )
            .is_err()
        );
        let invite = auth.pair_start(START + 1).unwrap();
        assert!(
            auth.pair_finish(&invite, &encoded(&key), START + 1)
                .is_err()
        );
        assert_eq!(auth.devices()[0]["revoked"], true);
    }
    #[test]
    #[cfg(not(target_os = "android"))]
    fn partners_keep_their_own_sync_clock_and_revoke_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let mut auth = Auth::open(dir.path()).unwrap();
        let key = dummy(1);
        let id = pair(&mut auth, &key);
        let now = START + 400 * DAY;
        let packet = |method: &str| sign(&key, &id, method, json!({}), now);
        assert!(auth.verify_partner(&packet("sync"), now).is_err());
        let request = packet("partner_catalog");
        assert_eq!(auth.verify_partner(&request, now).unwrap(), id);
        assert!(auth.verify_partner(&request, now).is_err());
        assert_eq!(auth.devices()[0]["last_sync"], now);
        auth.revoke(&id).unwrap();
        assert!(
            auth.verify_partner(&packet("partner_catalog"), now)
                .is_err()
        );
    }

    #[test]
    fn no_deadline_still_checks_signatures_replay_and_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let mut auth = Auth::open(dir.path()).unwrap();
        let key = dummy(1);
        let id = pair(&mut auth, &key);
        let t = START + 400 * DAY;
        let packet = sign(&key, &id, "sync", json!({}), t);
        assert!(
            auth.verify_request(&sign(&dummy(2), &id, "sync", json!({}), t), false, t, 0)
                .is_err()
        );
        assert!(auth.verify_request(&packet, false, t, 0).is_ok());
        assert!(auth.verify_request(&packet, false, t, 0).is_err());
        auth.revoke(&id).unwrap();
        assert!(
            auth.verify_request(&sign(&key, &id, "sync", json!({}), t), false, t, 0)
                .is_err()
        );
    }
    #[test]
    fn only_lan_sync_restores_expired_remote_access() {
        let dir = tempfile::tempdir().unwrap();
        let mut auth = Auth::open(dir.path()).unwrap();
        let key = dummy(1);
        let id = pair(&mut auth, &key);
        let packet = |method: &str, time| sign(&key, &id, method, json!({}), time);
        let expiry = START + DEFAULT_AWAY_DAYS * DAY;
        assert!(
            auth.verify_request(&packet("sync", START + DAY), false, START + DAY, 1)
                .is_err()
        );
        assert!(
            auth.verify(&packet("sync", expiry - 2), false, expiry - 2)
                .is_ok()
        );
        assert_eq!(auth.devices()[0]["last_sync"], START);
        assert!(
            auth.verify(&packet("read", expiry - 1), false, expiry - 1)
                .is_ok()
        );
        assert!(auth.verify(&packet("sync", expiry), false, expiry).is_err());
        assert!(auth.verify(&packet("read", expiry), true, expiry).is_ok());
        assert!(
            auth.verify(&packet("sync", expiry + 1), false, expiry + 1)
                .is_err()
        );
        assert!(
            auth.verify(&packet("sync", expiry + 1), true, expiry + 1)
                .is_ok()
        );
        assert!(
            auth.verify(&packet("sync", expiry + 2), false, expiry + 2)
                .is_ok()
        );
        assert_eq!(auth.devices()[0]["last_sync"], expiry + 1);
        assert!(
            auth.verify(&packet("read", expiry + 1), false, expiry + 1)
                .is_err()
        );
    }
    #[test]
    fn future_dated_nonce_survives_full_acceptance_window() {
        let dir = tempfile::tempdir().unwrap();
        let mut auth = Auth::open(dir.path()).unwrap();
        let key = dummy(1);
        let id = pair(&mut auth, &key);
        let future = sign(&key, &id, "read", json!({}), START + MAX_SKEW_SECONDS);
        auth.verify(&future, true, START).unwrap();
        let boundary = START + 2 * MAX_SKEW_SECONDS;
        auth.verify(
            &sign(&key, &id, "read", json!({}), boundary),
            true,
            boundary,
        )
        .unwrap();
        assert!(auth.verify(&future, true, boundary).is_err());
    }
}
