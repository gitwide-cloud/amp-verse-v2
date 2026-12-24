#[path = "../src/watch.rs"]
mod watch;
use serde_json::json;
use watch::Track;

#[test]
fn server_title_artist_and_cover_come_from_authorized_song_only() {
    let settings = json!({"server_name":"Studio","peer":{"device":"one","name":"Old name"}});
    let mut state = json!({"state":"playing","song":"song1","position":{"seconds":2}});
    let mut cache = Track::default();
    assert_eq!(
        cache.request(&settings, &state),
        Some(json!({"engine":"library","method":"song","params":{"id":"song1"}}))
    );
    cache.receive(&json!({"title":"Tone","artist":"Test artist","art":"data:image/png;base64,AAAA","path":"ignored"}));
    cache.project(&settings, &mut state);
    assert_eq!(state["name"], "Studio");
    assert_eq!(state["title"], "Tone");
    assert_eq!(state["artist"], "Test artist");
    assert_eq!(state["art"], "data:image/png;base64,AAAA");
    assert_eq!(state["position"]["seconds"], 2);
    assert!(state.get("path").is_none());
    state["state"] = json!("paused");
    assert!(cache.request(&settings, &state).is_none());
}

#[test]
fn failures_track_changes_and_repairing_cannot_reuse_old_metadata() {
    let settings = json!({"peer":{"device":"old","address":"private"}});
    let mut state = json!({"state":"playing","song":"a"});
    let mut cache = Track::default();
    assert!(cache.request(&settings, &state).is_some());
    cache.receive(&json!({"title":"  "}));
    assert!(cache.request(&settings, &state).is_some());
    cache.receive(&json!({"title":"First","art":"file:///invalid"}));
    cache.project(&settings, &mut state);
    assert_eq!(state["name"], "Server");
    assert!(state.get("art").is_none());
    let new = json!({"peer":{"device":"new","name":"Legacy"}});
    let mut next = json!({"state":"playing","song":"a"});
    assert!(cache.request(&new, &next).is_some());
    cache.project(&new, &mut next);
    assert_eq!(next["name"], "Legacy");
    assert!(next.get("title").is_none());
    cache.receive(&json!({"title":"Another"}));
    next["song"] = json!("b");
    assert!(cache.request(&new, &next).is_some());
    cache.project(&new, &mut next);
    assert!(next.get("title").is_none());
}

#[test]
fn no_song_lookup_for_books_stopped_or_external_files() {
    let mut cache = Track::default();
    let settings = json!({"server_name":"Desk"});
    let mut book =
        json!({"state":"playing","song":"b","book":{"title":"Book","chapter":"Chapter"}});
    assert!(cache.request(&settings, &book).is_none());
    cache.project(&settings, &mut book);
    assert_eq!(book["title"], "Chapter");
    assert_eq!(book["artist"], "Book");
    for state in [
        json!({"state":"stopped","song":"s"}),
        json!({"state":"playing","song":"file:3"}),
        json!({"state":"playing"}),
    ] {
        assert!(cache.request(&settings, &state).is_none());
    }
}
