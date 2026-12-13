//! Arena-backed intrusive DOM tree, selector matching, and HTML5 parser for Atkcat.

pub mod html;

use std::collections::HashMap;

pub type NodeId = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Namespace {
    #[default]
    Html,
    Svg,
    MathMl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementData {
    pub namespace: Namespace,
    pub tag_name: String,
    pub attributes: HashMap<String, String>,
    pub template_content: Option<NodeId>,
}

impl ElementData {
    pub fn id(&self) -> Option<&str> {
        self.attributes.get("id").map(|s| s.as_str())
    }

    pub fn has_class(&self, class_name: &str) -> bool {
        self.attributes
            .get("class")
            .map(|c| c.split_whitespace().any(|tok| tok == class_name))
            .unwrap_or(false)
    }

    pub fn add_class(&mut self, class_name: &str) {
        let trimmed = class_name.trim();
        if trimmed.is_empty() || self.has_class(trimmed) {
            return;
        }
        let entry = self
            .attributes
            .entry("class".to_string())
            .or_insert_with(String::new);
        if !entry.is_empty() {
            entry.push(' ');
        }
        entry.push_str(trimmed);
    }

    pub fn remove_class(&mut self, class_name: &str) {
        if let Some(cls) = self.attributes.get_mut("class") {
            let updated: Vec<&str> = cls
                .split_whitespace()
                .filter(|&tok| tok != class_name)
                .collect();
            *cls = updated.join(" ");
        }
    }

    pub fn toggle_class(&mut self, class_name: &str) -> bool {
        if self.has_class(class_name) {
            self.remove_class(class_name);
            false
        } else {
            self.add_class(class_name);
            true
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .get(&name.to_ascii_lowercase())
            .map(|s| s.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeData {
    Document,
    DocumentFragment,
    Doctype { name: String },
    Element(ElementData),
    Text(String),
    Comment(String),
}

/// Compact per-node dirty bitflags for incremental style, layout, and paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(transparent)]
pub struct DirtyFlags(pub u8);

impl DirtyFlags {
    pub const NONE: Self = Self(0);
    pub const STYLE: Self = Self(1 << 0);
    pub const LAYOUT: Self = Self(1 << 1);
    pub const PAINT: Self = Self(1 << 2);
    pub const CHILD_STYLE: Self = Self(1 << 3);
    pub const CHILD_LAYOUT: Self = Self(1 << 4);
    pub const CHILD_PAINT: Self = Self(1 << 5);
    pub const ALL: Self = Self(0b0011_1111);
    pub const SELF_ALL: Self = Self(0b0000_0111);

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    #[inline]
    pub const fn is_clean(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for DirtyFlags {
    type Output = Self;

    #[inline]
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for DirtyFlags {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Intrusive arena node with O(1) parent/child/sibling links and zero per-node heap `Vec`s.
#[derive(Debug, Clone)]
pub struct Node {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub prev_sibling: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
    pub dirty: DirtyFlags,
    pub data: NodeData,
}

impl Node {
    fn new(id: NodeId, data: NodeData) -> Self {
        Self {
            id,
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
            dirty: DirtyFlags::SELF_ALL,
            data,
        }
    }
}

pub struct ChildrenIter<'a> {
    doc: &'a Document,
    next: Option<NodeId>,
}

impl<'a> Iterator for ChildrenIter<'a> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        let cur = self.next?;
        self.next = self.doc.nodes[cur].next_sibling;
        Some(cur)
    }
}

#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    pub root: NodeId,
    pub hover_node: Option<NodeId>,
    pub focus_node: Option<NodeId>,
    pub mutation_generation: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self {
            nodes: vec![Node::new(0, NodeData::Document)],
            root: 0,
            hover_node: None,
            focus_node: None,
            mutation_generation: 0,
        }
    }

    #[inline]
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    #[inline]
    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id]
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    #[inline]
    pub fn children(&self, parent: NodeId) -> ChildrenIter<'_> {
        ChildrenIter {
            doc: self,
            next: self.nodes[parent].first_child,
        }
    }

    #[inline]
    pub fn has_children(&self, parent: NodeId) -> bool {
        self.nodes[parent].first_child.is_some()
    }

    pub fn children_vec(&self, parent: NodeId) -> Vec<NodeId> {
        self.children(parent).collect()
    }

    pub fn create_element(&mut self, tag_name: &str, attributes: HashMap<String, String>) -> NodeId {
        self.create_element_ns(Namespace::Html, tag_name, attributes)
    }

    pub fn create_element_ns(
        &mut self,
        namespace: Namespace,
        tag_name: &str,
        attributes: HashMap<String, String>,
    ) -> NodeId {
        let lower_tag = tag_name.to_ascii_lowercase();
        let template_content = if namespace == Namespace::Html && lower_tag == "template" {
            Some(self.create_document_fragment())
        } else {
            None
        };
        let id = self.nodes.len();
        self.nodes.push(Node::new(
            id,
            NodeData::Element(ElementData {
                namespace,
                tag_name: lower_tag,
                attributes,
                template_content,
            }),
        ));
        id
    }

    pub fn create_document_fragment(&mut self) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node::new(id, NodeData::DocumentFragment));
        id
    }

    pub fn create_text(&mut self, text: impl Into<String>) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node::new(id, NodeData::Text(text.into())));
        id
    }

    pub fn create_comment(&mut self, text: impl Into<String>) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node::new(id, NodeData::Comment(text.into())));
        id
    }

    pub fn create_doctype(&mut self, name: impl Into<String>) -> NodeId {
        let id = self.nodes.len();
        self.nodes
            .push(Node::new(id, NodeData::Doctype { name: name.into() }));
        id
    }

    /// Marks `node_id` with `flags` and propagates `CHILD_*` dirty bits up the ancestor chain.
    /// Stops early if an ancestor already has all propagated child bits set (amortized O(1)).
    pub fn mark_dirty(&mut self, node_id: NodeId, flags: DirtyFlags) {
        if node_id >= self.nodes.len() || flags.is_clean() {
            return;
        }
        self.nodes[node_id].dirty.insert(flags);

        let mut child_flags = DirtyFlags::NONE;
        if flags.intersects(DirtyFlags(DirtyFlags::STYLE.0 | DirtyFlags::CHILD_STYLE.0)) {
            child_flags.insert(DirtyFlags::CHILD_STYLE);
        }
        if flags.intersects(DirtyFlags(DirtyFlags::LAYOUT.0 | DirtyFlags::CHILD_LAYOUT.0)) {
            child_flags.insert(DirtyFlags::CHILD_LAYOUT);
        }
        if flags.intersects(DirtyFlags(DirtyFlags::PAINT.0 | DirtyFlags::CHILD_PAINT.0)) {
            child_flags.insert(DirtyFlags::CHILD_PAINT);
        }

        let mut cur = self.nodes[node_id].parent;
        while let Some(pid) = cur {
            if self.nodes[pid].dirty.contains(child_flags) {
                break;
            }
            self.nodes[pid].dirty.insert(child_flags);
            cur = self.nodes[pid].parent;
        }
    }

    /// Clears `flags` on `node_id`.
    #[inline]
    pub fn clear_dirty(&mut self, node_id: NodeId, flags: DirtyFlags) {
        if node_id < self.nodes.len() {
            self.nodes[node_id].dirty.remove(flags);
        }
    }

    /// Clears all dirty flags across the entire document arena.
    pub fn clear_all_dirty(&mut self) {
        for node in &mut self.nodes {
            node.dirty = DirtyFlags::NONE;
        }
    }

    /// Updates `:hover` target and marks only the old/new hovered nodes dirty.
    pub fn set_hover_node(&mut self, hit: Option<NodeId>) -> bool {
        if self.hover_node == hit {
            return false;
        }
        let old = self.hover_node;
        self.hover_node = hit;
        if let Some(id) = old {
            self.mark_dirty(id, DirtyFlags::SELF_ALL);
        }
        if let Some(id) = hit {
            self.mark_dirty(id, DirtyFlags::SELF_ALL);
        }
        true
    }

    /// Updates `:focus` target and marks only the old/new focused nodes dirty.
    pub fn set_focus_node(&mut self, focus: Option<NodeId>) -> bool {
        if self.focus_node == focus {
            return false;
        }
        let old = self.focus_node;
        self.focus_node = focus;
        if let Some(id) = old {
            self.mark_dirty(id, DirtyFlags::SELF_ALL);
        }
        if let Some(id) = focus {
            self.mark_dirty(id, DirtyFlags::SELF_ALL);
        }
        true
    }

    fn detach(&mut self, child: NodeId) {
        let Some(parent) = self.nodes[child].parent.take() else {
            return;
        };
        let prev = self.nodes[child].prev_sibling.take();
        let next = self.nodes[child].next_sibling.take();

        if let Some(p) = prev {
            self.nodes[p].next_sibling = next;
        } else {
            self.nodes[parent].first_child = next;
        }

        if let Some(n) = next {
            self.nodes[n].prev_sibling = prev;
        } else {
            self.nodes[parent].last_child = prev;
        }
        self.mutation_generation += 1;
        self.mark_dirty(parent, DirtyFlags::SELF_ALL);
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        if parent == child {
            return;
        }
        self.detach(child);
        let old_last = self.nodes[parent].last_child;
        self.nodes[child].parent = Some(parent);
        self.nodes[child].prev_sibling = old_last;
        self.nodes[child].next_sibling = None;

        if let Some(last) = old_last {
            self.nodes[last].next_sibling = Some(child);
        } else {
            self.nodes[parent].first_child = Some(child);
        }
        self.nodes[parent].last_child = Some(child);
        self.mutation_generation += 1;
        self.mark_dirty(child, DirtyFlags::SELF_ALL);
    }

    pub fn insert_before(&mut self, parent: NodeId, new_child: NodeId, ref_child: Option<NodeId>) {
        let Some(ref_id) = ref_child else {
            self.append_child(parent, new_child);
            return;
        };
        if self.nodes[ref_id].parent != Some(parent) || new_child == ref_id {
            self.append_child(parent, new_child);
            return;
        }
        self.detach(new_child);
        let prev = self.nodes[ref_id].prev_sibling;
        self.nodes[new_child].parent = Some(parent);
        self.nodes[new_child].prev_sibling = prev;
        self.nodes[new_child].next_sibling = Some(ref_id);
        self.nodes[ref_id].prev_sibling = Some(new_child);

        if let Some(p) = prev {
            self.nodes[p].next_sibling = Some(new_child);
        } else {
            self.nodes[parent].first_child = Some(new_child);
        }
        self.mutation_generation += 1;
        self.mark_dirty(new_child, DirtyFlags::SELF_ALL);
    }

    pub fn remove_child(&mut self, parent: NodeId, child: NodeId) -> bool {
        if self.nodes[child].parent == Some(parent) {
            self.detach(child);
            true
        } else {
            false
        }
    }

    pub fn reparent_children(&mut self, from: NodeId, to: NodeId) {
        while let Some(child) = self.nodes[from].first_child {
            self.append_child(to, child);
        }
    }

    pub fn remove_all_children(&mut self, parent: NodeId) {
        while let Some(child) = self.nodes[parent].first_child {
            self.detach(child);
        }
    }

    pub fn set_attribute(&mut self, node_id: NodeId, name: &str, value: &str) {
        let key = name.to_ascii_lowercase();
        let changed = if let NodeData::Element(el) = &mut self.nodes[node_id].data {
            let prev = el.attributes.insert(key, value.to_string());
            prev.as_deref() != Some(value)
        } else {
            false
        };
        if changed {
            self.mutation_generation += 1;
            self.mark_dirty(node_id, DirtyFlags::SELF_ALL);
        }
    }

    pub fn remove_attribute(&mut self, node_id: NodeId, name: &str) {
        let removed = if let NodeData::Element(el) = &mut self.nodes[node_id].data {
            el.attributes.remove(&name.to_ascii_lowercase()).is_some()
        } else {
            false
        };
        if removed {
            self.mutation_generation += 1;
            self.mark_dirty(node_id, DirtyFlags::SELF_ALL);
        }
    }

    pub fn set_text_content(&mut self, node_id: NodeId, text: &str) {
        match &mut self.nodes[node_id].data {
            NodeData::Text(t) => {
                if t != text {
                    *t = text.to_string();
                    self.mutation_generation += 1;
                    self.mark_dirty(node_id, DirtyFlags::SELF_ALL);
                }
            }
            NodeData::Element(_) | NodeData::DocumentFragment => {
                self.remove_all_children(node_id);
                if !text.is_empty() {
                    let txt = self.create_text(text);
                    self.append_child(node_id, txt);
                }
                self.mark_dirty(node_id, DirtyFlags::SELF_ALL);
            }
            _ => {}
        }
    }

    pub fn set_inner_html(&mut self, node_id: NodeId, html_str: &str) {
        let context_tag = match &self.nodes[node_id].data {
            NodeData::Element(el) => el.tag_name.clone(),
            _ => "div".to_string(),
        };
        self.remove_all_children(node_id);
        html::parse_fragment_into(self, node_id, &context_tag, html_str);
        self.mutation_generation += 1;
        self.mark_dirty(node_id, DirtyFlags::SELF_ALL);
    }

    pub fn inner_html(&self, node_id: NodeId) -> String {
        let mut out = String::new();
        for cid in self.children(node_id) {
            self.serialize_node(cid, &mut out);
        }
        out
    }

    pub fn outer_html(&self, node_id: NodeId) -> String {
        let mut out = String::new();
        self.serialize_node(node_id, &mut out);
        out
    }

    fn serialize_node(&self, node_id: NodeId, out: &mut String) {
        match &self.nodes[node_id].data {
            NodeData::Text(t) => out.push_str(t),
            NodeData::Comment(c) => {
                out.push_str("<!--");
                out.push_str(c);
                out.push_str("-->");
            }
            NodeData::Element(el) => {
                out.push('<');
                out.push_str(&el.tag_name);
                for (k, v) in &el.attributes {
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    out.push_str(&v.replace('"', "&quot;"));
                    out.push('"');
                }
                out.push('>');
                if !is_void_element(&el.tag_name) {
                    for cid in self.children(node_id) {
                        self.serialize_node(cid, out);
                    }
                    out.push_str("</");
                    out.push_str(&el.tag_name);
                    out.push('>');
                }
            }
            NodeData::Document | NodeData::DocumentFragment => {
                for cid in self.children(node_id) {
                    self.serialize_node(cid, out);
                }
            }
            NodeData::Doctype { name } => {
                out.push_str("<!DOCTYPE ");
                out.push_str(name);
                out.push('>');
            }
        }
    }

    pub fn text_content(&self, node_id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(node_id, &mut out);
        out
    }

    fn collect_text(&self, node_id: NodeId, out: &mut String) {
        match &self.nodes[node_id].data {
            NodeData::Text(t) => out.push_str(t),
            NodeData::Element(_) | NodeData::Document | NodeData::DocumentFragment => {
                for child in self.children(node_id) {
                    self.collect_text(child, out);
                }
            }
            _ => {}
        }
    }

    pub fn get_element_by_id(&self, id: &str) -> Option<NodeId> {
        self.nodes.iter().find_map(|node| match &node.data {
            NodeData::Element(el) if el.id() == Some(id) => Some(node.id),
            _ => None,
        })
    }

    pub fn elements_by_tag(&self, tag: &str) -> Vec<NodeId> {
        let target = tag.to_ascii_lowercase();
        let mut out = Vec::new();
        self.collect_elements_by_tag(self.root, &target, &mut out);
        out
    }

    fn collect_elements_by_tag(&self, node_id: NodeId, tag: &str, out: &mut Vec<NodeId>) {
        if let NodeData::Element(el) = &self.nodes[node_id].data {
            if tag == "*" || el.tag_name == tag {
                out.push(node_id);
            }
        }
        for cid in self.children(node_id) {
            self.collect_elements_by_tag(cid, tag, out);
        }
    }

    pub fn title(&self) -> String {
        if let Some(title_id) = self.elements_by_tag("title").first().copied() {
            return self.text_content(title_id).trim().to_string();
        }
        String::new()
    }

    pub fn body(&self) -> Option<NodeId> {
        self.elements_by_tag("body").first().copied()
    }

    pub fn html_element(&self) -> Option<NodeId> {
        self.elements_by_tag("html").first().copied()
    }

    pub fn prev_element_sibling(&self, node_id: NodeId) -> Option<NodeId> {
        let mut cur = self.nodes[node_id].prev_sibling;
        while let Some(id) = cur {
            if matches!(self.nodes[id].data, NodeData::Element(_)) {
                return Some(id);
            }
            cur = self.nodes[id].prev_sibling;
        }
        None
    }

    pub fn next_element_sibling(&self, node_id: NodeId) -> Option<NodeId> {
        let mut cur = self.nodes[node_id].next_sibling;
        while let Some(id) = cur {
            if matches!(self.nodes[id].data, NodeData::Element(_)) {
                return Some(id);
            }
            cur = self.nodes[id].next_sibling;
        }
        None
    }

    pub fn element_index_in_parent(&self, node_id: NodeId) -> Option<(usize, usize)> {
        let parent = self.nodes[node_id].parent?;
        let mut index = 0usize;
        let mut total = 0usize;
        for cid in self.children(parent) {
            if matches!(self.nodes[cid].data, NodeData::Element(_)) {
                if cid == node_id {
                    index = total;
                }
                total += 1;
            }
        }
        Some((index, total))
    }

    pub fn query_selector(&self, selector: &str) -> Option<NodeId> {
        self.query_selector_all(selector).into_iter().next()
    }

    pub fn query_selector_all(&self, selector: &str) -> Vec<NodeId> {
        let groups: Vec<&str> = split_top_level_commas(selector);
        if groups.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.walk_elements(self.root, &mut |nid| {
            if groups.iter().any(|g| self.matches_selector_chain(nid, g.trim())) {
                out.push(nid);
            }
        });
        out
    }

    pub fn walk_elements<F: FnMut(NodeId)>(&self, node_id: NodeId, f: &mut F) {
        if matches!(self.nodes[node_id].data, NodeData::Element(_)) {
            f(node_id);
        }
        for cid in self.children(node_id) {
            self.walk_elements(cid, f);
        }
    }

    fn matches_selector_chain(&self, node_id: NodeId, chain: &str) -> bool {
        let tokens = tokenize_selector_chain(chain);
        if tokens.is_empty() {
            return false;
        }
        self.matches_tokens(node_id, &tokens)
    }

    fn matches_tokens(&self, node_id: NodeId, tokens: &[SelectorToken<'_>]) -> bool {
        let Some((last, rest)) = tokens.split_last() else {
            return false;
        };
        let SelectorToken::Compound(sel) = last else {
            return false;
        };
        if !self.matches_compound(node_id, sel) {
            return false;
        }
        if rest.is_empty() {
            return true;
        }
        let Some((comb, prefix)) = rest.split_last() else {
            return false;
        };
        match comb {
            SelectorToken::Combinator('>') => {
                let Some(pid) = self.nodes[node_id].parent else {
                    return false;
                };
                self.matches_tokens(pid, prefix)
            }
            SelectorToken::Combinator('+') => {
                let Some(prev) = self.prev_element_sibling(node_id) else {
                    return false;
                };
                self.matches_tokens(prev, prefix)
            }
            SelectorToken::Combinator('~') => {
                let mut cur = self.prev_element_sibling(node_id);
                while let Some(sib) = cur {
                    if self.matches_tokens(sib, prefix) {
                        return true;
                    }
                    cur = self.prev_element_sibling(sib);
                }
                false
            }
            SelectorToken::Combinator(' ') => {
                let mut cur = self.nodes[node_id].parent;
                while let Some(pid) = cur {
                    if self.matches_tokens(pid, prefix) {
                        return true;
                    }
                    cur = self.nodes[pid].parent;
                }
                false
            }
            _ => false,
        }
    }

    fn matches_compound(&self, node_id: NodeId, sel: &str) -> bool {
        let NodeData::Element(el) = &self.nodes[node_id].data else {
            return false;
        };
        if sel == "*" {
            return true;
        }

        let mut i = 0usize;
        let bytes = sel.as_bytes();
        if i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
            let start = i;
            while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                i += 1;
            }
            let tag = &sel[start..i];
            if tag != "*" && !tag.eq_ignore_ascii_case(&el.tag_name) {
                return false;
            }
        }

        while i < bytes.len() {
            match bytes[i] {
                b'#' => {
                    i += 1;
                    let start = i;
                    while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                        i += 1;
                    }
                    if el.id() != Some(&sel[start..i]) {
                        return false;
                    }
                }
                b'.' => {
                    i += 1;
                    let start = i;
                    while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                        i += 1;
                    }
                    if !el.has_class(&sel[start..i]) {
                        return false;
                    }
                }
                b'[' => {
                    let close = sel[i..].find(']').map(|p| i + p);
                    let Some(close) = close else {
                        return false;
                    };
                    let inner = &sel[i + 1..close];
                    if !match_attr_selector(el, inner) {
                        return false;
                    }
                    i = close + 1;
                }
                b':' => {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b':' {
                        i += 1;
                    }
                    let start = i;
                    while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':' | b'(') {
                        i += 1;
                    }
                    let pseudo = &sel[start..i];
                    let arg = if i < bytes.len() && bytes[i] == b'(' {
                        let Some(close) = find_matching_paren(sel, i) else {
                            return false;
                        };
                        let inner = &sel[i + 1..close];
                        i = close + 1;
                        Some(inner)
                    } else {
                        None
                    };
                    if !self.match_pseudo(node_id, pseudo, arg) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        true
    }

    fn match_pseudo(&self, node_id: NodeId, pseudo: &str, arg: Option<&str>) -> bool {
        match pseudo.to_ascii_lowercase().as_str() {
            "hover" => self.hover_node == Some(node_id),
            "focus" => self.focus_node == Some(node_id),
            "first-child" => self.element_index_in_parent(node_id).map(|(idx, _)| idx == 0).unwrap_or(false),
            "last-child" => self
                .element_index_in_parent(node_id)
                .map(|(idx, total)| total > 0 && idx + 1 == total)
                .unwrap_or(false),
            "only-child" => self
                .element_index_in_parent(node_id)
                .map(|(_, total)| total == 1)
                .unwrap_or(false),
            "empty" => !self.has_children(node_id),
            "nth-child" => {
                let Some(expr) = arg else { return false };
                let Some((idx, _)) = self.element_index_in_parent(node_id) else {
                    return false;
                };
                match_nth(idx + 1, expr.trim())
            }
            "not" => {
                let Some(inner) = arg else { return false };
                !split_top_level_commas(inner)
                    .into_iter()
                    .any(|s| self.matches_selector_chain(node_id, s.trim()))
            }
            "has" => {
                let Some(inner) = arg else { return false };
                self.matches_has_pseudo(node_id, inner.trim())
            }
            _ => true,
        }
    }

    fn matches_has_pseudo(&self, scope_id: NodeId, inner: &str) -> bool {
        let mut found = false;
        for cid in self.children(scope_id) {
            self.walk_elements(cid, &mut |desc| {
                if !found && self.matches_selector_chain(desc, inner) {
                    found = true;
                }
            });
            if found {
                break;
            }
        }
        found
    }
}

fn is_void_element(tag: &str) -> bool {
    matches!(
        tag,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input"
            | "link" | "meta" | "param" | "source" | "track" | "wbr"
    )
}

fn match_attr_selector(el: &ElementData, expr: &str) -> bool {
    let ops = ["~=", "|=", "^=", "$=", "*=", "="];
    for op in ops {
        if let Some((k, v)) = expr.split_once(op) {
            let key = k.trim();
            let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
            let Some(actual) = el.attr(key) else {
                return false;
            };
            return match op {
                "=" => actual == val,
                "~=" => actual.split_whitespace().any(|w| w == val),
                "|=" => actual == val || actual.starts_with(&format!("{val}-")),
                "^=" => !val.is_empty() && actual.starts_with(val),
                "$=" => !val.is_empty() && actual.ends_with(val),
                "*=" => !val.is_empty() && actual.contains(val),
                _ => false,
            };
        }
    }
    el.attr(expr.trim()).is_some()
}

fn match_nth(one_based: usize, expr: &str) -> bool {
    let lower = expr.to_ascii_lowercase();
    if lower == "odd" {
        return one_based % 2 == 1;
    }
    if lower == "even" {
        return one_based % 2 == 0;
    }
    if let Ok(n) = lower.parse::<usize>() {
        return one_based == n;
    }
    if let Some((a_str, b_str)) = lower.split_once('n') {
        let a_str = a_str.trim();
        let a: i32 = if a_str.is_empty() || a_str == "+" {
            1
        } else if a_str == "-" {
            -1
        } else {
            a_str.parse().unwrap_or(0)
        };
        let b_clean: String = b_str.chars().filter(|c| !c.is_whitespace()).collect();
        let b: i32 = if b_clean.is_empty() {
            0
        } else {
            b_clean.parse().unwrap_or(0)
        };
        let target = one_based as i32;
        if a == 0 {
            return target == b;
        }
        let diff = target - b;
        diff % a == 0 && diff / a >= 0
    } else {
        false
    }
}

fn find_matching_paren(s: &str, open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in s[open_idx..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open_idx + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_commas(input: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    for (idx, ch) in input.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            ',' if paren == 0 && bracket == 0 => {
                out.push(&input[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    out.push(&input[start..]);
    out
}

enum SelectorToken<'a> {
    Compound(&'a str),
    Combinator(char),
}

fn tokenize_selector_chain(input: &str) -> Vec<SelectorToken<'_>> {
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut pending_space = false;

    for (idx, ch) in input.char_indices() {
        match ch {
            '(' => {
                if start.is_none() {
                    if pending_space && !tokens.is_empty() {
                        tokens.push(SelectorToken::Combinator(' '));
                    }
                    pending_space = false;
                    start = Some(idx);
                }
                paren += 1;
            }
            ')' => paren = paren.saturating_sub(1),
            '[' => {
                if start.is_none() {
                    if pending_space && !tokens.is_empty() {
                        tokens.push(SelectorToken::Combinator(' '));
                    }
                    pending_space = false;
                    start = Some(idx);
                }
                bracket += 1;
            }
            ']' => bracket = bracket.saturating_sub(1),
            '>' | '+' | '~' if paren == 0 && bracket == 0 => {
                if let Some(s) = start.take() {
                    tokens.push(SelectorToken::Compound(&input[s..idx]));
                }
                pending_space = false;
                tokens.push(SelectorToken::Combinator(ch));
            }
            c if c.is_ascii_whitespace() && paren == 0 && bracket == 0 => {
                if let Some(s) = start.take() {
                    tokens.push(SelectorToken::Compound(&input[s..idx]));
                }
                pending_space = true;
            }
            _ => {
                if start.is_none() {
                    if pending_space && !tokens.is_empty() && !matches!(tokens.last(), Some(SelectorToken::Combinator(_))) {
                        tokens.push(SelectorToken::Combinator(' '));
                    }
                    pending_space = false;
                    start = Some(idx);
                }
            }
        }
    }
    if let Some(s) = start {
        tokens.push(SelectorToken::Compound(&input[s..]));
    }
    tokens
}

pub fn parse_html(input: &str) -> Document {
    html::parse(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_bits_propagate_and_clear() {
        let mut doc = parse_html("<html><body><div id='a'><span id='b'>hi</span></div><div id='c'>ok</div></body></html>");
        doc.clear_all_dirty();
        let root = doc.root;
        let a = doc.get_element_by_id("a").unwrap();
        let b = doc.get_element_by_id("b").unwrap();
        let c = doc.get_element_by_id("c").unwrap();
        assert!(doc.node(root).dirty.is_clean());
        assert!(doc.node(c).dirty.is_clean());

        doc.set_attribute(b, "class", "active");
        assert!(doc.node(b).dirty.contains(DirtyFlags::STYLE | DirtyFlags::LAYOUT | DirtyFlags::PAINT));
        assert!(doc.node(a).dirty.contains(DirtyFlags::CHILD_STYLE | DirtyFlags::CHILD_LAYOUT | DirtyFlags::CHILD_PAINT));
        assert!(doc.node(root).dirty.contains(DirtyFlags::CHILD_STYLE));
        assert!(doc.node(c).dirty.is_clean());
    }
}
