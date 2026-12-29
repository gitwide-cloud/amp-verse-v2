use super::*;
impl Downloader {
    pub(super) async fn execute(
        &mut self,
        m: &str,
        p: Value,
        ctx: &Ctx,
        registry: provider::Registry,
    ) -> Result<Value, ApiError> {
        let name = p["provider"].as_str().ok_or_else(bad)?;
        let selected = registry
            .all()
            .iter()
            .find(|v| v.name() == name)
            .ok_or_else(bad)?;
        let valid = |link: &str| valid_link(&registry, name, link);
        match m {
            "resolve" | "import_playlist" => {
                let url = p["url"].as_str().ok_or_else(bad)?;
                if selected.extractor() && !valid(url) {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Paste an HTTPS link from a host listed by this source.",
                    ));
                }
                if selected.direct() && !valid(url) {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Paste a direct HTTPS audio file link from a host listed by this source.",
                    ));
                }
                let stream = parse::<Resolve>(p.clone())?
                    .audio_stream
                    .unwrap_or_default();
                if !selected.streams().contains(&stream) {
                    return Err(bad());
                }
                if m == "import_playlist" {
                    let source = selected.clone();
                    let link = url.to_owned();
                    let read = async move {
                        let valid = |link: &str| valid_link(&registry, source.name(), link);
                        preview::resolve(&source, &link, valid, stream).await
                    };
                    return self.imports.begin(ctx, name, url, read, &mut self.cleanup);
                }
                let list = preview::resolve(selected, url, valid, stream).await?;
                self.imports.remember(name, url, &list);
                m3u::preview(ctx, list, url).await
            }
            "search" => {
                let q = parse::<Search>(p.clone())?.query;
                if q.trim().is_empty() || q.len() > 512 {
                    return Err(bad());
                }
                if valid(&q) {
                    return Ok(json!([{"item":q}]));
                }
                if selected.direct() {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Paste a direct HTTPS audio file link from a host listed by this source.",
                    ));
                }
                let v = provider::process::call(selected, json!({"verb":"search","query":q}))
                    .await
                    .map_err(|_| failed())?;
                let results = v["items"]
                    .as_array()
                    .ok_or_else(failed)?
                    .iter()
                    .take(100)
                    .filter_map(|i| {
                        let link = i["url"].as_str()?;
                        if !valid(link) {
                            return None;
                        }
                        Some(json!({"item":link,"title":i["title"].as_str().unwrap_or_default(),"artist":i["artist"].as_str().unwrap_or_default()}))
                    })
                    .collect::<Vec<_>>();
                Ok(json!(results))
            }
            "download" => {
                let d: Download = parse(p.clone())?;
                if !valid(&d.item) || d.item.len() > 4096 {
                    return Err(bad());
                }
                let format = d.format.unwrap_or_else(|| "Original".into());
                if !matches!(
                    format.as_str(),
                    "Original" | "MP3" | "Opus" | "FLAC" | "M4A"
                ) {
                    return Err(bad());
                }
                // Android and the isolated package ship the Rust converter.
                #[cfg(target_os = "android")]
                let converter = PathBuf::new();
                #[cfg(not(target_os = "android"))]
                let converter = std::env::var_os("AMP_CONVERTER")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute() && path.is_file())
                    .unwrap_or_default();
                if (d.destination == Some(Destination::Folder)) != d.folder.is_some()
                    || d.folder.as_ref().is_some_and(|f| {
                        f.trim().is_empty() || f.len() > 4096 || f.chars().any(char::is_control)
                    })
                {
                    return Err(bad());
                }
                let available = selected.streams();
                let audio_stream = d
                    .audio_stream
                    .or_else(|| d.stream.map(|s| s.select(&available)))
                    .unwrap_or_default();
                if !available.contains(&audio_stream) {
                    return Err(bad());
                }
                let spec = plugin_queue::Spec {
                    audio_stream,
                    direct: selected.direct(),
                    destination: d.destination,
                    folder: d.folder,
                    bindings: vec![],
                    title: d.provider,
                    source: String::new(),
                    urls: vec![d.item],
                    local: None,
                    out: ctx.data_dir().join("downloads"),
                    providers: selected.dir.parent().map(PathBuf::from).unwrap_or_default(),
                    converter,
                    format,
                    bitrate: "256".into(),
                };
                let job = self
                    .queue
                    .enqueue_track(spec, d.title, d.artist)
                    .map_err(|_| ApiError::new(ErrorCode::Busy, "Download queue is full."))?;
                Ok(json!({"job":job}))
            }
            _ => Err(bad()),
        }
    }
}
