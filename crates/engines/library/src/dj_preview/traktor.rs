use super::{export_xml::*, *};
pub(super) struct Traktor;
impl DjSource for Traktor {
    fn app(&self) -> &'static str {
        "traktor"
    }
    fn name(&self) -> &'static str {
        "Traktor"
    }
    fn detect(&self) -> Option<PathBuf> {
        let native = dirs::document_dir()?.join("Native Instruments");
        if !plain(&native).ok()?.is_dir() {
            return None;
        }
        std::fs::read_dir(native)
            .ok()?
            .take(256)
            .flatten()
            .filter(|d| {
                d.file_name().to_string_lossy().starts_with("Traktor ")
                    && plain(&d.path()).is_ok_and(|m| m.is_dir())
            })
            .map(|d| d.path().join("collection.nml"))
            .filter_map(|p| {
                let m = plain(&p).ok()?;
                if !m.is_file() {
                    return None;
                }
                Some((m.modified().ok()?, p))
            })
            .max()
            .map(|(_, p)| p)
    }
    fn scan(&self, root: &Path) -> R<Export> {
        export_xml::parse(root, "collection.nml", "NML", read)
    }
}
fn location(key: &str) -> Option<String> {
    let (vol, dir) = key.split_once("/:")?;
    let prefix = match vol {
        "" | "Macintosh HD" => String::new(),
        v if v.ends_with(':') || v.starts_with("//") || v.starts_with(r"\\") => v.into(),
        v => format!("/Volumes/{v}"),
    };
    Some(format!("{prefix}/{}", dir.replace("/:", "/")))
}
fn musical_key(n: Node<'_, '_>) -> Option<String> {
    let v = n.attribute("VALUE")?.parse::<usize>().ok()?;
    if v >= 24 {
        return None;
    }
    let note = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ][v % 12];
    Some(format!("{note}{}", if v >= 12 { "m" } else { "" }))
}
fn read(root: Node<'_, '_>) -> R<Export> {
    let mut out = Export::default();
    for n in child(root, "COLLECTION")
        .ok_or_else(invalid)?
        .children()
        .filter(|n| n.has_tag_name("ENTRY"))
    {
        let Some(loc) = child(n, "LOCATION") else {
            continue;
        };
        let raw = format!(
            "{}{}{}",
            loc.attribute("VOLUME").unwrap_or_default(),
            loc.attribute("DIR").ok_or_else(invalid)?,
            loc.attribute("FILE").ok_or_else(invalid)?
        );
        let mut t = Track {
            path: location(&raw).ok_or_else(invalid)?,
            title: n.attribute("TITLE").unwrap_or_default().into(),
            artist: n.attribute("ARTIST").unwrap_or_default().into(),
            bpm: child(n, "TEMPO")
                .and_then(|b| number(b, "BPM"))
                .filter(|b| *b > 0.),
            key: child(n, "MUSICAL_KEY").and_then(musical_key),
            ..Default::default()
        };
        for m in n.children().filter(|m| m.has_tag_name("CUE_V2")) {
            let Some(at) = number(m, "START").map(|v| v / 1000.) else {
                continue;
            };
            let hot = slot(m, "HOTCUE");
            let kind = match m.attribute("TYPE") {
                Some("4") => {
                    t.grids.push(at);
                    if hot.is_none() {
                        continue;
                    }
                    "grid"
                }
                Some("5") => "loop",
                Some("0") => "hot",
                Some("1") => "fade_in",
                Some("2") => "fade_out",
                Some("3") => "load",
                _ => continue,
            };
            let length = number(m, "LEN").filter(|v| *v > 0.).map(|v| v / 1000.);
            if kind == "loop" && length.is_none() {
                continue;
            }
            t.cues.push(json!({"slot":hot,"kind":kind,"position":at,"length":length,"color":null,"name":m.attribute("NAME").unwrap_or_default(),"set_by":"import:traktor"}));
        }
        add(&mut out, t)?;
    }
    playlists(root, &mut out, |item| {
        location(child(item, "PRIMARYKEY")?.attribute("KEY")?).map(|s| normalized(&s))
    })?;
    Ok(out)
}
