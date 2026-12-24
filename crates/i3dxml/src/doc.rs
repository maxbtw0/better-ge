//! Lossless i3d XML document: parse -> write gives the identical bytes.
//!
//! Port of `research/i3dxml/doc.py`. The tree is an arena (`Vec<Node>`, addressed by [`NodeId`]);
//! every element keeps its attributes in order with raw (still escaped) values plus the exact formatting
//! ("trivia": whitespace before each attribute, around `=`, quote char, whitespace before `>`/`/>`).
//! Everything between tags (whitespace, comments, CDATA, PIs) is kept as text nodes.
//!
//! All strings live in one buffer (`buf`): the original text followed by text appended by edits, so a node
//! only stores `u32` spans. Edits never touch untouched bytes; edited/new parts get GE's canonical format.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use crate::canonical::{NEVER_SELFCLOSE, SPACE_BEFORE_GT, SPACE_BEFORE_SLASH, TOP_NEWLINES};
use crate::escape::{escape_quoted, unescape};
use crate::{attr_order, latin1};

/// Index of a node in a [`Document`]'s arena. Stable for the document's lifetime (ids are never reused).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// Inverse of [`index`](Self::index) (for bindings / serialized ids). Using an id that was never
    /// handed out by the document panics or returns garbage in queries.
    pub fn from_index(index: usize) -> NodeId {
        NodeId(u32::try_from(index).expect("node index fits u32"))
    }
}

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, Default)]
struct Span {
    s: u32,
    e: u32,
}

#[derive(Clone, Copy, Debug)]
struct Attr {
    ws: Span,
    name: Span,
    eq: Span,
    value: Span,
    quote: u8,
}

#[derive(Clone, Debug)]
struct Element {
    tag: Span,
    attrs: Vec<Attr>,
    children: Vec<NodeId>,
    /// whitespace before `>` / `/>`
    tail_ws: Span,
    selfclose: bool,
}

#[derive(Clone, Debug)]
enum Kind {
    Element(Element),
    Text(Span),
    Free,
}

#[derive(Clone, Debug)]
struct Node {
    parent: u32,
    kind: Kind,
}

/// Opaque copy of one arena slot (element, text node or free slot), for exact undo/redo:
/// snapshot the slots an edit touches with [`Document::raw_node`] and write them back with
/// [`Document::restore_raw_node`]. Spans stay valid because the string buffer is append-only.
/// `RawNode::default()` is a free (dead) slot.
#[derive(Clone, Debug)]
pub struct RawNode(Node);

impl Default for RawNode {
    fn default() -> Self {
        RawNode(Node { parent: NONE, kind: Kind::Free })
    }
}

/// Parse error with byte position in the (decoded) text.
#[derive(Debug, Clone)]
pub struct ParseError {
    pub pos: usize,
    pub msg: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "i3d xml parse error at {}: {}", self.pos, self.msg)
    }
}
impl std::error::Error for ParseError {}

/// Error from a tree edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    NotAnElement,
    /// the node was removed
    Removed,
    /// the child is still attached somewhere (detach it first or use `move_node`)
    Attached,
    IsRoot,
    /// inserting would make a node its own ancestor
    Cycle,
    IndexOutOfRange,
    /// the element holds other elements, not just text
    HasChildren,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}
impl std::error::Error for EditError {}

/// Lossless i3d document.
#[derive(Clone)]
pub struct Document {
    buf: String,
    nodes: Vec<Node>,
    prolog: Vec<Span>,
    epilog: Vec<Span>,
    root: NodeId,
    elements: usize,
    /// Einrückung pro Ebene für neu eingefügte Elemente (GE-i3d: zwei Leerzeichen).
    indent_unit: String,
    encoding: Encoding,
}

/// How [`Document::to_bytes`] writes characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    /// iso-8859-1 as in every i3d, other characters are an error.
    #[default]
    Latin1,
    /// iso-8859-1, other characters become character references.
    Latin1Escaped,
    Utf8,
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn find(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    if from > b.len() {
        return None;
    }
    let first = pat[0];
    let mut i = from;
    while let Some(off) = b[i..].iter().position(|&c| c == first) {
        let j = i + off;
        if b[j..].starts_with(pat) {
            return Some(j);
        }
        i = j + 1;
    }
    None
}

/// Escapes quotes, `<` and bare `&` in the values of `<Attribute …/>` lines; `None` if there are none.
fn escape_user_attributes(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 1024);
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let value = line.trim_start().starts_with("<Attribute ").then(|| {
            let start = line.find(" value=\"")? + 8;
            let end = line.rfind("\"/>").filter(|&e| e >= start)?;
            Some((start, end))
        });
        let Some((start, end)) = value.flatten().filter(|&(a, b)| line[a..b].contains(['"', '<', '&'])) else {
            out.push_str(line);
            continue;
        };
        out.push_str(&line[..start]);
        let raw = &line[start..end];
        for (i, c) in raw.char_indices() {
            let entity = || ["&quot;", "&amp;", "&lt;", "&gt;", "&apos;", "&#"].iter().any(|e| raw[i..].starts_with(e));
            match c {
                '"' => out.push_str("&quot;"),
                '<' => out.push_str("&lt;"),
                '&' if !entity() => out.push_str("&amp;"),
                c => {
                    out.push(c);
                    continue;
                }
            }
            changed = true;
        }
        out.push_str(&line[end..]);
    }
    changed.then_some(out)
}

impl Document {
    // ------------------------------------------------------------------ IO

    /// Parse decoded text (lossless).
    pub fn parse(text: impl Into<String>) -> Result<Document, ParseError> {
        let buf: String = text.into();
        if buf.len() >= NONE as usize {
            return Err(ParseError { pos: 0, msg: "document too large (>4 GiB)".into() });
        }
        let mut doc = Document {
            buf,
            nodes: Vec::new(),
            prolog: Vec::new(),
            epilog: Vec::new(),
            root: NodeId(NONE),
            elements: 0,
            indent_unit: "  ".into(),
            encoding: Encoding::default(),
        };
        doc.parse_tokens()?;
        Ok(doc)
    }

    /// Parse raw file bytes (iso-8859-1: every byte is one char).
    ///
    /// GE 10.0.14 writes user attribute values without escaping, so a value containing quotes makes the file it
    /// saves malformed. Such values are escaped again; every other error is reported as is.
    pub fn from_bytes(bytes: &[u8]) -> Result<Document, ParseError> {
        let error = match Document::parse(latin1::decode(bytes)) {
            Ok(doc) => return Ok(doc),
            Err(e) => e,
        };
        match escape_user_attributes(&latin1::decode(bytes)) {
            Some(text) => Document::parse(text).map_err(|_| error),
            None => Err(error),
        }
    }

    /// Parse an XML file other than an i3d: UTF-8 if it is valid UTF-8 (for pure ASCII the declared encoding
    /// decides), iso-8859-1 otherwise. [`to_bytes`](Self::to_bytes) keeps the encoding.
    pub fn from_xml_bytes(bytes: &[u8]) -> Result<Document, ParseError> {
        let head = bytes[..bytes.len().min(100)].to_ascii_lowercase();
        let declared_latin1 = || find(&head, 0, b"iso-8859-1").is_some();
        let utf8 = std::str::from_utf8(bytes).ok().filter(|_| !(bytes.is_ascii() && declared_latin1()));
        let mut doc = match utf8 {
            Some(text) => Document::parse(text)?,
            None => Document::from_bytes(bytes)?,
        };
        doc.encoding = if utf8.is_some() { Encoding::Utf8 } else { Encoding::Latin1Escaped };
        Ok(doc)
    }

    pub fn load(path: impl AsRef<Path>) -> std::io::Result<Document> {
        let bytes = std::fs::read(path)?;
        Document::from_bytes(&bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// Einrückung pro Ebene für neu eingefügte Elemente (Standard: zwei Leerzeichen wie GE-i3ds).
    pub fn set_indent_unit(&mut self, unit: &str) {
        self.indent_unit = unit.to_string();
    }

    /// Einrückung einer Ebene, wie sie die Kinder des Wurzelelements verwenden (z. B. vier Leerzeichen oder Tab).
    pub fn detect_indent_unit(&self) -> Option<String> {
        let root = self.root;
        if root.0 == NONE {
            return None;
        }
        let kids = &self.el(root).children;
        kids.iter().enumerate().find_map(|(i, &c)| {
            let t = self.text(c)?;
            kids.get(i + 1).filter(|&&n| self.is_element(n))?;
            let line = t.rsplit('\n').next()?;
            (!line.is_empty() && line.chars().all(|ch| ch == ' ' || ch == '\t')).then(|| line.to_string())
        })
    }

    fn indent(&self, depth: usize) -> String {
        self.indent_unit.repeat(depth)
    }

    /// Lossless serialisation (decoded text).
    pub fn write(&self) -> String {
        let mut out = String::with_capacity(self.buf.len() + 64);
        for &s in &self.prolog {
            out.push_str(self.s(s));
        }
        if self.root.0 != NONE {
            self.write_el(self.root, &mut out);
        }
        for &s in &self.epilog {
            out.push_str(self.s(s));
        }
        out
    }

    /// Lossless serialisation in the encoding of the document. An i3d (iso-8859-1) fails if a char > U+00FF was set.
    pub fn to_bytes(&self) -> Result<Vec<u8>, latin1::EncodeError> {
        let text = self.write();
        match self.encoding {
            Encoding::Latin1 => latin1::encode(&text),
            Encoding::Utf8 => Ok(text.into_bytes()),
            Encoding::Latin1Escaped => {
                let mut bytes = Vec::with_capacity(text.len());
                for c in text.chars() {
                    match u8::try_from(c as u32) {
                        Ok(b) => bytes.push(b),
                        Err(_) => bytes.extend(format!("&#{};", c as u32).bytes()),
                    }
                }
                Ok(bytes)
            }
        }
    }

    pub fn save(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let bytes = self.to_bytes().map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, bytes)
    }

    fn write_el(&self, id: NodeId, out: &mut String) {
        let el = self.el(id);
        let tag = self.s(el.tag);
        out.push('<');
        out.push_str(tag);
        for a in &el.attrs {
            out.push_str(self.s(a.ws));
            out.push_str(self.s(a.name));
            out.push_str(self.s(a.eq));
            out.push(a.quote as char);
            out.push_str(self.s(a.value));
            out.push(a.quote as char);
        }
        out.push_str(self.s(el.tail_ws));
        if el.selfclose && el.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for &c in &el.children {
            match &self.nodes[c.index()].kind {
                Kind::Element(_) => self.write_el(c, out),
                Kind::Text(s) => out.push_str(self.s(*s)),
                Kind::Free => {}
            }
        }
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }

    // ------------------------------------------------------------------ parser

    fn parse_tokens(&mut self) -> Result<(), ParseError> {
        // Borrow-free scanning: take the buffer out while building nodes.
        let buf = std::mem::take(&mut self.buf);
        let res = self.scan(buf.as_bytes());
        self.buf = buf;
        res
    }

    fn scan(&mut self, b: &[u8]) -> Result<(), ParseError> {
        let err = |pos: usize, msg: &str| ParseError { pos, msg: msg.to_string() };
        let sp = |s: usize, e: usize| Span { s: s as u32, e: e as u32 };
        let mut stack: Vec<NodeId> = Vec::with_capacity(64);
        self.nodes.reserve(b.len() / 80);
        let mut i = 0;
        let n = b.len();
        while i < n {
            let start = i;
            let end; // token end (exclusive)
            if b[i] != b'<' {
                end = b[i..].iter().position(|&c| c == b'<').map_or(n, |o| i + o);
            } else if b[i..].starts_with(b"<?") {
                end = find(b, i + 2, b"?>").ok_or_else(|| err(i, "unterminated <?"))? + 2;
            } else if b[i..].starts_with(b"<!--") {
                end = find(b, i + 4, b"-->").ok_or_else(|| err(i, "unterminated comment"))? + 3;
            } else if b[i..].starts_with(b"<![CDATA[") {
                end = find(b, i + 9, b"]]>").ok_or_else(|| err(i, "unterminated CDATA"))? + 3;
            } else if b[i..].starts_with(b"<!DOCTYPE") {
                end = find(b, i + 9, b">").ok_or_else(|| err(i, "unterminated DOCTYPE"))? + 1;
            } else if b[i..].starts_with(b"</") {
                let gt = find(b, i + 2, b">").ok_or_else(|| err(i, "unterminated end tag"))?;
                // XML allows whitespace before the closing bracket.
                let name = b[i + 2..gt].trim_ascii_end();
                let top = stack.pop().ok_or_else(|| err(i, "end tag without open element"))?;
                let el = self.el_mut(top);
                el.selfclose = false;
                let t = el.tag;
                if name != &b[t.s as usize..t.e as usize] {
                    return Err(err(i, &format!(
                        "unexpected </{}> for <{}>",
                        String::from_utf8_lossy(name),
                        String::from_utf8_lossy(&b[t.s as usize..t.e as usize])
                    )));
                }
                i = gt + 1;
                continue;
            } else {
                // start tag (quote-aware: '>' may appear unescaped inside attribute values)
                let mut j = i + 1;
                while j < n && !is_ws(b[j]) && b[j] != b'/' && b[j] != b'>' {
                    j += 1;
                }
                if j == i + 1 || b[i + 1] == b'!' || b[i + 1] == b'?' {
                    return Err(err(i, "invalid markup '<'"));
                }
                let tag = sp(i + 1, j);
                let mut attrs = Vec::new();
                let (tail_ws, selfclose);
                loop {
                    let ws0 = j;
                    while j < n && is_ws(b[j]) {
                        j += 1;
                    }
                    if j >= n {
                        return Err(err(i, "unterminated start tag"));
                    }
                    if b[j] == b'>' {
                        tail_ws = sp(ws0, j);
                        selfclose = false;
                        j += 1;
                        break;
                    }
                    if b[j] == b'/' {
                        if b.get(j + 1) != Some(&b'>') {
                            return Err(err(j, "expected '/>'"));
                        }
                        tail_ws = sp(ws0, j);
                        selfclose = true;
                        j += 2;
                        break;
                    }
                    if j == ws0 {
                        return Err(err(j, "missing whitespace before attribute"));
                    }
                    let ns = j;
                    while j < n && !is_ws(b[j]) && b[j] != b'=' && b[j] != b'/' && b[j] != b'>' {
                        j += 1;
                    }
                    if j == ns {
                        return Err(err(j, "invalid attribute name"));
                    }
                    let ne = j;
                    while j < n && is_ws(b[j]) {
                        j += 1;
                    }
                    if b.get(j) != Some(&b'=') {
                        return Err(err(j, "expected '='"));
                    }
                    j += 1;
                    while j < n && is_ws(b[j]) {
                        j += 1;
                    }
                    let q = *b.get(j).ok_or_else(|| err(j, "unexpected end"))?;
                    if q != b'"' && q != b'\'' {
                        return Err(err(j, "expected quote"));
                    }
                    let vs = j + 1;
                    let ve = b[vs..].iter().position(|&c| c == q).map(|o| vs + o).ok_or_else(|| err(j, "unterminated attribute value"))?;
                    attrs.push(Attr { ws: sp(ws0, ns), name: sp(ns, ne), eq: sp(ne, j), value: sp(vs, ve), quote: q });
                    j = ve + 1;
                }
                let parent = stack.last().copied();
                let id = self.push(
                    parent,
                    Kind::Element(Element { tag, attrs, children: Vec::new(), tail_ws, selfclose }),
                );
                self.elements += 1;
                match parent {
                    Some(p) => self.el_mut(p).children.push(id),
                    None if self.root.0 == NONE => self.root = id,
                    None => return Err(err(i, "second root element")),
                }
                if !selfclose {
                    stack.push(id);
                }
                i = j;
                continue;
            }
            let span = sp(start, end);
            match stack.last().copied() {
                Some(p) => {
                    let id = self.push(Some(p), Kind::Text(span));
                    self.el_mut(p).children.push(id);
                }
                None if self.root.0 == NONE => self.prolog.push(span),
                None => self.epilog.push(span),
            }
            i = end;
        }
        if let Some(&top) = stack.last() {
            return Err(err(n, &format!("unclosed <{}>", self.tag_in(b, top))));
        }
        if self.root.0 == NONE {
            return Err(err(0, "no root element"));
        }
        Ok(())
    }

    fn tag_in(&self, b: &[u8], id: NodeId) -> String {
        let t = self.el(id).tag;
        String::from_utf8_lossy(&b[t.s as usize..t.e as usize]).into_owned()
    }

    // ------------------------------------------------------------------ internals

    #[inline]
    fn s(&self, sp: Span) -> &str {
        &self.buf[sp.s as usize..sp.e as usize]
    }

    fn intern(&mut self, s: &str) -> Span {
        let st = self.buf.len();
        self.buf.push_str(s);
        assert!(self.buf.len() < NONE as usize, "document buffer exceeds 4 GiB");
        Span { s: st as u32, e: self.buf.len() as u32 }
    }

    fn push(&mut self, parent: Option<NodeId>, kind: Kind) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node { parent: parent.map_or(NONE, |p| p.0), kind });
        id
    }

    fn el(&self, id: NodeId) -> &Element {
        match &self.nodes[id.index()].kind {
            Kind::Element(e) => e,
            _ => panic!("node {id:?} is not an element"),
        }
    }

    fn el_mut(&mut self, id: NodeId) -> &mut Element {
        match &mut self.nodes[id.index()].kind {
            Kind::Element(e) => e,
            _ => panic!("node {id:?} is not an element"),
        }
    }

    fn check_el(&self, id: NodeId) -> Result<(), EditError> {
        match self.nodes.get(id.index()).map(|n| &n.kind) {
            Some(Kind::Element(_)) => Ok(()),
            Some(Kind::Free) => Err(EditError::Removed),
            _ => Err(EditError::NotAnElement),
        }
    }

    // ------------------------------------------------------------------ queries

    pub fn root(&self) -> NodeId {
        self.root
    }

    /// Number of elements created by parsing plus by `create_element` (removed ones included).
    pub fn element_count(&self) -> usize {
        self.elements
    }

    /// Number of arena slots (elements, text nodes, free slots). Edits only ever append slots.
    pub fn slot_count(&self) -> usize {
        self.nodes.len()
    }

    /// Snapshot of slot `id` (see [`RawNode`]).
    pub fn raw_node(&self, id: NodeId) -> RawNode {
        RawNode(self.nodes[id.index()].clone())
    }

    /// Overwrite slot `id` with a snapshot taken from this document. Restoring every slot an edit
    /// touched (and freeing the slots it appended) undoes the edit byte-exactly. No consistency
    /// checks: the caller must restore a consistent set of slots.
    pub fn restore_raw_node(&mut self, id: NodeId, raw: RawNode) {
        self.nodes[id.index()] = raw.0;
    }

    /// Like [`restore_raw_node`](Self::restore_raw_node) for attribute-only edits: writes back the attributes of an
    /// element without allocating.
    pub fn restore_attrs(&mut self, id: NodeId, raw: &RawNode) {
        if let (Kind::Element(e), Kind::Element(old)) = (&mut self.nodes[id.index()].kind, &raw.0.kind) {
            e.attrs.clone_from(&old.attrs);
        }
    }

    /// Update a snapshot of the same element after an attribute-only edit without allocating.
    pub fn store_attrs(&self, id: NodeId, raw: &mut RawNode) {
        if let (Kind::Element(e), Kind::Element(old)) = (&self.nodes[id.index()].kind, &mut raw.0.kind) {
            old.attrs.clone_from(&e.attrs);
        }
    }

    /// Length of the append-only string buffer (see [`truncate_text`](Self::truncate_text)).
    pub fn text_len(&self) -> usize {
        self.buf.len()
    }

    /// Drop all strings interned since the buffer had length `len`, so repeated edits of the same values
    /// (dragging) do not grow the document. The caller must first have restored every slot edited since then
    /// and must not use snapshots taken in between.
    pub fn truncate_text(&mut self, len: usize) {
        self.buf.truncate(len);
    }

    pub fn is_element(&self, id: NodeId) -> bool {
        matches!(self.nodes.get(id.index()).map(|n| &n.kind), Some(Kind::Element(_)))
    }

    /// `true` if the node was removed (its id is dead).
    pub fn is_removed(&self, id: NodeId) -> bool {
        matches!(self.nodes.get(id.index()).map(|n| &n.kind), Some(Kind::Free) | None)
    }

    /// Raw content of a text node (whitespace, comment, CDATA, ...).
    pub fn text(&self, id: NodeId) -> Option<&str> {
        match &self.nodes.get(id.index())?.kind {
            Kind::Text(s) => Some(self.s(*s)),
            _ => None,
        }
    }

    /// Replace the contents of a text node with escaped character data.
    pub fn set_text(&mut self, id: NodeId, value: &str) {
        assert!(self.text(id).is_some(), "expected text node");
        let span = self.intern(&crate::escape(value));
        self.nodes[id.index()].kind = Kind::Text(span);
    }

    /// Replace a text node by raw markup (already escaped, or a whole CDATA section).
    pub(crate) fn set_raw_text(&mut self, id: NodeId, raw: &str) {
        let span = self.intern(raw);
        self.nodes[id.index()].kind = Kind::Text(span);
    }

    /// Append raw markup as last child node.
    pub(crate) fn push_raw_text(&mut self, parent: NodeId, raw: &str) {
        let span = self.intern(raw);
        let id = self.push(Some(parent), Kind::Text(span));
        let el = self.el_mut(parent);
        el.children.push(id);
        el.selfclose = false;
    }

    pub(crate) fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub fn tag(&self, id: NodeId) -> &str {
        self.s(self.el(id).tag)
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let p = self.nodes[id.index()].parent;
        (p != NONE).then_some(NodeId(p))
    }

    /// Number of ancestors (root = 0; a detached subtree root is also 0).
    pub fn depth(&self, id: NodeId) -> usize {
        let mut d = 0;
        let mut cur = self.nodes[id.index()].parent;
        while cur != NONE {
            d += 1;
            cur = self.nodes[cur as usize].parent;
        }
        d
    }

    /// All child nodes incl. text nodes, in document order.
    pub fn child_nodes(&self, id: NodeId) -> &[NodeId] {
        &self.el(id).children
    }

    /// Element children in document order.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.el(id).children.iter().copied().filter(move |&c| self.is_element(c))
    }

    /// First element child with `tag`.
    pub fn find(&self, id: NodeId, tag: &str) -> Option<NodeId> {
        self.children(id).find(|&c| self.tag(c) == tag)
    }

    /// Pre-order traversal of `id` and all element descendants.
    pub fn descendants(&self, id: NodeId) -> Descendants<'_> {
        Descendants { doc: self, stack: vec![id] }
    }

    /// Pre-order traversal of all elements of the document.
    pub fn iter(&self) -> Descendants<'_> {
        self.descendants(self.root)
    }

    /// All elements with `tag`, in document order.
    pub fn iter_tag<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = NodeId> + 'a {
        self.iter().filter(move |&e| self.tag(e) == tag)
    }

    /// Attributes as `(name, raw escaped value)` in stored order.
    pub fn attrs(&self, id: NodeId) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.el(id).attrs.iter().map(move |a| (self.s(a.name), self.s(a.value)))
    }

    /// Raw (still escaped) value of attribute `name`.
    pub fn get_raw(&self, id: NodeId, name: &str) -> Option<&str> {
        self.el(id).attrs.iter().find(|a| self.s(a.name) == name).map(|a| self.s(a.value))
    }

    /// Unescaped value of attribute `name`.
    pub fn get(&self, id: NodeId, name: &str) -> Option<Cow<'_, str>> {
        self.get_raw(id, name).map(unescape)
    }

    pub(crate) fn attr_quote(&self, id: NodeId, idx: usize) -> u8 {
        self.el(id).attrs[idx].quote
    }

    // ------------------------------------------------------------------ attribute edits

    /// Change or add an attribute (value is escaped). The existing attribute keeps its position and trivia;
    /// a new one is inserted at GE's canonical position (`attr_order_ge10.json`) as ` name="value"`.
    pub fn set(&mut self, id: NodeId, name: &str, value: &str) {
        let pos = self.el(id).attrs.iter().position(|a| self.s(a.name) == name);
        if let Some(i) = pos {
            let q = self.el(id).attrs[i].quote;
            let v = self.intern(&escape_quoted(value, q));
            self.el_mut(id).attrs[i].value = v;
            return;
        }
        let v = self.intern(&escape_quoted(value, b'"'));
        let n = self.intern(name);
        let ws = self.intern(" ");
        let eq = self.intern("=");
        let new = Attr { ws, name: n, eq, value: v, quote: b'"' };
        let tag = self.tag(id).to_string();
        let mut at = None;
        if let Some(r) = attr_order::rank(&tag, name) {
            at = self
                .el(id)
                .attrs
                .iter()
                .position(|a| attr_order::rank(&tag, self.s(a.name)).is_some_and(|ra| ra > r));
        }
        let el = self.el_mut(id);
        match at {
            Some(i) => el.attrs.insert(i, new),
            None => el.attrs.push(new),
        }
    }

    /// Remove attribute `name`; returns whether it existed.
    pub fn remove_attr(&mut self, id: NodeId, name: &str) -> bool {
        let pos = self.el(id).attrs.iter().position(|a| self.s(a.name) == name);
        match pos {
            Some(i) => {
                self.el_mut(id).attrs.remove(i);
                true
            }
            None => false,
        }
    }

    // ------------------------------------------------------------------ tree edits

    /// Text of an element (`<filename>x.i3d</filename>`), trimmed and unescaped; `None` if empty.
    pub fn element_text(&self, id: NodeId) -> Option<String> {
        let s: String = self.child_nodes(id).iter().filter_map(|&c| self.text(c)).collect();
        let s = crate::unescape(s.trim()).into_owned();
        (!s.is_empty()).then_some(s)
    }

    /// Create a detached, childless element (insert it with [`insert_child`](Self::insert_child)).
    pub fn create_element(&mut self, tag: &str) -> NodeId {
        let tag = self.intern(tag);
        let tail_ws = if SPACE_BEFORE_SLASH.contains(&self.s(tag)) { self.intern(" ") } else { Span::default() };
        self.elements += 1;
        self.push(None, Kind::Element(Element { tag, attrs: Vec::new(), children: Vec::new(), tail_ws, selfclose: true }))
    }

    /// Create a detached element with attributes in the given order (values unescaped).
    pub fn create_element_with(&mut self, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
        let id = self.create_element(tag);
        for (k, v) in attrs {
            let v = self.intern(&escape_quoted(v, b'"'));
            let ws = self.intern(" ");
            let n = self.intern(k);
            let eq = self.intern("=");
            self.el_mut(id).attrs.push(Attr { ws, name: n, eq, value: v, quote: b'"' });
        }
        id
    }

    /// Copy an element and its contents from another document as a detached subtree.
    pub fn copy_subtree(&mut self, source: &Document, root: NodeId) -> Result<NodeId, EditError> {
        source.check_el(root)?;
        Ok(self.copy_subtree_node(source, root, None))
    }

    fn copy_subtree_node(&mut self, source: &Document, id: NodeId, parent: Option<NodeId>) -> NodeId {
        let Kind::Element(el) = &source.nodes[id.index()].kind else {
            let text = self.intern(source.text(id).expect("live text node"));
            return self.push(parent, Kind::Text(text));
        };
        let tag = self.intern(source.s(el.tag));
        let tail_ws = self.intern(source.s(el.tail_ws));
        let attrs = el.attrs.iter().map(|a| Attr {
            ws: self.intern(source.s(a.ws)),
            name: self.intern(source.s(a.name)),
            eq: self.intern(source.s(a.eq)),
            value: self.intern(source.s(a.value)),
            quote: a.quote,
        }).collect();
        let copy = self.push(parent, Kind::Element(Element { tag, tail_ws, attrs, children: Vec::new(), selfclose: el.selfclose }));
        self.elements += 1;
        let children = el.children.iter().map(|&child| self.copy_subtree_node(source, child, Some(copy))).collect();
        self.el_mut(copy).children = children;
        copy
    }

    /// Insert the detached element `child` as `index`-th element child of `parent` (`index` counts elements
    /// only, `index == count` appends). Whitespace follows GE's canonical layout; the inserted subtree is
    /// re-indented for its new depth.
    pub fn insert_child(&mut self, parent: NodeId, index: usize, child: NodeId) -> Result<(), EditError> {
        self.insert_children(parent, index, &[child])
    }

    /// Insert a block of detached elements at the given element index, in slice order.
    pub fn insert_children(&mut self, parent: NodeId, index: usize, children: &[NodeId]) -> Result<(), EditError> {
        self.insert_children_at(parent, &children.iter().map(|&c| (index, c)).collect::<Vec<_>>())
    }

    /// Insert detached elements at several places in one pass. The element indices count the present children and
    /// must not decrease; entries with the same index keep their order.
    pub fn insert_children_at(&mut self, parent: NodeId, children: &[(usize, NodeId)]) -> Result<(), EditError> {
        self.check_el(parent)?;
        let mut unique = HashSet::new();
        for &(_, child) in children {
            self.check_el(child)?;
            if child == self.root {
                return Err(EditError::IsRoot);
            }
            if self.nodes[child.index()].parent != NONE {
                return Err(EditError::Attached);
            }
            if children.len() > 1 && !unique.insert(child) {
                return Err(EditError::Attached);
            }
            let mut cur = parent.0;
            while cur != NONE {
                if cur == child.0 {
                    return Err(EditError::Cycle);
                }
                cur = self.nodes[cur as usize].parent;
            }
        }
        let elem_pos: Vec<usize> = self
            .el(parent)
            .children
            .iter()
            .enumerate()
            .filter(|(_, &c)| self.is_element(c))
            .map(|(i, _)| i)
            .collect();
        if children.iter().any(|c| c.0 > elem_pos.len()) || !children.is_sorted_by_key(|c| c.0) {
            return Err(EditError::IndexOutOfRange);
        }
        if children.is_empty() {
            return Ok(());
        }
        let pd = self.depth(parent);
        let top = parent == self.root;
        let eol = self.eol_of(parent);
        if elem_pos.is_empty() && self.el(parent).children.iter().all(|&c| self.is_blank_text(c)) {
            // (re)open the parent: drop stale whitespace, add closing whitespace
            let close = if top { format!("{eol}{eol}") } else { format!("{eol}{}", self.indent(pd)) };
            let close = self.intern(&close);
            let tail = self.open_tail(parent);
            let old = std::mem::take(&mut self.el_mut(parent).children);
            for o in old {
                self.free(o);
            }
            let cid = self.push(Some(parent), Kind::Text(close));
            let el = self.el_mut(parent);
            el.children.push(cid);
            el.selfclose = false;
            el.tail_ws = tail;
        } else if self.el(parent).selfclose {
            let tail = self.open_tail(parent);
            let el = self.el_mut(parent);
            el.selfclose = false;
            el.tail_ws = tail;
        }
        let mut inserted = 0;
        let old = std::mem::take(&mut self.el_mut(parent).children);
        let mut all = Vec::with_capacity(old.len() + children.len() * 2);
        for &(index, child) in children {
            let pos = if index == 0 { 0 } else { elem_pos[index - 1] + 1 };
            // so far: `taken` old children and two entries per inserted one
            let taken = all.len() - inserted;
            all.extend_from_slice(&old[taken..pos]);
            let nl = if top { TOP_NEWLINES.iter().find(|(t, _)| *t == self.tag(child)).map_or(2, |x| x.1) } else { 1 };
            let ws = self.intern(&format!("{}{}", eol.repeat(nl), self.indent(pd + 1)));
            let wsid = self.push(Some(parent), Kind::Text(ws));
            all.extend([wsid, child]);
            inserted += 2;
            self.nodes[child.index()].parent = parent.0;
            self.reindent(child, pd + 1, &eol);
        }
        all.extend_from_slice(&old[all.len() - inserted..]);
        self.el_mut(parent).children = all;
        Ok(())
    }

    /// Append `child` as last element child of `parent`.
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), EditError> {
        let n = self.children(parent).count();
        self.insert_child(parent, n, child)
    }

    /// Detach a node (and its preceding whitespace) from its parent; the subtree stays alive and can be
    /// re-inserted. A parent left without children becomes self-closing (or `<Tag>\n</Tag>` for GE's
    /// always-open containers).
    pub fn detach(&mut self, id: NodeId) -> Result<(), EditError> {
        if self.is_removed(id) {
            return Err(EditError::Removed);
        }
        if id == self.root {
            return Err(EditError::IsRoot);
        }
        let p = self.nodes[id.index()].parent;
        if p == NONE {
            return Ok(());
        }
        let parent = NodeId(p);
        let kids = &self.el(parent).children;
        let pos = kids.iter().position(|&c| c == id).expect("child listed in parent");
        let from = if self.is_element(id) && pos > 0 && self.is_blank_text(kids[pos - 1]) { pos - 1 } else { pos };
        let removed: Vec<NodeId> = self.el_mut(parent).children.drain(from..=pos).collect();
        for r in removed {
            if r != id {
                self.free(r);
            }
        }
        self.nodes[id.index()].parent = NONE;
        self.close_empty_parent(parent);
        Ok(())
    }

    /// Detach elements and their preceding whitespace, scanning shared parents only once.
    pub fn detach_elements(&mut self, ids: &[NodeId]) -> Result<(), EditError> {
        if let [id] = ids {
            self.check_el(*id)?;
            return self.detach(*id);
        }
        let mut by_parent = HashMap::<NodeId, HashSet<NodeId>>::new();
        for &id in ids {
            self.check_el(id)?;
            if id == self.root {
                return Err(EditError::IsRoot);
            }
            if let Some(parent) = self.parent(id) {
                by_parent.entry(parent).or_default().insert(id);
            }
        }
        for (parent, moving) in by_parent {
            let children = std::mem::take(&mut self.el_mut(parent).children);
            let mut remaining = Vec::with_capacity(children.len() - moving.len());
            for child in children {
                if moving.contains(&child) {
                    if let Some(ws) = remaining.last().copied().filter(|&n| self.is_blank_text(n)) {
                        remaining.pop();
                        self.free(ws);
                    }
                    self.nodes[child.index()].parent = NONE;
                } else {
                    remaining.push(child);
                }
            }
            self.el_mut(parent).children = remaining;
            self.close_empty_parent(parent);
        }
        Ok(())
    }

    fn close_empty_parent(&mut self, parent: NodeId) {
        let kids = &self.el(parent).children;
        if !kids.iter().any(|&c| self.is_element(c)) && kids.iter().all(|&c| self.is_blank_text(c)) {
            let tag = self.tag(parent);
            if NEVER_SELFCLOSE.contains(&tag) {
                if kids.is_empty() {
                    let pd = self.depth(parent);
                    let eol = self.eol_of(parent);
                    let s = self.intern(&format!("{eol}{}", self.indent(pd)));
                    let t = self.push(Some(parent), Kind::Text(s));
                    self.el_mut(parent).children.push(t);
                }
            } else {
                let tail = if SPACE_BEFORE_SLASH.contains(&tag) { self.intern(" ") } else { Span::default() };
                let old = std::mem::take(&mut self.el_mut(parent).children);
                for o in old {
                    self.free(o);
                }
                let el = self.el_mut(parent);
                el.selfclose = true;
                el.tail_ws = tail;
            }
        }
    }

    /// Remove a node and its whole subtree. Its ids become dead.
    pub fn remove(&mut self, id: NodeId) -> Result<(), EditError> {
        self.remove_elements(&[id])
    }

    /// [`remove`](Self::remove) for several elements, none of them inside another. Every parent is only rewritten once.
    pub fn remove_elements(&mut self, ids: &[NodeId]) -> Result<(), EditError> {
        self.detach_elements(ids)?;
        let mut stack = ids.to_vec();
        while let Some(n) = stack.pop() {
            if let Kind::Element(e) = &self.nodes[n.index()].kind {
                stack.extend_from_slice(&e.children);
            }
            self.free(n);
        }
        Ok(())
    }

    /// Move an attached or detached element to `new_parent` at element index `index`
    /// (index is interpreted after detaching).
    pub fn move_node(&mut self, id: NodeId, new_parent: NodeId, index: usize) -> Result<(), EditError> {
        self.check_el(id)?;
        self.check_el(new_parent)?;
        let mut cur = new_parent.0;
        while cur != NONE {
            if cur == id.0 {
                return Err(EditError::Cycle);
            }
            cur = self.nodes[cur as usize].parent;
        }
        if index > self.children(new_parent).count() + 1 {
            return Err(EditError::IndexOutOfRange);
        }
        self.detach(id)?;
        if index > self.children(new_parent).count() {
            return Err(EditError::IndexOutOfRange);
        }
        self.insert_child(new_parent, index, id)
    }

    fn free(&mut self, id: NodeId) {
        let n = &mut self.nodes[id.index()];
        n.kind = Kind::Free;
        n.parent = NONE;
    }

    fn is_blank_text(&self, id: NodeId) -> bool {
        matches!(&self.nodes[id.index()].kind, Kind::Text(s) if self.s(*s).bytes().all(is_ws))
    }

    fn open_tail(&mut self, id: NodeId) -> Span {
        if SPACE_BEFORE_GT.contains(&self.tag(id)) {
            self.intern(" ")
        } else {
            Span::default()
        }
    }

    /// Line ending used near `id` (CRLF if its surrounding whitespace uses it).
    pub(crate) fn eol_of(&self, id: NodeId) -> String {
        let mut cur = id.0;
        while cur != NONE {
            if let Kind::Element(e) = &self.nodes[cur as usize].kind {
                for &c in &e.children {
                    if let Kind::Text(s) = &self.nodes[c.index()].kind {
                        let t = self.s(*s);
                        if t.contains("\r\n") {
                            return "\r\n".into();
                        }
                        if t.contains('\n') {
                            return "\n".into();
                        }
                    }
                }
            }
            cur = self.nodes[cur as usize].parent;
        }
        "\n".into()
    }

    /// Normalise indentation inside the subtree `id` (which sits at `depth`): every whitespace-only text
    /// node with line breaks keeps its line-break count and gets the canonical 2-space indent.
    /// Childless always-open containers get `\n<indent>` as content.
    fn reindent(&mut self, id: NodeId, depth: usize, eol: &str) {
        let mut stack = vec![(id, depth)];
        while let Some((e, d)) = stack.pop() {
            let tag_never = NEVER_SELFCLOSE.contains(&self.tag(e));
            let kids = self.el(e).children.clone();
            if kids.is_empty() {
                if tag_never {
                    let s = self.intern(&format!("{eol}{}", self.indent(d)));
                    let t = self.push(Some(e), Kind::Text(s));
                    let el = self.el_mut(e);
                    el.children.push(t);
                    el.selfclose = false;
                    el.tail_ws = Span::default();
                }
                continue;
            }
            let last = kids.len() - 1;
            for (k, &c) in kids.iter().enumerate() {
                match &self.nodes[c.index()].kind {
                    Kind::Element(_) => stack.push((c, d + 1)),
                    Kind::Text(s) => {
                        let t = self.s(*s);
                        let nl = t.matches('\n').count();
                        if nl == 0 || !t.bytes().all(is_ws) {
                            continue;
                        }
                        let want = format!("{}{}", eol.repeat(nl), self.indent(if k == last { d } else { d + 1 }));
                        if want != t {
                            let sp = self.intern(&want);
                            self.nodes[c.index()].kind = Kind::Text(sp);
                        }
                    }
                    Kind::Free => {}
                }
            }
        }
    }
}


/// Pre-order element iterator.
pub struct Descendants<'a> {
    doc: &'a Document,
    stack: Vec<NodeId>,
}

impl Iterator for Descendants<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let id = self.stack.pop()?;
        if let Kind::Element(e) = &self.doc.nodes[id.index()].kind {
            for &c in e.children.iter().rev() {
                if self.doc.is_element(c) {
                    self.stack.push(c);
                }
            }
        }
        Some(id)
    }
}

impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document").field("nodes", &self.nodes.len()).field("elements", &self.elements).finish()
    }
}
