//! HTML5 tokenizer — an original implementation of the WHATWG tokenizer
//! state machine (spec section 13.2.5).
//!
//! Covers: data / RCDATA / RAWTEXT / script-data (including the
//! double-escape states, so `<script><!--<script>...` is handled correctly),
//! tag open / attributes (quoted, unquoted, duplicate handling), comments
//! (including bogus comments and `<!--<!-->`-style nesting), DOCTYPE states,
//! `<![CDATA[` in HTML content (bogus comment), and the full character
//! reference machinery (longest-prefix named references with legacy
//! no-semicolon entities + attribute rules, numeric references with the
//! windows-1252 remapping).
//!
//! Input is preprocessed per spec: `\r\n` and `\r` become `\n`.
//!
//! Tokens are emitted with text merged into runs (`Token::Text`), which the
//! tree builder further merges into text nodes.
#![forbid(unsafe_code)]

use std::collections::VecDeque;

use crystal_dom::Attribute;

use crate::entities;

/// A start- or end-tag as produced by the tokenizer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// ASCII-lowercased tag name.
    pub name: String,
    pub self_closing: bool,
    pub attrs: Vec<Attribute>,
}

impl Tag {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .map(|a| a.value.as_str())
    }
}

/// A DOCTYPE token.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DoctypeToken {
    pub name: Option<String>,
    pub public_id: Option<String>,
    pub system_id: Option<String>,
    pub force_quirks: bool,
}

/// A tokenizer token. Text is emitted as merged runs of one or more chars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Doctype(DoctypeToken),
    StartTag(Tag),
    EndTag(Tag),
    Comment(String),
    Text(String),
    Eof,
}

#[inline]
fn is_ws_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0C' | ' ')
}

#[inline]
fn lower_ascii(c: char) -> char {
    if c.is_ascii_uppercase() {
        (c as u8 + 32) as char
    } else {
        c
    }
}

/// windows-1252 remapping for numeric references `&#0x80;`..`&#0x9F;`.
static CP1252_REMAP: [u32; 32] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
    0x2039, 0x0152, 0xFFFD, 0x017D, 0xFFFD, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022,
    0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0xFFFD, 0x017E, 0x0178,
];

fn numeric_ref_codepoint(val: u32) -> u32 {
    match val {
        0 => 0xFFFD,
        0x80..=0x9F => CP1252_REMAP[(val - 0x80) as usize],
        0xD800..=0xDFFF => 0xFFFD, // surrogates
        v if v > 0x10FFFF => 0xFFFD,
        v => v,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Data,
    RcData,
    RawText,
    ScriptData,
    Plaintext,
    TagOpen,
    EndTagOpen,
    TagName,
    RcDataLessThanSign,
    RcDataEndTagOpen,
    RcDataEndTagName,
    RawTextLessThanSign,
    RawTextEndTagOpen,
    RawTextEndTagName,
    ScriptDataLessThanSign,
    ScriptDataEndTagOpen,
    ScriptDataEndTagName,
    ScriptDataEscapeStart,
    ScriptDataEscapeStartDash,
    ScriptDataEscaped,
    ScriptDataEscapedDash,
    ScriptDataEscapedDashDash,
    ScriptDataEscapedLessThanSign,
    ScriptDataEscapedEndTagOpen,
    ScriptDataEscapedEndTagName,
    ScriptDataDoubleEscapeStart,
    ScriptDataDoubleEscaped,
    ScriptDataDoubleEscapedDash,
    ScriptDataDoubleEscapedDashDash,
    ScriptDataDoubleEscapedLessThanSign,
    ScriptDataDoubleEscapeEnd,
    BeforeAttributeName,
    AttributeName,
    AfterAttributeName,
    BeforeAttributeValue,
    AttributeValueDoubleQuoted,
    AttributeValueSingleQuoted,
    AttributeValueUnquoted,
    AfterAttributeValueQuoted,
    SelfClosingStartTag,
    BogusComment,
    MarkupDeclarationOpen,
    CommentStart,
    CommentStartDash,
    Comment,
    CommentLessThanSign,
    CommentLessThanSignBang,
    CommentLessThanSignBangDash,
    CommentLessThanSignBangDashDash,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    Doctype,
    BeforeDoctypeName,
    DoctypeName,
    AfterDoctypeName,
    BeforeDoctypePublicIdentifier,
    DoctypePublicIdentifierDoubleQuoted,
    DoctypePublicIdentifierSingleQuoted,
    AfterDoctypePublicIdentifier,
    BetweenDoctypePublicAndSystemIdentifiers,
    BeforeDoctypeSystemIdentifier,
    DoctypeSystemIdentifierDoubleQuoted,
    DoctypeSystemIdentifierSingleQuoted,
    AfterDoctypeSystemIdentifier,
    BogusDoctype,
}

/// The HTML5 tokenizer. The tree builder drives it token by token and may
/// switch its state (RCDATA/RAWTEXT/script data) when raw-text elements open.
pub struct Tokenizer {
    input: Vec<char>,
    pos: usize,
    state: State,
    /// Name of the last emitted start tag ("appropriate end tag" checks).
    last_start_tag: String,
    tag: Option<Tag>,
    tag_is_end: bool,
    comment: String,
    comment_dashes: usize,
    doctype: Option<DoctypeToken>,
    /// Buffered character run, flushed as one `Token::Text`.
    pending: String,
    out: VecDeque<Token>,
    eof_done: bool,
    parse_errors: usize,
}

impl Tokenizer {
    pub fn new(input: &str) -> Self {
        // Input stream preprocessing: \r\n -> \n, lone \r -> \n.
        let mut chars = Vec::with_capacity(input.len());
        let mut prev_cr = false;
        for c in input.chars() {
            if c == '\r' {
                chars.push('\n');
                prev_cr = true;
            } else {
                if !(prev_cr && c == '\n') {
                    chars.push(c);
                }
                prev_cr = false;
            }
        }
        Tokenizer {
            input: chars,
            pos: 0,
            state: State::Data,
            last_start_tag: String::new(),
            tag: None,
            tag_is_end: false,
            comment: String::new(),
            comment_dashes: 0,
            doctype: None,
            pending: String::new(),
            out: VecDeque::new(),
            eof_done: false,
            parse_errors: 0,
        }
    }

    // ----- state switches used by the tree builder --------------------------

    pub fn set_state_rcdata(&mut self) {
        self.state = State::RcData;
    }
    pub fn set_state_rawtext(&mut self) {
        self.state = State::RawText;
    }
    pub fn set_state_script(&mut self) {
        self.state = State::ScriptData;
    }
    pub fn set_state_plaintext(&mut self) {
        self.state = State::Plaintext;
    }

    pub fn parse_errors(&self) -> usize {
        self.parse_errors
    }

    // ----- token pump ---------------------------------------------------------

    /// Return the next token. After EOF the tokenizer keeps returning `Eof`.
    pub fn next_token(&mut self) -> Token {
        loop {
            if let Some(t) = self.out.pop_front() {
                return t;
            }
            if self.eof_done {
                return Token::Eof;
            }
            let before = (self.pos, self.state, self.out.len(), self.eof_done);
            self.step();
            let after = (self.pos, self.state, self.out.len(), self.eof_done);
            if before == after {
                // Defensive: a state made no progress. Should be impossible;
                // break the loop instead of hanging.
                self.parse_errors += 1;
                self.emit_eof();
            }
        }
    }

    fn step(&mut self) {
        match self.state {
            State::Data => self.state_data(),
            State::RcData => self.state_rcdata(),
            State::RawText => self.state_rawtext(),
            State::ScriptData => self.state_script_data(),
            State::Plaintext => self.state_plaintext(),
            State::TagOpen => self.state_tag_open(),
            State::EndTagOpen => self.state_end_tag_open(),
            State::TagName => self.state_tag_name(),
            State::RcDataLessThanSign => self.state_rcdata_less_than_sign(),
            State::RcDataEndTagOpen => self.rawish_end_tag_open(State::RcDataEndTagName, State::RcData),
            State::RcDataEndTagName => self.rawish_end_tag_name(State::RcData),
            State::RawTextLessThanSign => self.state_rawtext_less_than_sign(),
            State::RawTextEndTagOpen => {
                self.rawish_end_tag_open(State::RawTextEndTagName, State::RawText)
            }
            State::RawTextEndTagName => self.rawish_end_tag_name(State::RawText),
            State::ScriptDataLessThanSign => self.state_script_data_less_than_sign(),
            State::ScriptDataEndTagOpen => {
                self.rawish_end_tag_open(State::ScriptDataEndTagName, State::ScriptData)
            }
            State::ScriptDataEndTagName => self.rawish_end_tag_name(State::ScriptData),
            State::ScriptDataEscapeStart => self.state_script_data_escape_start(),
            State::ScriptDataEscapeStartDash => self.state_script_data_escape_start_dash(),
            State::ScriptDataEscaped => self.state_script_data_escaped(),
            State::ScriptDataEscapedDash => self.state_script_data_escaped_dash(),
            State::ScriptDataEscapedDashDash => self.state_script_data_escaped_dash_dash(),
            State::ScriptDataEscapedLessThanSign => self.state_script_data_escaped_less_than_sign(),
            State::ScriptDataEscapedEndTagOpen => {
                self.rawish_end_tag_open(State::ScriptDataEscapedEndTagName, State::ScriptDataEscaped)
            }
            State::ScriptDataEscapedEndTagName => self.rawish_end_tag_name(State::ScriptDataEscaped),
            State::ScriptDataDoubleEscapeStart => self.state_script_data_double_escape_start(),
            State::ScriptDataDoubleEscaped => self.state_script_data_double_escaped(),
            State::ScriptDataDoubleEscapedDash => self.state_script_data_double_escaped_dash(),
            State::ScriptDataDoubleEscapedDashDash => self.state_script_data_double_escaped_dash_dash(),
            State::ScriptDataDoubleEscapedLessThanSign => {
                self.state_script_data_double_escaped_less_than_sign()
            }
            State::ScriptDataDoubleEscapeEnd => self.state_script_data_double_escape_end(),
            State::BeforeAttributeName => self.state_before_attribute_name(),
            State::AttributeName => self.state_attribute_name(),
            State::AfterAttributeName => self.state_after_attribute_name(),
            State::BeforeAttributeValue => self.state_before_attribute_value(),
            State::AttributeValueDoubleQuoted => self.state_attribute_value_quoted('"'),
            State::AttributeValueSingleQuoted => self.state_attribute_value_quoted('\''),
            State::AttributeValueUnquoted => self.state_attribute_value_unquoted(),
            State::AfterAttributeValueQuoted => self.state_after_attribute_value_quoted(),
            State::SelfClosingStartTag => self.state_self_closing_start_tag(),
            State::BogusComment => self.state_bogus_comment(),
            State::MarkupDeclarationOpen => self.state_markup_declaration_open(),
            State::CommentStart => self.state_comment_start(),
            State::CommentStartDash => self.state_comment_start_dash(),
            State::Comment => self.state_comment(),
            State::CommentLessThanSign => self.state_comment_less_than_sign(),
            State::CommentLessThanSignBang => self.state_comment_less_than_sign_bang(),
            State::CommentLessThanSignBangDash => self.state_comment_less_than_sign_bang_dash(),
            State::CommentLessThanSignBangDashDash => {
                self.state_comment_less_than_sign_bang_dash_dash()
            }
            State::CommentEndDash => self.state_comment_end_dash(),
            State::CommentEnd => self.state_comment_end(),
            State::CommentEndBang => self.state_comment_end_bang(),
            State::Doctype => self.state_doctype(),
            State::BeforeDoctypeName => self.state_before_doctype_name(),
            State::DoctypeName => self.state_doctype_name(),
            State::AfterDoctypeName => self.state_after_doctype_name(),
            State::BeforeDoctypePublicIdentifier => self.state_before_doctype_public_identifier(),
            State::DoctypePublicIdentifierDoubleQuoted => {
                self.state_doctype_public_identifier('"')
            }
            State::DoctypePublicIdentifierSingleQuoted => {
                self.state_doctype_public_identifier('\'')
            }
            State::AfterDoctypePublicIdentifier => self.state_after_doctype_public_identifier(),
            State::BetweenDoctypePublicAndSystemIdentifiers => {
                self.state_between_doctype_public_and_system()
            }
            State::BeforeDoctypeSystemIdentifier => self.state_before_doctype_system_identifier(),
            State::DoctypeSystemIdentifierDoubleQuoted => {
                self.state_doctype_system_identifier('"')
            }
            State::DoctypeSystemIdentifierSingleQuoted => {
                self.state_doctype_system_identifier('\'')
            }
            State::AfterDoctypeSystemIdentifier => self.state_after_doctype_system_identifier(),
            State::BogusDoctype => self.state_bogus_doctype(),
        }
    }

    // ----- input helpers --------------------------------------------------------

    fn peek(&self) -> Option<char> {
        self.input.get(self.pos).copied()
    }

    fn peek_at(&self, k: usize) -> Option<char> {
        self.input.get(self.pos + k).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.input.get(self.pos).copied();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn peek_matches_ci(&self, word: &str) -> bool {
        for (k, want) in word.chars().enumerate() {
            match self.peek_at(k) {
                Some(c) if lower_ascii(c) == want => {}
                _ => return false,
            }
        }
        true
    }

    // ----- emission helpers -------------------------------------------------------

    fn emit_char(&mut self, c: char) {
        self.pending.push(c);
    }

    fn emit_text(&mut self, s: &str) {
        self.pending.push_str(s);
    }

    /// Flush the pending character run, then emit `t`.
    fn emit(&mut self, t: Token) {
        if !self.pending.is_empty() {
            let p = std::mem::take(&mut self.pending);
            self.out.push_back(Token::Text(p));
        }
        if let Token::StartTag(tag) = &t {
            self.last_start_tag = tag.name.clone();
        }
        self.out.push_back(t);
    }

    fn emit_eof(&mut self) {
        self.eof_done = true;
        if !self.pending.is_empty() {
            let p = std::mem::take(&mut self.pending);
            self.out.push_back(Token::Text(p));
        }
        self.out.push_back(Token::Eof);
    }

    // ----- tag plumbing --------------------------------------------------------------

    fn start_tag(&mut self, first: char) {
        self.tag = Some(Tag {
            name: lower_ascii(first).to_string(),
            self_closing: false,
            attrs: Vec::new(),
        });
        self.tag_is_end = false;
    }

    fn end_tag(&mut self, first: char) {
        self.tag = Some(Tag {
            name: lower_ascii(first).to_string(),
            self_closing: false,
            attrs: Vec::new(),
        });
        self.tag_is_end = true;
    }

    fn tag_name_push(&mut self, c: char) {
        if let Some(t) = self.tag.as_mut() {
            t.name.push(c);
        }
    }

    fn push_attr(&mut self, name: String, value: String) {
        if let Some(t) = self.tag.as_mut() {
            t.attrs.push(Attribute { name, value });
        }
    }

    fn tag_attr_name_push(&mut self, c: char) {
        if let Some(t) = self.tag.as_mut() {
            if let Some(a) = t.attrs.last_mut() {
                a.name.push(c);
            }
        }
    }

    fn tag_attr_value_push(&mut self, s: &str) {
        if let Some(t) = self.tag.as_mut() {
            if let Some(a) = t.attrs.last_mut() {
                a.value.push_str(s);
            }
        }
    }

    fn is_appropriate_end_tag(&self) -> bool {
        match &self.tag {
            Some(t) => t.name == self.last_start_tag,
            None => false,
        }
    }

    fn emit_current_tag(&mut self) {
        let mut tag = self.tag.take().expect("emit_current_tag without a tag");
        let was_end = self.tag_is_end;
        self.tag_is_end = false;
        self.state = State::Data; // every tag emission transitions to data state
        // Duplicate attributes: first occurrence wins, later ones are
        // "duplicate-attribute" parse errors (spec 13.2.5.32).
        let before = tag.attrs.len();
        let mut seen = std::collections::HashSet::with_capacity(before);
        tag.attrs.retain(|a| seen.insert(a.name.clone()));
        if tag.attrs.len() != before {
            self.parse_errors += before - tag.attrs.len();
        }
        if was_end {
            if !tag.attrs.is_empty() || tag.self_closing {
                self.parse_errors += 1; // end-tag-with-attributes / self-closing flag
            }
            self.emit(Token::EndTag(Tag {
                name: tag.name,
                self_closing: false,
                attrs: Vec::new(),
            }));
        } else {
            self.emit(Token::StartTag(tag));
        }
    }

    /// The tokenizer matched a non-appropriate `</name>` inside a raw-text
    /// element: re-emit the consumed characters as ordinary text.
    fn abandon_end_tag_as_text(&mut self, terminator: Option<char>) {
        let name = match self.tag.take() {
            Some(t) => t.name,
            None => String::new(),
        };
        self.tag_is_end = false;
        self.emit_text("</");
        self.emit_text(&name);
        if let Some(c) = terminator {
            self.emit_char(c);
        }
    }

    fn flush_comment_dashes(&mut self) {
        for _ in 0..self.comment_dashes {
            self.comment.push('-');
        }
        self.comment_dashes = 0;
    }

    fn emit_current_comment(&mut self) {
        let c = std::mem::take(&mut self.comment);
        self.comment_dashes = 0;
        self.emit(Token::Comment(c));
    }

    fn emit_current_doctype(&mut self, force_quirks: bool) {
        let mut dt = self.doctype.take().unwrap_or_default();
        if force_quirks {
            dt.force_quirks = true;
        }
        self.emit(Token::Doctype(dt));
    }

    fn pending_ends_with_script(&self) -> bool {
        let tail: String = self.pending.chars().rev().take(6).collect();
        if tail.chars().count() != 6 {
            return false;
        }
        tail.chars().rev().collect::<String>().eq_ignore_ascii_case("script")
    }

    // ----- character references ---------------------------------------------------

    /// Consume a character reference. Preconditions: the `&` has already been
    /// consumed. Returns the replacement string (possibly just `&`).
    fn char_reference(&mut self, in_attr: bool) -> String {
        match self.peek() {
            Some('#') => self.numeric_reference(),
            Some(c) if c.is_ascii_alphanumeric() => self.named_reference(in_attr),
            _ => String::from("&"),
        }
    }

    fn numeric_reference(&mut self) -> String {
        self.bump(); // '#'
        let hex = matches!(self.peek(), Some('x') | Some('X'));
        if hex {
            self.bump();
        }
        let mut digits = String::new();
        while let Some(c) = self.peek() {
            let ok = if hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() };
            if !ok || digits.len() >= 8 {
                break;
            }
            digits.push(c);
            self.bump();
        }
        if digits.is_empty() {
            // Spec: flush the consumed `&#`/`&#x`; the semicolon (if any) is
            // re-processed as ordinary data.
            self.parse_errors += 1; // absence-of-digits-in-numeric-character-reference
            return if hex { String::from("&#x") } else { String::from("&#") };
        }
        let had_semi = self.peek() == Some(';');
        if had_semi {
            self.bump();
        }
        if !had_semi {
            self.parse_errors += 1; // missing-semicolon-after-character-reference
        }
        let val = u32::from_str_radix(&digits, if hex { 16 } else { 10 }).unwrap_or(u32::MAX);
        let cp = numeric_ref_codepoint(val);
        char::from_u32(cp).unwrap_or('\u{FFFD}').to_string()
    }

    fn named_reference(&mut self, in_attr: bool) -> String {
        // Longest match over the candidate = alnum run, plus one trailing ';'.
        let mut run = 0usize;
        while run < entities::MAX_ENTITY_NAME_LEN {
            match self.peek_at(run) {
                Some(c) if c.is_ascii_alphanumeric() => run += 1,
                _ => break,
            }
        }
        let mut total = run;
        if self.peek_at(total) == Some(';') {
            total += 1;
        }
        let mut match_len = 0usize;
        let mut match_val: Option<&'static str> = None;
        for len in (1..=total).rev() {
            let s: String = self.input[self.pos..self.pos + len].iter().collect();
            if let Some(v) = entities::lookup(&s) {
                match_len = len;
                match_val = Some(v);
                break;
            }
        }
        let (match_len, replacement) = match match_val {
            Some(v) => (match_len, v),
            None => {
                self.parse_errors += 1; // invalid-named-character-reference
                return String::from("&");
            }
        };
        let ends_semi = self.input[self.pos + match_len - 1] == ';';
        // Attribute legacy rule: a semicolon-less reference followed by '='
        // or an alphanumeric is not treated as a reference (spec 13.2.5.74).
        if in_attr && !ends_semi {
            if let Some(next) = self.peek_at(match_len) {
                if next == '=' || next.is_ascii_alphanumeric() {
                    self.parse_errors += 1;
                    return String::from("&");
                }
            }
        }
        if !ends_semi {
            self.parse_errors += 1; // missing-semicolon-after-character-reference
        }
        for _ in 0..match_len {
            self.bump();
        }
        replacement.to_string()
    }

    // ----- states ----------------------------------------------------------------

    fn state_data(&mut self) {
        match self.bump() {
            None => self.emit_eof(),
            Some('&') => {
                let s = self.char_reference(false);
                self.emit_text(&s);
            }
            Some('<') => self.state = State::TagOpen,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\0'); // tree builder drops nulls in body text
            }
            Some(c) => self.emit_char(c),
        }
    }

    fn state_rcdata(&mut self) {
        match self.bump() {
            None => self.emit_eof(),
            Some('&') => {
                let s = self.char_reference(false);
                self.emit_text(&s);
            }
            Some('<') => self.state = State::RcDataLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => self.emit_char(c),
        }
    }

    fn state_rawtext(&mut self) {
        match self.bump() {
            None => self.emit_eof(),
            Some('<') => self.state = State::RawTextLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => self.emit_char(c),
        }
    }

    fn state_script_data(&mut self) {
        match self.bump() {
            None => {
                self.parse_errors += 1; // eof-in-script-html-comment-like-text
                self.emit_eof();
            }
            Some('<') => self.state = State::ScriptDataLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => self.emit_char(c),
        }
    }

    fn state_plaintext(&mut self) {
        match self.bump() {
            None => self.emit_eof(),
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => self.emit_char(c),
        }
    }

    fn state_tag_open(&mut self) {
        match self.peek() {
            Some('!') => {
                self.bump();
                self.state = State::MarkupDeclarationOpen;
            }
            Some('/') => {
                self.bump();
                self.state = State::EndTagOpen;
            }
            Some(c) if c.is_ascii_alphabetic() => {
                let c = self.bump().unwrap();
                self.start_tag(c);
                self.state = State::TagName;
            }
            Some('?') => {
                self.bump();
                self.parse_errors += 1; // unexpected-question-mark-instead-of-tag-name
                self.comment.clear();
                self.comment_dashes = 0;
                self.comment.push('?');
                self.state = State::BogusComment;
            }
            None => {
                self.parse_errors += 1; // eof-before-tag-name
                self.emit_char('<');
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1; // invalid-first-character-of-tag-name
                self.emit_char('<'); // reconsumed as data
                self.state = State::Data;
            }
        }
    }

    fn state_end_tag_open(&mut self) {
        match self.peek() {
            Some(c) if c.is_ascii_alphabetic() => {
                let c = self.bump().unwrap();
                self.end_tag(c);
                self.state = State::TagName;
            }
            Some('>') => {
                self.bump();
                self.parse_errors += 1; // missing-end-tag-name
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1; // eof-before-tag-name
                self.emit_text("</");
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1; // invalid-first-character-of-tag-name
                self.comment.clear();
                self.comment_dashes = 0;
                self.state = State::BogusComment; // reconsumed as bogus-comment data
            }
        }
    }

    fn state_tag_name(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
                self.state = State::BeforeAttributeName;
            }
            Some('/') => {
                self.bump();
                self.state = State::SelfClosingStartTag;
            }
            Some('>') => {
                self.bump();
                self.emit_current_tag();
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                self.tag_name_push('\u{FFFD}');
            }
            None => {
                self.parse_errors += 1; // eof-in-tag
                self.emit_current_tag();
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                self.tag_name_push(lower_ascii(c));
            }
        }
    }

    fn state_rcdata_less_than_sign(&mut self) {
        match self.peek() {
            Some('/') => {
                self.bump();
                self.state = State::RcDataEndTagOpen;
            }
            None => {
                self.emit_char('<');
                self.emit_eof();
            }
            Some(_) => {
                self.emit_char('<'); // reconsumed as RCDATA
                self.state = State::RcData;
            }
        }
    }

    fn state_rawtext_less_than_sign(&mut self) {
        match self.peek() {
            Some('/') => {
                self.bump();
                self.state = State::RawTextEndTagOpen;
            }
            None => {
                self.emit_char('<');
                self.emit_eof();
            }
            Some(_) => {
                self.emit_char('<');
                self.state = State::RawText;
            }
        }
    }

    fn state_script_data_less_than_sign(&mut self) {
        match self.peek() {
            Some('/') => {
                self.bump();
                self.state = State::ScriptDataEndTagOpen;
            }
            Some('!') => {
                self.bump();
                self.emit_text("<!");
                self.state = State::ScriptDataEscapeStart;
            }
            None => {
                self.emit_char('<');
                self.emit_eof();
            }
            Some(_) => {
                self.emit_char('<');
                self.state = State::ScriptData;
            }
        }
    }

    /// Shared "end tag open" state for RCDATA/RAWTEXT/script-data contexts.
    /// `name_state` is where a valid name char continues; `fallback` is the
    /// raw-text-ish state re-entered when the `</...` turns out to be text.
    fn rawish_end_tag_open(&mut self, name_state: State, fallback: State) {
        match self.peek() {
            Some(c) if c.is_ascii_alphabetic() => {
                let c = self.bump().unwrap();
                self.end_tag(c);
                self.state = name_state;
            }
            None => {
                self.emit_text("</");
                self.emit_eof();
            }
            Some(_) => {
                self.emit_text("</");
                self.state = fallback;
            }
        }
    }

    /// Shared "end tag name" state; `fallback` is the raw-text-ish state we
    /// return to when the end tag is not the appropriate end tag.
    fn rawish_end_tag_name(&mut self, fallback: State) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                let c = self.bump().unwrap();
                if self.is_appropriate_end_tag() {
                    self.state = State::BeforeAttributeName;
                } else {
                    self.abandon_end_tag_as_text(Some(c));
                    self.state = fallback;
                }
            }
            Some('/') => {
                self.bump();
                if self.is_appropriate_end_tag() {
                    self.state = State::SelfClosingStartTag;
                } else {
                    self.abandon_end_tag_as_text(Some('/'));
                    self.state = fallback;
                }
            }
            Some('>') => {
                self.bump();
                if self.is_appropriate_end_tag() {
                    self.emit_current_tag();
                } else {
                    self.abandon_end_tag_as_text(Some('>'));
                    self.state = fallback;
                }
            }
            None => {
                self.abandon_end_tag_as_text(None);
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                self.tag_name_push(lower_ascii(c));
            }
        }
    }

    fn state_script_data_escape_start(&mut self) {
        match self.peek() {
            Some('-') => {
                self.bump();
                self.emit_char('-');
                self.state = State::ScriptDataEscapeStartDash;
            }
            _ => self.state = State::ScriptData,
        }
    }

    fn state_script_data_escape_start_dash(&mut self) {
        match self.peek() {
            Some('-') => {
                self.bump();
                self.emit_char('-');
                self.state = State::ScriptDataEscaped;
            }
            _ => self.state = State::ScriptData,
        }
    }

    fn state_script_data_escaped(&mut self) {
        match self.bump() {
            None => {
                self.parse_errors += 1;
                self.emit_eof();
            }
            Some('-') => {
                self.emit_char('-');
                self.state = State::ScriptDataEscapedDash;
            }
            Some('<') => self.state = State::ScriptDataEscapedLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => self.emit_char(c),
        }
    }

    fn state_script_data_escaped_dash(&mut self) {
        match self.bump() {
            None => {
                self.parse_errors += 1;
                self.emit_eof();
            }
            Some('-') => {
                self.emit_char('-');
                self.state = State::ScriptDataEscapedDashDash;
            }
            Some('<') => self.state = State::ScriptDataEscapedLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => {
                self.emit_char(c);
                self.state = State::ScriptDataEscaped;
            }
        }
    }

    fn state_script_data_escaped_dash_dash(&mut self) {
        match self.bump() {
            None => {
                self.parse_errors += 1;
                self.emit_eof();
            }
            Some('-') => self.emit_char('-'),
            Some('<') => self.state = State::ScriptDataEscapedLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => {
                self.emit_char(c);
                self.state = State::ScriptDataEscaped;
            }
        }
    }

    fn state_script_data_escaped_less_than_sign(&mut self) {
        match self.peek() {
            Some('/') => {
                self.bump();
                self.state = State::ScriptDataEscapedEndTagOpen;
            }
            Some(c) if c.is_ascii_alphabetic() => {
                self.emit_char('<');
                // spec: create a start tag token, then reconsume the letter
                // in the double-escape-start state (the token is discarded).
                self.tag = None;
                self.tag_is_end = false;
                self.state = State::ScriptDataDoubleEscapeStart;
            }
            None => {
                self.emit_char('<');
                self.emit_eof();
            }
            Some(_) => {
                self.emit_char('<');
                self.state = State::ScriptDataEscaped;
            }
        }
    }

    fn state_script_data_double_escape_start(&mut self) {
        match self.peek() {
            Some(c) if c.is_ascii_alphabetic() => {
                let c = self.bump().unwrap();
                self.emit_char(c); // stays in this state (spec 13.2.5.35)
            }
            Some(c) if is_ws_char(c) || c == '/' || c == '>' => {
                let c = self.bump().unwrap();
                // The spec checks the buffer BEFORE the decision char is
                // appended, so "script" must not yet include the '>'.
                let ends = self.pending_ends_with_script();
                self.emit_char(c);
                self.state = if ends {
                    State::ScriptDataDoubleEscaped
                } else {
                    State::ScriptDataEscaped
                };
            }
            None => self.emit_eof(),
            Some(c) => {
                self.bump();
                self.emit_char(c);
                self.state = State::ScriptDataEscaped;
            }
        }
    }

    fn state_script_data_double_escaped(&mut self) {
        match self.bump() {
            None => {
                self.parse_errors += 1;
                self.emit_eof();
            }
            Some('-') => {
                self.emit_char('-');
                self.state = State::ScriptDataDoubleEscapedDash;
            }
            Some('<') => self.state = State::ScriptDataDoubleEscapedLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => self.emit_char(c),
        }
    }

    fn state_script_data_double_escaped_dash(&mut self) {
        match self.bump() {
            None => {
                self.parse_errors += 1;
                self.emit_eof();
            }
            Some('-') => {
                self.emit_char('-');
                self.state = State::ScriptDataDoubleEscapedDashDash;
            }
            Some('<') => self.state = State::ScriptDataDoubleEscapedLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => {
                self.emit_char(c);
                self.state = State::ScriptDataDoubleEscaped;
            }
        }
    }

    fn state_script_data_double_escaped_dash_dash(&mut self) {
        match self.bump() {
            None => {
                self.parse_errors += 1;
                self.emit_eof();
            }
            Some('-') => self.emit_char('-'),
            Some('<') => self.state = State::ScriptDataDoubleEscapedLessThanSign,
            Some('\0') => {
                self.parse_errors += 1;
                self.emit_char('\u{FFFD}');
            }
            Some(c) => {
                self.emit_char(c);
                self.state = State::ScriptDataDoubleEscaped;
            }
        }
    }

    fn state_script_data_double_escaped_less_than_sign(&mut self) {
        match self.peek() {
            Some('/') => {
                self.bump();
                self.emit_text("</"); // becomes script text again
                self.state = State::ScriptDataDoubleEscapeEnd;
            }
            None => {
                self.emit_char('<');
                self.emit_eof();
            }
            Some(_) => {
                self.emit_char('<');
                self.state = State::ScriptDataDoubleEscaped;
            }
        }
    }

    fn state_script_data_double_escape_end(&mut self) {
        match self.peek() {
            Some(c) if c.is_ascii_alphabetic() => {
                let c = self.bump().unwrap();
                self.emit_char(c);
            }
            Some(c) if is_ws_char(c) || c == '/' || c == '>' => {
                let c = self.bump().unwrap();
                let ends = self.pending_ends_with_script();
                self.emit_char(c);
                self.state = if ends {
                    State::ScriptDataEscaped
                } else {
                    State::ScriptDataDoubleEscaped
                };
            }
            None => {
                self.parse_errors += 1;
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                self.emit_char(c);
                self.state = State::ScriptDataDoubleEscaped;
            }
        }
    }

    fn state_before_attribute_name(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('/') | Some('>') | None => self.state = State::AfterAttributeName,
            Some('=') => {
                self.bump();
                self.parse_errors += 1; // unexpected-equals-sign-before-attribute-name
                self.push_attr(String::from("="), String::new());
                self.state = State::AttributeValueUnquoted;
            }
            Some(_) => {
                self.push_attr(String::new(), String::new());
                self.state = State::AttributeName; // reconsume
            }
        }
    }

    fn state_attribute_name(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) || c == '/' || c == '>' => {
                self.state = State::AfterAttributeName; // reconsume
            }
            None => {
                self.emit_current_tag();
                self.emit_eof();
            }
            Some('=') => {
                self.bump();
                self.state = State::BeforeAttributeValue;
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                self.tag_attr_name_push('\u{FFFD}');
            }
            Some(c) => {
                self.bump();
                self.tag_attr_name_push(lower_ascii(c));
            }
        }
    }

    fn state_after_attribute_name(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('/') => {
                self.bump();
                self.state = State::SelfClosingStartTag;
            }
            Some('=') => {
                self.bump();
                self.state = State::BeforeAttributeValue;
            }
            Some('>') => {
                self.bump();
                self.emit_current_tag();
            }
            None => {
                self.emit_current_tag();
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                self.parse_errors += 1; // unexpected-character-in-attribute-name
                self.push_attr(lower_ascii(c).to_string(), String::new());
                self.state = State::AttributeName;
            }
        }
    }

    fn state_before_attribute_value(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('"') => {
                self.bump();
                self.state = State::AttributeValueDoubleQuoted;
            }
            Some('\'') => {
                self.bump();
                self.state = State::AttributeValueSingleQuoted;
            }
            Some('>') => {
                self.parse_errors += 1; // missing-attribute-value
                self.emit_current_tag();
                self.state = State::Data; // '>' reconsumed as data
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_tag();
                self.emit_eof();
            }
            Some(_) => {
                // spec: reconsume in attribute value (unquoted) state
                self.state = State::AttributeValueUnquoted;
            }
        }
    }

    fn state_attribute_value_quoted(&mut self, quote: char) {
        match self.peek() {
            Some(c) if c == quote => {
                self.bump();
                self.state = State::AfterAttributeValueQuoted;
            }
            Some('&') => {
                self.bump();
                let s = self.char_reference(true);
                self.tag_attr_value_push(&s);
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                self.tag_attr_value_push("\u{FFFD}");
            }
            None => {
                self.parse_errors += 1; // eof-in-tag
                self.emit_current_tag();
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                let s = c.to_string();
                self.tag_attr_value_push(&s);
            }
        }
    }

    fn state_attribute_value_unquoted(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
                self.state = State::BeforeAttributeName;
            }
            Some('&') => {
                self.bump();
                let s = self.char_reference(true);
                self.tag_attr_value_push(&s);
            }
            Some('>') => {
                self.emit_current_tag();
                self.state = State::Data; // '>' reconsumed as data
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                self.tag_attr_value_push("\u{FFFD}");
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_tag();
                self.emit_eof();
            }
            Some(_) => {
                let c = self.bump().unwrap();
                let s = c.to_string();
                self.tag_attr_value_push(&s);
            }
        }
    }

    fn state_after_attribute_value_quoted(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
                self.state = State::BeforeAttributeName;
            }
            Some('/') => {
                self.bump();
                self.state = State::SelfClosingStartTag;
            }
            Some('>') => {
                self.bump();
                self.emit_current_tag();
            }
            None => {
                self.emit_current_tag();
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1; // missing-whitespace-between-attributes
                self.state = State::BeforeAttributeName; // reconsume
            }
        }
    }

    fn state_self_closing_start_tag(&mut self) {
        match self.peek() {
            Some('>') => {
                self.bump();
                if let Some(t) = self.tag.as_mut() {
                    t.self_closing = true;
                }
                self.emit_current_tag();
            }
            None => {
                self.parse_errors += 1; // eof-in-tag
                self.emit_current_tag();
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1; // unexpected-solidus-in-tag
                self.state = State::BeforeAttributeName; // reconsume
            }
        }
    }

    fn state_bogus_comment(&mut self) {
        match self.bump() {
            None => {
                self.emit_current_comment();
                self.emit_eof();
            }
            Some('>') => {
                self.emit_current_comment();
                self.state = State::Data;
            }
            Some('\0') => {
                self.comment.push('\u{FFFD}');
            }
            Some(c) => self.comment.push(c),
        }
    }

    fn state_markup_declaration_open(&mut self) {
        if self.peek_at(0) == Some('-') && self.peek_at(1) == Some('-') {
            self.bump();
            self.bump();
            self.comment.clear();
            self.comment_dashes = 0;
            self.state = State::CommentStart;
        } else if self.peek_matches_ci("doctype") {
            for _ in 0..7 {
                self.bump();
            }
            self.doctype = Some(DoctypeToken::default());
            self.state = State::Doctype;
        } else if self.peek_at(0) == Some('[')
            && self.peek_at(1) == Some('C')
            && self.peek_at(2) == Some('D')
            && self.peek_at(3) == Some('A')
            && self.peek_at(4) == Some('T')
            && self.peek_at(5) == Some('A')
            && self.peek_at(6) == Some('[')
        {
            // In HTML content a CDATA section is a bogus comment containing
            // the literal "[CDATA[" (spec 13.2.5.72). Foreign-content CDATA
            // support arrives with SVG/MathML content rules.
            self.parse_errors += 1;
            self.comment.clear();
            self.comment_dashes = 0;
            self.state = State::BogusComment; // reconsume from '['
        } else {
            self.parse_errors += 1; // incorrectly-opened-comment
            self.comment.clear();
            self.comment_dashes = 0;
            self.state = State::BogusComment;
        }
    }

    fn state_comment_start(&mut self) {
        match self.peek() {
            Some('-') => {
                self.bump();
                self.state = State::CommentStartDash;
            }
            Some('>') => {
                self.bump();
                self.parse_errors += 1; // abrupt-closing-of-empty-comment
                self.emit_current_comment();
                self.state = State::Data;
            }
            None => {
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(_) => self.state = State::Comment, // reconsume
        }
    }

    fn state_comment_start_dash(&mut self) {
        match self.peek() {
            Some('-') => {
                // The dash consumed here is an opener dash, not comment data.
                self.bump();
                self.state = State::CommentEnd;
            }
            Some('>') => {
                self.bump();
                self.parse_errors += 1;
                self.emit_current_comment();
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(_) => self.state = State::Comment, // reconsume ('-' pending)
        }
    }

    fn state_comment(&mut self) {
        match self.peek() {
            Some('-') => {
                self.bump();
                self.comment_dashes += 1;
                self.state = State::CommentEndDash;
            }
            Some('<') => {
                self.bump();
                self.comment.push('<');
                self.state = State::CommentLessThanSign;
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                self.comment.push('\u{FFFD}');
            }
            None => {
                self.parse_errors += 1; // eof-in-comment
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                self.comment.push(c);
            }
        }
    }

    fn state_comment_less_than_sign(&mut self) {
        match self.peek() {
            Some('<') => {
                self.bump();
                self.comment.push('<');
                self.state = State::CommentLessThanSignBang;
            }
            None => {
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(_) => self.state = State::Comment, // reconsume ('<' already pushed)
        }
    }

    fn state_comment_less_than_sign_bang(&mut self) {
        match self.peek() {
            Some('-') => {
                self.bump();
                self.state = State::CommentLessThanSignBangDash;
            }
            None => {
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(_) => self.state = State::Comment, // reconsume
        }
    }

    fn state_comment_less_than_sign_bang_dash(&mut self) {
        match self.peek() {
            Some('-') => {
                self.bump();
                self.state = State::CommentLessThanSignBangDashDash;
            }
            None => {
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(_) => self.state = State::Comment, // reconsume
        }
    }

    fn state_comment_less_than_sign_bang_dash_dash(&mut self) {
        match self.peek() {
            Some('>') => {
                self.bump();
                self.state = State::CommentEnd; // reconsume: '>' closes the comment
            }
            None => {
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                self.parse_errors += 1; // nested-comment
                self.comment.push_str("--!");
                self.comment.push(c);
                self.state = State::Comment;
            }
        }
    }

    fn state_comment_end_dash(&mut self) {
        match self.peek() {
            Some('-') => {
                self.bump();
                self.comment_dashes += 1;
                self.state = State::CommentEnd;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(_) => {
                let c = self.bump().unwrap();
                self.flush_comment_dashes();
                self.comment.push(c);
                self.state = State::Comment;
            }
        }
    }

    fn state_comment_end(&mut self) {
        match self.peek() {
            Some('>') => {
                self.bump();
                self.emit_current_comment(); // trailing dashes are not data
                self.state = State::Data;
            }
            Some('-') => {
                self.bump();
                self.comment_dashes += 1;
            }
            Some('!') => {
                self.bump();
                self.flush_comment_dashes();
                self.comment.push('!');
                self.state = State::CommentEndBang;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(_) => {
                let c = self.bump().unwrap();
                self.flush_comment_dashes();
                self.comment.push(c);
                self.state = State::Comment;
            }
        }
    }

    fn state_comment_end_bang(&mut self) {
        match self.peek() {
            Some('-') => {
                self.bump();
                self.comment.push('-');
                self.comment_dashes = 1;
                self.state = State::CommentEndDash;
            }
            Some('>') => {
                self.bump();
                self.parse_errors += 1; // incorrectly-closed-comment
                self.emit_current_comment();
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_comment();
                self.emit_eof();
            }
            Some(_) => {
                let c = self.bump().unwrap();
                self.comment.push(c);
                self.state = State::Comment;
            }
        }
    }

    fn state_doctype(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
                self.state = State::BeforeDoctypeName;
            }
            Some('>') => {
                self.bump();
                self.parse_errors += 1; // missing-doctype-name
                self.emit_current_doctype(true);
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1;
                self.state = State::BeforeDoctypeName; // reconsume
            }
        }
    }

    fn state_before_doctype_name(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('>') => {
                self.bump();
                self.parse_errors += 1; // missing-doctype-name
                self.emit_current_doctype(true);
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1; // eof-in-doctype
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                if let Some(dt) = self.doctype.as_mut() {
                    dt.name.get_or_insert_with(String::new).push('\u{FFFD}');
                }
                self.state = State::DoctypeName;
            }
            Some(c) => {
                self.bump();
                if let Some(dt) = self.doctype.as_mut() {
                    dt.name = Some(lower_ascii(c).to_string());
                }
                self.state = State::DoctypeName;
            }
        }
    }

    fn state_doctype_name(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
                self.state = State::AfterDoctypeName;
            }
            Some('>') => {
                self.bump();
                self.emit_current_doctype(false);
                self.state = State::Data;
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                if let Some(dt) = self.doctype.as_mut() {
                    dt.name.get_or_insert_with(String::new).push('\u{FFFD}');
                }
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                if let Some(dt) = self.doctype.as_mut() {
                    dt.name.get_or_insert_with(String::new).push(lower_ascii(c));
                }
            }
        }
    }

    fn state_after_doctype_name(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('>') => {
                self.bump();
                self.emit_current_doctype(false);
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(_) if self.peek_matches_ci("public") => {
                for _ in 0..6 {
                    self.bump();
                }
                self.state = State::BeforeDoctypePublicIdentifier;
            }
            Some(_) if self.peek_matches_ci("system") => {
                for _ in 0..6 {
                    self.bump();
                }
                self.state = State::BeforeDoctypeSystemIdentifier;
            }
            Some(_) => {
                self.parse_errors += 1; // invalid-character-sequence-after-doctype-name
                self.state = State::BogusDoctype; // reconsume
            }
        }
    }

    fn state_before_doctype_public_identifier(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('"') => {
                self.bump();
                if let Some(dt) = self.doctype.as_mut() {
                    dt.public_id = Some(String::new());
                }
                self.state = State::DoctypePublicIdentifierDoubleQuoted;
            }
            Some('\'') => {
                self.bump();
                if let Some(dt) = self.doctype.as_mut() {
                    dt.public_id = Some(String::new());
                }
                self.state = State::DoctypePublicIdentifierSingleQuoted;
            }
            Some('>') => {
                self.bump();
                self.parse_errors += 1; // missing-doctype-public-identifier
                self.emit_current_doctype(true);
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1; // missing-quote-before-doctype-public-identifier
                if let Some(dt) = self.doctype.as_mut() {
                    dt.public_id = Some(String::new());
                }
                self.state = State::DoctypePublicIdentifierDoubleQuoted; // reconsume
            }
        }
    }

    fn state_doctype_public_identifier(&mut self, quote: char) {
        match self.peek() {
            Some(c) if c == quote => {
                self.bump();
                self.state = State::AfterDoctypePublicIdentifier;
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                if let Some(dt) = self.doctype.as_mut() {
                    dt.public_id.get_or_insert_with(String::new).push('\u{FFFD}');
                }
            }
            Some('>') => {
                self.parse_errors += 1; // abrupt-doctype-public-identifier
                self.emit_current_doctype(true);
                self.state = State::Data; // '>' reconsumed as data
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                if let Some(dt) = self.doctype.as_mut() {
                    dt.public_id.get_or_insert_with(String::new).push(c);
                }
            }
        }
    }

    fn state_after_doctype_public_identifier(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
                self.state = State::BetweenDoctypePublicAndSystemIdentifiers;
            }
            Some('>') => {
                self.bump();
                self.emit_current_doctype(false);
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some('"') | Some('\'') => {
                self.parse_errors += 1; // missing-whitespace-between-doctype-public-and-system-identifiers
                self.state = State::BeforeDoctypeSystemIdentifier; // reconsume
            }
            Some(_) => {
                self.parse_errors += 1; // bogus-doctype
                self.state = State::BogusDoctype; // reconsume
            }
        }
    }

    fn state_between_doctype_public_and_system(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('>') => {
                self.bump();
                self.emit_current_doctype(false);
                self.state = State::Data;
            }
            Some('"') | Some('\'') => {
                self.parse_errors += 1;
                self.state = State::BeforeDoctypeSystemIdentifier; // reconsume
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1;
                self.state = State::BogusDoctype; // reconsume
            }
        }
    }

    fn state_before_doctype_system_identifier(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('"') => {
                self.bump();
                if let Some(dt) = self.doctype.as_mut() {
                    dt.system_id = Some(String::new());
                }
                self.state = State::DoctypeSystemIdentifierDoubleQuoted;
            }
            Some('\'') => {
                self.bump();
                if let Some(dt) = self.doctype.as_mut() {
                    dt.system_id = Some(String::new());
                }
                self.state = State::DoctypeSystemIdentifierSingleQuoted;
            }
            Some('>') => {
                self.bump();
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1;
                if let Some(dt) = self.doctype.as_mut() {
                    dt.system_id = Some(String::new());
                }
                self.state = State::DoctypeSystemIdentifierDoubleQuoted; // reconsume
            }
        }
    }

    fn state_doctype_system_identifier(&mut self, quote: char) {
        match self.peek() {
            Some(c) if c == quote => {
                self.bump();
                self.state = State::AfterDoctypeSystemIdentifier;
            }
            Some('\0') => {
                self.bump();
                self.parse_errors += 1;
                if let Some(dt) = self.doctype.as_mut() {
                    dt.system_id.get_or_insert_with(String::new).push('\u{FFFD}');
                }
            }
            Some('>') => {
                self.parse_errors += 1; // abrupt-doctype-system-identifier
                self.emit_current_doctype(true);
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(c) => {
                self.bump();
                if let Some(dt) = self.doctype.as_mut() {
                    dt.system_id.get_or_insert_with(String::new).push(c);
                }
            }
        }
    }

    fn state_after_doctype_system_identifier(&mut self) {
        match self.peek() {
            Some(c) if is_ws_char(c) => {
                self.bump();
            }
            Some('>') => {
                self.bump();
                self.emit_current_doctype(false);
                self.state = State::Data;
            }
            None => {
                self.parse_errors += 1;
                self.emit_current_doctype(true);
                self.emit_eof();
            }
            Some(_) => {
                self.parse_errors += 1;
                self.state = State::BogusDoctype; // reconsume
            }
        }
    }

    fn state_bogus_doctype(&mut self) {
        match self.bump() {
            None => {
                self.emit_current_doctype(false);
                self.emit_eof();
            }
            Some('>') => {
                self.emit_current_doctype(false);
                self.state = State::Data;
            }
            Some(_) => {} // discarded
        }
    }
}
