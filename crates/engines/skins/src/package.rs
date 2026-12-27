use super::{TOKENS, bad};
use amp_engine_sdk::{ApiError, ErrorCode};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};

const MIB: usize = 1024 * 1024;
pub(super) const BUILTIN: &[&str] = &[
    "modern-black",
    "light",
    "material-dark",
    "material-light",
    "classic",
];
type Files = BTreeMap<String, Vec<u8>>;
type Check<T> = Result<T, ApiError>;

fn invalid(message: &str) -> ApiError {
    ApiError::new(ErrorCode::BadParams, message)
}

#[derive(Default)]
pub(super) struct Upload {
    id: String,
    name: String,
    bytes: Vec<u8>,
}

impl Upload {
    pub fn receive(&mut self, p: &Value) -> Check<Option<(Value, String)>> {
        let name = p["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 255 && !s.contains(['/', '\\']))
            .ok_or_else(bad)?;
        let id = p["upload_id"].as_str().unwrap_or_default();
        let offset = p["offset"].as_u64().unwrap_or(0);
        let last = p["last"].as_bool().unwrap_or(true);
        if (!last || offset != 0) && (id.is_empty() || id.len() > 128) {
            return Err(bad());
        }
        if offset == 0 {
            *self = Self {
                id: id.into(),
                name: name.into(),
                bytes: vec![],
            };
        }
        if self.id != id || self.name != name || offset != self.bytes.len() as u64 {
            return Err(invalid("Skin upload interrupted. Select the file again."));
        }
        let encoded = p["data_base64"]
            .as_str()
            .filter(|s| s.len() <= MIB.div_ceil(3) * 4)
            .ok_or_else(bad)?;
        let chunk = STANDARD.decode(encoded).map_err(|_| bad())?;
        if chunk.is_empty() || chunk.len() > MIB || self.bytes.len() + chunk.len() > 25 * MIB {
            *self = Self::default();
            return Err(invalid("Send a skin up to 25 MiB in chunks up to 1 MiB."));
        }
        self.bytes.extend(chunk);
        if !last {
            return Ok(None);
        }
        let body = std::mem::take(self);
        unpack(name, &body.bytes).map(Some)
    }
    pub fn received(&self) -> usize {
        self.bytes.len()
    }
}

fn unpack(name: &str, bytes: &[u8]) -> Check<(Value, String)> {
    let fail = || {
        invalid(
            "Choose a valid .ampskin or .wsz ZIP without duplicate files, links or unsafe paths.",
        )
    };
    let classic = name.to_ascii_lowercase().ends_with(".wsz");
    if !classic && !name.to_ascii_lowercase().ends_with(".ampskin") {
        return Err(fail());
    }
    let end = bytes
        .windows(22)
        .rfind(|w| w.starts_with(b"PK\x05\x06"))
        .ok_or_else(fail)?;
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    if count > 400 {
        return Err(invalid("A skin can have at most 400 files."));
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| fail())?;
    if count != zip.len() || zip.has_overlapping_files().map_err(|_| fail())? {
        return Err(fail());
    }
    let mut files = Files::new();
    let mut total = 0;
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(|_| fail())?;
        let path = f.name().map_err(|_| fail())?.into_owned();
        if f.is_symlink()
            || path.contains(['\\', ':'])
            || path
                .trim_end_matches('/')
                .split('/')
                .any(|s| matches!(s, "." | ".." | ""))
        {
            return Err(fail());
        }
        if f.is_dir() {
            continue;
        }
        let limit = match path.as_str() {
            "theme.css" => 200 * 1024,
            "skin.json" => 64 * 1024,
            _ if classic
                || path.starts_with("assets/")
                || matches!(path.as_str(), "preview.png" | "LICENSE.txt" | "README.txt") =>
            {
                10 * MIB
            }
            _ => {
                return Err(invalid(
                    "Unsupported skin file. Use skin.json, theme.css and local image assets.",
                ));
            }
        };
        let mut data = Vec::new();
        let size = f.size();
        if size > limit as u64 || total + size > 60 * MIB as u64 {
            return Err(invalid("Skin file or expanded ZIP exceeds its size limit."));
        }
        total += size;
        f.take(size + 1)
            .read_to_end(&mut data)
            .map_err(|_| fail())?;
        if data.len() as u64 != size || files.insert(path.to_ascii_lowercase(), data).is_some() {
            return Err(fail());
        }
    }
    if classic {
        return winamp(name, bytes, &files);
    }
    let manifest = || invalid("Check the id, name, base and modes in skin.json (format 1).");
    let m: Value = serde_json::from_slice(files.get("skin.json").ok_or_else(manifest)?)
        .map_err(|_| manifest())?;
    let id = m["id"].as_str().ok_or_else(manifest)?;
    let base = m["base"].as_str().ok_or_else(manifest)?;
    let modes = m["modes"].as_array().ok_or_else(manifest)?;
    if m["format"] != 1
        || !(2..=41).contains(&id.len())
        || !id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || BUILTIN.contains(&id)
        || id == "system"
        || !BUILTIN.contains(&base)
        || modes.is_empty()
        || modes.iter().any(|v| v != "light" && v != "dark")
        || !m["name"]
            .as_str()
            .is_some_and(|n| !n.trim().is_empty() && n.len() <= 160)
        || !m["version"]
            .as_str()
            .is_some_and(|v| !v.trim().is_empty() && v.len() <= 64)
        || m["description"].as_str().is_some_and(|v| v.len() > 1024)
        || m["author"].as_str().is_some_and(|v| v.len() > 160)
    {
        return Err(manifest());
    }
    for (path, data) in &files {
        if path.starts_with("assets/") || path == "preview.png" {
            validate_image(path, data)?;
        }
    }
    let css = std::str::from_utf8(files.get("theme.css").map_or(&[], Vec::as_slice))
        .map_err(|_| invalid("Save theme.css as UTF-8."))?;
    let style = stylesheet(css, &files)?;
    Ok((
        json!({"id":id,"name":m["name"],"base":base,"mode":modes[0],"kind":"amp","version":m["version"],"built_in":false,
        "author":m["author"].as_str().unwrap_or_default(),"description":m["description"].as_str().unwrap_or_default(),
        "supports":{"dark":modes.contains(&json!("dark")),"light":modes.contains(&json!("light")),"phone":m["phone"]==true,"layouts":[]}}),
        style,
    ))
}

fn validate_image(path: &str, data: &[u8]) -> Check<()> {
    use image::{ImageFormat, ImageReader, Limits};
    let fail = || invalid("Use valid PNG, JPEG or WebP artwork up to 4096 × 4096.");
    let fmt = ImageFormat::from_path(path).map_err(|_| fail())?;
    if !matches!(
        fmt,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Bmp
    ) {
        return Err(fail());
    }
    let mut reader = ImageReader::with_format(Cursor::new(data), fmt);
    let mut limits = Limits::default();
    limits.max_image_width = Some(if path == "preview.png" { 1280 } else { 4096 });
    limits.max_image_height = Some(if path == "preview.png" { 800 } else { 4096 });
    limits.max_alloc = Some(96 * MIB as u64);
    reader.limits(limits);
    reader.decode().map_err(|_| fail())?;
    Ok(())
}

fn winamp(name: &str, bytes: &[u8], files: &Files) -> Check<(Value, String)> {
    let file = |key: &str| {
        files
            .iter()
            .find(|(p, _)| p.rsplit('/').next() == Some(key))
            .map(|(_, data)| data)
    };
    let mut css = String::new();
    if let Some(text) = file("pledit.txt") {
        css.push_str(":root{");
        for line in String::from_utf8_lossy(text).lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let token = match k.trim().to_ascii_lowercase().as_str() {
                "normal" => "text",
                "normalbg" => "bg",
                "current" => "accent",
                "selectedbg" => "selected",
                _ => continue,
            };
            let color = v.trim().trim_start_matches('#');
            if color.len() == 6 && color.bytes().all(|b| b.is_ascii_hexdigit()) {
                css.push_str(&format!("--amp-{token}:#{color};"));
            }
        }
        css.push('}');
    }
    if let Some(bmp) = file("main.bmp") {
        validate_image("main.bmp", bmp)?;
        if bmp.len() > 700 * 1024 {
            return Err(invalid("Winamp MAIN.BMP is too large."));
        }
        css.push_str(&format!(":root [data-part=\"player-bar\"]{{background-image:url(data:image/bmp;base64,{});background-size:cover}}",STANDARD.encode(bmp)));
    } else if !css.contains("--amp-") {
        return Err(invalid(
            "Choose a Winamp classic skin with MAIN.BMP or PLEDIT.TXT.",
        ));
    }
    let id = format!("wsz-{:x}", Sha256::digest(bytes));
    Ok((
        json!({"id":&id[..36],"name":&name[..name.len()-4],"base":"classic","kind":"classic","mode":"dark","author":"","version":"2","description":"Winamp classic","built_in":false}),
        css,
    ))
}

// Rebuild a restricted stylesheet. The only URL production emits an image we decoded above.
fn stylesheet(source: &str, files: &Files) -> Check<String> {
    let fail = || {
        invalid(
            "Unsupported theme.css rule. Use :root tokens, [data-part] styles and local image backgrounds only.",
        )
    };
    let mut css = String::new();
    let mut rest = source;
    while let Some((before, after)) = rest.split_once("/*") {
        css.push_str(before);
        css.push(' ');
        rest = after.split_once("*/").ok_or_else(fail)?.1;
    }
    css.push_str(rest);
    let mut out = String::new();
    let mut rest = css.trim();
    while !rest.is_empty() {
        let (selector, body) = rest.split_once('{').ok_or_else(fail)?;
        let (rules, tail) = body.split_once('}').ok_or_else(fail)?;
        rest = tail.trim();
        let part = selector.contains("[data-part=");
        if !selector.bytes().all(|c| {
            c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || b"-_:[]=\"'.,>".contains(&c)
        }) || selector.split(',').any(|s| {
            let s = s.trim();
            if part {
                !s.starts_with(":root [data-part=")
            } else {
                !matches!(
                    s,
                    ":root" | ":root[data-amp-mode=\"light\"]" | ":root[data-amp-mode=\"dark\"]"
                )
            }
        }) {
            return Err(fail());
        }
        out.push_str(selector);
        out.push('{');
        for rule in rules.split(';').map(str::trim).filter(|r| !r.is_empty()) {
            let (key, value) = rule.split_once(':').ok_or_else(fail)?;
            let key = key.trim();
            let mut v = value.trim();
            let property = matches!(
                key,
                "background"
                    | "background-image"
                    | "background-color"
                    | "background-size"
                    | "color"
                    | "border"
                    | "border-color"
                    | "border-top"
                    | "border-bottom"
                    | "border-left"
                    | "border-right"
                    | "border-radius"
                    | "box-shadow"
                    | "text-shadow"
                    | "font-family"
                    | "font-weight"
                    | "font-size"
                    | "display"
                    | "align-items"
                    | "justify-content"
                    | "flex-direction"
                    | "gap"
                    | "padding"
                    | "margin"
                    | "margin-left"
                    | "margin-right"
                    | "width"
                    | "height"
                    | "content"
            );
            if !(TOKENS.lines().any(|t| t == key) || part && property)
                || (key == "content" && !matches!(v, "''" | "\"\""))
            {
                return Err(fail());
            }
            out.push_str(key);
            out.push(':');
            if let Some(arg) = v.strip_prefix("url(") {
                if !matches!(key, "background" | "background-image") {
                    return Err(fail());
                }
                let (file, end) = arg.split_once(')').ok_or_else(fail)?;
                let path = file.trim().trim_matches(['\'', '"']).to_ascii_lowercase();
                let data = files
                    .get(&path)
                    .filter(|_| path.starts_with("assets/"))
                    .ok_or_else(fail)?;
                if out.len() + data.len().div_ceil(3) * 4 > MIB {
                    return Err(invalid(
                        "Use smaller images. The rendered theme must fit in 1 MiB.",
                    ));
                }
                let mime = image::ImageFormat::from_path(&path)
                    .map_err(|_| fail())?
                    .to_mime_type();
                out.push_str(&format!(
                    "url(data:{mime};base64,{})",
                    STANDARD.encode(data)
                ));
                v = end;
            }
            if !v.bytes().all(|c| {
                c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || b"#(),.%-_/'\"".contains(&c)
            }) || v.contains("/*")
                || v.contains("*/")
                || v.contains("//")
                || v.contains("''") && key != "content"
                || !v.matches('\'').count().is_multiple_of(2)
                || !v.matches('"').count().is_multiple_of(2)
                || v.contains('\'') && v.contains('"')
                || v.split('(').take(v.matches('(').count()).any(|s| {
                    !matches!(
                        s.trim_end()
                            .rsplit(|c: char| !c.is_ascii_alphabetic() && c != '-')
                            .next(),
                        Some(
                            "linear-gradient"
                                | "radial-gradient"
                                | "rgb"
                                | "rgba"
                                | "hsl"
                                | "hsla"
                                | "var"
                                | "calc"
                                | "cubic-bezier"
                        )
                    )
                })
            {
                return Err(fail());
            }
            out.push_str(v);
            out.push(';');
        }
        out.push('}');
        if out.len() > MIB {
            return Err(invalid("The rendered theme must fit in 1 MiB."));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unsafe_archives_before_install() {
        use std::io::Write;
        use zip::{ZipWriter, write::SimpleFileOptions};
        for name in ["../bad", "assets/../bad", "script.js", "assets/bad.png"] {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file("skin.json", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(br#"{"id":"safe","name":"Safe","format":1,"base":"light","modes":["light"],"version":"1"}"#).unwrap();
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(b"not an image").unwrap();
            let archive = zip.finish().unwrap().into_inner();
            assert!(unpack("test.ampskin", &archive).is_err(), "{name}");
        }
    }
    #[test]
    fn refuses_untrusted_styles() {
        let files = Files::new();
        for rule in [
            "@import 'evil.css';",
            ":root{--amp-bg:url(https://bad)}",
            ":root{--amp-bg:U\\52L(file)}",
            ":root [data-part=\"nav\"]{background:image-set('evil')}",
            ":root [data-part=\"logo\"]{background:url(assets/../bad)}",
            ":root{--amp-unlisted:#000}",
            ":root,body{--amp-text:red}",
        ] {
            assert!(stylesheet(rule, &files).is_err(), "{rule}");
        }
    }

    #[test]
    fn classic_applies_only_palette_colors() {
        let files = Files::from([(
            "pledit.txt".into(),
            b"Normal=#11ff00\nNormalBG=#123abc\nCurrent=url(bad)".to_vec(),
        )]);
        let (info, css) = winamp("test.wsz", b"x", &files).unwrap();
        assert_eq!(info["base"], "classic");
        assert_eq!(css, ":root{--amp-text:#11ff00;--amp-bg:#123abc;}");
    }
}
