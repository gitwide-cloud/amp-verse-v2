use std::{
    io::Cursor,
    sync::Mutex,
    time::{Duration, Instant},
};

const BAD: &str = "bad icon";

#[derive(Default)]
pub(crate) struct Frames(Mutex<Option<Instant>>);

impl Frames {
    fn apply(
        &self,
        now: Instant,
        png: Option<&[u8]>,
        set: impl FnOnce(Option<tauri::image::Image<'static>>) -> Result<(), String>,
    ) -> Result<(), String> {
        let Ok(mut last) = self.0.try_lock() else {
            return Ok(());
        };
        let Some(bytes) = png else {
            set(None)?;
            *last = None;
            return Ok(());
        };
        if bytes.len() > 65536 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(BAD.into());
        }
        if last.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(90)) {
            return Ok(());
        }
        let mut reader =
            image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(256);
        limits.max_image_height = Some(256);
        limits.max_alloc = Some(4 * 1024 * 1024);
        reader.limits(limits);
        let rgba = reader.decode().map_err(|_| BAD)?.into_rgba8();
        let (w, h) = rgba.dimensions();
        set(Some(tauri::image::Image::new_owned(rgba.into_raw(), w, h)))?;
        *last = Some(now);
        Ok(())
    }
}

#[tauri::command]
pub(crate) fn set_taskbar_icon(
    window: tauri::WebviewWindow,
    png: Option<Vec<u8>>,
    frames: tauri::State<'_, Frames>,
) -> Result<(), String> {
    use tauri::Manager;
    if window.label() != "main" {
        return Err("denied".into());
    }
    frames.apply(Instant::now(), png.as_deref(), |frame| {
        let icon = match frame {
            Some(frame) => frame,
            None => window
                .app_handle()
                .default_window_icon()
                .cloned()
                .ok_or(BAD)?,
        };
        window
            .set_icon(icon)
            .map_err(|_| "Could not update the app icon.".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png(size: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::new(size, size)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }
    #[test]
    fn validates_frames_and_restores_even_when_throttled() {
        let frames = Frames::default();
        let start = Instant::now();
        for data in [vec![1, 2, 3], png(300), vec![0; 65537]] {
            assert_eq!(
                frames.apply(start, Some(&data), |_| panic!()).unwrap_err(),
                BAD
            );
        }
        let mut calls = 0;
        let frame = png(64);
        for i in 0..20 {
            frames
                .apply(start + Duration::from_millis(i * 5), Some(&frame), |icon| {
                    assert_eq!(icon.unwrap().width(), 64);
                    calls += 1;
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(calls, 2);
        frames
            .apply(start + Duration::from_millis(100), None, |icon| {
                assert!(icon.is_none());
                Ok(())
            })
            .unwrap();
    }
}
