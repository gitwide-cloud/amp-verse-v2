use super::*;
use roxmltree::{Document, Node, ParsingOptions};
use std::{fs, io::Read};

pub(super) struct VirtualDj;

fn invalid() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Check that the folder contains a readable VirtualDJ export.",
    )
}
struct Budget {
    bytes: u64,
    files: usize,
}
impl Budget {
    fn read(&mut self, path: &Path) -> R<String> {
        let meta = plain(path)?;
        if !meta.is_file() || meta.len() > self.bytes || self.files == 0 {
            return Err(invalid());
        }
        self.files -= 1;
        let mut text = String::new();
        fs::File::open(path)
            .map_err(|_| missing())?
            .take(self.bytes + 1)
            .read_to_string(&mut text)
            .map_err(|_| invalid())?;
        self.bytes = self
            .bytes
            .checked_sub(text.len() as u64)
            .ok_or_else(invalid)?;
        Ok(text)
    }
}
fn xml(s: &str) -> R<Document<'_>> {
    Document::parse_with_options(
        s,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 2_000_000,
            ..Default::default()
        },
    )
    .map_err(|_| invalid())
}
fn number(n: Node<'_, '_>, attr: &str) -> Option<f64> {
    n.attribute(attr)?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.)
}
fn color(raw: &str) -> Option<String> {
    let value = if let Some(hex) = raw.strip_prefix('#').or_else(|| raw.strip_prefix("0x")) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        raw.parse::<i64>()
            .ok()?
            .try_into()
            .ok()
            .or_else(|| raw.parse::<i32>().ok().map(|v| v as u32))?
    };
    Some(format!("#{:06X}", value & 0xffffff))
}
fn song(n: Node<'_, '_>) -> Option<Track> {
    let path = n.attribute("FilePath")?.trim();
    if path.is_empty() {
        return None;
    }
    let mut t = Track {
        path: path.into(),
        hash: n
            .attribute("SHA256")
            .filter(|v| valid_hash(v))
            .map(str::to_owned),
        audio: n
            .attribute("AudioId")
            .filter(|a| !a.is_empty())
            .map(str::to_owned),
        ..Default::default()
    };
    for child in n.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Tags" => {
                t.title = child.attribute("Title").unwrap_or_default().into();
                t.artist = child
                    .attribute("Author")
                    .or_else(|| child.attribute("Artist"))
                    .unwrap_or_default()
                    .into();
            }
            "Scan" => {
                t.bpm = number(child, "Bpm")
                    .filter(|b| *b > 0.)
                    .map(|v| if v < 4. { 60. / v } else { v })
                    .filter(|b| b.is_finite());
                t.key = child.attribute("Key").map(str::to_owned)
            }
            "Poi" => {
                let Some(pos) = number(child, "Pos") else {
                    continue;
                };
                let kind = child
                    .attribute("Type")
                    .unwrap_or("cue")
                    .to_ascii_lowercase();
                if kind == "beatgrid" {
                    t.grids.push(pos);
                    continue;
                }
                if !matches!(kind.as_str(), "cue" | "hotcue" | "loop") {
                    continue;
                }
                let slot = child.attribute("Num").and_then(|s| s.parse::<u16>().ok());
                let length = number(child, "Size").or_else(|| number(child, "Length"));
                t.cues.push(json!({"slot":slot,"position":pos,"kind":if kind=="loop"{"loop"}else{"hot"},"length":length,"name":child.attribute("Name").unwrap_or_default(),"color":child.attribute("Color").and_then(color),"set_by":"import:virtualdj"}));
            }
            _ => (),
        }
    }
    Some(t)
}
fn entries(
    budget: &mut Budget,
    dir: &Path,
    export: &mut Export,
    crate_folder: bool,
    depth: usize,
) -> R<()> {
    if depth > 8 || !plain(dir)?.is_dir() {
        return Err(invalid());
    }
    // Keep duplicate-name ordinals stable when filesystem order changes.
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(|_| missing())? {
        let file = entry.map_err(|_| failed())?.path();
        if files.len() >= 4096 {
            return Err(invalid());
        }
        files.push(file);
    }
    files.sort_unstable();
    for file in files {
        if plain(&file)?.is_dir() {
            budget.files = budget.files.checked_sub(1).ok_or_else(invalid)?;
            entries(budget, &file, export, crate_folder, depth + 1)?;
            continue;
        }
        let ext = file
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "m3u" | "m3u8" | "vdjfolder" | "xml") {
            continue;
        }
        let name = file
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?
            .to_owned();
        let body = budget.read(&file)?;
        let mut list = List {
            name,
            paths: vec![],
            note: None,
        };
        let mut add = |raw: &str| {
            let path = raw.trim();
            if !path.is_empty() {
                let key = normalized(path);
                export.tracks.entry(key.clone()).or_insert_with(|| Track {
                    path: path.into(),
                    ..Default::default()
                });
                list.paths.push(key);
            }
        };
        if ext.starts_with("m3u") {
            for line in body
                .trim_start_matches('\u{feff}')
                .lines()
                .map(str::trim)
                .filter(|l| !l.starts_with('#'))
            {
                add(line)
            }
        } else {
            let tree = xml(&body)?;
            for node in tree.descendants().filter(Node::is_element) {
                if let Some(path) = node
                    .attribute("FilePath")
                    .or_else(|| node.attribute("Path"))
                {
                    add(path)
                }
                if node.has_tag_name("Filter") || node.attribute("Filter").is_some() {
                    list.note = Some("Filter not translated. Only listed entries are shown.")
                }
            }
        }
        if crate_folder {
            export.crates.push(list)
        } else {
            export.playlists.push(list)
        }
    }
    Ok(())
}
impl DjSource for VirtualDj {
    fn app(&self) -> &'static str {
        "virtualdj"
    }
    fn name(&self) -> &'static str {
        "VirtualDJ"
    }
    fn detect(&self) -> Option<PathBuf> {
        dirs::document_dir()
            .or_else(|| dirs::home_dir().map(|d| d.join("Documents")))
            .map(|d| d.join("VirtualDJ"))
    }
    fn scan(&self, root: &Path) -> R<Export> {
        if !plain(root)?.is_dir() {
            return Err(invalid());
        }
        let mut budget = Budget {
            bytes: 128 * 1024 * 1024,
            files: 4096,
        };
        let mut out = Export::default();
        {
            let text = budget.read(&root.join("database.xml"))?;
            let tree = xml(&text)?;
            if !tree.root_element().has_tag_name("VirtualDJ_Database") {
                return Err(invalid());
            }
            for t in tree
                .root_element()
                .children()
                .filter(|n| n.has_tag_name("Song"))
                .filter_map(song)
            {
                out.tracks.insert(normalized(&t.path), t);
            }
        }
        for folder in ["Playlists", "MyLists", "Folders"] {
            let dir = root.join(folder);
            if dir.try_exists().map_err(|_| failed())? {
                entries(&mut budget, &dir, &mut out, folder == "Folders", 0)?
            }
        }
        Ok(out)
    }
}
