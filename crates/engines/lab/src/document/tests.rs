use super::*;
use crate::narration::plan;
use lopdf::{Stream, dictionary};
use std::io::Write;

fn book(ext: &str, data: &[u8], skip: bool) -> Result<Document> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("book.{ext}"));
    fs::write(&path, data).unwrap();
    let result = extract(&path, skip);
    assert_eq!(fs::read(path).unwrap(), data);
    result
}
fn archive(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, text) in entries {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(text.as_bytes()).unwrap()
    }
    z.finish().unwrap().into_inner()
}

#[test]
fn text_and_markdown_are_utf8() {
    for ext in ["txt", "MD", "markdown"] {
        assert_eq!(
            book(ext, "# Intro\nCafé.".as_bytes(), true).unwrap().text,
            "# Intro\nCafé."
        );
        assert!(book(ext, b"\xff", true).is_err())
    }
    assert!(extract(Path::new("relative.txt"), true).is_err());
}
#[test]
fn word_styles_and_runs() {
    let data = archive(&[(
        "word/document.xml",
        r#"<w:document xmlns:w="urn:example"><w:body><w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Once</w:t></w:r></w:p><w:p><w:r><w:t>Hel</w:t></w:r><w:r><w:t>lo.</w:t></w:r><w:del><w:t>deleted</w:t></w:del></w:p></w:body></w:document>"#,
    )]);
    let d = book("docx", &data, false).unwrap();
    assert_eq!(d.text, "# Once\n\nHello.\n\n");
}
#[test]
fn epub_spine_order_toc_and_notes() {
    let data = archive(&[
        (
            "META-INF/container.xml",
            r#"<container><rootfile full-path="O/a.opf"/></container>"#,
        ),
        (
            "O/a.opf",
            r#"<package><manifest><item id="a" href="a.xhtml"/><item id="b" href="b.xhtml"/><item id="n" href="nav.xhtml" properties="nav"/></manifest><spine><itemref idref="b"/><itemref idref="a"/></spine></package>"#,
        ),
        ("O/nav.xhtml", r#"<nav><a href="b.xhtml">First</a></nav>"#),
        (
            "O/b.xhtml",
            r#"<body><p>One.<a type="noteref">1</a></p><aside type="footnote"><p>note</p></aside></body>"#,
        ),
        ("O/a.xhtml", "<body><h2>Second</h2><p>Two.</p></body>"),
    ]);
    let d = book("epub", &data, true).unwrap();
    assert_eq!(d.pages, 2);
    assert_eq!(d.text, "# First\n\nOne.\n\n# Second\n\nTwo.\n\n");
    assert!(book("epub", &data, false).unwrap().text.contains("note"));
}
#[test]
fn rejects_external_and_malformed_books() {
    assert!(resolve("folder/a", "../../outside").is_err());
    assert!(resolve("folder/a", "https://example.invalid").is_err());
    assert!(parse("<!DOCTYPE b [<!ENTITY e 'text'>]><b>&e;</b>").is_err());
    for ext in ["docx", "epub", "pdf"] {
        assert!(book(ext, b"broken", true).is_err())
    }
}

fn pdf() -> Vec<u8> {
    let mut pdf = lopdf::Document::with_version("1.5");
    let pages = pdf.new_object_id();
    let font=pdf.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let mut kids = Vec::new();
    for i in 1..=5 {
        let mut content = String::new();
        let mut line =
            |sz, y, s: &str| content.push_str(&format!("BT /F1 {sz} Tf 72 {y} Td ({s}) Tj ET\n"));
        line(12, 754, "Running title");
        if i == 1 {
            line(18, 715, "First")
        }
        if i == 4 {
            line(18, 715, "Second")
        }
        line(12, 660, "An extraor-");
        line(12, 646, "dinary story.");
        if i == 4 {
            line(12, 610, "Fourth page.")
        }
        line(8, 55, "Small note");
        line(12, 20, &format!("Page {i}"));
        let stream = pdf.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        kids.push(pdf.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"Contents"=>stream,"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}}).into());
    }
    pdf.objects.insert(pages,dictionary!{"Type"=>"Pages","Kids"=>kids,"Count"=>5,"MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()]}.into());
    let root = pdf.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    pdf.trailer.set("Root", root);
    let mut bytes = vec![];
    pdf.save_to(&mut bytes).unwrap();
    bytes
}
#[test]
fn pdf_headings_repeated_edges_and_small_notes() {
    let data = pdf();
    let d = book("pdf", &data, true).unwrap();
    assert_eq!(d.pages, 5);
    assert!(d.text.contains("Fourth page."));
    for s in ["Running title", "Small note", "Page 4"] {
        assert!(!d.text.contains(s))
    }
    let p = plan(&d.text, 1., true, true).unwrap();
    assert_eq!(p.preview(), Some("An extraordinary story."));
    assert_eq!(p.chapters.len(), 2);
    assert_eq!(p.chapters[1].heading, "Second");
    let full = book("pdf", &data, false).unwrap();
    for s in ["Running title", "Small note", "Page 4"] {
        assert!(full.text.contains(s))
    }
}

#[test]
fn oversized_text_references_and_expanded_xml_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("huge.txt");
    fs::File::create(&path)
        .unwrap()
        .set_len(MAX_TEXT as u64 + 1)
        .unwrap();
    assert!(extract(&path, true).is_err());
    let data = archive(&[(
        "word/document.xml",
        "<document><p><t>test</t></p></document>",
    )]);
    let mut zip = Package::open(data).unwrap();
    zip.left = 10;
    assert!(zip.read("word/document.xml").is_err());
    assert!(resolve("dir/a", &"x".repeat(4096)).is_err());
    assert!(parse(&format!("{}test{}", "<p>".repeat(70), "</p>".repeat(70))).is_err());
}
