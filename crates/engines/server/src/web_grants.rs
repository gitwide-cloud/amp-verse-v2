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
