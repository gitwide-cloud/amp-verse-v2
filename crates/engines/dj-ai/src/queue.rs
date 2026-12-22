//! Adapted from v1 song_requests.rs. Host sessions are enforced by Remote.
//! Pending requests and replay protection survive DJ engine restarts.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    path::Path,
};

#[derive(Serialize, Deserialize, Clone, Default)]
pub(super) struct Queue {
    pub pending: VecDeque<SongRequest>,
    seen: VecDeque<SongRequest>,
    blocked: BTreeSet<String>,
    pub next: Option<String>,
    serial: u64,
}

impl Queue {
    pub fn load(dir: &Path) -> Result<Self> {
        let file = dir.join("requests.json");
        match fs::read(file) {
            Ok(data) => serde_json::from_slice(&data).map_err(|_| failed()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(failed()),
        }
    }
    pub fn save(&self, ctx: &Ctx) -> Result<()> {
        let dir = ctx.data_dir();
        fs::create_dir_all(&dir).map_err(|_| failed())?;
        let mut f = tempfile::NamedTempFile::new_in(&dir).map_err(|_| failed())?;
        serde_json::to_writer(&mut f, self).map_err(|_| failed())?;
        f.as_file().sync_all().map_err(|_| failed())?;
        f.persist(dir.join("requests.json")).map_err(|_| failed())?;
        ctx.announce("dj.ai.requests", &self.pending);
        Ok(())
    }
    pub fn add(&mut self, params: AddRequest) -> Result<SongRequest> {
        if self.blocked.contains(&params.from) {
            return Err(denied());
        }
        let id = match params.id {
            Some(id) if !id.starts_with("auto-") && valid(&id) => id,
            Some(_) => return Err(bad()),
            None => {
                self.serial = self.serial.checked_add(1).ok_or_else(failed)?;
                format!("auto-{}", self.serial)
            }
        };
        let request = SongRequest {
            id,
            song: params.song,
            from: params.from,
        };
        if let Some(previous) = self
            .seen
            .iter()
            .chain(&self.pending)
            .find(|r| r.id == request.id)
        {
            return if *previous == request {
                Ok(request)
            } else {
                Err(bad())
            };
        }
        if self.pending.len() >= 100 {
            return Err(ApiError::new(ErrorCode::Busy, "Request queue is full."));
        }
        self.pending.push_back(request.clone());
        self.seen.push_back(request.clone());
        if self.seen.len() > 256 {
            self.seen.pop_front();
        }
        Ok(request)
    }
    pub fn remove(&mut self, id: &str) {
        self.pending.retain(|r| r.id != id);
        if self.next.as_deref() == Some(id) {
            self.next = None;
        }
    }
    pub fn block(&mut self, guest: String) {
        self.pending.retain(|r| r.from != guest);
        self.next = self
            .next
            .take()
            .filter(|id| self.pending.iter().any(|r| r.id == *id));
        self.blocked.insert(guest);
    }
}

#[test]
fn requests_are_idempotent_bounded_and_guest_scoped() {
    let mut q = Queue::default();
    let add = |id: &str, from: &str| AddRequest {
        id: Some(id.into()),
        song: "track".into(),
        from: from.into(),
    };
    q.add(add("one", "guest")).unwrap();
    q.add(add("one", "guest")).unwrap();
    assert!(q.add(add("one", "someone")).is_err());
    q.remove("one");
    q.add(add("one", "guest")).unwrap();
    assert!(q.pending.is_empty());
    q.block("guest".into());
    assert!(q.add(add("two", "guest")).is_err());
    for i in 0..100 {
        q.add(add(&format!("q{i}"), "other")).unwrap();
    }
    assert_eq!(
        q.add(add("extra", "other")).unwrap_err().code,
        ErrorCode::Busy
    );
}
