//! Profile changes sit above immutable per-device backups. A periodic upload
//! must never roll back another device's changes or export them to a new owner.
use super::*;

fn stale() -> ApiError {
    ApiError::new(
        ErrorCode::Busy,
        "This playlist changed. Reopen it before editing.",
    )
}

pub(super) fn revision(d: &Document) -> Result<String> {
    Ok(digest(&serde_json::to_vec(d).map_err(|_| failed())?))
}

fn apply(db: &Connection, profile: &str, docs: &mut [Document]) -> Result<HashSet<String>> {
    let mut ids = HashSet::new();
    let mut docs_by_id = docs
        .iter_mut()
        .map(|d| (d.id.clone(), d))
        .collect::<HashMap<_, _>>();
    let mut query = db
        .prepare("SELECT id,base,body FROM mirrored WHERE profile=?")
        .map_err(|_| failed())?;
    let mut rows = query.query([profile]).map_err(|_| failed())?;
    while let Some(row) = rows.next().map_err(|_| failed())? {
        let key: String = row.get(0).map_err(|_| failed())?;
        let Some(d) = docs_by_id.remove(&key) else {
            continue;
        };
        let base: String = row.get(1).map_err(|_| failed())?;
        let body: Vec<u8> = row.get(2).map_err(|_| failed())?;
        // Different backup content invalidates the edit. Retain both versions
        // and do not silently apply old changes to a replaced source list.
        if revision(d)? != base {
            continue;
        }
        let changed: Document = serde_json::from_slice(&body).map_err(|_| failed())?;
        if changed.id != d.id || !changed.valid() {
            return Err(failed());
        }
        *d = changed;
        ids.insert(d.id.clone());
    }
    Ok(ids)
}

pub(super) fn read(
    ctx: &Ctx,
    device: &str,
    profile: Option<&str>,
) -> Result<(Vec<Document>, HashSet<String>)> {
    let mut docs = current(ctx, device)?;
    let ids = if let Some(profile) = profile.filter(|s| !s.is_empty())
        && !docs.is_empty()
    {
        apply(
            &store(ctx, device, false)?.ok_or_else(failed)?,
            profile,
            &mut docs,
        )?
    } else {
        HashSet::new()
    };
    Ok((docs, ids))
}

fn change(d: &mut Document, op: &Value, additions: Vec<String>) -> Result<()> {
    let index = |k: &str| {
        op[k]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n < d.song_ids.len())
            .ok_or_else(bad)
    };
    match op["action"].as_str() {
        Some("rename") => {
            d.name = op["name"]
                .as_str()
                .map(str::trim)
                .filter(|n| label(n))
                .ok_or_else(bad)?
                .into()
        }
        Some("move") => {
            let (from, to) = (index("from")?, index("to")?);
            let song = d.song_ids.remove(from);
            d.song_ids.insert(to, song);
        }
        Some("remove") => {
            let pos = index("index")?;
            d.song_ids.remove(pos);
        }
        Some("replace_song") if additions.len() == 1 => {
            let pos = index("index")?;
            d.song_ids[pos] = additions[0].clone();
        }
        Some("add") if !additions.is_empty() => d.song_ids.extend(additions),
        _ => return Err(bad()),
    }
    // Never promote a private track into the public projection.
    let allowed = d.public_song_ids.iter().collect::<HashSet<_>>();
    d.public_song_ids = d
        .song_ids
        .iter()
        .filter(|s| allowed.contains(s))
        .cloned()
        .collect();
    if !d.valid() {
        return Err(bad());
    }
    Ok(())
}

fn save_edit(
    db: &mut Connection,
    profile: &str,
    id: &str,
    op: &Value,
    additions: Vec<String>,
) -> Result<()> {
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| failed())?;
    let raw: Vec<u8> = tx
        .query_row(
            "SELECT body FROM versions JOIN current USING(hash)",
            [],
            |r| r.get(0),
        )
        .map_err(|_| failed())?;
    let mut d = documents(&raw)?
        .into_iter()
        .find(|d| d.id == id && d.kind == "playlist")
        .ok_or_else(stale)?;
    let base = revision(&d)?;
    apply(&tx, profile, std::slice::from_mut(&mut d))?;
    if op["revision"] != revision(&d)? {
        return Err(stale());
    }
    change(&mut d, op, additions)?;
    let body = serde_json::to_vec(&d).map_err(|_| failed())?;
    let size: u64 = tx
        .query_row(
            "SELECT COALESCE(sum(length(body)),0) FROM mirrored WHERE profile!=? OR id!=?",
            params![profile, id],
            |r| r.get(0),
        )
        .map_err(|_| failed())?;
    if size + body.len() as u64 > CAP as u64 {
        return Err(ApiError::new(
            ErrorCode::Busy,
            "Profile playlist storage is full.",
        ));
    }
    let count=tx.execute("INSERT INTO mirrored VALUES(?,?,?,?) ON CONFLICT(profile,id) DO UPDATE SET body=excluded.body WHERE base=excluded.base",params![profile,id,base,body]).map_err(|_|failed())?;
    if count != 1 {
        return Err(stale());
    }
    tx.commit().map_err(|_| failed())
}

pub(super) async fn write(
    ctx: &Ctx,
    (device, actor): (&str, &str),
    profile: &str,
    d: &Document,
    op: &Value,
    source: &str,
    limits: &Value,
) -> Result<()> {
    let mut additions = Vec::new();
    if op["action"] == "add" || op["action"] == "replace_song" {
        let ids = op["ids"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 2000)
            .ok_or_else(bad)?;
        let prefix = format!("server:{source}:");
        let local: Vec<String> = ids
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|s| id(s))
                    .map(str::to_owned)
                    .ok_or_else(bad)
            })
            .collect::<Result<_>>()?;
        if local
            .iter()
            .any(|s| s.starts_with("server:") && !s.starts_with(&prefix))
        {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "Choose a version on this server.",
            ));
        }
        let local = if actor == "host" {
            local
                .into_iter()
                .map(|s| s.strip_prefix(&prefix).unwrap_or(&s).to_owned())
                .collect::<Vec<_>>()
        } else {
            mapped(ctx, actor, source, &local)?
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::BadParams,
                        "Choose songs on the server or back them up first.",
                    )
                })?
        };
        if source.is_empty() {
            return Err(denied());
        }
        additions.extend(local.iter().map(|song| format!("{prefix}{song}")));
        let mask: Vec<bool> = parse(ok(ctx
            .ask(
                "library",
                "has_songs",
                json!({"ids":local,"_limits":limits}),
            )
            .await)?)?;
        if mask.len() != local.len() || mask.contains(&false) {
            return Err(denied());
        }
    }
    if profile_identity(ctx, actor, &Value::Null).await?["profile"] != profile
        || profile_identity(ctx, device, &Value::Null).await?["profile"] != profile
    {
        return Err(denied());
    }
    let mut db = store(ctx, device, false)?.ok_or_else(failed)?;
    save_edit(&mut db, profile, &d.id, op, additions)?;
    Server::register_snapshot(ctx, device).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[tokio::test]
    async fn profile_mirror_replaces_one_slot_using_the_editing_devices_mapping() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), dir.path().into());
        let owner = "a".repeat(64);
        let actor = "b".repeat(64);
        let raw=serde_json::to_vec(&json!([{"id":"mix","name":"Road","kind":"playlist","visibility":"private","song_ids":["a","b","a"],"public_song_ids":[],"options":{"shuffle":false,"repeat":"off"},"filters":[],"crate":null}])).unwrap();
        save(&ctx, &owner, &raw).unwrap();
        let db = Connection::open(ctx.data_dir().join("uploads.sqlite3")).unwrap();
        db.execute_batch("CREATE TABLE backup_links(device TEXT,local_id TEXT,song TEXT)")
            .unwrap();
        db.execute(
            "INSERT INTO backup_links VALUES(?,'a','original'),(?,'a','replacement')",
            params![owner, actor],
        )
        .unwrap();
        fake.replies.lock().unwrap().insert(
            "remote.profile_dispatch".into(),
            Outcome::Ok(json!({"profile":"one"})),
        );
        fake.replies
            .lock()
            .unwrap()
            .insert("library.has_songs".into(), Outcome::Ok(json!([true])));
        let doc = current(&ctx, &owner).unwrap().remove(0);
        let mut op = json!({"action":"replace_song","index":2,"ids":["a"],"revision":revision(&doc).unwrap()});
        write(
            &ctx,
            (&owner, &actor),
            "one",
            &doc,
            &op,
            "abc",
            &Value::Null,
        )
        .await
        .unwrap();
        let edited = read(&ctx, &owner, Some("one")).unwrap().0.remove(0);
        assert_eq!(edited.song_ids, ["a", "b", "server:abc:replacement"]);
        assert_eq!(
            mapped(&ctx, &owner, "abc", &edited.song_ids).unwrap(),
            vec![
                Some("original".to_owned()),
                None,
                Some("replacement".to_owned())
            ]
        );
        op["revision"] = json!(revision(&edited).unwrap());
        op["ids"] = json!(["server:other:unsafe"]);
        assert!(
            write(
                &ctx,
                (&owner, &actor),
                "one",
                &edited,
                &op,
                "abc",
                &Value::Null
            )
            .await
            .is_err()
        );
        op["ids"] = json!(["server:abc:studio"]);
        write(
            &ctx,
            (&owner, &actor),
            "one",
            &edited,
            &op,
            "abc",
            &Value::Null,
        )
        .await
        .unwrap();
        assert_eq!(
            read(&ctx, &owner, Some("one")).unwrap().0[0].song_ids,
            ["a", "b", "server:abc:studio"]
        );
    }

    #[test]
    fn profile_mirror_survives_reuploads_is_scoped_and_rejects_stale_edits() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), dir.path().into());
        let device = "a".repeat(64);
        let raw=serde_json::to_vec(&json!([{"id":"mix","name":"Road","kind":"playlist","visibility":"public","song_ids":["a","b","a"],"public_song_ids":["a","a"],"options":{"shuffle":false,"repeat":"off"},"filters":[],"crate":null}])).unwrap();
        save(&ctx, &device, &raw).unwrap();
        let mut db = store(&ctx, &device, false).unwrap().unwrap();
        let rev = revision(&current(&ctx, &device).unwrap()[0]).unwrap();
        let mut example = current(&ctx, &device).unwrap().remove(0);
        let replacement = json!({"action":"replace_song","index":1});
        change(&mut example, &replacement, vec!["c".into()]).unwrap();
        assert_eq!(example.song_ids, ["a", "c", "a"]);
        assert!(change(&mut example, &replacement, vec![]).is_err());
        let op = json!({"action":"remove","index":0,"revision":rev});
        save_edit(&mut db, "one", "mix", &op, vec![]).unwrap();
        assert!(save_edit(&mut db, "one", "mix", &op, vec![]).is_err());
        save(&ctx, &device, &raw).unwrap();
        let (docs, edited) = read(&ctx, &device, Some("one")).unwrap();
        assert!(edited.contains("mix"));
        assert_eq!(docs[0].song_ids, ["b", "a"]);
        assert_eq!(docs[0].public_song_ids, ["a"]);
        let (other, edited) = read(&ctx, &device, Some("two")).unwrap();
        assert!(edited.is_empty());
        assert_eq!(other[0].song_ids, ["a", "b", "a"]);
        let rev = revision(&docs[0]).unwrap();
        save_edit(
            &mut db,
            "one",
            "mix",
            &json!({"action":"rename","name":"Trip","revision":rev}),
            vec![],
        )
        .unwrap();
        assert_eq!(read(&ctx, &device, Some("one")).unwrap().0[0].name, "Trip");
    }
}
