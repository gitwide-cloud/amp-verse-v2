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
        .get_page_content_with_limit(id, MAX_TEXT.min(*remaining))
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
    let ids: Vec<_> = pdf.page_iter().take(4097).collect();
    let pages = ids.len();
    if pages == 0 || pages > 4096 || pdf.is_encrypted() {
        return Err(invalid());
    }
    let mut all = Vec::new();
    let mut left = 64 * 1024 * 1024;
    let mut budget = MAX_TEXT;
    let mut edges = HashMap::new();
    let mut line_budget = 500_000usize;
    for &id in &ids {
        let rows = lines(&pdf, id, &mut left)?;
        line_budget = line_budget.checked_sub(rows.len()).ok_or_else(invalid)?;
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
        return ocr(&pdf, ids.into_iter(), pages);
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
const MAX_SCAN: u64 = 24_000_000;
const OCR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

// A PDF can claim arbitrarily small dimensions for a much larger JPEG.
// Decode with limits and pass only regenerated pixels to the OCR tool.
fn scan_pixels(bytes: &[u8], width: i64, height: i64, left: &mut u64) -> Result<image::GrayImage> {
    let size = (
        u32::try_from(width).map_err(|_| invalid())?,
        u32::try_from(height).map_err(|_| invalid())?,
    );
    let pixels = u64::from(size.0) * u64::from(size.1);
    if bytes.len() > 16 * 1024 * 1024
        || size.0 > 8192
        || size.1 > 8192
        || pixels == 0
        || pixels > MAX_SCAN
        || pixels > *left
    {
        return Err(invalid());
    }
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size.0);
    limits.max_image_height = Some(size.1);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| invalid())?;
    if (img.width(), img.height()) != size {
        return Err(invalid());
    }
    *left -= pixels;
    Ok(img.into_luma8())
}

fn read_output(path: &std::path::Path, limit: usize) -> Result<String> {
    use std::io::Read;
    let meta = path.symlink_metadata().map_err(|_| invalid())?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(invalid());
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .map_err(|_| invalid())?
        .take((limit + 1) as u64)
        .read_to_string(&mut text)
        .map_err(|_| invalid())?;
    if text.len() > limit || text.contains('\0') {
        return Err(invalid());
    }
    Ok(text)
}

fn run_ocr(
    cmd: &mut std::process::Command,
    output: &std::path::Path,
    limit: usize,
    deadline: std::time::Instant,
) -> Result<String> {
    use std::{
        process::Stdio,
        time::{Duration, Instant},
    };
    if Instant::now() >= deadline || limit == 0 {
        return Err(invalid());
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| pictures())?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() && Instant::now() < deadline => {
                return read_output(output, limit);
            }
            Ok(Some(_)) => return Err(invalid()),
            Ok(None)
                if Instant::now() < deadline
                    && !output
                        .symlink_metadata()
                        .is_ok_and(|m| !m.is_file() || m.len() > limit as u64) =>
            {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(invalid());
            }
        }
    }
}

fn ocr(pdf: &Pdf, ids: impl Iterator<Item = ObjectId>, pages: usize) -> Result<Document> {
    use std::{env, fs, process::Command, time::Instant};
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
    let image = temp.path().join("page.png");
    let base = temp.path().join("out");
    let output = base.with_extension("txt");
    let mut text = String::new();
    let deadline = Instant::now() + OCR_TIMEOUT;
    let mut pixels_left = 1_500_000_000u64;
    for id in ids {
        if Instant::now() >= deadline {
            return Err(invalid());
        }
        let images = pdf.get_page_images(id).map_err(|_| invalid())?;
        let [scan] = images.as_slice() else {
            return Err(invalid());
        };
        if !scan
            .filters
            .as_ref()
            .is_some_and(|f| f.len() == 1 && f[0] == "DCTDecode")
            || !scan.content.starts_with(&[255, 216])
        {
            return Err(invalid());
        }
        scan_pixels(scan.content, scan.width, scan.height, &mut pixels_left)?
            .save_with_format(&image, image::ImageFormat::Png)
            .map_err(|_| invalid())?;
        let mut cmd = Command::new(&executable);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }

        cmd.arg(&image).arg(&base).current_dir(temp.path());
        let page = run_ocr(&mut cmd, &output, MAX_TEXT - text.len(), deadline)?;
        add(&mut text, &page, false)?;
        fs::remove_file(&output).map_err(|_| invalid())?;
    }
    Ok(Document { text, pages })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command, time::Instant};
    #[test]
    fn ocr_limits_actual_dimensions_before_external_processing() {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&image::GrayImage::new(32, 16))
            .unwrap();
        let mut left = 512;
        for (w, h) in [
            (1, 1),
            (32, 17),
            (8193, 1),
            (6000, 5000),
            (i64::MAX, 1),
            (0, 1),
        ] {
            assert!(scan_pixels(&bytes, w, h, &mut left).is_err());
        }
        assert!(scan_pixels(&bytes[..8], 32, 16, &mut left).is_err());
        assert_eq!(
            scan_pixels(&bytes, 32, 16, &mut left).unwrap().dimensions(),
            (32, 16)
        );
        assert_eq!(left, 0);
        assert!(scan_pixels(&bytes, 32, 16, &mut left).is_err());
    }
    #[test]
    fn ocr_rejects_excess_text_binary_output_and_unavailable_tool() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output.txt");
        fs::write(&path, "Test").unwrap();
        assert_eq!(read_output(&path, 4).unwrap(), "Test");
        assert!(read_output(&path, 3).is_err());
        fs::write(&path, b"a\0b").unwrap();
        assert!(read_output(&path, 3).is_err());
        let mut missing = Command::new(dir.path().join("missing-tesseract"));
        assert!(matches!(
            run_ocr(&mut missing, &path, 32, Instant::now())
                .unwrap_err()
                .code,
            ErrorCode::BadParams
        ));
        let error = run_ocr(&mut missing, &path, 32, Instant::now() + OCR_TIMEOUT).unwrap_err();
        assert!(matches!(error.code, ErrorCode::Failed));
        assert_eq!(error.message, pictures().message);
        dir.close().unwrap();
    }
}
