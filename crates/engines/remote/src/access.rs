use super::*;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use std::collections::HashMap;
#[derive(Default)]
pub(super) struct Guard {
    attempts: HashMap<IpAddr, (u8, u64)>,
}
impl Guard {
    pub fn set(dir: &Path, password: &str) -> Result<()> {
        if !(12..=256).contains(&password.len()) {
            return Err(bad());
        }
        let salt = SaltString::generate(&mut OsRng);
        let phc = Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map_err(|_| failed())?
            .to_string();
        atomic(dir, "remote.phc", phc.as_bytes())
    }
    pub fn check(&mut self, dir: &Path, ip: IpAddr, password: &str, time: u64) -> Result<()> {
        if !lan(ip) || password.len() > 256 {
            return Err(denied());
        }
        self.attempts.retain(|_, (_, until)| *until > time);
        if self.attempts.len() >= 256 && !self.attempts.contains_key(&ip) {
            return Err(denied());
        }
        let entry = self.attempts.entry(ip).or_insert((0, time + 900));
        if entry.0 >= 5 {
            return Err(denied());
        }
        entry.0 += 1;
        let phc = std::fs::read_to_string(dir.join("remote.phc")).map_err(|_| denied())?;
        let h = PasswordHash::new(&phc).map_err(|_| denied())?;
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .map_err(|_| denied())?;
        self.attempts.remove(&ip);
        Ok(())
    }
}
#[cfg(test)]
#[test]
fn lockout_and_network_scope() {
    let d = tempfile::tempdir().unwrap();
    let ip = "127.0.0.1".parse().unwrap();
    let password = format!("test-only-{}", rand::random::<u64>());
    Guard::set(d.path(), &password).unwrap();
    let mut g = Guard::default();
    assert!(
        g.check(d.path(), "203.0.113.2".parse().unwrap(), &password, 0)
            .is_err()
    );
    for _ in 0..5 {
        assert!(g.check(d.path(), ip, "", 1).is_err())
    }
    assert!(g.check(d.path(), ip, &password, 2).is_err());
    assert!(g.check(d.path(), ip, &password, 902).is_ok());
}
