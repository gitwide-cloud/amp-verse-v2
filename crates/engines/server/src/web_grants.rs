use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub fn secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}
pub fn digest(key: &str) -> [u8; 32] {
    Sha256::digest(key.as_bytes()).into()
}

#[derive(Clone)]
pub struct Session {
    pub device: String,
    pub admin: bool,
    ip: IpAddr,
    expires: Instant,
}
struct Ticket {
    session: Session,
    proof: [u8; 32],
}
#[derive(Default)]
pub struct Grants {
    pending: HashMap<[u8; 32], Ticket>,
    live: HashMap<[u8; 32], Session>,
}
impl Grants {
    pub fn issue(
        &mut self,
        device: String,
        ip: IpAddr,
        admin: bool,
        at: Instant,
    ) -> Result<(String, String)> {
        self.pending.retain(|_, ticket| ticket.session.expires > at);
        self.live.retain(|_, s| s.expires > at);
        if self.pending.len() >= 128 || self.live.len() >= 128 {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Too many server views are open.",
            ));
        }
        let token = secret();
        let proof = secret();
        self.pending.insert(
            digest(&token),
            Ticket {
                session: Session {
                    device,
                    ip,
                    admin,
                    expires: at + Duration::from_secs(60),
                },
                proof: digest(&proof),
            },
        );
        Ok((token, proof))
    }
    pub fn exchange(
        &mut self,
        token: &str,
        proof: &str,
        ip: IpAddr,
        at: Instant,
    ) -> Option<String> {
        // A session can expire between ticket issuance and redemption.
        self.live.retain(|_, session| session.expires > at);
        let key = digest(token);
        let ticket = self.pending.get(&key)?;
        if ticket.session.ip != ip
            || ticket.session.expires <= at
            || ticket.proof != digest(proof)
            || self.live.len() >= 128
        {
            return None;
        }
        let mut session = self.pending.remove(&key)?.session;
        session.expires = at + Duration::from_secs(12 * 3600);
        let cookie = secret();
        self.live.insert(digest(&cookie), session);
        Some(cookie)
    }
    pub fn get(&self, cookie: &str, ip: IpAddr, at: Instant) -> Option<Session> {
        self.live
            .get(&digest(cookie))
            .filter(|s| s.expires > at && s.ip == ip)
            .cloned()
    }
    pub fn retire(&mut self, cookie: &str) {
        self.live.remove(&digest(cookie));
    }
    pub fn revoke(&mut self, id: &str) {
        self.pending.retain(|_, t| t.session.device != id);
        self.live.retain(|_, s| s.device != id);
    }
}
#[test]
fn remote_view_revoke_clears_pending_and_live_for_only_one_device() {
    let mut grants = Grants::default();
    let ip = std::net::Ipv4Addr::LOCALHOST.into();
    let now = Instant::now();
    let (token, proof) = grants.issue("phone".into(), ip, true, now).unwrap();
    let cookie = grants.exchange(&token, &proof, ip, now).unwrap();
    let (pending, second_proof) = grants.issue("phone".into(), ip, true, now).unwrap();
    let (other, other_proof) = grants.issue("desktop".into(), ip, false, now).unwrap();
    for value in [&token, &proof, &cookie] {
        assert_eq!(URL_SAFE_NO_PAD.decode(value).unwrap().len(), 32);
    }
    grants.revoke("phone");
    assert!(grants.get(&cookie, ip, now).is_none());
    assert!(grants.exchange(&pending, &second_proof, ip, now).is_none());
    let cookie = grants.exchange(&other, &other_proof, ip, now).unwrap();
    let session = grants.get(&cookie, ip, now).unwrap();
    assert_eq!(session.device, "desktop");
    assert!(!session.admin);
}

#[test]
fn remote_view_redemption_reclaims_expired_capacity() {
    let mut grants = Grants::default();
    let ip = std::net::Ipv4Addr::LOCALHOST.into();
    let now = Instant::now();
    for _ in 0..127 {
        let (token, proof) = grants.issue("desktop".into(), ip, false, now).unwrap();
        grants.exchange(&token, &proof, ip, now).unwrap();
    }
    let expiry = now + Duration::from_secs(12 * 3600);
    let issued = expiry - Duration::from_secs(1);
    let (first, p1) = grants.issue("one".into(), ip, false, issued).unwrap();
    let (second, p2) = grants.issue("two".into(), ip, false, issued).unwrap();
    grants.exchange(&first, &p1, ip, issued).unwrap();
    assert!(grants.exchange(&second, &p2, ip, issued).is_none());
    let cookie = grants.exchange(&second, &p2, ip, expiry).unwrap();
    assert_eq!(grants.get(&cookie, ip, expiry).unwrap().device, "two");
    assert!(grants.exchange(&second, &p2, ip, expiry).is_none());
}

#[test]
fn tokens_require_same_device_proof_and_ip_and_expire() {
    let mut grants = Grants::default();
    let ip = "192.168.1.2".parse().unwrap();
    let other = "192.168.1.3".parse().unwrap();
    let at = Instant::now();
    let (token, proof) = grants.issue("a".into(), ip, false, at).unwrap();
    let (second, wrong) = grants.issue("b".into(), ip, true, at).unwrap();
    assert!(grants.exchange(&token, &wrong, ip, at).is_none());
    assert!(grants.exchange(&token, &proof, other, at).is_none());
    assert!(
        grants
            .exchange(&second, &wrong, ip, at + Duration::from_secs(60))
            .is_none()
    );
    let cookie = grants.exchange(&token, &proof, ip, at).unwrap();
    assert!(grants.exchange(&token, &proof, ip, at).is_none());
    let session = grants.get(&cookie, ip, at).unwrap();
    assert!(!session.admin);
    assert_eq!(session.device, "a");
    assert!(grants.get(&cookie, other, at).is_none());
    assert!(
        grants
            .get(&cookie, ip, at + Duration::from_secs(43200))
            .is_none()
    );
    grants.revoke("a");
    assert!(grants.get(&cookie, ip, at).is_none());
}
