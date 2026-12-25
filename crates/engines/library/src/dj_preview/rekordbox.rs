use super::{export_xml::*, *};
pub(super) struct Rekordbox;
impl DjSource for Rekordbox {
    fn app(&self) -> &'static str {
        "rekordbox"
    }
    fn name(&self) -> &'static str {
        "rekordbox"
    }
    fn detect(&self) -> Option<PathBuf> {
        [dirs::audio_dir(), dirs::document_dir()]
            .into_iter()
            .flatten()
            .map(|p| p.join("rekordbox.xml"))
            .find(|p| plain(p).is_ok_and(|m| m.is_file()))
    }
    fn scan(&self, root: &Path) -> R<Export> {
        export_xml::parse(root, "rekordbox.xml", "DJ_PLAYLISTS", read)
    }
}
fn location(uri: &str) -> Option<String> {
    let raw = uri.strip_prefix("file://")?;
    let raw = raw
        .strip_prefix("localhost/")
        .or_else(|| raw.strip_prefix('/'))
        .map(|v| format!("/{v}"))
        .unwrap_or_else(|| format!("//{raw}"));
    let mut bytes = raw.bytes();
    let mut path = Vec::new();
    while let Some(c) = bytes.next() {
        path.push(if c == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            c
        });
    }
    let mut path = String::from_utf8(path).ok()?;
    if path.contains('\0') {
        return None;
    }
    if path.starts_with('/')
        && path.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic)
        && path.as_bytes().get(2) == Some(&b':')
    {
        path.remove(0);
    }
    Some(path)
}
fn rgb(n: Node<'_, '_>) -> Option<String> {
    let channel = |k| n.attribute(k)?.parse::<u8>().ok();
    Some(format!(
        "#{:02X}{:02X}{:02X}",
        channel("Red")?,
        channel("Green")?,
        channel("Blue")?
    ))
}
fn read(root: Node<'_, '_>) -> R<Export> {
    let mut out = Export::default();
    let mut ids = HashMap::new();
    for n in child(root, "COLLECTION")
        .ok_or_else(invalid)?
        .children()
        .filter(|n| n.has_tag_name("TRACK"))
    {
        let id = n.attribute("TrackID").ok_or_else(invalid)?;
        let mut t = Track {
            path: n
                .attribute("Location")
                .and_then(location)
                .ok_or_else(invalid)?,
            title: n.attribute("Name").unwrap_or_default().into(),
            artist: n.attribute("Artist").unwrap_or_default().into(),
            bpm: number(n, "AverageBpm").filter(|b| *b > 0.),
            key: n.attribute("Tonality").map(str::to_owned),
            ..Default::default()
        };
        for m in n.children().filter(Node::is_element) {
            if m.has_tag_name("TEMPO") {
                if let Some(at) = number(m, "Inizio") {
                    t.grids.push(at)
                }
                if t.bpm.is_none() {
                    t.bpm = number(m, "Bpm").filter(|b| *b > 0.)
                }
            } else if m.has_tag_name("POSITION_MARK") {
                let Some(at) = number(m, "Start") else {
                    continue;
                };
                let is_loop = m.attribute("Type") == Some("4");
                let length = number(m, "End").filter(|end| *end > at).map(|end| end - at);
                if is_loop && length.is_none() {
                    continue;
                }
                t.cues.push(json!({"slot":slot(m,"Num"),"kind":if is_loop{"loop"}else{"hot"},"position":at,"length":length,"color":rgb(m),"name":m.attribute("Name").unwrap_or_default(),"set_by":"import:rekordbox"}));
            }
        }
        if ids.insert(id, add(&mut out, t)?).is_some() {
            return Err(invalid());
        }
    }
    playlists(root, &mut out, |item| {
        let key = item.attribute("Key")?;
        if key.starts_with("file://") {
            location(key).map(|s| normalized(&s))
        } else {
            ids.get(key).cloned()
        }
    })?;
    Ok(out)
}
