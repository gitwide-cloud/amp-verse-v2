//! Only deliberately published search terms cross the pairing boundary.
use super::*;

fn checked(v: &Value) -> Result<Vec<String>> {
    let rows = v.as_array().filter(|a| a.len() <= 250).ok_or_else(bad)?;
    rows.iter()
        .map(|row| {
            row.as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or_else(bad)
        })
        .collect()
}

pub(super) fn published(ctx: &Ctx) -> Value {
    json!(checked(&ctx.settings().get()["hitlist"]).unwrap_or_default())
}

pub(super) fn change(ctx: &Ctx, p: Value) -> Result<Value> {
    let mut cfg = ctx.settings().get();
    let mut rows = if cfg["hitlist"].is_null() {
        vec![]
    } else {
        checked(&cfg["hitlist"])?
    };
    let term = checked(&json!([p["term"]]))?.remove(0);
    match p["op"].as_str() {
        Some("add") if !rows.contains(&term) => rows.push(term),
        Some("add") => (),
        Some("remove") => rows.retain(|s| s != &term),
        _ => return Err(bad()),
    }
    cfg["hitlist"] = json!(rows);
    checked(&cfg["hitlist"])?;
    ctx.settings().set(cfg)?;
    Ok(json!(rows))
}

impl Server {
    pub(super) fn hitlist(&self, ctx: &Ctx, update: Option<Value>) -> Result<Value> {
        if self.host {
            return Ok(published(ctx));
        }
        let Some(scope) = self.catalog_sync.mirror.scope.as_deref() else {
            return Ok(json!([]));
        };
        let db = metadata::db(&ctx.data_dir()).map_err(|_| failed())?;
        if let Some(v) = update {
            let rows = checked(&v)?;
            db.execute(
                "INSERT OR REPLACE INTO hitlist(id,scope,data) VALUES(1,?1,?2)",
                rusqlite::params![scope, json!(rows).to_string()],
            )
            .map_err(|_| failed())?;
            return Ok(json!(rows));
        }
        use rusqlite::OptionalExtension;
        let data: Option<String> = db
            .query_row("SELECT data FROM hitlist WHERE scope=?1", [scope], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|_| failed())?;
        Ok(json!(checked(
            &serde_json::from_str(data.as_deref().unwrap_or("[]")).map_err(|_| failed())?
        )?))
    }
}
#[test]
fn only_bounded_plain_search_terms_are_shared() {
    assert_eq!(
        checked(&json!(["  Song (live) "])).unwrap(),
        ["Song (live)"]
    );
    assert!(checked(&json!([{"playlist":"private"}])).is_err());
    assert!(checked(&json!(vec!["x"; 251])).is_err());
    assert!(checked(&json!(["x".repeat(257)])).is_err());
}
