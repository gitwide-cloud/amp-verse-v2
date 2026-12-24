use super::*;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
struct Attempts {
    recent: VecDeque<u64>,
    failures: u8,
    until: u64,
    expires: u64,
}

#[derive(Default)]
pub(super) struct Guard {
    attempts: HashMap<IpAddr, Attempts>,
}

fn length(password: &str) -> Result<usize> {
    let n = password.chars().take(4097).count();
    if n > 4096 {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "That password is too long (over 4,096 characters).",
        ));
    }
    Ok(n)
}

impl Guard {
    pub fn set(dir: &Path, password: &str) -> Result<()> {
        if length(password)? < 6 {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "Use at least 6 characters.",
            ));
        }
        let salt = SaltString::generate(&mut OsRng);
        let phc = Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map_err(|_| failed())?
            .to_string();
        atomic(dir, PASSWORD_FILE, phc.as_bytes())
    }

    fn attempt(&mut self, ip: IpAddr, time: u64) -> Result<&mut Attempts> {
        let ip = ip.to_canonical();
        if !lan(ip) {
            return Err(denied());
        }
        self.attempts.retain(|_, v| v.expires > time);
        if self.attempts.len() >= 256 && !self.attempts.contains_key(&ip) {
            return Err(denied());
        }
        let a = self.attempts.entry(ip).or_default();
        a.recent.retain(|t| t.saturating_add(60) > time);
        if a.until > time || a.recent.len() >= 5 {
            return Err(denied());
        }
        a.recent.push_back(time);
        a.failures = a.failures.saturating_add(1);
        if a.failures >= 10 {
            a.until = time.saturating_add(60u64 << (a.failures - 10).min(6));
        }
        a.expires = time.max(a.until).saturating_add(900);
        Ok(a)
    }

    pub fn check(&mut self, dir: &Path, ip: IpAddr, password: &str, time: u64) -> Result<()> {
        let a = self.attempt(ip, time)?;
        // Previously valid short multibyte passphrases must still unlock upgrades.
        length(password)?;
        let phc = std::fs::read_to_string(dir.join(PASSWORD_FILE)).map_err(|_| denied())?;
        let h = PasswordHash::new(&phc).map_err(|_| denied())?;
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .map_err(|_| denied())?;
        // Each paired control action authenticates again. Charge only failures
        // against the rolling budget, keeping prior failures for this IP.
        a.recent.pop_back();
        a.until = 0;
        a.failures = 0;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn lockout_and_network_scope() {
    let ip = "127.0.0.1".parse().unwrap();
    let mut g = Guard::default();
    assert!(g.attempt("203.0.113.2".parse().unwrap(), 0).is_err());
    for t in 1..=5 {
        assert!(g.attempt(ip, t).is_ok())
    }
    assert!(g.attempt(ip, 60).is_err());
    assert!(g.attempt("::ffff:127.0.0.1".parse().unwrap(), 60).is_err());
    assert!(g.attempt("192.168.1.2".parse().unwrap(), 60).is_ok());
    for t in 61..=65 {
        assert!(g.attempt(ip, t).is_ok())
    }
    assert!(g.attempt(ip, 124).is_err());
    assert!(g.attempt(ip, 125).is_ok());
    assert!(g.attempt(ip, 244).is_err());
    assert!(g.attempt(ip, 245).is_ok());
}

#[cfg(test)]
#[test]
fn unicode_password_boundaries() {
    let d = tempfile::tempdir().unwrap();
    let ip = "127.0.0.1".parse().unwrap();
    let mut g = Guard::default();
    for n in [5, 4097] {
        let e = Guard::set(d.path(), &"🎧".repeat(n)).unwrap_err();
        assert_eq!(e.code, ErrorCode::BadParams);
    }
    for n in [6, 300] {
        let value = "🎧".repeat(n);
        Guard::set(d.path(), &value).unwrap();
        g.check(d.path(), ip, &value, 0).unwrap();
    }
    assert_eq!(
        g.check(d.path(), ip, &"🎧".repeat(4097), 0)
            .unwrap_err()
            .code,
        ErrorCode::BadParams
    );
}
