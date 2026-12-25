//! Native Windows AAC encoder. The caller publishes only a completed TempPath.
use crate::{
    ApiError, ErrorCode,
    audiobook::{RATE, Render},
    bad, failed,
};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
use windows::{
    Media::{
        MediaProperties::{AudioEncodingProperties, AudioEncodingQuality, MediaEncodingProfile},
        Transcoding::MediaTranscoder,
    },
    Storage::StorageFile,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};
type Result<T> = std::result::Result<T, ApiError>;

/// The host deliberately strips all inherited environment variables. Windows
/// resolves media components using %SystemRoot% in registered module paths.
/// Derive this directory from the OS, never from an add-on or the parent.
pub fn initialize_media() {
    use std::os::windows::ffi::OsStringExt;
    let mut dir = [0u16; 32768];
    // SAFETY: the binding passes the length of this writable buffer.
    let n =
        unsafe { windows::Win32::System::SystemInformation::GetWindowsDirectoryW(Some(&mut dir)) }
            as usize;
    if n > 0 && n < dir.len() {
        let root = std::ffi::OsString::from_wide(&dir[..n]);
        // SAFETY: Windows supports changing process environment variables. The
        // standalone calls this before starting any runtime or worker threads.
        unsafe {
            std::env::set_var("SystemRoot", &root);
            std::env::set_var("windir", root);
        }
    }
}

// The process host gives add-ons canonical paths. StorageFile requires
// ordinary drive or UNC names, including when the profile is on a mapped share.
fn storage_path(path: &Path) -> Result<HSTRING> {
    let Some(text) = path.to_str() else {
        return Ok(HSTRING::from(path.as_os_str()));
    };
    let name = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        std::path::PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        std::path::PathBuf::from(rest)
    } else {
        return Ok(HSTRING::from(path.as_os_str()));
    };
    if !name.is_absolute() || name.canonicalize().map_err(|_| failed())? != path {
        return Err(failed());
    }
    Ok(HSTRING::from(name.as_os_str()))
}

fn transcode(source: &HSTRING, destination: &HSTRING) -> windows::core::Result<()> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: the guard stays on the initializing thread.
            unsafe { RoUninitialize() }
        }
    }
    // SAFETY: called on a dedicated thread, balanced by Apartment on every exit.
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let _guard = Apartment;
    let open = |path: &HSTRING| StorageFile::GetFileFromPathAsync(path)?.join();
    let input = open(source)?;
    let output = open(destination)?;
    let profile = MediaEncodingProfile::CreateM4a(AudioEncodingQuality::Medium)?;
    profile.SetAudio(&AudioEncodingProperties::CreateAac(48_000, 1, 64_000)?)?;
    let task = MediaTranscoder::new()?
        .PrepareFileTranscodeAsync(&input, &output, &profile)?
        .join()?;
    if !task.CanTranscode()? {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x80004005u32 as i32,
        )));
    }
    task.TranscodeAsync()?.join()
}

fn atom(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 8);
    out.extend(((bytes.len() + 8) as u32).to_be_bytes());
    out.extend(kind);
    out.extend(bytes);
    out
}

fn metadata(render: &Render, title: &str, author: Option<&str>) -> Result<Vec<u8>> {
    if title.trim().is_empty()
        || title.len() > 4096
        || author.is_some_and(|s| s.len() > 4096)
        || render.chapters.is_empty()
        || render.chapters.len() > 255
    {
        return Err(bad());
    }
    let mut markers = vec![1, 0, 0, 0, 0, 0, 0, 0, render.chapters.len() as u8];
    let mut previous = 0.;
    for chapter in &render.chapters {
        let name = chapter["title"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 255)
            .ok_or_else(bad)?;
        let start = chapter["start"].as_f64().ok_or_else(bad)?;
        let end = chapter["end"].as_f64().ok_or_else(bad)?;
        if start != previous || start >= end {
            return Err(bad());
        }
        markers.extend(((start * 10_000_000.).round() as u64).to_be_bytes());
        markers.push(name.len() as u8);
        markers.extend(name.as_bytes());
        previous = end;
    }
    if (previous * RATE as f64 - render.frames as f64).abs() > 1. {
        return Err(bad());
    }
    let tag = |name: &[u8; 4], text: &str| {
        let mut data = vec![0, 0, 0, 1, 0, 0, 0, 0];
        data.extend(text.as_bytes());
        atom(name, &atom(b"data", &data))
    };
    let mut list = tag(b"\xa9nam", title);
    if let Some(name) = author {
        list.extend(tag(b"\xa9ART", name));
    }
    let mut meta = vec![0; 4];
    meta.extend(atom(b"hdlr", b"\0\0\0\0\0\0\0\0mdirappl\0\0\0\0\0\0\0\0\0"));
    meta.extend(atom(b"ilst", &list));
    let mut payload = atom(b"chpl", &markers);
    payload.extend(atom(b"meta", &meta));
    Ok(atom(b"udta", &payload))
}

// Preserve all original sample offsets, including fast-start MP4s whose movie
// atom precedes audio. Only rewrite the private temporary output.
fn tag_movie(file: &mut File, metadata: &[u8]) -> Result<()> {
    let len = file.metadata().map_err(|_| failed())?.len();
    let mut pos = 0;
    while pos + 8 <= len {
        file.seek(SeekFrom::Start(pos)).map_err(|_| failed())?;
        let mut header = [0; 8];
        file.read_exact(&mut header).map_err(|_| failed())?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as u64;
        if size < 8 || pos + size > len {
            return Err(failed());
        }
        if &header[4..] == b"moov" {
            if size > 64 * 1024 * 1024 {
                return Err(failed());
            }
            let mut movie = vec![0; size as usize - 8];
            file.read_exact(&mut movie).map_err(|_| failed())?;
            movie.extend(metadata);
            let updated = atom(b"moov", &movie);
            if pos + size == len {
                file.seek(SeekFrom::Start(pos)).map_err(|_| failed())?;
            } else {
                file.seek(SeekFrom::Start(pos + 4)).map_err(|_| failed())?;
                file.write_all(b"free").map_err(|_| failed())?;
                file.seek(SeekFrom::End(0)).map_err(|_| failed())?;
            }
            file.write_all(&updated).map_err(|_| failed())?;
            return file.sync_all().map_err(|_| failed());
        }
        pos += size;
    }
    Err(failed())
}

/// Blocking. Run from a background job; keep the returned file private until
/// the caller publishes the book and its matching sidecar.
pub fn encode(
    dir: &Path,
    render: &Render,
    title: &str,
    author: Option<&str>,
) -> Result<tempfile::TempPath> {
    let tags = metadata(render, title, author)?;
    let bytes = u32::try_from(render.frames.checked_mul(2).ok_or_else(bad)?).map_err(|_| bad())?;
    let mut input = File::open(&render.pcm).map_err(|_| failed())?;
    let mut wav = tempfile::Builder::new()
        .prefix("amp-narration-")
        .suffix(".wav")
        .tempfile_in(dir)
        .map_err(|_| failed())?;
    let mut header = b"RIFF".to_vec();
    header.extend(bytes.checked_add(36).ok_or_else(bad)?.to_le_bytes());
    header.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    header.extend((RATE as u32).to_le_bytes());
    header.extend((RATE as u32 * 2).to_le_bytes());
    header.extend(b"\x02\0\x10\0data");
    header.extend(bytes.to_le_bytes());
    wav.write_all(&header).map_err(|_| failed())?;
    if std::io::copy(&mut input, &mut wav).map_err(|_| failed())? != u64::from(bytes) {
        return Err(bad());
    }
    let wav = wav.into_temp_path();
    let output = tempfile::Builder::new()
        .prefix("amp-narration-")
        .suffix(".m4a")
        .tempfile_in(dir)
        .map_err(|_| failed())?
        .into_temp_path();
    let source = storage_path(&wav)?;
    let destination = storage_path(&output)?;
    let result = std::thread::scope(|s| s.spawn(|| transcode(&source, &destination)).join())
        .map_err(|_| failed())?;
    result.map_err(|err| {
        ApiError::new(
            ErrorCode::Failed,
            format!(
                "Windows could not encode the audiobook as AAC (0x{:08X}).",
                err.code().0
            ),
        )
    })?;
    let mut file = File::options()
        .read(true)
        .write(true)
        .open(&output)
        .map_err(|_| failed())?;
    tag_movie(&mut file, &tags)?;
    Ok(output)
}

#[cfg(test)]
#[path = "../../chapters.rs"]
mod chapters;
#[cfg(test)]
#[path = "../../quicktime.rs"]
mod quicktime;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn native_aac_with_nero_chapters() {
        let temp = tempfile::Builder::new()
            .prefix("amp-book-")
            .tempdir()
            .unwrap();
        let mut pcm = tempfile::NamedTempFile::new_in(temp.path()).unwrap();
        let mut bytes = Vec::new();
        for n in 0..4 * RATE {
            let t = n as f64 / RATE as f64;
            let hz = if n < 2 * RATE { 220. } else { 440. };
            let signal = (t * hz * std::f64::consts::TAU).sin() * (0.6 + 0.4 * (t * 24.).sin());
            bytes.extend(((signal * 16000.) as i16).to_le_bytes());
        }
        pcm.write_all(&bytes).unwrap();
        let render = Render {
            pcm: pcm.into_temp_path(),
            frames: 4 * RATE,
            chapters: vec![
                json!({"title":"One","start":0.,"end":2.}),
                json!({"title":"Deuxième","start":2.,"end":4.}),
            ],
            text: vec![],
        };
        let output = encode(
            &temp.path().canonicalize().unwrap(),
            &render,
            "Title",
            "Writer".into(),
        )
        .unwrap();
        let book = temp.path().join("Title.m4b");
        output.persist_noclobber(&book).unwrap();
        assert_eq!(
            chapters::embedded(&book, 4.),
            [(0., "One".into()), (2., "Deuxième".into())]
        );
        let audio = amp_pcm::decode(&book).unwrap();
        let duration = audio.len() as f64 / 96000.;
        assert!((duration - 4.).abs() < 0.16, "duration {duration}");
        for (offset, hz) in [(48000, 220), (240000, 440)] {
            let mono = audio[offset..offset + 96000]
                .iter()
                .step_by(2)
                .copied()
                .collect::<Vec<_>>();
            assert!(mono.iter().any(|v| v.abs() > 0.05));
            let crossings = mono.windows(2).filter(|p| p[0] < 0. && p[1] >= 0.).count();
            assert!(crossings.abs_diff(hz) < 8, "{crossings} vs {hz}");
        }
    }
}
