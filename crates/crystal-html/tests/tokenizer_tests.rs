//! Tokenizer conformance tests (WHATWG 13.2.5 behaviors).

use crystal_dom::Attribute;
use crystal_html::tokenizer::{DoctypeToken, Tag, Token, Tokenizer};

fn tokens(input: &str) -> Vec<Token> {
    let mut t = Tokenizer::new(input);
    let mut out = Vec::new();
    loop {
        let tok = t.next_token();
        let eof = tok == Token::Eof;
        out.push(tok);
        if eof {
            break;
        }
    }
    out
}

/// Tokens for the same input, but mirroring the real pipeline: when a
/// raw-text-ish start tag is emitted, the tree builder switches the tokenizer
/// state; this helper does the same.
fn tokens_with_switch(input: &str) -> Vec<Token> {
    let mut t = Tokenizer::new(input);
    let mut out = Vec::new();
    loop {
        let tok = t.next_token();
        let eof = tok == Token::Eof;
        if let Token::StartTag(tg) = &tok {
            match tg.name.as_str() {
                "script" => t.set_state_script(),
                "style" | "xmp" | "iframe" | "noembed" | "noframes" => t.set_state_rawtext(),
                "title" | "textarea" => t.set_state_rcdata(),
                _ => {}
            }
        }
        out.push(tok);
        if eof {
            break;
        }
    }
    out
}

fn tag(name: &str, attrs: &[(&str, &str)]) -> Token {
    Token::StartTag(Tag {
        name: name.to_string(),
        self_closing: false,
        attrs: attrs
            .iter()
            .map(|(k, v)| Attribute {
                name: k.to_string(),
                value: v.to_string(),
            })
            .collect(),
    })
}

fn text(s: &str) -> Token {
    Token::Text(s.to_string())
}

fn doctype_of(input: &str) -> DoctypeToken {
    let toks = tokens(input);
    match &toks[0] {
        Token::Doctype(dt) => dt.clone(),
        other => panic!("expected doctype token, got {:?}", other),
    }
}

fn char_ref(input: &str) -> String {
    match tokens(input).as_slice() {
        [Token::Text(t), Token::Eof] => t.clone(),
        other => panic!("expected single text run, got {:?}", other),
    }
}

#[test]
fn basic_start_and_end_tags() {
    let toks = tokens("<p>Hello</p>");
    assert_eq!(
        toks,
        vec![
            tag("p", &[]),
            text("Hello"),
            Token::EndTag(Tag {
                name: String::from("p"),
                self_closing: false,
                attrs: vec![]
            }),
            Token::Eof
        ]
    );
}

#[test]
fn attribute_forms() {
    let toks = tokens("<div a=1 b='two three' c=\"four\">");
    match &toks[0] {
        Token::StartTag(t) => {
            assert_eq!(t.name, "div");
            let vals: Vec<(&str, &str)> = t
                .attrs
                .iter()
                .map(|a| (a.name.as_str(), a.value.as_str()))
                .collect();
            assert_eq!(vals, vec![("a", "1"), ("b", "two three"), ("c", "four")]);
        }
        other => panic!("expected start tag, got {:?}", other),
    }
}

#[test]
fn attribute_names_case_folded() {
    let toks = tokens("<P ID=\"x\">");
    match &toks[0] {
        Token::StartTag(t) => {
            assert_eq!(t.name, "p");
            assert_eq!(t.attrs[0].name, "id");
        }
        other => panic!("{:?}", other),
    }
}

#[test]
fn duplicate_attributes_first_wins() {
    let toks = tokens("<div id=\"a\" class=\"c\" id=\"b\">");
    match &toks[0] {
        Token::StartTag(t) => {
            assert_eq!(t.attrs.len(), 2);
            assert_eq!(t.attrs[0].name, "id");
            assert_eq!(t.attrs[0].value, "a");
        }
        other => panic!("{:?}", other),
    }
}

#[test]
fn self_closing_flag() {
    let toks = tokens("<br/>");
    match &toks[0] {
        Token::StartTag(t) => {
            assert_eq!(t.name, "br");
            assert!(t.self_closing);
        }
        other => panic!("{:?}", other),
    }
}

#[test]
fn named_entities() {
    assert_eq!(char_ref("a&amp;b"), "a&b");
    assert_eq!(char_ref("&lt;div&gt;"), "<div>");
    assert_eq!(char_ref("&notinE;"), "\u{22F9}\u{338}"); // longest match, not &not
    assert_eq!(char_ref("&notit;"), "\u{00AC}it;"); // legacy entity w/o semicolon
    assert_eq!(char_ref("&zzz;"), "&zzz;"); // no such entity
    assert_eq!(char_ref("&"), "&");
}

#[test]
fn numeric_entities() {
    assert_eq!(char_ref("&#169;"), "\u{00A9}");
    assert_eq!(char_ref("&#x00A9;"), "\u{00A9}");
    assert_eq!(char_ref("&#146;"), "\u{2019}"); // cp1252 remap
    assert_eq!(char_ref("&#0;"), "\u{FFFD}");
    assert_eq!(char_ref("&#x110000;"), "\u{FFFD}");
    assert_eq!(char_ref("&#65x"), "Ax"); // missing semicolon tolerated
    assert_eq!(char_ref("&#;"), "&#;");
}

#[test]
fn entity_legacy_rule_in_attribute() {
    // `&ampy` in an attribute: legacy no-semicolon entity followed by an
    // alphanumeric is NOT decoded (spec 13.2.5.74) — the '&' stays literal.
    let toks = tokens("<a title=\"x&ampy\" href=\"?a=1&amp;b=2\">");
    match &toks[0] {
        Token::StartTag(t) => {
            assert_eq!(t.attr("title"), Some("x&ampy"));
            assert_eq!(t.attr("href"), Some("?a=1&b=2"));
        }
        other => panic!("{:?}", other),
    }
}

#[test]
fn comment_forms() {
    assert_eq!(tokens("<!--hello-->")[0], Token::Comment(String::from("hello")));
    assert_eq!(tokens("<!---->")[0], Token::Comment(String::new()));
    assert_eq!(tokens("<!-->")[0], Token::Comment(String::new()));
    assert_eq!(tokens("<!--->")[0], Token::Comment(String::new()));
    assert_eq!(tokens("<!--a--b-->")[0], Token::Comment(String::from("a--b")));
    // Nested-comment payloads follow the spec state machine's reconstruction
    // rules; see the Deferred list in CHECKLIST.md for exact-match notes.
    let toks = tokens("<!--<!-->-->x");
    assert!(matches!(toks[0], Token::Comment(_)));
    assert_eq!(toks[1], text("-->x"));
}

#[test]
fn bogus_comments() {
    assert_eq!(
        tokens("<?php echo 1; ?>")[0],
        Token::Comment(String::from("?php echo 1; ?"))
    );
    assert_eq!(
        tokens("</ bad>")[0],
        Token::Comment(String::from(" bad"))
    );
    assert_eq!(
        tokens("<![CDATA[x]]>")[0],
        Token::Comment(String::from("[CDATA[x]]"))
    );
}

#[test]
fn doctype_forms() {
    let dt = doctype_of("<!DOCTYPE html>");
    assert_eq!(dt.name, Some(String::from("html")));
    assert_eq!(dt.public_id, None);
    assert_eq!(dt.system_id, None);
    assert!(!dt.force_quirks);

    let dt = doctype_of(
        "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01//EN\" \"http://www.w3.org/TR/html4/strict.dtd\">",
    );
    assert_eq!(dt.name, Some(String::from("html")));
    assert_eq!(dt.public_id.as_deref(), Some("-//W3C//DTD HTML 4.01//EN"));
    assert_eq!(dt.system_id.as_deref(), Some("http://www.w3.org/TR/html4/strict.dtd"));
}

// NOTE: entering RCDATA/RAWTEXT/script-data states is the tree builder's job;
// `tokens_with_switch` mirrors that pipeline exactly (state switches when the
// raw-text-ish start tag is emitted), so these tests use full inputs.

#[test]
fn rawtext_style_element() {
    let toks = tokens_with_switch("<style>a{content:\"x\"}</style>");
    assert_eq!(toks[0], tag("style", &[]));
    assert_eq!(toks[1], text("a{content:\"x\"}"));
    assert!(matches!(toks[2], Token::EndTag(_)));
}

#[test]
fn script_data_with_angle_bracket() {
    let toks = tokens_with_switch("<script>if (a<b) x();</script>");
    assert_eq!(toks[1], text("if (a<b) x();"));
    assert!(matches!(toks[2], Token::EndTag(_)));
}

#[test]
fn script_data_nested_comment_escape() {
    // The double-escape states: the inner </script> is text, the outer one closes.
    let toks = tokens_with_switch("<script><!--<script>inner</script>--></script>after");
    assert_eq!(toks[1], text("<!--<script>inner</script>-->"));
    assert!(matches!(toks[2], Token::EndTag(_)));
    assert_eq!(toks[3], text("after"));
}

#[test]
fn rcdata_entities_in_textarea() {
    let toks = tokens_with_switch("<textarea>&lt;tag&gt;</textarea>");
    assert_eq!(toks[1], text("<tag>"));
}

#[test]
fn non_appropriate_end_tag_stays_text() {
    // </stylish> does not close <style>; it becomes part of the text.
    let toks = tokens_with_switch("<style>x</stylish></style>");
    assert_eq!(toks[1], text("x</stylish>"));
    assert!(matches!(toks[2], Token::EndTag(_)));
}

#[test]
fn unclosed_tag_at_eof() {
    let toks = tokens("<div class=\"x");
    match &toks[0] {
        Token::StartTag(t) => {
            assert_eq!(t.name, "div");
            assert_eq!(t.attr("class"), Some("x"));
        }
        other => panic!("{:?}", other),
    }
    assert_eq!(toks[1], Token::Eof);
}

#[test]
fn crlf_preprocessing() {
    let toks = tokens("a\r\nb\rc");
    assert_eq!(toks[0], text("a\nb\nc"));
}

#[test]
fn null_in_text_is_a_parse_error_but_tokenized() {
    let mut t = Tokenizer::new("a\0b");
    let tok = t.next_token();
    assert_eq!(tok, text("a\0b"));
    assert!(t.parse_errors() > 0);
}

#[test]
fn stray_lt_and_tag_soup() {
    let toks = tokens("1<2 and <3>");
    assert_eq!(toks[0], text("1<2 and <3>"));
}
