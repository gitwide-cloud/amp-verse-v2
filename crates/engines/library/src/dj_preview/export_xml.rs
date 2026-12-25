use super::*;
pub(super) use roxmltree::Node;
use std::io::Read;

const MAX_BYTES: u64 = 64 * 1024 * 1024;
pub(super) fn invalid() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Choose a readable rekordbox XML or Traktor NML export within the import limits.",
    )
}
pub(super) fn parse(
    root: &Path,
    filename: &str,
    tag: &str,
    read: fn(Node<'_, '_>) -> R<Export>,
) -> R<Export> {
    let file = if plain(root)?.is_dir() {
        root.join(filename)
    } else {
        root.to_owned()
    };
    let meta = plain(&file)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(invalid());
    }
    let mut text = String::new();
    std::fs::File::open(file)
        .map_err(|_| missing())?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|_| invalid())?;
    if text.len() as u64 > MAX_BYTES {
        return Err(invalid());
    }
    let doc = roxmltree::Document::parse_with_options(
        &text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 1_000_000,
            ..Default::default()
        },
    )
    .map_err(|_| invalid())?;
    let n = doc.root_element();
    let mut markers = 0usize;
    if !n.has_tag_name(tag)
        || n.descendants().any(|v| {
            if v.has_tag_name("CUE_V2") || v.has_tag_name("POSITION_MARK") {
                markers += 1;
            }
            markers > 200_000
                || v.ancestors().take(33).count() > 32
                || v.attributes().any(|a| a.value().len() > 4096)
        })
    {
        return Err(invalid());
    }
    read(n)
}
pub(super) fn child<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}
pub(super) fn number(n: Node<'_, '_>, name: &str) -> Option<f64> {
    n.attribute(name)?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0. && *n <= 1e10)
}
pub(super) fn slot(n: Node<'_, '_>, name: &str) -> Option<u8> {
    n.attribute(name)?
        .parse::<u8>()
        .ok()
        .filter(|v| *v < 128)
        .map(|v| v + 1)
}
pub(super) fn add(out: &mut Export, t: Track) -> R<String> {
    if t.cues.len() > 1024 {
        return Err(invalid());
    }
    let key = normalized(&t.path);
    if key.is_empty() || out.tracks.len() >= 100_000 || out.tracks.insert(key.clone(), t).is_some()
    {
        return Err(invalid());
    }
    Ok(key)
}
// Bound expanded references as well as input size (a short TrackID can repeat).
pub(super) fn playlists(
    root: Node<'_, '_>,
    out: &mut Export,
    resolve: impl Fn(Node<'_, '_>) -> Option<String>,
) -> R<()> {
    let Some(tree) = child(root, "PLAYLISTS") else {
        return Ok(());
    };
    let mut budget = MAX_BYTES as usize;
    for n in tree.descendants().filter(|n| {
        n.has_tag_name("NODE")
            && (n.attribute("Type") == Some("1") || n.attribute("TYPE") == Some("PLAYLIST"))
    }) {
        let mut parts = n
            .ancestors()
            .filter(|p| p.has_tag_name("NODE"))
            .filter_map(|p| p.attribute("Name").or_else(|| p.attribute("NAME")))
            .collect::<Vec<_>>();
        if parts.len() > 1 && matches!(parts.last(), Some(&"ROOT" | &"$ROOT")) {
            parts.pop();
        }
        parts.reverse();
        let name = parts.join(" / ");
        if name.trim().is_empty() || name.len() > 1024 || out.playlists.len() >= 4096 {
            return Err(invalid());
        }
        let mut paths = Vec::new();
        for entry in child(n, "PLAYLIST")
            .unwrap_or(n)
            .children()
            .filter(|e| e.has_tag_name("ENTRY") || e.has_tag_name("TRACK"))
        {
            let path = resolve(entry).unwrap_or_default();
            budget = budget.checked_sub(path.len() + 128).ok_or_else(invalid)?;
            paths.push(path);
        }
        out.playlists.push(List {
            name,
            paths,
            note: None,
        });
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture(reader: &dyn DjSource, name: &str, text: &str) -> Value {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(name);
        fs::write(&file, text).unwrap();
        let export = reader.scan(dir.path()).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert_eq!(
            reader.scan(&file).unwrap().tracks.len(),
            export.tracks.len()
        );
        let p = plan(
            export,
            vec![Song {
                path: PathBuf::from("C:/Test/A B.wav"),
                id: "a".into(),
                hash: None,
                audio: None,
                stamp: Value::Null,
                has_cues: false,
            }],
            reader,
        );
        assert_eq!(p["matched"], 1);
        assert_eq!(p["unmatched"].as_array().unwrap().len(), 1);
        assert_eq!(p["_lists"][0]["name"], "Set / Main");
        assert_eq!(p["_lists"][0]["ids"], json!(["a", "a"]));
        assert_eq!(p["playlists"][0]["tracks"], 3);
        let row = &p["_rows"][0];
        apply::assert_roundtrip(row);
        assert_eq!(row["grids"], json!([0.25]));
        assert_eq!(row["bpm"], 124.);
        assert_eq!(row["key"], "Am");
        let cues = &row["cues"];
        assert_eq!(cues[0]["name"], "A & B");
        assert_eq!(cues[0]["position"], 1.125);
        assert_eq!(cues[0]["slot"], 1);
        assert_eq!(cues[0]["set_by"], format!("import:{}", reader.app()));
        assert_eq!(cues[1]["kind"], "loop");
        assert_eq!(cues[1]["length"], 2.25);
        p
    }
    #[test]
    fn rekordbox_xml_export() {
        let p = fixture(
            &rekordbox::Rekordbox,
            "rekordbox.xml",
            r#"<DJ_PLAYLISTS>
 <COLLECTION><TRACK TrackID="8" Name="Same title" Tonality="Am" Location="file://localhost/C:/Test/A%20B.wav">
 <TEMPO Inizio="0.25" Bpm="124"/>
 <POSITION_MARK Name="A &amp; B" Type="0" Start="1.125" Num="0" Red="255" Green="1" Blue="15"/>
 <POSITION_MARK Type="4" Start="3.5" End="5.75" Num="-1"/>
 <POSITION_MARK Type="0" Start="NaN"/>
 </TRACK><TRACK TrackID="9" Name="Same title" Location="file://localhost/C:/Other.wav"/></COLLECTION>
 <PLAYLISTS><NODE Name="ROOT"><NODE Name="Set"><NODE Name="Main" Type="1"><TRACK Key="8"/><TRACK Key="9"/><TRACK Key="8"/></NODE></NODE></NODE></PLAYLISTS>
 </DJ_PLAYLISTS>"#,
        );
        assert_eq!(p["cues"]["total"], 2);
        assert_eq!(p["examples"][0]["cues"][0]["color"], "#FF010F");
        assert!(p["examples"][0]["cues"][1]["slot"].is_null());
    }
    #[test]
    fn traktor_nml_export() {
        fixture(
            &traktor::Traktor,
            "collection.nml",
            r#"<NML><COLLECTION>
 <ENTRY TITLE="Same title"><LOCATION VOLUME="C:" DIR="/:Test/:" FILE="A B.wav"/><MUSICAL_KEY VALUE="21"/><TEMPO BPM="124"/>
 <CUE_V2 NAME="A &amp; B" TYPE="0" START="1125" HOTCUE="0"/>
 <CUE_V2 TYPE="4" START="250" HOTCUE="-1"/>
 <CUE_V2 TYPE="5" START="3500" LEN="2250" HOTCUE="5"/>
 </ENTRY><ENTRY TITLE="Same title"><LOCATION VOLUME="C:" DIR="/:" FILE="Other.wav"/></ENTRY></COLLECTION>
 <PLAYLISTS><NODE NAME="$ROOT"><SUBNODES><NODE NAME="Set"><SUBNODES><NODE TYPE="PLAYLIST" NAME="Main"><PLAYLIST>
 <ENTRY><PRIMARYKEY KEY="C:/:Test/:A B.wav"/></ENTRY><ENTRY><PRIMARYKEY KEY="C:/:Other.wav"/></ENTRY><ENTRY><PRIMARYKEY KEY="C:/:Test/:A B.wav"/></ENTRY>
 </PLAYLIST></NODE></SUBNODES></NODE></SUBNODES></NODE></PLAYLISTS></NML>"#,
        );
    }
    #[test]
    fn duplicate_export_names_keep_their_members() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("rekordbox.xml");
        let xml = r#"<DJ_PLAYLISTS><COLLECTION><TRACK TrackID="8" Location="file:///a.wav"/></COLLECTION><PLAYLISTS>
        <NODE Type="1" Name="Mix"><TRACK Key="8"/></NODE>
        <NODE Type="1" Name="Mix"><TRACK Key="8"/><TRACK Key="8"/></NODE>
        </PLAYLISTS></DJ_PLAYLISTS>"#;
        fs::write(&file, xml).unwrap();
        let export = rekordbox::Rekordbox.scan(&file).unwrap();
        assert_eq!(export.playlists.len(), 2);
        assert_eq!(export.playlists[1].paths.len(), 2);
        assert_eq!(fs::read_to_string(file).unwrap(), xml);
    }

    #[test]
    fn reject_invalid_exports() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("rekordbox.xml");
        for text in [r#"<!DOCTYPE DJ_PLAYLISTS [<!ENTITY a "hidden">]><DJ_PLAYLISTS><COLLECTION/></DJ_PLAYLISTS>"#.to_string(),format!("<DJ_PLAYLISTS><COLLECTION/>{}{}</DJ_PLAYLISTS>","<x>".repeat(40),"</x>".repeat(40)),r#"<DJ_PLAYLISTS><COLLECTION><TRACK TrackID="1" Location="file:///bad%ZZ"/></COLLECTION></DJ_PLAYLISTS>"#.into(),r#"<DJ_PLAYLISTS><COLLECTION><TRACK TrackID="1" Location="file:///a"/><TRACK TrackID="1" Location="file:///b"/></COLLECTION></DJ_PLAYLISTS>"#.into()]{
 fs::write(&file,text).unwrap();
 assert!(rekordbox::Rekordbox.scan(&file).is_err());
 }
        fs::File::create(&file)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        assert!(traktor::Traktor.scan(&file).is_err());
    }
}
