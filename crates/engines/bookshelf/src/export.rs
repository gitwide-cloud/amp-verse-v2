use super::*;
use std::io::Write;
use zip::{ZipWriter, write::SimpleFileOptions};

fn clock(seconds: f64) -> String {
    let ms = (seconds * 1000.).round() as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
fn xml(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn docx(file: &mut std::fs::File, text: &str) -> Result<(), ApiError> {
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("[Content_Types].xml", opts).map_err(fail)?;
    zip.write_all(br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).map_err(fail)?;
    zip.start_file("_rels/.rels", opts).map_err(fail)?;
    zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#).map_err(fail)?;
    zip.start_file("word/document.xml", opts).map_err(fail)?;
    zip.write_all(br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#).map_err(fail)?;
    for line in text.lines() {
        write!(
            zip,
            r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml(line)
        )
        .map_err(fail)?;
    }
    zip.write_all(b"</w:body></w:document>").map_err(fail)?;
    zip.finish().map_err(fail)?;
    Ok(())
}
fn render(db: &Connection, id: &str, data: &V, p: &V, format: &str) -> Result<String, ApiError> {
    use std::fmt::Write;
    let included = |key: &str| p["include"][key].as_bool().unwrap_or(true);
    let mut text = String::new();
    let srt = format == "srt";
    let heading = if format == "md" { "## " } else { "" };
    if !srt {
        let title = data["book"]["title"].as_str().ok_or_else(bad)?;
        writeln!(text, "{}{title}", if format == "md" { "# " } else { "" }).unwrap();
        for (key, rows, label, stamp, value) in [
            ("chapters", "chapters", "Chapters", "start", "title"),
            ("notes", "bookmarks", "Notes", "at", "note"),
        ] {
            if !included(key) {
                continue;
            }
            writeln!(text, "\n{heading}{label}").unwrap();
            for entry in data[rows].as_array().ok_or_else(bad)? {
                writeln!(
                    text,
                    "{}  {}",
                    clock(entry[stamp].as_f64().unwrap_or_default()),
                    entry[value].as_str().unwrap_or_default()
                )
                .unwrap();
            }
        }
    }
    if included("transcript") || srt {
        if !srt {
            writeln!(text, "\n{heading}Transcript").unwrap();
        }
        let mut statement = db
            .prepare("SELECT start,end,text FROM transcript WHERE book=? ORDER BY start")
            .map_err(fail)?;
        let mut rows = statement.query([id]).map_err(fail)?;
        let mut n = 0;
        while let Some(row) = rows.next().map_err(fail)? {
            let start = clock(row.get(0).map_err(fail)?);
            let words: String = row.get(2).map_err(fail)?;
            n += 1;
            if srt {
                writeln!(
                    text,
                    "{n}\n{start} --> {}\n{words}\n",
                    clock(row.get(1).map_err(fail)?)
                )
                .unwrap();
            } else {
                writeln!(text, "{start}  {words}").unwrap();
            }
        }
        if srt && n == 0 {
            return Err(ApiError::new(
                ErrorCode::NotFound,
                "Transcribe the book before exporting subtitles.",
            ));
        }
    }
    Ok(text)
}
pub(super) fn save(db: &Connection, id: &str, data: &V, p: &V, _ctx: &Ctx) -> Result<V, ApiError> {
    let format = match p["format"].as_str() {
        Some(f @ ("txt" | "md" | "docx" | "srt")) => f,
        Some("pdf") => {
            return Err(ApiError::new(
                ErrorCode::NotImplemented,
                "Export Word or text instead of PDF for now.",
            ));
        }
        _ => return Err(bad()),
    };
    let text = render(db, id, data, p, format)?;
    #[cfg(test)]
    let base = _ctx.data_dir();
    #[cfg(not(test))]
    let base = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|p| p.join("Downloads")))
        .ok_or_else(|| fail(()))?;
    let dir = base.join("AMP Verse").join("Bookshelf");
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let mut file = tempfile::Builder::new()
        .prefix(&format!("Book-{}-", &id[..12]))
        .suffix(&format!(".{format}"))
        .tempfile_in(&dir)
        .map_err(fail)?;
    if format == "docx" {
        docx(file.as_file_mut(), &text)?;
    } else {
        file.write_all(text.as_bytes()).map_err(fail)?;
    }
    file.as_file().sync_all().map_err(fail)?;
    let (_, path) = file.keep().map_err(fail)?;
    Ok(json!({"path":path}))
}
