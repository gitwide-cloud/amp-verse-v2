//! Bounded local input for narration. Package names identify entries only.
//! Never extract a path or follow an external reference.
use super::{ApiError, ErrorCode};
use roxmltree::{Node, ParsingOptions};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Cursor, Read},
    path::Path,
};
mod ocr_tool;
mod pdf;
#[cfg(test)]
mod tests;
type Result<T> = std::result::Result<T, ApiError>;
const MAX_TEXT: usize = 8 * 1024 * 1024;
const MAX_FILE: usize = 128 * 1024 * 1024;

#[derive(Debug)]
pub struct Document {
    pub text: String,
    pub pages: usize,
}
fn invalid() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Choose a readable local PDF, EPUB, DOCX, TXT or Markdown book within the import limits.",
    )
}
pub fn extract(path: &Path, skip_notes: bool) -> Result<Document> {
    if !path.is_absolute() {
        return Err(invalid());
    }
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .ok_or_else(invalid)?
        .to_ascii_lowercase();
    let limit = match ext.as_str() {
        "txt" | "md" | "markdown" => MAX_TEXT,
        "pdf" | "epub" | "docx" => MAX_FILE,
        _ => return Err(invalid()),
    };
    let m = fs::symlink_metadata(path).map_err(|_| invalid())?;
    if !m.is_file() || m.len() > limit as u64 {
        return Err(invalid());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(invalid());
        }
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| invalid())?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > limit {
        return Err(invalid());
    }
    let doc = match ext.as_str() {
        "txt" | "md" | "markdown" => Document {
            text: String::from_utf8(bytes).map_err(|_| invalid())?,
            pages: 1,
        },
        "pdf" => pdf::read(&bytes, skip_notes)?,
        "docx" | "epub" => {
            let mut package = Package::open(bytes)?;
            if ext == "docx" {
                docx(&mut package)?
            } else {
                epub(&mut package, skip_notes)?
            }
        }
        _ => return Err(invalid()),
    };
    if doc.text.trim().is_empty() || doc.text.len() > MAX_TEXT || doc.text.contains('\0') {
        return Err(invalid());
    }
    Ok(doc)
}
struct Package {
    zip: zip::ZipArchive<Cursor<Vec<u8>>>,
    left: usize,
}
impl Package {
    fn open(data: Vec<u8>) -> Result<Self> {
        let zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| invalid())?;
        if zip.len() > 8192 {
            return Err(invalid());
        }
        Ok(Self {
            zip,
            left: 32 * 1024 * 1024,
        })
    }
    fn read(&mut self, key: &str) -> Result<String> {
        if key.len() > 4096
            || key.contains([':', '\\', '\0'])
            || key.split('/').any(|s| matches!(s, "" | ".." | "."))
        {
            return Err(invalid());
        }
        let f = self.zip.by_name(key).map_err(|_| invalid())?;
        let limit = MAX_TEXT.min(self.left);
        if f.is_symlink() || !f.is_file() || f.size() > limit as u64 {
            return Err(invalid());
        }
        let mut text = String::new();
        f.take((limit + 1) as u64)
            .read_to_string(&mut text)
            .map_err(|_| invalid())?;
        if text.len() > limit {
            return Err(invalid());
        }
        self.left -= text.len();
        Ok(text)
    }
}
fn parse(s: &str) -> Result<roxmltree::Document<'_>> {
    let d = roxmltree::Document::parse_with_options(
        s,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 500_000,
            ..Default::default()
        },
    )
    .map_err(|_| invalid())?;
    if d.descendants().any(|n| n.ancestors().take(65).count() > 64) {
        return Err(invalid());
    }
    Ok(d)
}
fn tag<'a>(n: Node<'a, '_>) -> &'a str {
    n.tag_name().name()
}
fn attr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}
fn add(text: &mut String, s: &str, heading: bool) -> Result<()> {
    let s = s.trim();
    if !s.is_empty() {
        let extra = if heading { 4 } else { 2 };
        if s.len().saturating_add(extra) > MAX_TEXT.saturating_sub(text.len()) {
            return Err(invalid());
        }
        if heading {
            text.push_str("# ")
        }
        text.push_str(s);
        text.push_str("\n\n");
    }
    Ok(())
}
fn docx(pkg: &mut Package) -> Result<Document> {
    let s = pkg.read("word/document.xml")?;
    let d = parse(&s)?;
    if tag(d.root_element()) != "document" {
        return Err(invalid());
    }
    let mut text = String::new();
    let mut pages = 1;
    for p in d.descendants().filter(|&p| tag(p) == "p") {
        let mut para = String::new();
        let mut heading = false;
        for n in p.descendants().filter(Node::is_element) {
            if n.ancestors().any(|a| tag(a) == "del") {
                continue;
            }
            match tag(n) {
                "pStyle" => {
                    heading = attr(n, "val").is_some_and(|v| {
                        matches!(
                            v.to_ascii_lowercase().replace(' ', "").as_str(),
                            "heading1" | "heading2"
                        )
                    })
                }
                "t" => para.push_str(n.text().unwrap_or_default()),
                "tab" | "br" | "cr" => {
                    para.push(' ');
                    if attr(n, "type") == Some("page") {
                        pages += 1
                    }
                }
                _ => (),
            }
        }
        add(&mut text, &para, heading)?;
    }
    Ok(Document { text, pages })
}
fn resolve(base: &str, href: &str) -> Result<String> {
    if base.len() > 4096
        || href.is_empty()
        || href.starts_with('/')
        || href.contains([':', '\\', '\0'])
        || href.len() > 4096
    {
        return Err(invalid());
    }
    let mut parts = base.split('/').collect::<Vec<_>>();
    parts.pop();
    for part in href.split('/') {
        match part {
            "." => (),
            ".." => {
                parts.pop().ok_or_else(invalid)?;
            }
            "" => return Err(invalid()),
            s => parts.push(s),
        }
    }
    let path = parts.join("/");
    if path.len() > 4096 {
        return Err(invalid());
    }
    Ok(path)
}
fn inline(n: Node<'_, '_>, skip_notes: bool) -> String {
    let mut text = String::new();
    for v in n.descendants() {
        if matches!(tag(v), "br") {
            text.push(' ')
        }
        if v.is_text()
            && !v.ancestors().any(|a| {
                matches!(tag(a), "style" | "script" | "nav")
                    || skip_notes && attr(a, "type") == Some("noteref")
            })
        {
            text.push_str(v.text().unwrap_or_default())
        }
    }
    let mut compact = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !compact.is_empty() {
            compact.push(' ');
        }
        compact.push_str(word);
    }
    compact
}
fn epub(pkg: &mut Package, skip_notes: bool) -> Result<Document> {
    let container = pkg.read("META-INF/container.xml")?;
    let root = parse(&container)?
        .descendants()
        .find(|&n| tag(n) == "rootfile")
        .and_then(|n| attr(n, "full-path"))
        .ok_or_else(invalid)?
        .to_owned();
    let xml = pkg.read(&root)?;
    let opf = parse(&xml)?;
    let mut files = HashMap::new();
    let mut titles = HashMap::new();
    for item in opf.descendants().filter(|&n| tag(n) == "item") {
        let id = attr(item, "id").ok_or_else(invalid)?;
        let href = attr(item, "href").ok_or_else(invalid)?;
        if href.contains(':') {
            continue;
        }
        let path = resolve(&root, href)?;
        if attr(item, "properties").is_some_and(|p| p.split_whitespace().any(|s| s == "nav"))
            || attr(item, "media-type") == Some("application/x-dtbncx+xml")
        {
            let toc = pkg.read(&path)?;
            for n in parse(&toc)?
                .descendants()
                .filter(|&n| matches!(tag(n), "a" | "content"))
            {
                let Some(target) = attr(n, "href").or_else(|| attr(n, "src")) else {
                    continue;
                };
                if target.len() > 4096 {
                    return Err(invalid());
                }
                let (page, anchor) = target.split_once('#').unwrap_or((target, ""));
                let Ok(page) = resolve(&path, page) else {
                    continue;
                };
                let title = if tag(n) == "a" {
                    n.descendants()
                        .filter(Node::is_text)
                        .filter_map(|t| t.text())
                        .collect::<String>()
                } else {
                    n.parent()
                        .and_then(|v| v.children().find(|&x| tag(x) == "navLabel"))
                        .map(|n| inline(n, false))
                        .unwrap_or_default()
                };
                if titles.len() >= 8192 || title.len() > 2048 {
                    return Err(invalid());
                }
                titles.entry((page, anchor.to_owned())).or_insert(title);
            }
        }
        if files.len() >= 8192 || files.insert(id, path).is_some() {
            return Err(invalid());
        }
    }
    let mut text = String::new();
    let mut pages = 0;
    let mut seen = HashSet::new();
    for item in opf
        .descendants()
        .filter(|&n| tag(n) == "itemref" && attr(n, "linear") != Some("no"))
    {
        let path = files
            .get(attr(item, "idref").ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        if !seen.insert(path) {
            continue;
        }
        let page = pkg.read(path)?;
        let doc = parse(&page)?;
        let body = doc
            .descendants()
            .find(|&n| tag(n) == "body")
            .ok_or_else(invalid)?;
        pages += 1;
        if let Some(title) = titles.get(&(path.clone(), String::new())) {
            add(&mut text, title, true)?
        }
        for n in body.descendants().filter(Node::is_element) {
            if n.ancestors().any(|a| {
                matches!(tag(a), "nav" | "script" | "style")
                    || (skip_notes
                        && attr(a, "type").is_some_and(|v| {
                            v.split_whitespace()
                                .any(|s| matches!(s, "footnote" | "endnote" | "noteref"))
                        }))
            }) {
                continue;
            }
            let heading = matches!(tag(n), "h1" | "h2");
            if !heading
                && let Some(id) = attr(n, "id")
                && let Some(title) = titles.get(&(path.clone(), id.into()))
            {
                add(&mut text, title, true)?
            }
            if heading
                || matches!(tag(n), "p" | "h3" | "h4" | "h5" | "h6")
                || (matches!(tag(n), "div" | "li")
                    && !n
                        .descendants()
                        .skip(1)
                        .any(|v| matches!(tag(v), "p" | "div" | "h1" | "h2" | "li")))
            {
                add(&mut text, &inline(n, skip_notes), heading)?;
            }
        }
    }
    Ok(Document { text, pages })
}
