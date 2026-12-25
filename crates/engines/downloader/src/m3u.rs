//! Only source labels and inspected HTTPS links go to the playlist importer.
use super::*;

fn safe_label(v: &Value) -> Result<String, ApiError> {
    let text = v
        .as_str()
        .unwrap_or_default()
        .replace(['/', '\\'], " ")
        .trim_start_matches([' ', '#'])
        .trim()
        .to_owned();
    if text.chars().any(char::is_control) {
        return Err(bad());
    }
    Ok(text)
}
pub(super) fn export(preview: &Value, url: &str) -> Result<String, ApiError> {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(bad());
    }
    let title = safe_label(&preview["title"])?;
    let provider = preview["provider"].as_str().ok_or_else(bad)?;
    let mut out = format!("#EXTM3U\n#PLAYLIST:{title}\n#AMP-PLAYLIST:{provider} {url}\n");
    for track in preview["tracks"].as_array().ok_or_else(bad)? {
        let title = safe_label(&track["title"])?;
        let artist = safe_label(&track["artist"])?;
        let label = if artist.is_empty() {
            title
        } else {
            format!("{artist} - {title}")
        };
        if label.is_empty() {
            return Err(bad());
        }
        let seconds = track["seconds"]
            .as_f64()
            .map(|s| s.round() as i64)
            .unwrap_or(-1);
        let item = track["item"].as_str().ok_or_else(bad)?;
        out.push_str(&format!(
            "#EXTINF:{seconds},{label}\n#AMP-SOURCE:{provider} {item}\n{label}\n"
        ));
    }
    if out.len() > 650000 {
        return Err(bad());
    }
    Ok(out)
}
pub(super) async fn call(
    ctx: &Ctx,
    mut list: Value,
    url: &str,
    import: bool,
) -> Result<Value, ApiError> {
    let body = match export(&list, url) {
        Ok(body) => body,
        Err(e) if import => return Err(e),
        Err(_) => return Ok(list),
    };
    let method = if import {
        "import_source"
    } else {
        "preview_source"
    };
    match ctx.ask("playlists", method, json!({"body":body})).await {
        Outcome::Ok(reply) if import => Ok(reply),
        Outcome::Ok(Value::Array(items)) => {
            let rows = list["tracks"].as_array_mut().ok_or_else(bad)?;
            if rows.len() != items.len() {
                return Err(failed());
            }
            for (track, matched) in rows.iter_mut().zip(items) {
                track["library"] = matched;
            }
            Ok(list)
        }
        Outcome::Error(e) if import => Err(e),
        _ => Ok(list),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_m3u_preserves_order_and_labels() {
        let data = json!({"provider":"Offline tones","title":"Five tones","tracks":(1..=5).map(|n|json!({"artist":"Fixture","title":format!("Tone {n}"),"seconds":2.0,"item":format!("https://audio.invalid/{n}")})).collect::<Vec<_>>()});
        let m3u = export(&data, "https://audio.invalid/playlist").unwrap();
        assert_eq!(
            m3u.lines()
                .filter(|line| line.starts_with("#AMP-SOURCE:"))
                .count(),
            5
        );
        assert_eq!(
            m3u.lines()
                .filter(|line| !line.starts_with('#'))
                .collect::<Vec<_>>(),
            (1..=5)
                .map(|n| format!("Fixture - Tone {n}"))
                .collect::<Vec<_>>()
        );
        assert!(m3u.contains("#EXTINF:2,Fixture - Tone 5\n#AMP-SOURCE:Offline tones https://audio.invalid/5\nFixture - Tone 5\n"));
        assert!(export(&data, "https://audio.invalid/playlist\n#x").is_err());
    }
}
