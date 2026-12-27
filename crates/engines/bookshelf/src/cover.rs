use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io::{Cursor, Read},
    path::Path,
};

const MAX: usize = 8 * 1024 * 1024;

pub(super) fn thumbnail(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?.thumbnail(192, 192).to_rgb8();
    let mut data = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 75)
        .encode_image(&img)
        .ok()?;
    Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(data)))
}
pub(super) fn folder(path: &Path) -> Option<String> {
    ["cover.jpg", "folder.jpg"].iter().find_map(|name| {
        let path = path.join(name);
        let m = path.symlink_metadata().ok()?;
        if !m.is_file() || m.len() > MAX as u64 {
            return None;
        }
        let mut bytes = vec![];
        std::fs::File::open(path)
            .ok()?
            .take((MAX + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        thumbnail(&bytes)
    })
}
pub(super) fn ensure(book: &mut serde_json::Value) {
    use sha2::{Digest, Sha256};
    if book["cover"].as_str().is_some_and(|s| !s.is_empty()) {
        return;
    }
    let title = book["title"].as_str().unwrap_or("");
    let color = Sha256::digest(title.as_bytes());
    let escape = |s: &str| {
        s.chars()
            .take(96)
            .collect::<String>()
            .replace('%', "%25")
            .replace('#', "%23")
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let author = escape(&book["author"].as_str().unwrap_or("").to_uppercase());
    let title = escape(title);
    book["cover"] = serde_json::json!(format!(
        r#"data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 300"><rect width="200" height="300" fill="rgb({},{},{})"/><text x="12" y="38" fill="white" font-family="serif" font-size="20" font-weight="bold">{title}</text><text x="12" y="282" fill="white" font-size="11">{author}</text></svg>"#,
        30 + color[0] % 70,
        35 + color[1] % 70,
        45 + color[2] % 80
    ));
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resizes_and_skips_invalid_art() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("cover.jpg"), b"invalid").unwrap();
        image::RgbImage::new(800, 400)
            .save(dir.path().join("folder.jpg"))
            .unwrap();
        let url = folder(dir.path()).unwrap();
        let data = STANDARD
            .decode(url.strip_prefix("data:image/jpeg;base64,").unwrap())
            .unwrap();
        let img = image::load_from_memory(&data).unwrap();
        assert_eq!((img.width(), img.height()), (192, 96));
    }
}
