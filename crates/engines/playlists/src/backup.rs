//! A restore document uses stable identifiers and never includes a filesystem location.
use super::*;
async fn detail(ctx: &Ctx, roots: &[Folder], id: &str, audience: Option<bool>) -> Result<Value> {
    let params = json!({"id":id});
    if id.starts_with("crate:") {
        return crates::dispatch(
            ctx,
            roots.to_vec(),
            Request {
                id: 1,
                engine: "playlists".parse().unwrap(),
                method: "get".into(),
                params,
                origin: Origin::Engine {
                    engine: "server".parse().unwrap(),
                },
            },
            audience,
        )
        .await;
    }
    indexed(ctx, roots.to_vec(), "get".into(), params, audience).await
}
pub(super) async fn snapshot(ctx: &Ctx, roots: Vec<Folder>) -> Result<Value> {
    let local = roots.clone();
    let mut summaries = tokio::task::spawn_blocking(move || list(&local))
        .await
        .map_err(|_| failed())??;
    for row in crates::summaries(ctx, &json!({}))? {
        summaries.push(parse(row)?);
    }
    summaries.sort_by(|a, b| a.id.cmp(&b.id));
    let ids = summaries.iter().map(|s| s.id.as_str()).collect::<Vec<_>>();
    let public = project(ctx, true, &ids, &[])
        .await?
        .lists
        .into_iter()
        .collect::<std::collections::HashSet<_>>();
    let unlisted = project(ctx, false, &ids, &[])
        .await?
        .lists
        .into_iter()
        .collect::<std::collections::HashSet<_>>();
    let mut documents = Vec::new();
    let mut size = 0;
    for item in summaries {
        let mut data = detail(ctx, &roots, &item.id, None).await?;
        let mut visible = json!([]);
        let visibility = if public.contains(&item.id) {
            // Re-expand nested crates for a public audience before sending anything.
            visible = detail(ctx, &roots, &item.id, Some(true)).await?["song_ids"].take();
            "public"
        } else if unlisted.contains(&item.id) {
            "unlisted"
        } else {
            "private"
        };
        let row = json!({"id":item.id,"name":item.name,"kind":item.kind,"visibility":visibility,
            "options":data["options"].take(),"song_ids":data["song_ids"].take(),"public_song_ids":visible,
            "filters":data["filters"].take(),"crate":if item.kind=="crate"{data["crate"].take()}else{Value::Null}});
        size += serde_json::to_vec(&row).map_err(|_| failed())?.len() + 1;
        if size >= 16 * 1024 * 1024 || documents.len() >= 4096 {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "The playlist backup exceeds 16 MiB or 4,096 lists.",
            ));
        }
        documents.push(row);
    }
    Ok(Value::Array(documents))
}
