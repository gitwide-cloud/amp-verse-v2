//! Private GitHub Git Data adapter. All routes are relative to one pinned repo.
//! Host connector enforces HTTPS, rate budget, no redirects and bounded responses.
use super::*;
use serde_json::json;
use std::collections::BTreeMap;

#[async_trait::async_trait]
pub trait Repository: Send {
    /// Return None only for a non-fast-forward update of the main ref.
    async fn request(&mut self, verb: &str, route: &str, body: Value) -> Result<Option<Value>>;
}

async fn call(repo: &mut dyn Repository, verb: &str, route: &str, data: Value) -> Result<Value> {
    repo.request(verb, route, data).await?.ok_or_else(denied)
}

fn sha(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(bad)
}

struct Tree {
    parent: String,
    root: String,
    entries: BTreeMap<String, String>,
}

async fn tree(repo: &mut dyn Repository, member: &str) -> Result<Tree> {
    if !identifier(member) || call(repo, "GET", "", Value::Null).await?["private"] != true {
        return Err(denied());
    }
    let commit = call(repo, "GET", "commits/main", Value::Null).await?;
    let parent = sha(&commit["sha"])?.to_owned();
    let root = sha(&commit["commit"]["tree"]["sha"])?.to_owned();
    let data = call(
        repo,
        "GET",
        &format!("git/trees/{root}?recursive=1"),
        Value::Null,
    )
    .await?;
    if data["truncated"] != false {
        return Err(bad());
    }
    let prefix = format!("members/{member}/playlists/");
    let mut entries = BTreeMap::new();
    for entry in data["tree"].as_array().ok_or_else(bad)? {
        let name = entry["path"].as_str().ok_or_else(bad)?;
        let Some(id) = name
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(".json"))
        else {
            continue;
        };
        if !identifier(id) {
            continue;
        }
        if entry["mode"] != "100644"
            || entry["type"] != "blob"
            || entry["size"]
                .as_u64()
                .is_none_or(|n| n > MAX_DOCUMENT as u64)
            || entries.len() >= super::super::MAX_LISTS
            || entries
                .insert(name.to_owned(), sha(&entry["sha"])?.to_owned())
                .is_some()
        {
            return Err(bad());
        }
    }
    Ok(Tree {
        parent,
        root,
        entries,
    })
}

/// Full initial read. Callers must replace the member cache only after success.
pub async fn read(
    repo: &mut dyn Repository,
    circle: &str,
    member: &str,
    pin: &VerifyingKey,
) -> Result<Vec<Value>> {
    let state = tree(repo, member).await?;
    let mut documents = Vec::new();
    for (name, blob) in state.entries {
        let file = call(repo, "GET", &format!("git/blobs/{blob}"), Value::Null).await?;
        if file["encoding"] != "base64" || file["sha"] != blob {
            return Err(bad());
        }
        let content = file["content"]
            .as_str()
            .filter(|s| s.len() <= 2 * MAX_DOCUMENT)
            .ok_or_else(bad)?;
        let bytes = STANDARD
            .decode(content.replace(['\r', '\n'], ""))
            .map_err(|_| bad())?;
        documents.push(verify(circle, member, &name, &bytes, pin)?)
    }
    Ok(documents)
}

/// Publish one explicitly requested batch. Resolve a concurrent writer by
/// re-reading both local visibility and the shared tree before retrying.
pub async fn publish(
    repo: &mut dyn Repository,
    ctx: &Ctx,
    circle: &str,
    key: &SigningKey,
) -> Result<()> {
    for _ in 0..=3 {
        let owner = get(&open(ctx)?, circle)?["members"][0]["id"]
            .as_str()
            .ok_or_else(bad)?
            .to_owned();
        let state = tree(repo, &owner).await?;
        let desired = snapshot(ctx, circle, key).await?;
        if owner != desired.member {
            return Err(denied());
        }
        let mut changes = Vec::new();
        let mut remaining = state.entries;
        for (name, data) in desired.files {
            remaining.remove(&name);
            changes.push(json!({"path":name,"mode":"100644","type":"blob","content":String::from_utf8(data).map_err(|_|bad())?}));
        }
        for name in remaining.keys() {
            changes.push(json!({"path":name,"mode":"100644","type":"blob","sha":null}));
        }
        if changes.is_empty() {
            return Ok(());
        }
        let response = call(
            repo,
            "POST",
            "git/trees",
            json!({"base_tree":state.root,"tree":changes}),
        )
        .await?;
        let tree_sha = sha(&response["sha"])?;
        if tree_sha == state.root {
            return Ok(());
        }
        let commit = call(
            repo,
            "POST",
            "git/commits",
            json!({"message":"Update shared playlists","tree":tree_sha,"parents":[state.parent]}),
        )
        .await?;
        let next = sha(&commit["sha"])?;
        if let Some(result) = repo
            .request(
                "PATCH",
                "git/refs/heads/main",
                json!({"sha":next,"force":false}),
            )
            .await?
        {
            if result["object"]["sha"] != next {
                return Err(denied());
            }
            return Ok(());
        }
    }
    Err(denied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    struct Writer {
        path: String,
        updates: usize,
    }
    #[async_trait::async_trait]
    impl Repository for Writer {
        async fn request(&mut self, verb: &str, route: &str, body: Value) -> Result<Option<Value>> {
            let root = "1".repeat(40);
            let next = "2".repeat(40);
            Ok(Some(match (verb, route) {
                ("GET", "") => json!({"private":true}),
                ("GET", "commits/main") => json!({"sha":root,"commit":{"tree":{"sha":root}}}),
                ("GET", s) if s.starts_with("git/trees/") => json!({"truncated":false,"tree":[
                    {"path":self.path,"mode":"100644","type":"blob","sha":root,"size":2048},
                    {"path":"members/another/playlists/example.json"}]}),
                ("POST", "git/trees") => {
                    assert_eq!(
                        body,
                        json!({"base_tree":root,"tree":[{"path":self.path,"mode":"100644","type":"blob","sha":null}]})
                    );
                    json!({"sha":next})
                }
                ("POST", "git/commits") => json!({"sha":next}),
                ("PATCH", "git/refs/heads/main") => {
                    assert_eq!(body, json!({"force":false,"sha":next}));
                    self.updates += 1;
                    if self.updates == 1 {
                        return Ok(None);
                    }
                    json!({"object":{"sha":next}})
                }
                _ => panic!("unexpected route"),
            }))
        }
    }

    #[tokio::test]
    async fn disabling_lists_reconciles_only_our_folder_even_after_a_ref_race() {
        use amp_engine_sdk::FakeCore;
        let dir = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("circles".parse().unwrap(), dir.path().into());
        let card = crate::circles::run(&ctx, "create", json!({"name":"Fixture"}))
            .await
            .unwrap();
        let mut repo = Writer {
            path: path(
                card["members"][0]["id"].as_str().unwrap(),
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            )
            .unwrap(),
            updates: 0,
        };
        publish(
            &mut repo,
            &ctx,
            card["id"].as_str().unwrap(),
            &SigningKey::from_bytes(&[3; 32]),
        )
        .await
        .unwrap();
        assert_eq!(repo.updates, 2);
        assert!(core.calls.lock().unwrap().is_empty());
    }
    struct Fake(VecDeque<(String, Value)>);
    #[async_trait::async_trait]
    impl Repository for Fake {
        async fn request(&mut self, verb: &str, route: &str, _: Value) -> Result<Option<Value>> {
            assert_eq!(verb, "GET");
            let (expected, result) = self.0.pop_front().unwrap();
            assert_eq!(route, expected);
            Ok(Some(result))
        }
    }
    #[tokio::test]
    async fn private_tree_reads_only_pinned_member_playlist_blobs() {
        let circle = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let member = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let item = "cccccccccccccccccccccccccccccccc";
        let key = SigningKey::from_bytes(&[4; 32]);
        let pin = key.verifying_key();
        let list = json!({"id":item,"name":"Test","updated":100,"songs":[{"title":"Tone","artist":"Test","audio_hash":"aaaaaaaaaaaaaaaa","duration_ms":1200}],"visibility":"public"});
        let (name, bytes) = encode(
            circle,
            member,
            serde_json::from_value(list.clone()).unwrap(),
            &key,
        )
        .unwrap();
        let hash = "1".repeat(40);
        let mut repo = Fake(VecDeque::from([
            (String::new(), json!({"private":false})),
            (String::new(), json!({"private":true})),
            (
                "commits/main".into(),
                json!({"sha":hash,"commit":{"tree":{"sha":hash}}}),
            ),
            (
                format!("git/trees/{hash}?recursive=1"),
                json!({"truncated":false,"tree":[{"path":"media/other.mp3"},{"path":name,"mode":"100644","type":"blob","sha":hash,"size":bytes.len()}]}),
            ),
            (
                format!("git/blobs/{hash}"),
                json!({"encoding":"base64","sha":hash,"content":STANDARD.encode(bytes)}),
            ),
        ]));
        assert!(read(&mut repo, circle, member, &pin).await.is_err());
        assert_eq!(
            read(&mut repo, circle, member, &pin).await.unwrap(),
            vec![list]
        );
        assert!(repo.0.is_empty());
    }
}
