//! Tree-construction tests (WHATWG 13.2.6 behaviors).

use crystal_dom::{Dom, Namespace, NodeData, NodeId};
use crystal_html::parse_document;

fn parse(input: &str) -> Dom {
    parse_document(input)
}

fn node_name(dom: &Dom, id: NodeId) -> String {
    match dom.data(id) {
        NodeData::Element(e) => e.name.clone(),
        NodeData::Text(_) => String::from("#text"),
        NodeData::Comment(_) => String::from("#comment"),
        NodeData::Doctype { .. } => String::from("#doctype"),
        NodeData::Document => String::from("#document"),
    }
}

fn child_names(dom: &Dom, id: NodeId) -> Vec<String> {
    dom.children(id).iter().map(|&c| node_name(dom, c)).collect()
}

fn body(dom: &Dom) -> NodeId {
    *dom.elements_by_tag_name("body")
        .first()
        .expect("body element exists")
}

fn text_of(dom: &Dom, id: NodeId) -> String {
    dom.text_content(id)
}

fn element(dom: &Dom, id: NodeId) -> crystal_dom::ElementData {
    dom.element_data(id).cloned().expect("is an element")
}

// ---------------------------------------------------------------------------
// document skeleton
// ---------------------------------------------------------------------------

#[test]
fn document_skeleton_with_implied_elements() {
    let dom = parse("<!DOCTYPE html><p>hi");
    let doc = dom.document();
    assert_eq!(child_names(&dom, doc), vec!["#doctype", "html"]);
    let html = dom.children(doc)[1];
    assert_eq!(element(&dom, html).name, "html");
    assert_eq!(child_names(&dom, html), vec!["head", "body"]);
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["p"]);
    assert_eq!(text_of(&dom, dom.children(b)[0]), "hi");
}

#[test]
fn explicit_head_and_body() {
    let dom = parse("<html><head><title>T</title></head><body><p>x</p></body></html>");
    let html = dom.children(dom.document())[0];
    let head = dom.children(html)[0];
    let b = dom.children(html)[1];
    assert_eq!(element(&dom, head).name, "head");
    assert_eq!(child_names(&dom, head), vec!["title"]);
    assert_eq!(child_names(&dom, b), vec!["p"]);
}

#[test]
fn doctype_node_recorded() {
    let dom = parse("<!DOCTYPE html><p>x");
    let doc = dom.document();
    match dom.data(dom.children(doc)[0]) {
        NodeData::Doctype { name, public_id, system_id } => {
            assert_eq!(name.as_deref(), Some("html"));
            assert!(public_id.is_none());
            assert!(system_id.is_none());
        }
        other => panic!("{:?}", other),
    }
}

// ---------------------------------------------------------------------------
// void elements, paragraphs, headings
// ---------------------------------------------------------------------------

#[test]
fn void_elements_have_no_children() {
    let dom = parse("<br><img src=\"x.png\"><input type=\"text\"><hr>");
    let b = body(&dom);
    let names = child_names(&dom, b);
    assert_eq!(names, vec!["br", "img", "input", "hr"]);
    for c in dom.children(b) {
        assert_eq!(dom.child_count(*c), 0);
    }
    assert_eq!(element(&dom, dom.children(b)[1]).attr("src"), Some("x.png"));
}

#[test]
fn paragraphs_close_on_new_paragraph() {
    let dom = parse("<p>one<p>two");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["p", "p"]);
    assert_eq!(text_of(&dom, dom.children(b)[0]), "one");
    assert_eq!(text_of(&dom, dom.children(b)[1]), "two");
}

#[test]
fn text_and_paragraph_nest_inside_div() {
    let dom = parse("<div>a<p>b");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["div"]);
    let div = dom.children(b)[0];
    assert_eq!(child_names(&dom, div), vec!["#text", "p"]);
}

#[test]
fn headings_close_each_other() {
    let dom = parse("<h1>alpha<h2>beta<h1>gamma");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["h1", "h2", "h1"]);
}

#[test]
fn stray_end_p_creates_empty_paragraph() {
    let dom = parse("a</p>b");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["#text", "p", "#text"]);
    assert_eq!(dom.child_count(dom.children(b)[1]), 0);
}

#[test]
fn lists_close_previous_items() {
    let dom = parse("<ul><li>1<li>2</ul>");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["ul"]);
    let ul = dom.children(b)[0];
    assert_eq!(child_names(&dom, ul), vec!["li", "li"]);
    assert_eq!(text_of(&dom, dom.children(ul)[0]), "1");
    assert_eq!(text_of(&dom, dom.children(ul)[1]), "2");
}

#[test]
fn pre_strips_single_leading_newline() {
    let dom = parse("<pre>\nhello</pre>");
    let pre = dom.elements_by_tag_name("pre")[0];
    assert_eq!(text_of(&dom, pre), "hello");
}

#[test]
fn whitespace_text_nodes_are_preserved() {
    let dom = parse("<p>a <b>bold</b> c");
    let b = body(&dom);
    let p = dom.children(b)[0];
    assert_eq!(text_of(&dom, p), "a bold c");
    assert_eq!(child_names(&dom, p), vec!["#text", "b", "#text"]);
}

#[test]
fn adjacent_text_is_merged_into_one_node() {
    let dom = parse("a&amp;b<!--x-->c");
    let b = body(&dom);
    // the comment splits the run into two text nodes, each merged internally
    assert_eq!(child_names(&dom, b), vec!["#text", "#comment", "#text"]);
    assert_eq!(text_of(&dom, dom.children(b)[0]), "a&b");
}

// ---------------------------------------------------------------------------
// active formatting elements
// ---------------------------------------------------------------------------

#[test]
fn formatting_end_tag_without_block_keeps_element_open() {
    // </p> closes the paragraph first, so </b> has no furthest block:
    // everything stays inside <b>.
    let dom = parse("<b>1<p>2</p>3</b>");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["b"]);
    let bold = dom.children(b)[0];
    assert_eq!(child_names(&dom, bold), vec!["#text", "p", "#text"]);
}

#[test]
fn adoption_agency_with_furthest_block() {
    // Spec result for <b><p>x</b>y</p>: the paragraph is moved out of <b>
    // (leaving the original <b> empty as a sibling), a <b> clone wraps "x"
    // inside the paragraph, and "y" is a direct child of <p>.
    let dom = parse("<b><p>x</b>y</p>");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["b", "p"]);
    assert_eq!(dom.child_count(dom.children(b)[0]), 0);
    let p = dom.children(b)[1];
    assert_eq!(child_names(&dom, p), vec!["b", "#text"]);
    let inner_b = dom.children(p)[0];
    assert_eq!(element(&dom, inner_b).name, "b");
    assert_eq!(text_of(&dom, inner_b), "x");
    assert_eq!(text_of(&dom, p), "xy");
}

#[test]
fn nested_anchor_split() {
    let dom = parse("<a href=\"1\">1<a href=\"2\">2</a>");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["a", "a"]);
    let a1 = dom.children(b)[0];
    let a2 = dom.children(b)[1];
    assert_eq!(element(&dom, a1).attr("href"), Some("1"));
    assert_eq!(element(&dom, a2).attr("href"), Some("2"));
    assert_eq!(text_of(&dom, a1), "1");
    assert_eq!(text_of(&dom, a2), "2");
}

#[test]
fn formatting_reconstruction_in_table_cell() {
    // <b> is fostered out of the table and popped from the stack when <tr>
    // clears it (html5ever reference: "1" stays in <b>, "2" stays plain text
    // in the cell because the cell marker stops reconstruction).
    let dom = parse("<table><b>1<tr><td>2</td></tr></table>");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["b", "table"]);
    let bold = dom.children(b)[0];
    assert_eq!(text_of(&dom, bold), "1");
    let table = dom.children(b)[1];
    let tbody = dom.children(table)[0];
    let tr = dom.children(tbody)[0];
    assert_eq!(element(&dom, tr).name, "tr");
    let td = dom.children(tr)[0];
    assert_eq!(child_names(&dom, td), vec!["#text"]);
    assert_eq!(text_of(&dom, td), "2");
}

// ---------------------------------------------------------------------------
// tables
// ---------------------------------------------------------------------------

#[test]
fn table_with_caption_and_cells() {
    let dom = parse("<table><caption>cap</caption><tr><td>1<td>2</table>");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["table"]);
    let table = dom.children(b)[0];
    assert_eq!(child_names(&dom, table), vec!["caption", "tbody"]);
    let tbody = dom.children(table)[1];
    assert_eq!(child_names(&dom, tbody), vec!["tr"]);
    let tr = dom.children(tbody)[0];
    assert_eq!(child_names(&dom, tr), vec!["td", "td"]);
    assert_eq!(text_of(&dom, dom.children(tr)[0]), "1");
    assert_eq!(text_of(&dom, dom.children(tr)[1]), "2");
}

#[test]
fn foster_parenting_moves_stray_content_before_table() {
    let dom = parse("<table><b>x</b><tr><td>c</table>");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["b", "table"]);
    let table = dom.children(b)[1];
    assert_eq!(child_names(&dom, table), vec!["tbody"]);
    let tbody = dom.children(table)[0];
    assert_eq!(child_names(&dom, tbody), vec!["tr"]);
}

#[test]
fn foster_parenting_for_non_whitespace_text() {
    let dom = parse("<table>text<tr><td>c</table>");
    let b = body(&dom);
    assert_eq!(child_names(&dom, b), vec!["#text", "table"]);
    assert_eq!(text_of(&dom, dom.children(b)[0]), "text");
}

#[test]
fn whitespace_inside_table_stays_in_table() {
    let dom = parse("<table> <tr><td>x</table>");
    let table = dom.elements_by_tag_name("table")[0];
    assert_eq!(child_names(&dom, table), vec!["#text", "tbody"]);
}

// ---------------------------------------------------------------------------
// head elements, raw text, select, namespaces
// ---------------------------------------------------------------------------

#[test]
fn title_content_is_rcdata() {
    let dom = parse("<head><title>a&amp;b&lt;c</title></head>");
    let title = dom.elements_by_tag_name("title")[0];
    assert_eq!(text_of(&dom, title), "a&b<c");
}

#[test]
fn script_content_is_raw() {
    let dom = parse("<script>if (a<b && c>d) {}</script>");
    let script = dom.elements_by_tag_name("script")[0];
    assert_eq!(text_of(&dom, script), "if (a<b && c>d) {}");
}

#[test]
fn noscript_in_head_parses_normally() {
    let dom = parse("<head><noscript><link rel=\"stylesheet\"></noscript></head>");
    let head = dom.elements_by_tag_name("head")[0];
    assert_eq!(child_names(&dom, head), vec!["noscript"]);
    let noscript = dom.children(head)[0];
    assert_eq!(child_names(&dom, noscript), vec!["link"]);
}

#[test]
fn select_options_close_each_other() {
    let dom = parse("<select><option>a<option>b</select>");
    let sel = dom.elements_by_tag_name("select")[0];
    assert_eq!(child_names(&dom, sel), vec!["option", "option"]);
    assert_eq!(text_of(&dom, dom.children(sel)[0]), "a");
    assert_eq!(text_of(&dom, dom.children(sel)[1]), "b");
}

#[test]
fn svg_elements_get_their_namespace() {
    let dom = parse("<div><svg><circle/><rect></rect></svg></div>");
    let circle = dom.elements_by_tag_name("circle")[0];
    let rect = dom.elements_by_tag_name("rect")[0];
    assert_eq!(element(&dom, circle).namespace, Namespace::Svg);
    assert_eq!(element(&dom, rect).namespace, Namespace::Svg);
    // <circle/> is self-closed inside the svg subtree: no children.
    assert_eq!(dom.child_count(circle), 0);
    let svg = dom.elements_by_tag_name("svg")[0];
    assert_eq!(element(&dom, svg).namespace, Namespace::Svg);
}

#[test]
fn entity_in_attribute_value() {
    let dom = parse("<a title=\"a &amp; b\" id=\"x\">t</a>");
    let a = dom.elements_by_tag_name("a")[0];
    assert_eq!(element(&dom, a).attr("title"), Some("a & b"));
    assert_eq!(element(&dom, a).id(), Some("x"));
}

#[test]
fn duplicate_attributes_first_occurrence_wins() {
    let dom = parse("<p id=\"a\" id=\"b\">x");
    let p = dom.elements_by_tag_name("p")[0];
    assert_eq!(element(&dom, p).id(), Some("a"));
}

#[test]
fn merged_html_and_body_attributes() {
    let dom = parse("<html lang=\"en\"><html dir=\"ltr\"><body><p>x");
    let html = dom.children(dom.document())[0];
    let ed = element(&dom, html);
    assert_eq!(ed.attr("lang"), Some("en"));
    assert_eq!(ed.attr("dir"), Some("ltr"));
}

#[test]
fn comments_land_in_the_right_places() {
    // Comment before <html> belongs to the document (spec: BeforeHtml rules).
    let dom = parse("<!--before--><html><!--top-->x");
    let doc = dom.document();
    assert_eq!(child_names(&dom, doc), vec!["#comment", "html"]);
    let html = dom.children(doc)[1];
    assert_eq!(child_names(&dom, html), vec!["#comment", "head", "body"]);
}

#[test]
fn null_characters_are_dropped_from_text() {
    let dom = parse("a\0b");
    let b = body(&dom);
    assert_eq!(text_of(&dom, dom.children(b)[0]), "ab");
}

#[test]
fn parse_errors_are_counted_not_fatal() {
    let (dom, stats) = crystal_html::parse_document_with_stats("<p><p><table><td></html>");
    assert!(dom.count_elements() > 0);
    assert!(stats.parse_errors > 0);
}

#[test]
fn deep_nesting_roundtrip() {
    let mut src = String::new();
    for _ in 0..60 {
        src.push_str("<div class=\"d\">");
    }
    src.push_str("deep");
    for _ in 0..60 {
        src.push_str("</div>");
    }
    let dom = parse(&src);
    let divs = dom.elements_by_tag_name("div");
    assert_eq!(divs.len(), 60);
    let inner = divs[59];
    assert_eq!(text_of(&dom, inner), "deep");
}
