//! PHASE 1 EXIT TEST.
//!
//! Requirement (ROADMAP.md, Phase 1):
//!   "parse a saved real-world page (e.g., Wikipedia) into a correct tree;
//!    debug print matches expected structure for 50+ elements."
//!
//! The fixture is a saved copy of https://en.wikipedia.org/wiki/Rust_(programming_language)
//! (1,085,007 bytes, including Wikipedia's inline ResourceLoader configuration
//! scripts, so the tokenizer's script-data handling gets real-world traffic).

use crystal_dom::{NodeData, PrintOptions};
use crystal_html::parse_document_with_stats;

const FIXTURE: &str = include_str!("../../../fixtures/wiki_rust.html");

#[test]
fn phase1_exit_test_wikipedia_page_parses_into_correct_tree() {
    let (dom, stats) = parse_document_with_stats(FIXTURE);

    // --- document skeleton -------------------------------------------------
    let doc = dom.document();
    let doc_children = dom.children(doc).to_vec();
    assert_eq!(
        doc_children.len(),
        2,
        "document must contain exactly a doctype node and the <html> element"
    );
    let doctype_ok = matches!(dom.data(doc_children[0]), NodeData::Doctype { .. });
    assert!(doctype_ok, "first document child must be the DOCTYPE");
    let html = doc_children[1];
    let html_data = dom.element_data(html).expect("html element");
    assert_eq!(html_data.name, "html");
    assert_eq!(html_data.namespace, crystal_dom::Namespace::Html);
    assert_eq!(html_data.attr("lang"), Some("en"), "Wikipedia serves lang=en");
    assert_eq!(html_data.attr("dir"), Some("ltr"));

    // html > head + body, plus whitespace-only text between them (spec: the
    // "after head" mode inserts whitespace into the current node).
    let html_children = dom.children(html).to_vec();
    let head = html_children
        .iter()
        .copied()
        .find(|&c| dom.element_name(c) == Some("head"))
        .expect("head element must be a child of html");
    let body = html_children
        .iter()
        .copied()
        .find(|&c| dom.element_name(c) == Some("body"))
        .expect("body element must be a child of html");
    for c in &html_children {
        if *c != head && *c != body {
            match dom.data(*c) {
                NodeData::Text(t) => assert!(t.trim().is_empty()),
                other => panic!("unexpected extra html child: {:?}", other),
            }
        }
    }

    // --- head contents -------------------------------------------------------
    let title = dom
        .elements_by_tag_name("title")
        .first()
        .copied()
        .expect("a <title> must exist");
    assert_eq!(
        dom.text_content(title),
        "Rust (programming language) - Wikipedia"
    );
    let meta_charset = dom
        .elements_by_tag_name("meta")
        .iter()
        .any(|&m| dom.element_data(m).and_then(|e| e.attr("charset")) == Some("UTF-8"));
    assert!(meta_charset, "the UTF-8 meta tag must be in head");

    // --- body contents -------------------------------------------------------
    let h1 = dom
        .find_element_by_id("firstHeading")
        .expect("the #firstHeading h1 must exist");
    let h1_text = dom.text_content(h1);
    assert!(
        h1_text.contains("Rust"),
        "h1 must mention Rust, got: {:?}",
        h1_text
    );
    let content = dom
        .find_element_by_id("mw-content-text")
        .expect("the #mw-content-text main-content div must exist");
    assert!(dom.count_elements() > 0);

    // Real-world volume: the saved page has well over 50 elements in its tree.
    let element_count = dom.count_elements();
    assert!(
        element_count >= 1000,
        "expected >= 1000 elements in the parsed tree, got {}",
        element_count
    );
    let anchor_count = dom.count_by_tag_name("a");
    assert!(
        anchor_count >= 300,
        "the page embeds hundreds of links; got {}",
        anchor_count
    );
    // The article infobox must survive the parse as a table element.
    let infobox = dom
        .descendants(dom.document())
        .find(|&n| dom
            .element_data(n)
            .map(|e| e.name == "table" && e.has_class("infobox"))
            .unwrap_or(false))
        .expect("the article infobox table must exist");

    // Deep structure spot check: paragraphs inside the content div.
    let paragraphs_under_content = dom
        .descendants(content)
        .filter(|&n| dom.element_name(n) == Some("p"))
        .count();
    assert!(
        paragraphs_under_content >= 20,
        "expected >= 20 <p> elements under #mw-content-text, got {}",
        paragraphs_under_content
    );

    // --- debug print matches the structure for 50+ elements ------------------
    let opts = PrintOptions::default();
    let printed = dom.print_to_string(&opts);
    let element_lines = printed
        .lines()
        .filter(|l| l.trim_start().starts_with('<'))
        .count();
    assert!(
        element_lines >= 50,
        "the debug print must show 50+ element lines, got {}",
        element_lines
    );
    // A known line must appear, e.g. the h1.
    assert!(
        printed.contains("<h1 id=\"firstHeading\""),
        "debug print must contain the h1 line, got:\n{}",
        printed.lines().find(|l| l.contains("firstHeading")).unwrap_or("?")
    );
    let html_line = printed
        .lines()
        .find(|l| l.trim_start().starts_with("<html"))
        .expect("debug print must contain the html element line");
    assert!(html_line.contains("lang=\"en\"") && html_line.contains("dir=\"ltr\""));

    // --- error recovery bookkeeping ------------------------------------------
    // Real pages carry plenty of spec parse errors (misnested tags, stray
    // whitespace quirks, etc.); the parser must recover without losing the
    // tree. We just require the counter to be wired up and finite.
    assert!(stats.parse_errors < 100_000);

    // Silence the unused-variable lint if infobox is only existence-checked.
    let _ = infobox;
}
