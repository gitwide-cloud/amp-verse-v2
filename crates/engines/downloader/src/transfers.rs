use super::*;
impl Downloader {
    pub(super) async fn transfer(
        &mut self,
        m: &str,
        p: Value,
        ctx: &Ctx,
    ) -> Result<Value, ApiError> {
        if m == "read_completed" {
            let request: ReadCompleted = parse(p)?;
            let (path, transfer_id) = self
                .queue
                .completed_file(request.job, request.index)
                .ok_or_else(bad)?;
            let mut chunk = read_chunk(ctx, path, transfer_id, request.offset).await?;
            if request.offset == 0
                && let Some(source) = self.queue.source(request.job)
            {
                chunk["source"] = json!(source);
            }
            return Ok(chunk);
        }
        if m == "queue" {
            return Ok(json!(self.jobs()));
        }
        if m == "retry_failed" {
            let fields = p
                .as_object()
                .filter(|fields| fields.len() == 1)
                .ok_or_else(bad)?;
            let target = if fields.get("all") == Some(&Value::Bool(true)) {
                None
            } else {
                Some(parse::<Cancel>(p)?.job)
            };
            return Ok(json!({"retried": self.queue.retry_failed(target)}));
        }
        if m == "cancel" {
            let id = parse::<Cancel>(p)?.job;
            if !self.jobs().iter().any(|j| j.job == id) {
                return Err(bad());
            }
            self.queue.cancel(id.into());
            return Ok(Value::Null);
        }
        Err(bad())
    }
}
async fn read_chunk(
    ctx: &Ctx,
    path: PathBuf,
    transfer_id: String,
    offset: u64,
) -> Result<Value, ApiError> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let root = tokio::fs::canonicalize(ctx.data_dir())
        .await
        .map_err(|_| failed())?
        .join("downloads");
    let resolved = tokio::fs::canonicalize(&path).await.map_err(|_| failed())?;
    if resolved.parent() != Some(root.as_path())
        || !tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|_| failed())?
            .is_file()
    {
        return Err(bad());
    }
    let name = resolved
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.contains(['/', '\\', ':']) && !s.chars().any(char::is_control))
        .ok_or_else(bad)?
        .to_owned();
    let mut file = tokio::fs::File::open(resolved)
        .await
        .map_err(|_| failed())?;
    let length = file.metadata().await.map_err(|_| failed())?.len();
    if offset > length || length > 9_007_199_254_740_991 {
        return Err(bad());
    }
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|_| failed())?;
    let mut chunk = vec![0; (length - offset).min(192 * 1024) as usize];
    file.read_exact(&mut chunk).await.map_err(|_| failed())?;
    Ok(json!(CompletedChunk {
        transfer_id,
        name,
        offset,
        length,
        data: STANDARD.encode(chunk)
    }))
}
