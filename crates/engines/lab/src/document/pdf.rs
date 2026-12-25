use super::{ApiError, Document, ErrorCode, MAX_TEXT, Result, add, invalid};
use lopdf::{Document as Pdf, LoadOptions, ObjectId, content::Content};
use std::collections::HashMap;

struct Line {
    text: String,
    y: f32,
    size: f32,
}

fn lines(pdf: &Pdf, id: ObjectId, remaining: &mut usize) -> Result<Vec<Line>> {
    let raw = pdf
        .get_page_content_with_limit(id, MAX_TEXT)
        .map_err(|_| invalid())?;
    *remaining = remaining.checked_sub(raw.len()).ok_or_else(invalid)?;
    if raw.len() > MAX_TEXT {
        return Err(invalid());
    }
    let fonts = pdf.get_page_fonts(id).map_err(|_| invalid())?;
    if fonts.len() > 128 {
        return Err(invalid());
    }
    let encodings = fonts
        .iter()
        .filter_map(|(name, font)| {
            Some((
                name.as_slice(),
                font.get_font_encoding_with_limit(pdf, 1024 * 1024).ok()?,
            ))
        })
        .collect::<HashMap<_, _>>();
    let ops = Content::decode(&raw).map_err(|_| invalid())?;
    let mut font = None;
    let (mut size, mut y, mut leading) = (12f32, 0f32, 0f32);
    let mut newline = true;
    let mut lines: Vec<Line> = vec![];
    let mut bytes = 0;
    for op in &ops.operations {
        let v = &op.operands;
        let num = |i: usize| v.get(i).and_then(|x| x.as_float().ok()).unwrap_or_default();
        match op.operator.as_str() {
            "BT" => {
                y = 0.;
                newline = true
            }
            "Tf" => {
                font = v
                    .first()
                    .and_then(|x| x.as_name().ok())
                    .and_then(|name| encodings.get(name));
                size = num(1).abs()
            }
            "TL" => leading = num(0),
            "Tm" => {
                newline |= (y - num(5)).abs() > 1.;
                y = num(5)
            }
            "Td" | "TD" => {
                if op.operator == "TD" {
                    leading = -num(1)
                }
                newline |= num(1).abs() > 1.;
                y += num(1)
            }
            "T*" => {
                y -= leading;
                newline = true
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if matches!(op.operator.as_str(), "'" | "\"") {
                    y -= leading;
                    newline = true
                }
                let Some(obj) = v.last() else { continue };
                let parts = obj
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_else(|_| std::slice::from_ref(obj));
                for part in parts {
                    let fragment = if let Ok(s) = part.as_str() {
                        if let Some(enc) = font {
                            Pdf::decode_text(enc, s).map_err(|_| invalid())?
                        } else {
                            String::from_utf8(s.to_vec()).map_err(|_| invalid())?
                        }
                    } else if part.as_float().is_ok_and(|space| space < -180.) {
                        " ".into()
                    } else {
                        continue;
                    };
                    bytes += fragment.len();
                    if bytes > MAX_TEXT || lines.len() > 100000 {
                        return Err(invalid());
                    }
                    if newline {
                        lines.push(Line {
                            text: String::new(),
                            y,
                            size,
                        });
                        newline = false
                    }
                    if let Some(l) = lines.last_mut() {
                        l.text.push_str(&fragment)
                    }
                }
            }
            _ => (),
        }
    }
    lines.retain(|l| !l.text.trim().is_empty());
    Ok(lines)
}

fn page_number(s: &str) -> bool {
    let s = s.strip_prefix("Page ").unwrap_or(s);
    let s = s.replace(" of ", "/");
    s.split('/').all(|v| v.trim().parse::<u32>().is_ok())
}

pub(super) fn read(bytes: &[u8], skip: bool) -> Result<Document> {
    let pdf = Pdf::load_mem_with_options(bytes, LoadOptions::with_max_decompressed_size(MAX_TEXT))
        .map_err(|_| invalid())?;
    let ids = pdf.get_pages();
    let pages = ids.len();
    if pages == 0 || pages > 4096 || pdf.is_encrypted() {
        return Err(invalid());
    }
    let mut all = Vec::new();
    let mut left = 64 * 1024 * 1024;
    let mut budget = MAX_TEXT;
    let mut edges = HashMap::new();
    for &id in ids.values() {
        let rows = lines(&pdf, id, &mut left)?;
        for row in &rows {
            budget = budget.checked_sub(row.text.len() + 1).ok_or_else(invalid)?
        }
        if skip && let Some(first) = rows.first() {
            *edges.entry(first.text.trim().to_owned()).or_insert(0) += 1;
            if let Some(last) = rows.last()
                && last.text.trim() != first.text.trim()
            {
                *edges.entry(last.text.trim().to_owned()).or_insert(0) += 1;
            }
        }
        all.push(rows);
    }
    if all.iter().all(Vec::is_empty) {
        return ocr(&pdf, ids.values().copied(), pages);
    }
    let mut text = String::new();
    for rows in all {
        let mut sizes = rows.iter().map(|r| r.size).collect::<Vec<_>>();
        sizes.sort_by(f32::total_cmp);
        let body = sizes.get(sizes.len() / 2).copied().unwrap_or(12.);
        let mut para = String::new();
        let mut prev = 0f32;
        for (i, row) in rows.iter().enumerate() {
            let s = row.text.trim();
            if skip
                && (page_number(s)
                    || (row.size < body * 0.85 && row.y < 120.)
                    || ((i == 0 || i + 1 == rows.len())
                        && pages > 1
                        && edges.get(s).copied().unwrap_or_default() > pages / 2))
            {
                continue;
            }
            let title = row.size > body * 1.25 || crate::narration::heading(s).is_some();
            if title || (prev - row.y).abs() > body * 1.7 {
                add(&mut text, &para, false)?;
                para.clear()
            }
            prev = row.y;
            if title {
                add(&mut text, s, true)?;
                continue;
            }
            if para.ends_with('-') {
                para.pop();
            } else if !para.is_empty() {
                para.push(' ')
            }
            para.push_str(s);
        }
        add(&mut text, &para, false)?;
    }
    Ok(Document { text, pages })
}

fn pictures() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "This PDF is pictures of pages. Install Tesseract to read it, or use a text PDF.",
    )
}
fn ocr(pdf: &Pdf, ids: impl Iterator<Item = ObjectId>, pages: usize) -> Result<Document> {
    use std::{
        env, fs,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let path = env::var_os("PATH").ok_or_else(pictures)?;
    let executable = env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| {
            dir.join(if cfg!(windows) {
                "tesseract.exe"
            } else {
                "tesseract"
            })
        })
        .find(|file| file.is_file())
        .ok_or_else(pictures)?;
    let temp = tempfile::tempdir().map_err(|_| invalid())?;
    let image = temp.path().join("page.jpg");
    let base = temp.path().join("out");
    let output = base.with_extension("txt");
    let mut text = String::new();
    let start = Instant::now();
    for id in ids {
        let images = pdf.get_page_images(id).map_err(|_| invalid())?;
        let [scan] = images.as_slice() else {
            return Err(invalid());
        };
        if scan.width <= 0
            || scan.height <= 0
            || scan.width.saturating_mul(scan.height) > 24_000_000
            || !scan
                .filters
                .as_ref()
                .is_some_and(|f| f.len() == 1 && f[0] == "DCTDecode")
            || !scan.content.starts_with(&[255, 216])
        {
            return Err(invalid());
        }
        fs::write(&image, scan.content).map_err(|_| invalid())?;
        let mut cmd = Command::new(&executable);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .arg(&image)
            .arg(&base)
            .current_dir(temp.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| pictures())?;
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => break,
                Ok(None) if start.elapsed() < Duration::from_secs(300) => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(invalid());
                }
            }
        }
        if fs::metadata(&output).map_err(|_| invalid())?.len() > MAX_TEXT as u64 {
            return Err(invalid());
        }
        add(
            &mut text,
            &fs::read_to_string(&output).map_err(|_| invalid())?,
            false,
        )?;
        fs::remove_file(&output).map_err(|_| invalid())?;
    }
    Ok(Document { text, pages })
}
