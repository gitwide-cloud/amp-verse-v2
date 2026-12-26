//! Normalize provider output for preview. Only the active provider can supply tracks.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

#[derive(Deserialize, TS)]
pub struct Resolve {
    #[ts(optional)]
    pub audio_stream: Option<AudioStream>,
    pub provider: String,
    pub url: String,
}
#[derive(Serialize, TS)]
pub struct ResolvedTrack {
    pub item: String,
    pub title: String,
    pub artist: String,
    pub seconds: Option<f64>,
    #[ts(type = "{ status: 'missing' | 'have' | 'check', id?: string, title?: string }")]
    pub library: Value,
}
#[derive(Serialize, TS)]
pub struct ResolvedList {
    pub provider: String,
    pub title: String,
    #[ts(type = "'song' | 'album' | 'playlist'")]
    pub kind: String,
    pub art: Option<String>,
    pub tracks: Vec<ResolvedTrack>,
}
fn label(v: &Value) -> String {
    v.as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect::<String>()
        .trim()
        .to_string()
}
fn artwork(v: &Value) -> Option<String> {
    let bytes = v["bytes"]
        .as_array()?
        .iter()
        .take(49153)
        .map(|n| u8::try_from(n.as_u64()?).ok())
        .collect::<Option<Vec<u8>>>()?;
    if bytes.len() > 49152 {
        return None;
    }
    let mime = v["mime"].as_str()?;
    match mime {
        "image/png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => (),
        "image/jpeg" if bytes.starts_with(&[255, 216, 255]) => (),
        _ => return None,
    }
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}
fn preview(
    provider: &str,
    url: &str,
    data: &Value,
    valid: impl Fn(&str) -> bool,
) -> Result<Value, ApiError> {
    let title = label(&data["title"]);
    let kind = match data["kind"].as_str() {
        Some("playlist") => "playlist",
        Some("album") => "album",
        Some("song" | "track") => "song",
        None if data["id"].is_string() => "song",
        None if data["items"].is_array() => "playlist",
        _ => return Err(bad()),
    };
    let rows = if kind == "song" {
        std::slice::from_ref(data)
    } else {
        data["items"]
            .as_array()
            .or_else(|| data["tracks"].as_array())
            .ok_or_else(bad)?
            .as_slice()
    };
    let mut tracks = Vec::new();
    for row in rows.iter().take(1000) {
        let item = if kind == "song" {
            url
        } else {
            row["url"]
                .as_str()
                .or_else(|| row["item"].as_str())
                .unwrap_or_default()
        };
        if row["available"] == false
            || item.len() > 2048
            || item.chars().any(char::is_whitespace)
            || item.chars().any(char::is_control)
            || !valid(item)
        {
            continue;
        }
        let name = label(&row["title"]);
        tracks.push(ResolvedTrack {
            item: item.to_owned(),
            title: if name.is_empty() {
                "Untitled track".into()
            } else {
                name
            },
            artist: label(&row["artist"]),
            seconds: row["duration"]
                .as_f64()
                .or_else(|| row["seconds"].as_f64())
                .filter(|n| n.is_finite() && *n >= 0.),
            library: json!({"status":"missing"}),
        });
    }
    if tracks.is_empty() {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "The source returned no available songs.",
        ));
    }
    let reply = json!(ResolvedList {
        provider: provider.into(),
        title: if title.is_empty() {
            "Imported playlist".into()
        } else {
            title
        },
        kind: kind.into(),
        art: artwork(&data["artwork"]),
        tracks
    });
    if serde_json::to_vec(&reply).map_err(|_| failed())?.len() > 700000 {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "Split this playlist into smaller lists.",
        ));
    }
    Ok(reply)
}
pub(super) async fn resolve(
    source: &provider::Provider,
    url: &str,
    valid: impl Fn(&str) -> bool,
    stream: AudioStream,
) -> Result<Value, ApiError> {
    if url.len() > 4096 || !valid(url) {
        return Err(bad());
    }
    // The source guide uses inspect. Older providers only implement resolve.
    let data =
        match provider::process::media_call(source, stream, json!({"verb":"inspect","url":url}))
            .await
        {
            Ok(data) => data,
            Err(_) => {
                provider::process::media_call(source, stream, json!({"verb":"resolve","url":url}))
                    .await
                    .map_err(|_| {
                        ApiError::new(
                            ErrorCode::NotImplemented,
                            "This source cannot preview links.",
                        )
                    })?
            }
        };
    preview(source.name(), url, &data, valid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playlist_rejects_untrusted_and_unavailable_rows() {
        let data = json!({"kind":"playlist","title":"Title\r\n#tag","artwork":"https://other.invalid","items":[
            {"item":"https://audio.invalid/1","title":"First","seconds":1.0},
            {"url":"https://other.invalid/2"},
            {"url":"https://audio.invalid/3","available":false},
            {"url":"https://audio.invalid/4\n#tag"},
            {"url":"https://audio.invalid/5","title":"Last"}
        ]});
        let result = preview("fixture", "", &data, |s| {
            s.starts_with("https://audio.invalid/")
        })
        .unwrap();
        assert_eq!(result["tracks"].as_array().unwrap().len(), 2);
        assert_eq!(result["tracks"][1]["title"], "Last");
        assert_eq!(result["title"], "Title#tag");
        assert!(result["art"].is_null());
    }
}
