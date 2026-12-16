//! Crystal DOM — the arena-backed document tree shared by every Crystal crate.
//!
//! Design notes:
//! * Nodes live in a flat `Vec<Node>` arena; a `NodeId` is an index into it.
//!   This avoids `Rc<RefCell<...>>` borrow-panics and makes traversal cheap
//!   and cache friendly (matters for layout in later phases).
//! * `Document` is always node 0. The parser appends nodes monotonically, so
//!   ids double as creation order.
//! * The tree API (`append`, `insert_before`, `detach`) moves nodes instead of
//!   copying them; detached nodes stay alive in the arena but unreferenced.
#![forbid(unsafe_code)]

use std::fmt::Write as _;

/// A handle to a node inside a [`Dom`]. Cheap to copy, orderable, hashable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

impl NodeId {
    #[inline]
    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

/// Which markup vocabulary an element belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Namespace {
    Html,
    Svg,
    MathMl,
}

impl Namespace {
    pub fn as_str(self) -> &'static str {
        match self {
            Namespace::Html => "html",
            Namespace::Svg => "svg",
            Namespace::MathMl => "mathml",
        }
    }
}

/// One attribute (the parser lowercases HTML element names and attribute names).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
}

/// Payload of an element node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementData {
    pub namespace: Namespace,
    pub name: String,
    pub attributes: Vec<Attribute>,
}

impl ElementData {
    /// Attribute lookup: exact match first (SVG attrs like `viewBox` are
    /// case-sensitive), then ASCII case-insensitive fallback (HTML attrs).
    pub fn attr(&self, name: &str) -> Option<&str> {
        if let Some(a) = self.attributes.iter().find(|a| a.name == name) {
            return Some(a.value.as_str());
        }
        self.attributes
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .map(|a| a.value.as_str())
    }

    pub fn id(&self) -> Option<&str> {
        self.attr("id")
    }

    pub fn class_list(&self) -> impl Iterator<Item = &str> {
        self.attr("class").unwrap_or("").split_whitespace()
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.class_list().any(|c| c == class)
    }
}

/// Payload of any node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeData {
    Document,
    Doctype {
        name: Option<String>,
        public_id: Option<String>,
        system_id: Option<String>,
    },
    Element(ElementData),
    Text(String),
    Comment(String),
}

/// A node: its payload plus its links into the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub data: NodeData,
}

/// The document tree arena.
#[derive(Debug, Clone)]
pub struct Dom {
    nodes: Vec<Node>,
}

impl Default for Dom {
    fn default() -> Self {
        Self::new()
    }
}

impl Dom {
    /// A fresh tree containing only the `#document` node.
    pub fn new() -> Self {
        Dom {
            nodes: vec![Node {
                parent: None,
                children: Vec::new(),
                data: NodeData::Document,
            }],
        }
    }

    pub fn document(&self) -> NodeId {
        NodeId(0)
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn get(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    pub fn data(&self, id: NodeId) -> &NodeData {
        &self.nodes[id.index()].data
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes[id.index()].parent
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.nodes[id.index()].children
    }

    pub fn child_count(&self, id: NodeId) -> usize {
        self.nodes[id.index()].children.len()
    }

    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        self.nodes[id.index()].children.first().copied()
    }

    pub fn last_child(&self, id: NodeId) -> Option<NodeId> {
        self.nodes[id.index()].children.last().copied()
    }

    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        let p = self.parent(id)?;
        let ch = self.children(p);
        let i = ch.iter().position(|&c| c == id)?;
        ch.get(i + 1).copied()
    }

    pub fn prev_sibling(&self, id: NodeId) -> Option<NodeId> {
        let p = self.parent(id)?;
        let ch = self.children(p);
        let i = ch.iter().position(|&c| c == id)?;
        if i == 0 {
            None
        } else {
            Some(ch[i - 1])
        }
    }

    pub fn is_element(&self, id: NodeId) -> bool {
        matches!(self.nodes[id.index()].data, NodeData::Element(_))
    }

    pub fn is_text(&self, id: NodeId) -> bool {
        matches!(self.nodes[id.index()].data, NodeData::Text(_))
    }

    pub fn element_name(&self, id: NodeId) -> Option<&str> {
        match &self.nodes[id.index()].data {
            NodeData::Element(e) => Some(e.name.as_str()),
            _ => None,
        }
    }

    pub fn element_data(&self, id: NodeId) -> Option<&ElementData> {
        match &self.nodes[id.index()].data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn text(&self, id: NodeId) -> Option<&str> {
        match &self.nodes[id.index()].data {
            NodeData::Text(t) => Some(t.as_str()),
            _ => None,
        }
    }

    // ----- node creation ----------------------------------------------------

    pub fn create_element(&mut self, namespace: Namespace, name: String, attrs: Vec<Attribute>) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            parent: None,
            children: Vec::new(),
            data: NodeData::Element(ElementData {
                namespace,
                name,
                attributes: attrs,
            }),
        });
        id
    }

    pub fn create_text(&mut self, text: String) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            parent: None,
            children: Vec::new(),
            data: NodeData::Text(text),
        });
        id
    }

    pub fn create_comment(&mut self, comment: String) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            parent: None,
            children: Vec::new(),
            data: NodeData::Comment(comment),
        });
        id
    }

    pub fn create_doctype(
        &mut self,
        name: Option<String>,
        public_id: Option<String>,
        system_id: Option<String>,
    ) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            parent: None,
            children: Vec::new(),
            data: NodeData::Doctype {
                name,
                public_id,
                system_id,
            },
        });
        id
    }

    // ----- tree surgery -------------------------------------------------------

    /// Move `child` so it becomes the last child of `parent`.
    pub fn append(&mut self, parent: NodeId, child: NodeId) {
        debug_assert_ne!(parent, child, "cannot append a node to itself");
        self.detach(child);
        self.nodes[parent.index()].children.push(child);
        self.nodes[child.index()].parent = Some(parent);
    }

    /// Move `child` so it sits directly before `reference` under `parent`.
    /// If `reference` is not a child of `parent`, the child is appended.
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, reference: NodeId) {
        debug_assert_ne!(parent, child, "cannot insert a node into itself");
        self.detach(child);
        let pos = self.nodes[parent.index()]
            .children
            .iter()
            .position(|&c| c == reference)
            .unwrap_or(self.nodes[parent.index()].children.len());
        self.nodes[parent.index()].children.insert(pos, child);
        self.nodes[child.index()].parent = Some(parent);
    }

    /// Unlink `id` from its parent (if any).
    pub fn detach(&mut self, id: NodeId) {
        if let Some(p) = self.nodes[id.index()].parent.take() {
            self.nodes[p.index()].children.retain(|&c| c != id);
        }
    }

    /// Append `s` to an existing text node (keeps adjacent runs merged).
    pub fn append_to_text(&mut self, id: NodeId, s: &str) {
        if let NodeData::Text(t) = &mut self.nodes[id.index()].data {
            t.push_str(s);
        }
    }

    /// A new element with the same namespace, name and attributes as `id`
    /// (no children). Used by the tree builder's formatting-element logic.
    pub fn clone_element(&mut self, id: NodeId) -> NodeId {
        match &self.nodes[id.index()].data {
            NodeData::Element(e) => {
                self.create_element(e.namespace, e.name.clone(), e.attributes.clone())
            }
            _ => panic!("clone_element called on a non-element node"),
        }
    }

    /// Add attributes that are not present yet (the HTML "merge attributes"
    /// rule for a repeated `<html>`/`<body>` start tag).
    pub fn merge_attributes(&mut self, id: NodeId, attrs: &[Attribute]) {
        let existing: Vec<String> = match &self.nodes[id.index()].data {
            NodeData::Element(e) => e.attributes.iter().map(|a| a.name.clone()).collect(),
            _ => return,
        };
        for a in attrs {
            let present = existing
                .iter()
                .any(|n| n == &a.name || n.eq_ignore_ascii_case(&a.name));
            if !present {
                if let NodeData::Element(e) = &mut self.nodes[id.index()].data {
                    e.attributes.push(a.clone());
                }
            }
        }
    }

    // ----- traversal ------------------------------------------------------------

    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut cur = self.parent(id);
        std::iter::from_fn(move || {
            let n = cur?;
            cur = self.parent(n);
            Some(n)
        })
    }

    /// Pre-order descendants of `start` (excluding `start` itself).
    pub fn descendants(&self, start: NodeId) -> Descendants<'_> {
        let mut stack: Vec<NodeId> = self.nodes[start.index()].children.clone();
        stack.reverse();
        Descendants { dom: self, stack }
    }

    pub fn find_element_by_id(&self, wanted: &str) -> Option<NodeId> {
        self.descendants(self.document())
            .find(|&n| self.element_data(n).and_then(|e| e.id()) == Some(wanted))
    }

    pub fn elements_by_tag_name(&self, name: &str) -> Vec<NodeId> {
        self.descendants(self.document())
            .filter(|&n| self.element_name(n) == Some(name))
            .collect()
    }

    pub fn count_elements(&self) -> usize {
        self.descendants(self.document())
            .filter(|&n| self.is_element(n))
            .count()
    }

    pub fn count_by_tag_name(&self, name: &str) -> usize {
        self.elements_by_tag_name(name).len()
    }

    pub fn count_by_type(&self, want: &NodeData) -> usize {
        self.descendants(self.document())
            .filter(|&n| {
                std::mem::discriminant(self.data(n)) == std::mem::discriminant(want)
            })
            .count()
    }

    /// Concatenated text of `start` itself and all its descendants.
    pub fn text_content(&self, start: NodeId) -> String {
        let mut out = String::new();
        if let NodeData::Text(t) = self.data(start) {
            out.push_str(t);
        }
        for d in self.descendants(start) {
            if let NodeData::Text(t) = self.data(d) {
                out.push_str(t);
            }
        }
        out
    }

    // ----- debug printing ---------------------------------------------------------

    /// Pretty-print the whole document, one node per line, with indentation.
    pub fn print_to_string(&self, opts: &PrintOptions) -> String {
        let mut out = String::new();
        self.print_node(self.document(), 0, &mut out, opts);
        out
    }

    fn print_node(&self, id: NodeId, depth: usize, out: &mut String, opts: &PrintOptions) {
        let indent = "  ".repeat(depth);
        if depth > opts.max_depth {
            let _ = writeln!(out, "{}... (deeper content elided)", indent);
            return;
        }
        let node = &self.nodes[id.index()];
        match &node.data {
            NodeData::Document => {
                let _ = writeln!(out, "{}#document", indent);
            }
            NodeData::Doctype { name, public_id, system_id } => {
                let n = name.clone().unwrap_or_default();
                if public_id.is_some() || system_id.is_some() {
                    let _ = writeln!(
                        out,
                        "{}<!DOCTYPE {} PUBLIC \"{}\" \"{}\">",
                        indent,
                        n,
                        public_id.clone().unwrap_or_default(),
                        system_id.clone().unwrap_or_default()
                    );
                } else {
                    let _ = writeln!(out, "{}<!DOCTYPE {}>", indent, n);
                }
            }
            NodeData::Element(e) => {
                let mut attrs = String::new();
                for a in &e.attributes {
                    let _ = write!(attrs, " {}=\"{}\"", a.name, a.value.replace('"', "&quot;"));
                }
                let _ = writeln!(out, "{}<{}{}>", indent, e.name, attrs);
            }
            NodeData::Text(t) => {
                if opts.skip_whitespace_only_text && t.trim().is_empty() {
                    return;
                }
                let _ = writeln!(out, "{}#text {:?}", indent, truncate_text(t, opts.max_text_len));
            }
            NodeData::Comment(c) => {
                let _ = writeln!(out, "{}#comment {:?}", indent, truncate_text(c, opts.max_text_len));
            }
        }
        for &c in &node.children {
            self.print_node(c, depth + 1, out, opts);
        }
    }
}

fn truncate_text(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{}...", cut)
}

/// Options for the debug pretty-printer.
#[derive(Debug, Clone)]
pub struct PrintOptions {
    /// Maximum characters of a text/comment payload to print.
    pub max_text_len: usize,
    /// Hide text nodes that consist only of whitespace (tree-structure noise).
    pub skip_whitespace_only_text: bool,
    /// Maximum indentation depth to print.
    pub max_depth: usize,
}

impl Default for PrintOptions {
    fn default() -> Self {
        PrintOptions {
            max_text_len: 72,
            skip_whitespace_only_text: true,
            max_depth: 64,
        }
    }
}

/// Pre-order iterator over the descendants of a node.
pub struct Descendants<'a> {
    dom: &'a Dom,
    stack: Vec<NodeId>,
}

impl<'a> Iterator for Descendants<'a> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let id = self.stack.pop()?;
        let mut kids = self.dom.children(id).to_vec();
        kids.reverse();
        self.stack.extend(kids);
        Some(id)
    }
}
