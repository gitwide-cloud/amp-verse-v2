use super::*;

fn segment(path: &Path, duration: f64) -> Result<Vec<V>, ApiError> {
    // amp-pcm emits stereo frames at 48 kHz, including across decoder blocks.
    let mut samples = 0u64;
    let mut quiet = 0u64;
    let mut heard = false;
    let mut starts = vec![0.];
    amp_pcm::blocks(path, 0., |block, _| {
        for pair in block.as_chunks::<2>().0 {
            if pair[0].abs().max(pair[1].abs()) < 0.0032 {
                quiet += 1;
            } else {
                if heard && quiet >= 96000 {
                    let at = (samples - quiet / 2) as f64 / 48000.;
                    if at < duration {
                        starts.push(at)
                    }
                }
                heard = true;
                quiet = 0;
            }
            samples += 1;
        }
        Ok(())
    })
    .map_err(fail)?;
    Ok(starts.iter().enumerate().map(|(index,&start)|{
        let end=starts.get(index+1).copied().unwrap_or(duration);
        json!({"index":index,"title":format!("Chapter {}",index+1),"start":start,"end":end,"source":"silence"})
    }).collect())
}

fn detect(tracks: &[V], duration: f64) -> Result<Vec<V>, ApiError> {
    if let [file] = tracks {
        return segment(Path::new(file["path"].as_str().ok_or_else(bad)?), duration);
    }
    if tracks.is_empty() {
        return Err(bad());
    }
    let mut result = vec![];
    for (index, file) in tracks.iter().enumerate() {
        let start = file["start"].as_f64().ok_or_else(bad)?;
        let end = tracks
            .get(index + 1)
            .and_then(|next| next["start"].as_f64())
            .unwrap_or(duration);
        let path = Path::new(file["path"].as_str().ok_or_else(bad)?);
        let title = path.file_stem().unwrap_or_default().to_string_lossy();
        result.push(json!({"index":index,"title":title,"start":start,"end":end,"source":"file"}));
    }
    Ok(result)
}

pub(super) fn start(
    tasks: &mut tokio::task::JoinSet<()>,
    db: &Connection,
    c: &Ctx,
    id: &str,
    data: &V,
) -> Result<V, ApiError> {
    while tasks.try_join_next().is_some() {}
    if !tasks.is_empty() {
        return Err(ApiError::new(
            ErrorCode::Busy,
            "Bookshelf is already looking for chapters.",
        ));
    }
    if data["book"]["locked"] == true {
        return Err(ApiError::new(ErrorCode::Denied, "Locked by Audible."));
    }
    let raw: String = db
        .query_row("SELECT tracks FROM books WHERE id=?", [id], |r| r.get(0))
        .map_err(fail)?;
    let tracks: Vec<V> = serde_json::from_str(&raw).map_err(fail)?;
    let duration = data["book"]["duration"].as_f64().ok_or_else(bad)?;
    let old = data["chapters"].to_string();
    let id = id.to_owned();
    let ctx = c.clone();
    tasks.spawn(async move{
        let result=tokio::task::spawn_blocking(move || detect(&tracks,duration)).await;
        let saved=if let Ok(Ok(chapters))=result {
            open(&ctx).and_then(|conn|{
                conn.execute("UPDATE books SET data=json_set(data,'$.chapters',json(?1),'$.book.chapters',?2) WHERE id=?3 AND data -> '$.chapters'=json(?4)",rusqlite::params![json!(chapters).to_string(),chapters.len() as i64,id,old]).map_err(fail)
            }).is_ok_and(|n|n==1)
        }else{false};
        ctx.announce("bookshelf.changed",json!({"id":id,"chapters":if saved{"done"}else{"failed"}}));
    });
    Ok(json!({"state":"running"}))
}
