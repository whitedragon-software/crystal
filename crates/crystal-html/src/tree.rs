//! HTML5 tree construction — an original implementation of the WHATWG tree
//! builder (spec section 13.2.6).
//!
//! Implemented insertion modes: initial, before html, before head, in head,
//! in head noscript (scripting disabled), after head, in body, text, in table,
//! in table text, in caption, in column group, in table body, in row, in cell,
//! in select, in select in table, after body, in frameset, after frameset,
//! after after body / head / frameset.
//!
//! Spec machinery included: implied end tags, void elements, the stack of open
//! elements with the four scope variants, active formatting elements with
//! markers, reconstruction and the full adoption agency algorithm, foster
//! parenting, quirks-mode flag from the DOCTYPE, and "reset the insertion
//! mode appropriately".
#![forbid(unsafe_code)]

use crate::tokenizer::{DoctypeToken, Tag, Token, Tokenizer};
use crystal_dom::{Dom, Namespace, NodeId};

/// Parse `input` as a full HTML document and return the DOM tree.
pub fn parse_document(input: &str) -> Dom {
    parse_document_with_stats(input).0
}

/// Statistics about a parse run (exposed for the CLI and tests).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParseStats {
    /// Number of parse errors the spec's error-recovery rules absorbed.
    pub parse_errors: usize,
}

/// Parse a document, also returning recovery statistics.
pub fn parse_document_with_stats(input: &str) -> (Dom, ParseStats) {
    let mut tb = TreeBuilder::new(input);
    tb.run();
    let stats = ParseStats {
        parse_errors: tb.parse_errors,
    };
    (tb.dom, stats)
}

// ---------------------------------------------------------------------------
// static element lists from the spec
// ---------------------------------------------------------------------------

const SPECIAL_ELEMENTS: &[&str] = &[
    "address", "applet", "area", "article", "aside", "base", "basefont", "bgsound",
    "blockquote", "body", "br", "button", "caption", "center", "col", "colgroup", "dd",
    "details", "dir", "div", "dl", "dt", "embed", "fieldset", "figcaption", "figure",
    "footer", "form", "frame", "frameset", "h1", "h2", "h3", "h4", "h5", "h6", "head",
    "header", "hgroup", "hr", "html", "iframe", "img", "input", "keygen", "li", "link",
    "listing", "main", "marquee", "menu", "meta", "nav", "noembed", "noframes",
    "noscript", "object", "ol", "p", "param", "plaintext", "pre", "script", "search",
    "section", "select", "source", "style", "summary", "table", "tbody", "td",
    "template", "textarea", "tfoot", "th", "thead", "title", "tr", "track", "ul",
    "wbr", "xmp",
    // foreign-content special elements (relevant once foreign content lands)
    "mi", "mo", "mn", "ms", "mtext", "annotation-xml", "foreignObject", "desc",
];

const IMPLIED_END_TAGS: &[&str] = &["dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc"];

const FORMATTING_ELEMENTS: &[&str] = &[
    "a", "b", "big", "code", "del", "em", "font", "i", "ins", "kbd", "mark", "nobr",
    "q", "s", "samp", "small", "strike", "strong", "sub", "sup", "tt", "u",
];

const DEFAULT_SCOPE_TERMINATORS: &[&str] =
    &["applet", "caption", "html", "table", "td", "th", "marquee", "object", "template"];

const TABLE_SCOPE_TERMINATORS: &[&str] = &["html", "table", "template"];

const SELECT_SCOPE_TERMINATORS: &[&str] = &["optgroup", "option", "select"];

fn is_special_element(name: &str) -> bool {
    SPECIAL_ELEMENTS.contains(&name)
}

#[inline]
fn is_ws_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0C' | ' ')
}

/// Reduced quirks detection: full obsolete-DOCTYPE table is deferred.
/// A document is in quirks mode when there is no DOCTYPE, the DOCTYPE has
/// force-quirks set, the name is missing or not `html`, or the public id is
/// not one of the well-known standards-mode identifiers.
fn doctype_quirks(dt: &DoctypeToken) -> bool {
    if dt.force_quirks {
        return true;
    }
    match &dt.name {
        Some(n) if n == "html" => {}
        _ => return true,
    }
    match &dt.public_id {
        None => false,
        Some(pid) => {
            const STANDARDS_PUBLIC_IDS: &[&str] = &[
                "-//W3C//DTD HTML 4.0//EN",
                "-//W3C//DTD HTML 4.01//EN",
                "-//W3C//DTD XHTML 1.0 Strict//EN",
                "-//W3C//DTD XHTML 1.1//EN",
            ];
            match &dt.system_id {
                Some(sys)
                    if STANDARDS_PUBLIC_IDS.contains(&pid.as_str())
                        && (sys.contains("strict.dtd")
                            || sys.contains("REC-html40/strict.dtd")
                            || sys.contains("xhtml1-strict.dtd")
                            || sys.contains("xhtml11.dtd")) =>
                {
                    false
                }
                _ => true,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// tree builder
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    Text,
    InTable,
    InTableText,
    InCaption,
    InColumnGroup,
    InTableBody,
    InRow,
    InCell,
    InSelect,
    InSelectInTable,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterHead,
    AfterAfterFrameset,
}

/// One entry of the list of active formatting elements; `None` marks a marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AfeEntry {
    element: Option<NodeId>,
}

pub(crate) struct TreeBuilder {
    dom: Dom,
    tok: Tokenizer,
    stack: Vec<NodeId>,
    mode: Mode,
    /// Insertion mode to return to when a raw-text element closes.
    original_mode: Mode,
    head: Option<NodeId>,
    form: Option<NodeId>,
    frameset_ok: bool,
    quirks: bool,
    afe: Vec<AfeEntry>,
    skip_next_lf: bool,
    table_text: String,
    /// Set while processing a token under "in table" anything-else rules.
    foster: bool,
    done: bool,
    parse_errors: usize,
}

impl TreeBuilder {
    fn new(input: &str) -> Self {
        TreeBuilder {
            dom: Dom::new(),
            tok: Tokenizer::new(input),
            stack: Vec::new(),
            mode: Mode::Initial,
            original_mode: Mode::Initial,
            head: None,
            form: None,
            frameset_ok: true,
            quirks: true,
            afe: Vec::new(),
            skip_next_lf: false,
            table_text: String::new(),
            foster: false,
            done: false,
            parse_errors: 0,
        }
    }

    fn run(&mut self) {
        loop {
            let token = self.tok.next_token();
            let is_eof = token == Token::Eof;
            self.process(token);
            if is_eof || self.done {
                break;
            }
        }
        // Close any elements left open at EOF (the tree simply keeps the
        // open elements in the document; the stack itself is discarded).
    }

    fn process(&mut self, token: Token) {
        match self.mode {
            Mode::Initial => self.mode_initial(token),
            Mode::BeforeHtml => self.mode_before_html(token),
            Mode::BeforeHead => self.mode_before_head(token),
            Mode::InHead => self.mode_in_head(token),
            Mode::InHeadNoscript => self.mode_in_head_noscript(token),
            Mode::AfterHead => self.mode_after_head(token),
            Mode::InBody => {
                self.foster = false;
                self.mode_in_body(token);
            }
            Mode::Text => self.mode_text(token),
            Mode::InTable => self.mode_in_table(token),
            Mode::InTableText => self.mode_in_table_text(token),
            Mode::InCaption => self.mode_in_caption(token),
            Mode::InColumnGroup => self.mode_in_column_group(token),
            Mode::InTableBody => self.mode_in_table_body(token),
            Mode::InRow => self.mode_in_row(token),
            Mode::InCell => self.mode_in_cell(token),
            Mode::InSelect => self.mode_in_select(token),
            Mode::InSelectInTable => self.mode_in_select_in_table(token),
            Mode::AfterBody => self.mode_after_body(token),
            Mode::InFrameset => self.mode_in_frameset(token),
            Mode::AfterFrameset => self.mode_after_frameset(token),
            Mode::AfterAfterBody => self.mode_after_after_body(token),
            Mode::AfterAfterHead => self.mode_after_after_head(token),
            Mode::AfterAfterFrameset => self.mode_after_after_frameset(token),
        }
    }

    // ------------------------------------------------------------------
    // basic queries and stack helpers
    // ------------------------------------------------------------------

    fn current_node(&self) -> NodeId {
        *self.stack.last().expect("html element is always on the stack")
    }

    fn is_element_named(&self, id: NodeId, name: &str) -> bool {
        matches!(
            self.dom.data(id),
            crystal_dom::NodeData::Element(e)
                if e.namespace == Namespace::Html && e.name == name
        )
    }

    fn current_is(&self, name: &str) -> bool {
        self.is_element_named(self.current_node(), name)
    }

    fn current_name_is_heading(&self) -> bool {
        let n = self.current_node();
        matches!(
            self.dom.element_name(n),
            Some("h1") | Some("h2") | Some("h3") | Some("h4") | Some("h5") | Some("h6")
        )
    }

    fn has_element_named_in_stack(&self, name: &str) -> bool {
        self.stack.iter().any(|&n| self.is_element_named(n, name))
    }

    fn has_in_scope_impl(&self, target: &str, terminators: &[&str]) -> bool {
        for &n in self.stack.iter().rev() {
            if self.is_element_named(n, target) {
                return true;
            }
            let name = self.dom.element_name(n).unwrap_or("");
            if terminators.contains(&name) {
                return false;
            }
        }
        false
    }

    fn has_in_scope(&self, target: &str) -> bool {
        self.has_in_scope_impl(target, DEFAULT_SCOPE_TERMINATORS)
    }

    fn has_in_list_item_scope(&self, target: &str) -> bool {
        let mut terms = DEFAULT_SCOPE_TERMINATORS.to_vec();
        terms.push("ol");
        terms.push("ul");
        self.has_in_scope_impl(target, &terms)
    }

    fn has_in_button_scope(&self, target: &str) -> bool {
        let mut terms = DEFAULT_SCOPE_TERMINATORS.to_vec();
        terms.push("button");
        self.has_in_scope_impl(target, &terms)
    }

    fn has_in_table_scope(&self, target: &str) -> bool {
        self.has_in_scope_impl(target, TABLE_SCOPE_TERMINATORS)
    }

    /// Select scope is inverted: only option/optgroup/select terminate.
    fn has_in_select_scope(&self, target: &str) -> bool {
        for &n in self.stack.iter().rev() {
            if self.is_element_named(n, target) {
                return true;
            }
            let name = self.dom.element_name(n).unwrap_or("");
            if SELECT_SCOPE_TERMINATORS.contains(&name) {
                return false;
            }
        }
        false
    }

    fn has_heading_in_scope(&self) -> bool {
        for &n in self.stack.iter().rev() {
            match self.dom.element_name(n) {
                Some("h1" | "h2" | "h3" | "h4" | "h5" | "h6") => return true,
                Some(name) if DEFAULT_SCOPE_TERMINATORS.contains(&name) => return false,
                _ => {}
            }
        }
        false
    }

    fn pop_until(&mut self, name: &str) {
        while self.stack.len() > 1 {
            let top = *self.stack.last().unwrap();
            if self.is_element_named(top, name) {
                self.stack.pop();
                return;
            }
            self.stack.pop();
        }
    }

    fn pop_until_any(&mut self, names: &[&str]) {
        while self.stack.len() > 1 {
            let top = *self.stack.last().unwrap();
            if names.iter().any(|n| self.is_element_named(top, n)) {
                self.stack.pop();
                return;
            }
            self.stack.pop();
        }
    }

    fn generate_implied_end_tags(&mut self, except: &[&str]) {
        loop {
            let top = *self.stack.last().unwrap();
            let name = match self.dom.element_name(top) {
                Some(n) => n,
                None => break,
            };
            if IMPLIED_END_TAGS.contains(&name) && !except.contains(&name) {
                self.stack.pop();
            } else {
                break;
            }
        }
    }

    fn close_p_element(&mut self) {
        self.generate_implied_end_tags(&["p"]);
        if !self.current_is("p") {
            self.parse_errors += 1;
        }
        self.pop_until("p");
    }

    fn clear_stack_back_to(&mut self, terminators: &[&str]) {
        while self.stack.len() > 1 {
            let top = *self.stack.last().unwrap();
            if terminators.iter().any(|t| self.is_element_named(top, t)) {
                break;
            }
            self.stack.pop();
        }
    }

    fn clear_stack_back_to_table_context(&mut self) {
        self.clear_stack_back_to(&["table", "html"]);
    }

    fn clear_stack_back_to_table_body_context(&mut self) {
        self.clear_stack_back_to(&["tbody", "tfoot", "thead", "html"]);
    }

    fn clear_stack_back_to_table_row_context(&mut self) {
        self.clear_stack_back_to(&["tr", "html"]);
    }

    /// Spec 13.2.6.4.6 "reset the insertion mode appropriately".
    fn reset_insertion_mode(&mut self) {
        let last = self.stack.len();
        for i in (0..self.stack.len()).rev() {
            let n = self.stack[i];
            let name = self.dom.element_name(n).unwrap_or("");
            self.mode = match name {
                "select" if i + 1 == last => Mode::InSelect,
                "td" | "th" => Mode::InCell,
                "tr" => Mode::InRow,
                "tbody" | "tfoot" | "thead" => Mode::InTableBody,
                "caption" => Mode::InCaption,
                "colgroup" => Mode::InColumnGroup,
                "table" => Mode::InTable,
                "template" => Mode::InBody, // template insertion modes deferred
                "head" if self.head.is_some() => Mode::AfterHead,
                "body" => Mode::InBody,
                "frameset" => Mode::InFrameset,
                "html" => Mode::BeforeHead,
                _ => {
                    if i == 0 {
                        Mode::InBody
                    } else {
                        continue;
                    }
                }
            };
            return;
        }
        self.mode = Mode::InBody;
    }

    // ------------------------------------------------------------------
    // insertion helpers
    // ------------------------------------------------------------------

    fn insert_element_for(&mut self, tag: &Tag, ns: Namespace, push: bool) -> NodeId {
        let id = self.dom.create_element(ns, tag.name.clone(), tag.attrs.clone());
        self.insert_node(id);
        if push {
            self.stack.push(id);
        }
        id
    }

    fn insert_node(&mut self, id: NodeId) {
        if self.foster && self.current_is_foster_target() {
            self.foster_insert(id);
        } else {
            let cur = self.current_node();
            self.dom.append(cur, id);
        }
    }

    fn current_is_foster_target(&self) -> bool {
        matches!(
            self.dom.element_name(self.current_node()),
            Some("table") | Some("tbody") | Some("tfoot") | Some("thead") | Some("tr")
        )
    }

    /// Spec 13.2.6 "foster parenting": insert before the last table in the
    /// stack (or into it when the table has no parent).
    fn foster_insert(&mut self, id: NodeId) {
        let table = self
            .stack
            .iter()
            .rev()
            .find(|&&n| self.is_element_named(n, "table"))
            .copied();
        match table {
            Some(t) => {
                if let Some(parent) = self.dom.parent(t) {
                    self.dom.insert_before(parent, id, t);
                } else {
                    self.dom.append(t, id);
                }
            }
            None => {
                let cur = self.current_node();
                self.dom.append(cur, id);
            }
        }
    }

    fn insert_text_run(&mut self, s: &str) {
        let mut s = s;
        if self.skip_next_lf {
            self.skip_next_lf = false;
            if let Some(rest) = s.strip_prefix('\n') {
                s = rest;
            }
        }
        let cleaned: String = s.chars().filter(|&c| c != '\0').collect();
        if cleaned.is_empty() {
            return;
        }
        // Merge with an adjacent previous text node.
        let cur = self.current_node();
        let last = self.dom.children(cur).last().copied();
        if let Some(l) = last {
            if self.dom.is_text(l) {
                self.dom.append_to_text(l, &cleaned);
                return;
            }
        }
        let id = self.dom.create_text(cleaned);
        self.insert_node(id);
    }

    fn insert_comment_current(&mut self, comment: String) {
        let id = self.dom.create_comment(comment);
        self.insert_node(id);
    }

    fn insert_comment_into(&mut self, target: NodeId, comment: String) {
        let id = self.dom.create_comment(comment);
        self.dom.append(target, id);
    }

    fn insert_comment_into_document(&mut self, comment: String) {
        let id = self.dom.create_comment(comment);
        let doc = self.dom.document();
        self.dom.append(doc, id);
    }

    // ------------------------------------------------------------------
    // active formatting elements
    // ------------------------------------------------------------------

    fn afe_index_of(&self, element: NodeId) -> Option<usize> {
        self.afe.iter().position(|e| e.element == Some(element))
    }

    fn afe_has_named(&self, name: &str) -> bool {
        for e in self.afe.iter().rev() {
            match e.element {
                None => return false, // marker
                Some(el) => {
                    if self.dom.element_name(el) == Some(name) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn afe_remove_all_named(&mut self, name: &str) {
        self.afe.retain(|e| match e.element {
            None => true,
            Some(el) => self.dom.element_name(el) != Some(name),
        });
    }

    fn clear_afe_to_marker(&mut self) {
        while let Some(e) = self.afe.pop() {
            if e.element.is_none() {
                break;
            }
        }
    }

    /// Spec 13.2.6.4.4 "reconstruct the active formatting elements".
    fn reconstruct_afe(&mut self) {
        if self.afe.is_empty() {
            return;
        }
        // If the last entry is a marker or already in the stack, done.
        let last = match self.afe.last() {
            Some(e) => match e.element {
                Some(el) => el,
                None => return,
            },
            None => return,
        };
        if self.stack.contains(&last) {
            return;
        }
        // Walk backwards to find the restart point: the entry right after the
        // last marker (or in-stack element).
        let mut idx = self.afe.len() - 1;
        loop {
            let entry = self.afe[idx];
            match entry.element {
                None => {
                    idx += 1;
                    break;
                }
                Some(el) => {
                    if self.stack.contains(&el) {
                        idx += 1;
                        break;
                    }
                }
            }
            if idx == 0 {
                break;
            }
            idx -= 1;
        }
        // Re-create each out-of-stack element at its position.
        let mut i = idx;
        while i < self.afe.len() {
            let el = match self.afe[i].element {
                Some(el) => el,
                None => {
                    i += 1;
                    continue;
                }
            };
            if self.stack.contains(&el) {
                i += 1;
                continue;
            }
            let clone = self.dom.clone_element(el);
            self.insert_node(clone);
            self.stack.push(clone);
            self.afe[i] = AfeEntry { element: Some(clone) };
            i += 1;
        }
    }

    /// Spec 13.2.6.4.4 "the adoption agency algorithm", given `subject`.
    /// Returns true when the algorithm handled the token.
    fn adoption_agency(&mut self, subject: &str) -> bool {
        debug_assert!(FORMATTING_ELEMENTS.contains(&subject));
        // Step 1: find the formatting element (between the last marker and
        // the end of the AFE list) whose name matches.
        let mut fe_afe_idx: Option<usize> = None;
        for i in (0..self.afe.len()).rev() {
            match self.afe[i].element {
                None => break,
                Some(el) => {
                    if self.dom.element_name(el) == Some(subject) {
                        fe_afe_idx = Some(i);
                        break;
                    }
                }
            }
        }
        let fe_afe_idx = match fe_afe_idx {
            Some(i) => i,
            None => return false,
        };
        let fe = self.afe[fe_afe_idx].element.unwrap();

        // Step 2: not in the stack -> remove the entry, done.
        if !self.stack.contains(&fe) {
            self.parse_errors += 1;
            self.afe.remove(fe_afe_idx);
            return true;
        }
        // Step 3: in the stack but not in scope -> nothing to do.
        if !self.has_in_scope(subject) {
            self.parse_errors += 1;
            return true;
        }
        // Step 4: formatting element is not the current node -> parse error
        // (but the algorithm continues).
        if self.current_node() != fe {
            self.parse_errors += 1;
        }

        // Step 5: furthest block.
        let fe_pos = self.stack.iter().position(|&n| n == fe).unwrap();
        let mut furthest: Option<NodeId> = None;
        for i in (fe_pos + 1)..self.stack.len() {
            let n = self.stack[i];
            if is_special_element(self.dom.element_name(n).unwrap_or("")) {
                furthest = Some(n);
                break;
            }
        }
        let furthest = match furthest {
            None => {
                // Pop until the formatting element is popped, drop its entry.
                while let Some(top) = self.stack.pop() {
                    if top == fe {
                        break;
                    }
                }
                self.afe.remove(fe_afe_idx);
                return true;
            }
            Some(f) => f,
        };

        // Step 6: common ancestor = element immediately above the formatting
        // element in the stack.
        let common_ancestor = self.stack[fe_pos - 1];

        // Step 7: bookmark.
        let mut bookmark = fe_afe_idx;

        // Steps 8-9: inner loop.
        let mut last_node = furthest;
        let mut node = furthest;
        let mut counter = 0u32;
        loop {
            let node_pos = self.stack.iter().position(|&n| n == node).unwrap();
            node = self.stack[node_pos - 1];
            if node == fe {
                break;
            }
            counter += 1;
            if counter > 3 {
                if let Some(i) = self.afe_index_of(node) {
                    self.afe.remove(i);
                    if bookmark > i {
                        bookmark -= 1;
                    }
                }
            }
            if self.afe_index_of(node).is_none() {
                self.stack.remove(node_pos);
                continue;
            }
            let clone = self.dom.clone_element(node);
            let i = self.afe_index_of(node).unwrap();
            if bookmark == i {
                bookmark = i + 1;
            }
            self.afe[i] = AfeEntry { element: Some(clone) };
            self.dom.append(common_ancestor, clone);
            self.stack.push(clone);
            self.dom.append(clone, last_node);
            last_node = clone;
        }

        // Step 10: outer loop.
        self.dom.append(common_ancestor, last_node);
        let new_fe = self.dom.clone_element(fe);
        let children: Vec<NodeId> = self.dom.children(furthest).to_vec();
        for c in children {
            self.dom.append(new_fe, c);
        }
        self.dom.append(furthest, new_fe);
        self.afe.remove(fe_afe_idx);
        if bookmark > fe_afe_idx {
            bookmark -= 1;
        }
        let bm = bookmark.min(self.afe.len());
        self.afe.insert(bm, AfeEntry { element: Some(new_fe) });
        self.stack.retain(|&n| n != fe);
        if let Some(furthest_pos) = self.stack.iter().position(|&n| n == furthest) {
            self.stack.insert(furthest_pos, new_fe);
        } else {
            self.stack.push(new_fe);
        }
        true
    }

    /// Spec 13.2.6.4.7 "any other end tag".
    fn any_other_end_tag(&mut self, name: &str) {
        for i in (0..self.stack.len()).rev() {
            let n = self.stack[i];
            if self.is_element_named(n, name) {
                self.generate_implied_end_tags(&[name]);
                if !self.current_is(name) {
                    self.parse_errors += 1;
                }
                self.pop_until(name);
                return;
            }
            let cname = self.dom.element_name(n).unwrap_or("").to_string();
            if is_special_element(&cname) {
                self.parse_errors += 1;
                return;
            }
        }
        self.parse_errors += 1; // no matching element: ignore the token
    }

    // ------------------------------------------------------------------
    // initial / before html / before head
    // ------------------------------------------------------------------

    fn mode_initial(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    // ignored
                } else {
                    self.parse_errors += 1;
                    self.quirks = true;
                    self.mode = Mode::BeforeHtml;
                    self.mode_before_html(Token::Text(s));
                }
            }
            Token::Comment(c) => self.insert_comment_into_document(c),
            Token::Doctype(dt) => {
                self.quirks = doctype_quirks(&dt);
                let id = self.dom.create_doctype(dt.name, dt.public_id, dt.system_id);
                let doc = self.dom.document();
                self.dom.append(doc, id);
                self.mode = Mode::BeforeHtml;
            }
            Token::Eof => {
                self.quirks = true;
                self.done = true;
            }
            Token::StartTag(_) | Token::EndTag(_) => {
                self.parse_errors += 1;
                self.quirks = true;
                self.mode = Mode::BeforeHtml;
                self.mode_before_html(token);
            }
        }
    }

    fn mode_before_html(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    // ignored
                } else {
                    self.create_html_element();
                    self.mode = Mode::BeforeHead;
                    self.mode_before_head(Token::Text(s));
                }
            }
            Token::Comment(c) => self.insert_comment_into_document(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                if tag.name == "html" {
                    // The stack is empty here; the root element is appended
                    // straight to the document node.
                    let html = self.dom.create_element(Namespace::Html, tag.name.clone(), tag.attrs.clone());
                    let doc = self.dom.document();
                    self.dom.append(doc, html);
                    self.stack.push(html);
                    self.mode = Mode::BeforeHead;
                } else {
                    self.create_html_element();
                    self.mode = Mode::BeforeHead;
                    self.mode_before_head(Token::StartTag(tag));
                }
            }
            Token::EndTag(_) => self.parse_errors += 1,
        }
    }

    fn create_html_element(&mut self) {
        let html = self.dom.create_element(Namespace::Html, String::from("html"), Vec::new());
        let doc = self.dom.document();
        self.dom.append(doc, html);
        self.stack.push(html);
    }

    fn create_head_element(&mut self) {
        let head = self.dom.create_element(Namespace::Html, String::from("head"), Vec::new());
        let cur = self.current_node();
        self.dom.append(cur, head);
        self.stack.push(head);
        self.head = Some(head);
    }

    fn mode_before_head(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    // ignored
                } else {
                    self.create_head_element();
                    self.mode = Mode::InHead;
                    self.mode_in_head(Token::Text(s));
                }
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                if tag.name == "head" {
                    self.insert_element_for(&tag, Namespace::Html, true);
                    self.head = Some(self.current_node());
                    self.mode = Mode::InHead;
                } else {
                    self.create_head_element();
                    self.mode = Mode::InHead;
                    self.mode_in_head(Token::StartTag(tag));
                }
            }
            Token::EndTag(_) => self.parse_errors += 1,
        }
    }

    // ------------------------------------------------------------------
    // in head / in head noscript / after head
    // ------------------------------------------------------------------

    fn mode_in_head(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    self.insert_text_run(&s);
                } else {
                    self.pop_head_and_reprocess(Token::Text(s));
                }
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.pop_head_and_reprocess(Token::Eof),
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "html" => self.mode_in_body(Token::StartTag(tag)),
                    "base" | "basefont" | "bgsound" | "link" | "meta" => {
                        self.insert_element_for(&tag, Namespace::Html, false);
                    }
                    "title" => {
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.original_mode = self.mode;
                        self.mode = Mode::Text;
                        self.tok.set_state_rcdata();
                    }
                    "noscript" => {
                        // scripting flag is disabled until the JS engine lands
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.mode = Mode::InHeadNoscript;
                    }
                    "noframes" | "style" => {
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.original_mode = self.mode;
                        self.mode = Mode::Text;
                        self.tok.set_state_rawtext();
                    }
                    "script" => {
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.original_mode = self.mode;
                        self.mode = Mode::Text;
                        self.tok.set_state_script();
                    }
                    "template" => {
                        // full template insertion modes deferred; insert as a
                        // plain element so contents still parse normally
                        self.insert_element_for(&tag, Namespace::Html, true);
                    }
                    "head" => self.parse_errors += 1,
                    _ => self.pop_head_and_reprocess(Token::StartTag(tag)),
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "head" => {
                        self.stack.pop();
                        self.mode = Mode::AfterHead;
                    }
                    "body" | "html" | "br" => self.pop_head_and_reprocess(Token::EndTag(tag)),
                    "template" => {
                        if self.current_is("template") {
                            self.stack.pop();
                        }
                    }
                    _ => self.parse_errors += 1,
                }
            }
        }
    }

    fn pop_head_and_reprocess(&mut self, token: Token) {
        if self.current_is("head") {
            self.stack.pop();
        }
        self.mode = Mode::AfterHead;
        self.process(token);
    }

    fn mode_in_head_noscript(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    self.insert_text_run(&s);
                } else {
                    self.mode_in_head(Token::Text(s));
                }
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.mode_in_head(Token::Eof),
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "html" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style" => {
                        self.mode_in_head(Token::StartTag(tag))
                    }
                    "head" | "noscript" | "br" => self.parse_errors += 1,
                    _ => self.mode_in_head(Token::StartTag(tag)),
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "noscript" => {
                        if self.current_is("noscript") {
                            self.stack.pop();
                            self.mode = Mode::InHead;
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "br" => self.parse_errors += 1,
                    _ => self.mode_in_head(Token::EndTag(tag)),
                }
            }
        }
    }

    fn mode_after_head(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    self.insert_text_run(&s);
                } else {
                    self.implied_body_and_reprocess(Token::Text(s));
                }
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "body" => {
                        let el = self.insert_element_for(&tag, Namespace::Html, true);
                        let _ = el;
                        self.frameset_ok = true;
                        self.mode = Mode::InBody;
                    }
                    "html" => self.mode_in_body(Token::StartTag(tag)),
                    "frameset" => {
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.mode = Mode::InFrameset;
                    }
                    "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style"
                    | "template" | "title" => self.mode_in_head(Token::StartTag(tag)),
                    "head" => self.parse_errors += 1,
                    _ => self.implied_body_and_reprocess(Token::StartTag(tag)),
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "head" | "body" | "html" | "br" => {
                        self.implied_body_and_reprocess(Token::EndTag(tag))
                    }
                    _ => self.parse_errors += 1,
                }
            }
        }
    }

    fn implied_body_and_reprocess(&mut self, token: Token) {
        if !(self.stack.len() > 1 && self.is_element_named(self.stack[1], "body")) {
            let body = self.dom.create_element(Namespace::Html, String::from("body"), Vec::new());
            let cur = self.current_node();
            self.dom.append(cur, body);
            self.stack.push(body);
        }
        self.frameset_ok = true;
        self.mode = Mode::InBody;
        self.mode_in_body(token);
    }

    // ------------------------------------------------------------------
    // text mode
    // ------------------------------------------------------------------

    fn mode_text(&mut self, token: Token) {
        match token {
            Token::Text(s) => self.insert_text_run(&s),
            // The tokenizer only lets the *appropriate* end tag out of a
            // raw-text element, so this closes the current element. We pop
            // and return to the original mode without reprocessing the end
            // tag (a deliberate, behaviour-equivalent micro-deviation).
            Token::EndTag(_) => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
                self.mode = self.original_mode;
            }
            Token::Eof => {
                self.parse_errors += 1;
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
                self.mode = self.original_mode;
                self.process(Token::Eof);
            }
            other => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
                self.mode = self.original_mode;
                self.process(other);
            }
        }
    }

    // ------------------------------------------------------------------
    // in body
    // ------------------------------------------------------------------

    fn mode_in_body(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                // Spec 13.2.6.4.7 (in body): reconstruct formatting elements
                // before inserting character tokens.
                self.reconstruct_afe();
                self.insert_text_run(&s);
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => self.in_body_start_tag(tag),
            Token::EndTag(tag) => self.in_body_end_tag(tag),
        }
    }

    fn in_body_start_tag(&mut self, tag: Tag) {
        let name = tag.name.clone();
        match name.as_str() {
            "html" => {
                self.parse_errors += 1;
                let html = self.stack[0];
                self.dom.merge_attributes(html, &tag.attrs);
            }
            "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script"
            | "style" | "template" | "title" => self.mode_in_head(Token::StartTag(tag)),
            "body" => {
                self.parse_errors += 1;
                if self.stack.len() > 1 && self.is_element_named(self.stack[1], "body") {
                    self.dom.merge_attributes(self.stack[1], &tag.attrs);
                }
            }
            "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog"
            | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer"
            | "header" | "hgroup" | "main" | "menu" | "nav" | "ol" | "p" | "search"
            | "section" | "summary" | "ul" => {
                if self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.insert_element_for(&tag, Namespace::Html, true);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                if self.current_name_is_heading() {
                    self.parse_errors += 1;
                    self.stack.pop();
                }
                self.insert_element_for(&tag, Namespace::Html, true);
            }
            "pre" | "listing" => {
                if self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.insert_element_for(&tag, Namespace::Html, true);
                self.skip_next_lf = true;
                self.frameset_ok = false;
            }
            "form" => {
                if self.form.is_some() {
                    self.parse_errors += 1; // ignore: form pointer already set
                } else {
                    if self.has_in_button_scope("p") {
                        self.close_p_element();
                    }
                    let el = self.insert_element_for(&tag, Namespace::Html, true);
                    self.form = Some(el);
                }
            }
            "li" => {
                self.frameset_ok = false;
                let mut i = self.stack.len();
                while i > 1 {
                    i -= 1;
                    let n = self.stack[i];
                    if self.is_element_named(n, "li") {
                        self.generate_implied_end_tags(&["li"]);
                        self.pop_until("li");
                        break;
                    }
                    let cname = self.dom.element_name(n).unwrap_or("").to_string();
                    if is_special_element(&cname) && !matches!(cname.as_str(), "address" | "div" | "p") {
                        break;
                    }
                }
                if self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.insert_element_for(&tag, Namespace::Html, true);
            }
            "dd" | "dt" => {
                self.frameset_ok = false;
                let mut i = self.stack.len();
                while i > 1 {
                    i -= 1;
                    let n = self.stack[i];
                    let cname = self.dom.element_name(n).unwrap_or("").to_string();
                    if cname == "dd" || cname == "dt" {
                        self.generate_implied_end_tags(&[cname.as_str()]);
                        self.pop_until(&cname);
                        break;
                    }
                    if is_special_element(&cname) && !matches!(cname.as_str(), "address" | "div" | "p") {
                        break;
                    }
                }
                if self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.insert_element_for(&tag, Namespace::Html, true);
            }
            "plaintext" => {
                if self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.insert_element_for(&tag, Namespace::Html, true);
                self.tok.set_state_plaintext();
                self.frameset_ok = false;
            }
            "button" => {
                if self.has_in_scope("button") {
                    self.parse_errors += 1;
                    self.generate_implied_end_tags(&[]);
                    self.pop_until("button");
                }
                self.reconstruct_afe();
                self.insert_element_for(&tag, Namespace::Html, true);
                self.frameset_ok = false;
            }
            "a" => {
                if self.afe_has_named("a") {
                    self.adoption_agency("a");
                    self.afe_remove_all_named("a");
                }
                self.reconstruct_afe();
                let el = self.insert_element_for(&tag, Namespace::Html, true);
                self.afe.push(AfeEntry { element: Some(el) });
            }
            "b" | "big" | "code" | "del" | "em" | "font" | "i" | "ins" | "kbd" | "mark"
            | "nobr" | "q" | "s" | "samp" | "small" | "strike" | "strong" | "sub" | "sup"
            | "tt" | "u" => {
                if name == "nobr" && self.afe_has_named("nobr") {
                    self.adoption_agency("nobr");
                    self.afe_remove_all_named("nobr");
                }
                self.reconstruct_afe();
                let el = self.insert_element_for(&tag, Namespace::Html, true);
                self.afe.push(AfeEntry { element: Some(el) });
            }
            "applet" | "marquee" | "object" => {
                self.reconstruct_afe();
                self.insert_element_for(&tag, Namespace::Html, true);
                self.afe.push(AfeEntry { element: None });
                self.frameset_ok = false;
            }
            "table" => {
                if !self.quirks && self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.insert_element_for(&tag, Namespace::Html, true);
                self.mode = Mode::InTable;
                self.frameset_ok = false;
            }
            "area" | "br" | "embed" | "img" | "keygen" | "wbr" => {
                self.reconstruct_afe();
                self.insert_element_for(&tag, Namespace::Html, false);
                self.frameset_ok = false;
            }
            "input" => {
                self.reconstruct_afe();
                self.insert_element_for(&tag, Namespace::Html, false);
                if tag.attr("type") != Some("hidden") {
                    self.frameset_ok = false;
                }
            }
            "param" | "source" | "track" => {
                self.insert_element_for(&tag, Namespace::Html, false);
            }
            "hr" => {
                if self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.insert_element_for(&tag, Namespace::Html, false);
                self.frameset_ok = false;
            }
            "image" => {
                self.parse_errors += 1; // parse error in browsers too: reparse as <img>
                let t2 = Tag {
                    name: String::from("img"),
                    self_closing: tag.self_closing,
                    attrs: tag.attrs,
                };
                self.in_body_start_tag(t2);
            }
            "textarea" => {
                self.insert_element_for(&tag, Namespace::Html, true);
                self.skip_next_lf = true;
                self.original_mode = self.mode;
                self.mode = Mode::Text;
                self.tok.set_state_rcdata();
                self.frameset_ok = false;
            }
            "xmp" => {
                if self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.reconstruct_afe();
                self.insert_element_for(&tag, Namespace::Html, true);
                self.original_mode = self.mode;
                self.mode = Mode::Text;
                self.tok.set_state_rawtext();
                self.frameset_ok = false;
            }
            "iframe" | "noembed" => {
                self.insert_element_for(&tag, Namespace::Html, true);
                self.original_mode = self.mode;
                self.mode = Mode::Text;
                self.tok.set_state_rawtext();
            }
            // scripting is disabled until the JS engine lands: <noscript>
            // content parses normally.
            "noscript" => {
                self.insert_element_for(&tag, Namespace::Html, true);
            }
            "select" => {
                self.reconstruct_afe();
                self.insert_element_for(&tag, Namespace::Html, true);
                self.frameset_ok = false;
                self.mode = if matches!(
                    self.mode,
                    Mode::InTable | Mode::InCaption | Mode::InTableBody | Mode::InRow | Mode::InCell
                ) {
                    Mode::InSelectInTable
                } else {
                    Mode::InSelect
                };
            }
            "optgroup" | "option" => {
                if name == "option" && self.current_is("option") {
                    self.stack.pop();
                }
                if name == "optgroup" {
                    if self.current_is("option") {
                        self.stack.pop();
                    }
                    if self.current_is("optgroup") {
                        self.stack.pop();
                    }
                }
                self.reconstruct_afe();
                self.insert_element_for(&tag, Namespace::Html, true);
            }
            "rb" | "rtc" | "rp" | "rt" => {
                self.generate_implied_end_tags(&[]);
                self.insert_element_for(&tag, Namespace::Html, true);
            }
            "math" => {
                let el = self.insert_element_for(&tag, Namespace::MathMl, true);
                if tag.self_closing {
                    self.stack.pop();
                }
                let _ = el;
            }
            "svg" => {
                let el = self.insert_element_for(&tag, Namespace::Svg, true);
                if tag.self_closing {
                    self.stack.pop();
                }
                let _ = el;
            }
            "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => {
                if self.has_element_named_in_stack("table") {
                    self.mode_in_table(Token::StartTag(tag));
                } else {
                    self.insert_element_for(&tag, Namespace::Html, true);
                }
            }
            "frameset" => {
                if self.frameset_ok
                    && self.stack.len() > 1
                    && self.is_element_named(self.stack[1], "body")
                {
                    self.parse_errors += 1;
                    self.pop_until("body");
                    self.insert_element_for(&tag, Namespace::Html, true);
                    self.mode = Mode::InFrameset;
                    self.frameset_ok = false;
                } else {
                    self.parse_errors += 1;
                }
            }
            _ => {
                // any other start tag
                match self.active_foreign_namespace() {
                    Some(ns) => {
                        // Inside an svg/math subtree: keep the foreign
                        // namespace and honor self-closing syntax. (Full
                        // foreign-content tokenization rules are deferred.)
                        let push = !tag.self_closing;
                        self.insert_element_for(&tag, ns, push);
                    }
                    None => {
                        self.reconstruct_afe();
                        self.insert_element_for(&tag, Namespace::Html, true);
                    }
                }
            }
        }
    }

    /// The foreign namespace in effect, if the current node is inside an
    /// svg or math subtree (nearest one wins).
    fn active_foreign_namespace(&self) -> Option<Namespace> {
        for &n in self.stack.iter().rev() {
            match self.dom.element_name(n) {
                Some("svg") => return Some(Namespace::Svg),
                Some("math") => return Some(Namespace::MathMl),
                _ => {}
            }
        }
        None
    }

    fn in_body_end_tag(&mut self, tag: Tag) {
        let name = tag.name.clone();
        match name.as_str() {
            "body" => {
                if self.has_in_scope("body") {
                    self.mode = Mode::AfterBody;
                } else {
                    self.parse_errors += 1;
                }
            }
            "html" => {
                if self.has_in_scope("body") {
                    self.mode = Mode::AfterAfterBody;
                } else {
                    self.parse_errors += 1;
                }
            }
            "address" | "article" | "aside" | "blockquote" | "button" | "center" | "details"
            | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure"
            | "footer" | "header" | "hgroup" | "listing" | "main" | "menu" | "nav" | "ol"
            | "pre" | "search" | "section" | "summary" | "ul" => {
                if self.has_in_scope(&name) {
                    self.generate_implied_end_tags(&[name.as_str()]);
                    if !self.current_is(&name) {
                        self.parse_errors += 1;
                    }
                    self.pop_until(&name);
                } else {
                    self.parse_errors += 1;
                }
            }
            "form" => {
                let open = self.form.map(|f| self.stack.contains(&f)).unwrap_or(false);
                if !open {
                    self.parse_errors += 1;
                } else {
                    self.generate_implied_end_tags(&[]);
                    if !self.current_is("form") {
                        self.parse_errors += 1;
                    }
                    self.pop_until("form");
                    self.form = None;
                }
            }
            "p" => {
                if !self.has_in_button_scope("p") {
                    self.parse_errors += 1;
                    // A stray </p> first creates an empty <p> (pushed, like a
                    // start tag), then closes it (spec behavior).
                    let tag = Tag {
                        name: String::from("p"),
                        self_closing: false,
                        attrs: Vec::new(),
                    };
                    self.insert_element_for(&tag, Namespace::Html, true);
                }
                self.close_p_element();
            }
            "li" => {
                if self.has_in_list_item_scope("li") {
                    self.generate_implied_end_tags(&["li"]);
                    if !self.current_is("li") {
                        self.parse_errors += 1;
                    }
                    self.pop_until("li");
                } else {
                    self.parse_errors += 1;
                }
            }
            "dd" | "dt" => {
                if self.has_in_scope(&name) {
                    self.generate_implied_end_tags(&[name.as_str()]);
                    if !self.current_is(&name) {
                        self.parse_errors += 1;
                    }
                    self.pop_until(&name);
                } else {
                    self.parse_errors += 1;
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if self.has_heading_in_scope() {
                    self.generate_implied_end_tags(&[]);
                    if !self.current_is(&name) {
                        self.parse_errors += 1;
                    }
                    self.pop_until_any(&["h1", "h2", "h3", "h4", "h5", "h6"]);
                } else {
                    self.parse_errors += 1;
                }
            }
            "a" | "b" | "big" | "code" | "del" | "em" | "font" | "i" | "ins" | "kbd" | "mark"
            | "nobr" | "q" | "s" | "samp" | "small" | "strike" | "strong" | "sub" | "sup"
            | "tt" | "u" => {
                self.adoption_agency(&name);
                if self.current_is(&name) {
                    self.pop_until(&name);
                } else {
                    self.parse_errors += 1;
                    self.any_other_end_tag(&name);
                }
            }
            "applet" | "marquee" | "object" => {
                if self.has_in_table_scope(&name) {
                    self.generate_implied_end_tags(&[]);
                    if !self.current_is(&name) {
                        self.parse_errors += 1;
                    }
                    self.pop_until(&name);
                    self.clear_afe_to_marker();
                } else {
                    self.parse_errors += 1;
                }
            }
            "table" => {
                if !self.quirks && self.has_in_button_scope("p") {
                    self.close_p_element();
                }
                self.mode_in_table(Token::EndTag(tag));
            }
            "area" | "br" | "embed" | "hr" | "img" | "keygen" | "wbr" | "input" | "param"
            | "source" | "track" => {
                self.parse_errors += 1;
                if name == "br" {
                    // </br> is treated as <br> (spec behavior).
                    let t2 = Tag {
                        name: String::from("br"),
                        self_closing: false,
                        attrs: Vec::new(),
                    };
                    self.in_body_start_tag(t2);
                }
            }
            "select" => {
                if self.has_in_select_scope("select") {
                    self.pop_until("select");
                    self.reset_insertion_mode();
                } else {
                    self.parse_errors += 1;
                }
            }
            "optgroup" | "option" => {
                if name == "option" {
                    if self.current_is("option") {
                        self.stack.pop();
                    } else {
                        self.parse_errors += 1;
                    }
                } else {
                    if self.current_is("option") {
                        self.stack.pop();
                    }
                    if self.current_is("optgroup") {
                        self.stack.pop();
                    } else {
                        self.parse_errors += 1;
                    }
                }
            }
            "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => {
                self.mode_in_table(Token::EndTag(tag));
            }
            "frameset" => self.parse_errors += 1,
            _ => self.any_other_end_tag(&name),
        }
    }

    // ------------------------------------------------------------------
    // in table & friends
    // ------------------------------------------------------------------

    fn mode_in_table(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    self.insert_text_run(&s);
                } else {
                    self.mode = Mode::InTableText;
                    self.table_text = s;
                }
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "caption" => {
                        self.clear_stack_back_to_table_context();
                        self.afe.push(AfeEntry { element: None });
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.mode = Mode::InCaption;
                    }
                    "colgroup" => {
                        self.clear_stack_back_to_table_context();
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.mode = Mode::InColumnGroup;
                    }
                    "col" => {
                        self.clear_stack_back_to_table_context();
                        let cg = self.dom.create_element(Namespace::Html, String::from("colgroup"), Vec::new());
                        let cur = self.current_node();
                        self.dom.append(cur, cg);
                        self.stack.push(cg);
                        self.mode = Mode::InColumnGroup;
                        self.insert_element_for(&tag, Namespace::Html, false);
                    }
                    "tbody" | "tfoot" | "thead" => {
                        self.clear_stack_back_to_table_context();
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.mode = Mode::InTableBody;
                    }
                    "td" | "th" | "tr" => {
                        // Spec: act as if a <tbody> start tag had been seen
                        // first, so stray rows get an implied tbody section.
                        self.clear_stack_back_to_table_context();
                        let tbody = self.dom.create_element(Namespace::Html, String::from("tbody"), Vec::new());
                        let cur = self.current_node();
                        self.dom.append(cur, tbody);
                        self.stack.push(tbody);
                        self.mode = Mode::InTableBody;
                        if name == "tr" {
                            self.mode_in_table_body(Token::StartTag(tag));
                        } else {
                            let tr = Tag {
                                name: String::from("tr"),
                                self_closing: false,
                                attrs: Vec::new(),
                            };
                            self.mode_in_table_body(Token::StartTag(tr));
                            self.mode_in_row(Token::StartTag(tag));
                        }
                    }
                    "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script"
                    | "style" | "template" | "title" => self.mode_in_head(Token::StartTag(tag)),
                    "input" => {
                        if tag.attr("type") == Some("hidden") {
                            self.insert_element_for(&tag, Namespace::Html, false);
                        } else {
                            self.foster = true;
                            self.mode_in_body(Token::StartTag(tag));
                            self.foster = false;
                        }
                    }
                    "form" => {
                        if self.form.is_none() {
                            let el = self.insert_element_for(&tag, Namespace::Html, true);
                            self.form = Some(el);
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "table" => {
                        self.parse_errors += 1;
                        if self.has_in_table_scope("table") {
                            self.pop_until("table");
                            self.reset_insertion_mode();
                            self.mode_in_body(Token::StartTag(tag));
                        }
                    }
                    _ => {
                        // anything else: in-body rules with foster parenting
                        self.foster = true;
                        self.mode_in_body(Token::StartTag(tag));
                        self.foster = false;
                    }
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "table" => {
                        if self.has_in_table_scope("table") {
                            self.generate_implied_end_tags(&[]);
                            if !self.current_is("table") {
                                self.parse_errors += 1;
                            }
                            self.pop_until("table");
                            self.reset_insertion_mode();
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "body" | "caption" | "col" | "colgroup" | "html" | "tbody" | "td"
                    | "tfoot" | "th" | "thead" | "tr" => self.parse_errors += 1,
                    _ => {
                        self.foster = true;
                        self.mode_in_body(Token::EndTag(tag));
                        self.foster = false;
                    }
                }
            }
        }
    }

    fn mode_in_table_text(&mut self, token: Token) {
        match token {
            Token::Text(s) => self.table_text.push_str(&s),
            other => {
                self.flush_table_text();
                self.mode = Mode::InTable;
                self.process(other);
            }
        }
    }

    fn flush_table_text(&mut self) {
        let text = std::mem::take(&mut self.table_text);
        if text.is_empty() {
            return;
        }
        if text.chars().all(is_ws_char) {
            self.insert_text_run(&text);
        } else {
            self.parse_errors += 1;
            self.foster = true;
            self.reconstruct_afe();
            self.insert_text_run(&text);
            self.foster = false;
        }
    }

    fn mode_in_caption(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                self.foster = false;
                self.mode_in_body(Token::Text(s));
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th"
                    | "thead" | "tr" => self.close_caption_and_reprocess(Token::StartTag(tag)),
                    _ => {
                        self.foster = false;
                        self.mode_in_body(Token::StartTag(tag));
                    }
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "caption" => self.close_caption_and_reprocess(Token::EndTag(tag)),
                    "table" => self.mode_in_table(Token::EndTag(tag)),
                    "body" | "col" | "colgroup" | "html" => self.parse_errors += 1,
                    "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => {
                        self.close_caption_and_reprocess(Token::EndTag(tag))
                    }
                    _ => {
                        self.foster = false;
                        self.mode_in_body(Token::EndTag(tag));
                    }
                }
            }
        }
    }

    fn close_caption_and_reprocess(&mut self, token: Token) {
        if self.has_in_table_scope("caption") {
            self.generate_implied_end_tags(&[]);
            if !self.current_is("caption") {
                self.parse_errors += 1;
            }
            self.pop_until("caption");
            self.clear_afe_to_marker();
            self.mode = Mode::InTable;
            self.mode_in_table(token);
        } else {
            self.parse_errors += 1;
        }
    }

    fn mode_in_column_group(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    self.insert_text_run(&s);
                } else if self.current_is("colgroup") {
                    self.stack.pop();
                    self.mode = Mode::InTable;
                    self.mode_in_table(Token::Text(s));
                } else {
                    self.parse_errors += 1;
                }
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "html" => {
                        self.foster = false;
                        self.mode_in_body(Token::StartTag(tag));
                    }
                    "col" => {
                        self.insert_element_for(&tag, Namespace::Html, false);
                    }
                    "template" => self.mode_in_head(Token::StartTag(tag)),
                    "caption" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => {
                        self.leave_colgroup_and_reprocess(Token::StartTag(tag))
                    }
                    _ => self.leave_colgroup_and_reprocess(Token::StartTag(tag)),
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "colgroup" => {
                        if self.current_is("colgroup") {
                            self.stack.pop();
                            self.mode = Mode::InTable;
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "col" => {
                        if self.current_is("col") {
                            self.stack.pop();
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "caption" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
                    | "table" => self.leave_colgroup_and_reprocess(Token::EndTag(tag)),
                    _ => self.leave_colgroup_and_reprocess(Token::EndTag(tag)),
                }
            }
        }
    }

    fn leave_colgroup_and_reprocess(&mut self, token: Token) {
        if self.has_in_table_scope("colgroup") {
            self.pop_until("colgroup");
            self.mode = Mode::InTable;
            self.mode_in_table(token);
        } else {
            self.parse_errors += 1;
        }
    }

    fn mode_in_table_body(&mut self, token: Token) {
        match token {
            Token::Text(s) => self.mode_in_table(Token::Text(s)),
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "tr" => {
                        self.clear_stack_back_to_table_body_context();
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.mode = Mode::InRow;
                    }
                    "td" | "th" => {
                        self.parse_errors += 1;
                        self.clear_stack_back_to_table_body_context();
                        let tr = self.dom.create_element(Namespace::Html, String::from("tr"), Vec::new());
                        let cur = self.current_node();
                        self.dom.append(cur, tr);
                        self.stack.push(tr);
                        self.mode = Mode::InRow;
                        self.mode_in_row(Token::StartTag(tag));
                    }
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" => {
                        self.leave_table_body_and_reprocess(Token::StartTag(tag))
                    }
                    _ => self.mode_in_table(Token::StartTag(tag)),
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "tbody" | "tfoot" | "thead" => {
                        if self.has_in_table_scope(&name) {
                            self.clear_stack_back_to_table_body_context();
                            if !self.current_is(&name) {
                                self.parse_errors += 1;
                            }
                            self.pop_until(&name);
                            self.mode = Mode::InTable;
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "table" => self.mode_in_table(Token::EndTag(tag)),
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" | "tr" => {
                        self.parse_errors += 1
                    }
                    _ => self.mode_in_table(Token::EndTag(tag)),
                }
            }
        }
    }

    fn leave_table_body_and_reprocess(&mut self, token: Token) {
        let has_body = ["tbody", "tfoot", "thead"]
            .iter()
            .any(|n| self.has_in_table_scope(n));
        if has_body {
            self.clear_stack_back_to_table_body_context();
            if let Some(top) = self.stack.last().copied() {
                let name = self.dom.element_name(top).unwrap_or("").to_string();
                if matches!(name.as_str(), "tbody" | "tfoot" | "thead") {
                    self.stack.pop();
                }
            }
            self.mode = Mode::InTable;
            self.mode_in_table(token);
        } else {
            self.parse_errors += 1;
        }
    }

    fn mode_in_row(&mut self, token: Token) {
        match token {
            Token::Text(s) => self.mode_in_table(Token::Text(s)),
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "th" | "td" => {
                        self.clear_stack_back_to_table_row_context();
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.mode = Mode::InCell;
                        self.afe.push(AfeEntry { element: None });
                    }
                    "tr" => self.leave_row_and_reprocess(Token::StartTag(tag)),
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" => {
                        self.leave_row_and_reprocess(Token::StartTag(tag))
                    }
                    _ => self.mode_in_table(Token::StartTag(tag)),
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "tr" => {
                        if self.has_in_table_scope("tr") {
                            self.clear_stack_back_to_table_row_context();
                            if !self.current_is("tr") {
                                self.parse_errors += 1;
                            }
                            self.pop_until("tr");
                            self.mode = Mode::InTableBody;
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "table" => self.leave_row_and_reprocess(Token::EndTag(tag)),
                    "tbody" | "tfoot" | "thead" => self.leave_row_and_reprocess(Token::EndTag(tag)),
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" => {
                        self.parse_errors += 1
                    }
                    _ => self.mode_in_table(Token::EndTag(tag)),
                }
            }
        }
    }

    fn leave_row_and_reprocess(&mut self, token: Token) {
        if self.has_in_table_scope("tr") {
            self.clear_stack_back_to_table_row_context();
            if !self.current_is("tr") {
                self.parse_errors += 1;
            }
            self.pop_until("tr");
            self.mode = Mode::InTableBody;
            self.mode_in_table_body(token);
        } else {
            self.parse_errors += 1;
        }
    }

    fn mode_in_cell(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                self.foster = false;
                self.mode_in_body(Token::Text(s));
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th"
                    | "thead" | "tr" => {
                        if self.cell_in_table_scope() {
                            self.close_cell();
                            self.mode = Mode::InRow;
                            self.mode_in_row(Token::StartTag(tag));
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    _ => {
                        self.foster = false;
                        self.mode_in_body(Token::StartTag(tag));
                    }
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "td" | "th" => {
                        if self.has_in_table_scope(&name) {
                            self.generate_implied_end_tags(&[name.as_str()]);
                            if !self.current_is(&name) {
                                self.parse_errors += 1;
                            }
                            self.pop_until(&name);
                            self.clear_afe_to_marker();
                            self.mode = Mode::InRow;
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "body" | "caption" | "col" | "colgroup" | "html" => self.parse_errors += 1,
                    "tbody" | "tfoot" | "thead" | "tr" => {
                        if self.cell_in_table_scope() {
                            self.close_cell();
                            self.mode = Mode::InRow;
                            self.mode_in_row(Token::EndTag(tag));
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    _ => {
                        self.foster = false;
                        self.mode_in_body(Token::EndTag(tag));
                    }
                }
            }
        }
    }

    fn cell_in_table_scope(&self) -> bool {
        self.has_in_table_scope("td") || self.has_in_table_scope("th")
    }

    fn close_cell(&mut self) {
        let name = if self.has_in_table_scope("td") { "td" } else { "th" };
        self.generate_implied_end_tags(&[name]);
        if !self.current_is(name) {
            self.parse_errors += 1;
        }
        self.pop_until(name);
        self.clear_afe_to_marker();
    }

    // ------------------------------------------------------------------
    // select
    // ------------------------------------------------------------------

    fn mode_in_select(&mut self, token: Token) {
        match token {
            Token::Text(s) => self.insert_text_run(&s),
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "html" => self.mode_in_body(Token::StartTag(tag)),
                    "option" => {
                        if self.current_is("option") {
                            self.stack.pop();
                        }
                        self.insert_element_for(&tag, Namespace::Html, true);
                    }
                    "optgroup" => {
                        if self.current_is("option") {
                            self.stack.pop();
                        }
                        if self.current_is("optgroup") {
                            self.stack.pop();
                        }
                        self.insert_element_for(&tag, Namespace::Html, true);
                    }
                    "select" => {
                        self.parse_errors += 1;
                        if self.has_in_select_scope("select") {
                            self.pop_until("select");
                            self.reset_insertion_mode();
                            self.process(Token::StartTag(tag));
                        }
                    }
                    "input" | "keygen" | "textarea" => {
                        self.parse_errors += 1;
                        // ignored while a select is open
                    }
                    "script" | "template" => self.mode_in_head(Token::StartTag(tag)),
                    _ => self.parse_errors += 1,
                }
            }
            Token::EndTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "optgroup" => {
                        if self.current_is("option") && self.stack.len() > 2 {
                            // pop the option if an optgroup sits right below
                            if self.is_element_named(self.stack[self.stack.len() - 2], "optgroup") {
                                self.stack.pop();
                            }
                        }
                        if self.current_is("optgroup") {
                            self.stack.pop();
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "option" => {
                        if self.current_is("option") {
                            self.stack.pop();
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    "select" => {
                        if self.has_in_select_scope("select") {
                            self.pop_until("select");
                            self.reset_insertion_mode();
                        } else {
                            self.parse_errors += 1;
                        }
                    }
                    _ => self.parse_errors += 1,
                }
            }
        }
    }

    fn mode_in_select_in_table(&mut self, token: Token) {
        let name = match &token {
            Token::StartTag(t) => Some(t.name.clone()),
            Token::EndTag(t) => Some(t.name.clone()),
            _ => None,
        };
        let name = match name {
            Some(n) => n,
            None => return self.mode_in_select(token),
        };
        match name.as_str() {
            "option" | "optgroup" | "select" => self.mode_in_select(token),
            "caption" | "table" | "tbody" | "tfoot" | "thead" | "tr" | "td" | "th" => {
                if token_is_end_tag(&token) && self.has_in_table_scope(&name) {
                    self.pop_until("select");
                    self.reset_insertion_mode();
                    self.process(token);
                } else if !token_is_end_tag(&token) {
                    self.parse_errors += 1;
                } else {
                    self.parse_errors += 1;
                }
            }
            _ => self.mode_in_select(token),
        }
    }

    // ------------------------------------------------------------------
    // after body & frameset family
    // ------------------------------------------------------------------

    fn mode_after_body(&mut self, token: Token) {
        match token {
            Token::Comment(c) => {
                let html = self.stack[0];
                self.insert_comment_into(html, c);
            }
            Token::Text(_) | Token::Doctype(_) => {
                self.parse_errors += 1;
                self.foster = false;
                self.mode_in_body(token);
            }
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                if tag.name == "html" {
                    self.foster = false;
                    self.mode_in_body(Token::StartTag(tag));
                } else {
                    self.parse_errors += 1;
                    self.foster = false;
                    self.mode_in_body(Token::StartTag(tag));
                }
            }
            Token::EndTag(tag) => {
                if tag.name == "html" {
                    self.mode = Mode::AfterAfterBody;
                } else {
                    self.parse_errors += 1;
                    self.foster = false;
                    self.mode_in_body(Token::EndTag(tag));
                }
            }
        }
    }

    fn mode_in_frameset(&mut self, token: Token) {
        match token {
            Token::Text(s) => {
                if s.chars().all(is_ws_char) {
                    self.insert_text_run(&s);
                } else {
                    self.parse_errors += 1;
                }
            }
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                let name = tag.name.clone();
                match name.as_str() {
                    "html" => self.mode_in_body(Token::StartTag(tag)),
                    "frameset" => {
                        self.parse_errors += 1;
                        let cur = self.current_node();
                        self.dom.merge_attributes(cur, &tag.attrs);
                    }
                    "frame" => {
                        self.insert_element_for(&tag, Namespace::Html, false);
                    }
                    "noframes" => self.mode_in_head(Token::StartTag(tag)),
                    _ => self.parse_errors += 1,
                }
            }
            Token::EndTag(tag) => {
                if tag.name == "frameset" {
                    if self.current_is("html") {
                        self.parse_errors += 1;
                    } else {
                        self.stack.pop();
                        self.mode = Mode::AfterFrameset;
                    }
                } else if tag.name == "html" {
                    self.mode = Mode::AfterAfterHead;
                } else {
                    self.parse_errors += 1;
                }
            }
        }
    }

    fn mode_after_frameset(&mut self, token: Token) {
        match token {
            Token::Text(_) => self.parse_errors += 1,
            Token::Comment(c) => self.insert_comment_current(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                if tag.name == "html" {
                    self.mode_in_body(Token::StartTag(tag));
                } else if tag.name == "noframes" {
                    self.mode_in_head(Token::StartTag(tag));
                } else {
                    self.parse_errors += 1;
                }
            }
            Token::EndTag(tag) => {
                if tag.name == "html" {
                    self.mode = Mode::AfterAfterFrameset;
                } else {
                    self.parse_errors += 1;
                }
            }
        }
    }

    fn mode_after_after_body(&mut self, token: Token) {
        match token {
            Token::Comment(c) => self.insert_comment_into_document(c),
            Token::Doctype(_) => {
                self.parse_errors += 1;
                self.foster = false;
                self.mode_in_body(Token::Doctype(DoctypeToken::default()));
            }
            Token::Text(_) | Token::Eof => {
                if matches!(token, Token::Eof) {
                    self.done = true;
                } else {
                    self.parse_errors += 1;
                    self.foster = false;
                    self.mode_in_body(token);
                }
            }
            Token::StartTag(tag) => {
                if tag.name == "html" {
                    self.foster = false;
                    self.mode_in_body(Token::StartTag(tag));
                } else {
                    self.parse_errors += 1;
                    self.foster = false;
                    self.mode_in_body(Token::StartTag(tag));
                }
            }
            Token::EndTag(tag) => {
                self.parse_errors += 1;
                self.foster = false;
                self.mode_in_body(Token::EndTag(tag));
            }
        }
    }

    fn mode_after_after_head(&mut self, token: Token) {
        match token {
            Token::Comment(c) => self.insert_comment_into_document(c),
            Token::Doctype(_) => self.parse_errors += 1,
            Token::Text(s) => {
                self.foster = false;
                self.mode_in_body(Token::Text(s));
            }
            Token::Eof => self.done = true,
            Token::StartTag(tag) => {
                if tag.name == "html" {
                    self.foster = false;
                    self.mode_in_body(Token::StartTag(tag));
                } else if tag.name == "frameset" {
                    self.parse_errors += 1;
                    if self.frameset_ok
                        && self.stack.len() > 1
                        && self.is_element_named(self.stack[1], "body")
                    {
                        self.pop_until("body");
                        self.insert_element_for(&tag, Namespace::Html, true);
                        self.mode = Mode::InFrameset;
                        self.frameset_ok = false;
                    }
                } else {
                    self.foster = false;
                    self.mode_in_body(Token::StartTag(tag));
                }
            }
            Token::EndTag(_) => {
                self.parse_errors += 1;
                self.foster = false;
                self.mode_in_body(token);
            }
        }
    }

    fn mode_after_after_frameset(&mut self, token: Token) {
        match token {
            Token::Comment(c) => self.insert_comment_into_document(c),
            Token::Doctype(_) | Token::Text(_) | Token::StartTag(_) | Token::EndTag(_) => {
                self.parse_errors += 1
            }
            Token::Eof => self.done = true,
        }
    }
}

fn token_is_end_tag(token: &Token) -> bool {
    matches!(token, Token::EndTag(_))
}
