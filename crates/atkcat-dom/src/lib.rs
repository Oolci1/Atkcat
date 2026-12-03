//! Arena-backed DOM tree, selector matching, and HTML5 parser for Atkcat.

pub mod html;

use std::collections::HashMap;

pub type NodeId = usize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementData {
    pub tag_name: String,
    pub attributes: HashMap<String, String>,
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

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes.get(&name.to_ascii_lowercase()).map(|s| s.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeData {
    Document,
    Doctype { name: String },
    Element(ElementData),
    Text(String),
    Comment(String),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub data: NodeData,
}

#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    pub root: NodeId,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let root_node = Node {
            id: 0,
            parent: None,
            children: Vec::new(),
            data: NodeData::Document,
        };
        Self {
            nodes: vec![root_node],
            root: 0,
        }
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id]
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn create_element(&mut self, tag_name: &str, attributes: HashMap<String, String>) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node {
            id,
            parent: None,
            children: Vec::new(),
            data: NodeData::Element(ElementData {
                tag_name: tag_name.to_ascii_lowercase(),
                attributes,
            }),
        });
        id
    }

    pub fn create_text(&mut self, text: impl Into<String>) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node {
            id,
            parent: None,
            children: Vec::new(),
            data: NodeData::Text(text.into()),
        });
        id
    }

    pub fn create_comment(&mut self, text: impl Into<String>) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node {
            id,
            parent: None,
            children: Vec::new(),
            data: NodeData::Comment(text.into()),
        });
        id
    }

    pub fn create_doctype(&mut self, name: impl Into<String>) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node {
            id,
            parent: None,
            children: Vec::new(),
            data: NodeData::Doctype { name: name.into() },
        });
        id
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        if let Some(old_parent) = self.nodes[child].parent {
            self.nodes[old_parent].children.retain(|&c| c != child);
        }
        self.nodes[child].parent = Some(parent);
        self.nodes[parent].children.push(child);
    }

    pub fn remove_child(&mut self, parent: NodeId, child: NodeId) -> bool {
        let before = self.nodes[parent].children.len();
        self.nodes[parent].children.retain(|&c| c != child);
        if self.nodes[parent].children.len() < before {
            self.nodes[child].parent = None;
            true
        } else {
            false
        }
    }

    pub fn set_attribute(&mut self, node_id: NodeId, name: &str, value: &str) {
        if let NodeData::Element(el) = &mut self.nodes[node_id].data {
            el.attributes
                .insert(name.to_ascii_lowercase(), value.to_string());
        }
    }

    pub fn set_text_content(&mut self, node_id: NodeId, text: &str) {
        match &mut self.nodes[node_id].data {
            NodeData::Text(t) => *t = text.to_string(),
            NodeData::Element(_) => {
                let children = std::mem::take(&mut self.nodes[node_id].children);
                for c in children {
                    self.nodes[c].parent = None;
                }
                let txt = self.create_text(text);
                self.append_child(node_id, txt);
            }
            _ => {}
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
            NodeData::Element(_) | NodeData::Document => {
                for &child in &self.nodes[node_id].children {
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
        self.nodes
            .iter()
            .filter_map(|n| match &n.data {
                NodeData::Element(el) if el.tag_name == target => Some(n.id),
                _ => None,
            })
            .collect()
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

    pub fn query_selector(&self, selector: &str) -> Option<NodeId> {
        self.query_selector_all(selector).into_iter().next()
    }

    pub fn query_selector_all(&self, selector: &str) -> Vec<NodeId> {
        let parts: Vec<&str> = selector.split_whitespace().collect();
        if parts.is_empty() {
            return Vec::new();
        }
        self.nodes
            .iter()
            .filter(|n| matches!(n.data, NodeData::Element(_)))
            .filter(|n| self.matches_simple_chain(n.id, &parts))
            .map(|n| n.id)
            .collect()
    }

    fn matches_simple_chain(&self, node_id: NodeId, parts: &[&str]) -> bool {
        let Some((last, rest)) = parts.split_last() else {
            return false;
        };
        if !self.matches_compound(node_id, last) {
            return false;
        }
        let mut cur = self.nodes[node_id].parent;
        for &part in rest.iter().rev() {
            let mut matched = false;
            while let Some(pid) = cur {
                cur = self.nodes[pid].parent;
                if self.matches_compound(pid, part) {
                    matched = true;
                    break;
                }
            }
            if !matched {
                return false;
            }
        }
        true
    }

    fn matches_compound(&self, node_id: NodeId, sel: &str) -> bool {
        let NodeData::Element(el) = &self.nodes[node_id].data else {
            return false;
        };
        if sel == "*" {
            return true;
        }
        // Parse tag#id.class1.class2
        let mut rest = sel;
        if let Some(dot_or_hash) = rest.find(['#', '.']) {
            let tag = &rest[..dot_or_hash];
            if !tag.is_empty() && !tag.eq_ignore_ascii_case(&el.tag_name) {
                return false;
            }
            rest = &rest[dot_or_hash..];
        } else {
            return rest.eq_ignore_ascii_case(&el.tag_name);
        }

        while !rest.is_empty() {
            let prefix = &rest[..1];
            let tail = &rest[1..];
            let end = tail.find(['#', '.']).unwrap_or(tail.len());
            let ident = &tail[..end];
            if prefix == "#" && el.id() != Some(ident) {
                return false;
            }
            if prefix == "." && !el.has_class(ident) {
                return false;
            }
            rest = &tail[end..];
        }
        true
    }
}

pub fn parse_html(input: &str) -> Document {
    html::parse(input)
}
