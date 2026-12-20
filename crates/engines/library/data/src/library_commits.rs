//! Semantic notifications emitted only after successful metadata publication in this process.
//! No filesystem polling and no network work occurs on a commit path.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock, Weak},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Playlists,
    Catalog,
    Preparation,
    Tasks,
    Library,
}
impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playlists => "playlists",
            Self::Catalog => "catalog",
            Self::Preparation => "preparation",
            Self::Tasks => "tasks",
            Self::Library => "library",
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Changes {
    pub playlists: u64,
    pub catalog: u64,
    pub preparation: u64,
    pub analysis: u64,
    pub tasks: u64,
    pub library: u64,
}
impl Changes {
    fn advance(&mut self, kind: Kind) {
        let count = match kind {
            Kind::Playlists => &mut self.playlists,
            Kind::Catalog => &mut self.catalog,
            Kind::Preparation => &mut self.preparation,
            Kind::Tasks => &mut self.tasks,
            Kind::Library => &mut self.library,
        };
        *count = count.saturating_add(1);
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Commit {
    pub root: PathBuf,
    pub epoch: String,
    pub sequence: u64,
    pub kinds: BTreeSet<Kind>,
    pub changes: Changes,
}
#[derive(Default)]
struct State {
    closed: bool,
    pending: BTreeMap<PathBuf, Commit>,
}
#[derive(Default)]
struct Mailbox {
    state: Mutex<State>,
    changed: Condvar,
}
#[derive(Clone)]
pub struct Receiver {
    mailbox: Arc<Mailbox>,
}
impl Receiver {
    /// Drain committed changes without blocking the UI or walking the filesystem.
    pub fn try_recv(&self) -> Option<Commit> {
        self.mailbox
            .state
            .lock()
            .unwrap()
            .pending
            .pop_first()
            .map(|(_, commit)| commit)
    }
    pub fn recv(&self) -> Option<Commit> {
        let mut state = self.mailbox.state.lock().unwrap();
        loop {
            if state.closed {
                return None;
            }
            if let Some((_, commit)) = state.pending.pop_first() {
                return Some(commit);
            }
            state = self.mailbox.changed.wait(state).unwrap();
        }
    }
    pub fn close_and_drain(&self) -> Vec<Commit> {
        let mut state = self.mailbox.state.lock().unwrap();
        state.closed = true;
        let pending = std::mem::take(&mut state.pending).into_values().collect();
        self.mailbox.changed.notify_all();
        pending
    }
    pub fn close(&self) {
        drop(self.close_and_drain());
    }
}
fn subscribers() -> &'static Mutex<Vec<Weak<Mailbox>>> {
    static BUS: OnceLock<Mutex<Vec<Weak<Mailbox>>>> = OnceLock::new();
    BUS.get_or_init(Default::default)
}
pub fn subscribe() -> Receiver {
    let receiver = Receiver {
        mailbox: Arc::new(Mailbox::default()),
    };
    subscribers()
        .lock()
        .unwrap()
        .push(Arc::downgrade(&receiver.mailbox));
    receiver
}
pub fn kind(document: &Path) -> Option<(PathBuf, Kind)> {
    let root = crate::storage::root_for(document);
    let relative = document.strip_prefix(root.join("ampdj")).ok()?;
    let name = relative.file_name()?.to_str()?;
    if name.contains(".conflict-") || name.contains(".proposal-") || name.contains(".draft-") {
        return None;
    }
    let text = relative.to_string_lossy().replace('\\', "/");
    let kind = if text == "smart-playlists.json"
        || (text.starts_with("playlists/") && text.ends_with(".json"))
    {
        Kind::Playlists
    } else if text.starts_with("tracks/") && text.ends_with(".json") {
        Kind::Preparation
    } else if text == "music-sources.json" || text == "song-registry.json" {
        Kind::Catalog
    } else if text == "library.json"
        || text == "playback.json"
        || (text.starts_with("playlist-learning/") && text.ends_with(".json"))
    {
        Kind::Library
    } else {
        return None;
    };
    Some((root, kind))
}
/// Called after DB/shard replacement or native document rename and fsync succeeds.
pub(crate) fn committed(document: &Path) {
    let Some((root, kind)) = kind(document) else {
        return;
    };
    emit(root, kind);
}
pub(crate) fn tasks_committed(root: &Path) {
    emit(root.into(), Kind::Tasks);
}
fn emit(root: PathBuf, kind: Kind) {
    static EPOCH: OnceLock<String> = OnceLock::new();
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut subscribers = subscribers().lock().unwrap();
    static COUNTERS: OnceLock<Mutex<BTreeMap<PathBuf, Changes>>> = OnceLock::new();
    let changes = {
        let mut all = COUNTERS.get_or_init(Default::default).lock().unwrap();
        let counts = all.entry(root.clone()).or_default();
        counts.advance(kind);
        counts.clone()
    };
    let commit = Commit {
        root,
        epoch: EPOCH.get_or_init(crate::coordination::token).clone(),
        sequence: SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
        kinds: BTreeSet::from([kind]),
        changes,
    };
    subscribers.retain(|weak| {
        let Some(mailbox) = weak.upgrade() else {
            return false;
        };
        let mut state = mailbox.state.lock().unwrap();
        if state.closed {
            return false;
        }
        let pending = state
            .pending
            .entry(commit.root.clone())
            .or_insert_with(|| commit.clone());
        pending.kinds.extend(commit.kinds.iter().copied());
        pending.sequence = commit.sequence;
        pending.epoch = commit.epoch.clone();
        pending.changes = commit.changes.clone();
        mailbox.changed.notify_one();
        true
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    fn document(root: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(root.join("ampdj")).unwrap();
        std::fs::write(
            root.join("ampdj/library.json"),
            r#"{"version":1,"id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"}"#,
        )
        .unwrap();
        root.join("ampdj").join(name)
    }
    #[test]
    fn committed_native_and_database_documents_emit_semantic_events() {
        let dir = tempfile::tempdir().unwrap();
        let path = document(dir.path(), "smart-playlists.json");
        let receiver = subscribe();
        crate::coordination::atomic_write(&path, &serde_json::json!({"version":1})).unwrap();
        let event = loop {
            let event = receiver.recv().unwrap();
            if event.root == dir.path() {
                break event;
            }
        };
        assert_eq!(event.root, dir.path());
        assert_eq!(event.kinds, BTreeSet::from([Kind::Playlists]));
        crate::catalog_db::compact(dir.path()).unwrap();
        assert!(crate::catalog_db::write(&path, br#"{"version":2}"#).unwrap());
        let event = loop {
            let event = receiver.recv().unwrap();
            if event.root == dir.path() {
                break event;
            }
        };
        assert!(event.kinds.contains(&Kind::Playlists));
        receiver.close();
        assert!(receiver.recv().is_none());
    }
    #[test]
    fn shared_queue_commit_emits_tasks_even_without_native_marker_observation() {
        let dir = tempfile::tempdir().unwrap();
        document(dir.path(), "smart-playlists.json");
        std::fs::write(dir.path().join("song.wav"), b"fixture").unwrap();
        let queue = crate::analysis_queue::Queue::for_library(
            dir.path(),
            &format!("commit-test-{}", crate::coordination::token()),
        )
        .unwrap();
        let receiver = subscribe();
        assert_eq!(
            queue.enqueue([(PathBuf::from("song.wav"), false)]).unwrap(),
            1
        );
        let event = loop {
            let event = receiver.recv().unwrap();
            if event.root == dir.path() {
                break event;
            }
        };
        assert!(event.kinds.contains(&Kind::Tasks));
        assert!(event.changes.tasks > 0);
        assert_eq!(
            queue.enqueue([(PathBuf::from("song.wav"), false)]).unwrap(),
            0
        );
        assert!(
            !receiver
                .close_and_drain()
                .iter()
                .any(|e| e.root == dir.path())
        );
    }
    #[test]
    fn coalesces_real_kinds_and_excludes_internal_coordination_files() {
        let dir = tempfile::tempdir().unwrap();
        let smart = document(dir.path(), "smart-playlists.json");
        let receiver = subscribe();
        committed(&smart);
        committed(&dir.path().join("ampdj/music-sources.json"));
        let event = loop {
            let event = receiver.recv().unwrap();
            if event.root == dir.path() {
                break event;
            }
        };
        assert_eq!(
            event.kinds,
            BTreeSet::from([Kind::Playlists, Kind::Catalog])
        );
        for name in [
            "catalog.ampdb-wal",
            "library-events.key",
            "catalog-publication.lock",
            "playlists/x.conflict-abc.json",
        ] {
            assert!(kind(&dir.path().join("ampdj").join(name)).is_none());
        }
    }
}
