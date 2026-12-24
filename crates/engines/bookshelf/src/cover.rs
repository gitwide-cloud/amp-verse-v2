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
