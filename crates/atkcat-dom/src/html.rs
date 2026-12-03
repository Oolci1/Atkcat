//! Spec-compliant WHATWG HTML5 parser backed by `html5ever::interface::TreeSink`.

use std::borrow::Cow;
use std::collections::HashMap;

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::TendrilSink;
use html5ever::{parse_document, Attribute, ExpandedName, ParseOpts, QualName};

use crate::{Document, NodeData, NodeId};

pub fn parse(input: &str) -> Document {
    let sink = ArenaSink {
        doc: Document::new(),
        names: HashMap::new(),
        quirks: QuirksMode::NoQuirks,
    };
    let parser = parse_document(sink, ParseOpts::default());
    let sink = parser.one(input);
    sink.doc
}

struct ArenaSink {
    doc: Document,
    names: HashMap<NodeId, QualName>,
    quirks: QuirksMode,
}

impl TreeSink for ArenaSink {
    type Handle = NodeId;
    type Output = Self;

    fn finish(self) -> Self::Output {
        self
    }

    fn parse_error(&mut self, _msg: Cow<'static, str>) {}

    fn get_document(&mut self) -> Self::Handle {
        self.doc.root
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> ExpandedName<'a> {
        self.names
            .get(target)
            .expect("elem_name called on non-element node")
            .expanded()
    }

    fn create_element(
        &mut self,
        name: QualName,
        attrs: Vec<Attribute>,
        _flags: ElementFlags,
    ) -> Self::Handle {
        let mut attr_map = HashMap::with_capacity(attrs.len());
        for a in attrs {
            attr_map.insert(a.name.local.to_string(), a.value.to_string());
        }
        let tag = name.local.to_string();
        let id = self.doc.create_element(&tag, attr_map);
        self.names.insert(id, name);
        id
    }

    fn create_comment(&mut self, text: html5ever::tendril::StrTendril) -> Self::Handle {
        self.doc.create_comment(text.to_string())
    }

    fn create_pi(
        &mut self,
        target: html5ever::tendril::StrTendril,
        data: html5ever::tendril::StrTendril,
    ) -> Self::Handle {
        self.doc.create_comment(format!("?{} {}?", target, data))
    }

    fn append(&mut self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        match child {
            NodeOrText::AppendNode(nid) => self.doc.append_child(*parent, nid),
            NodeOrText::AppendText(txt) => {
                if let Some(&last_id) = self.doc.node(*parent).children.last() {
                    if let NodeData::Text(existing) = &mut self.doc.node_mut(last_id).data {
                        existing.push_str(&txt);
                        return;
                    }
                }
                let tid = self.doc.create_text(txt.to_string());
                self.doc.append_child(*parent, tid);
            }
        }
    }

    fn append_based_on_parent_node(
        &mut self,
        element: &Self::Handle,
        prev_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        let has_parent = self.doc.node(*element).parent.is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &mut self,
        name: html5ever::tendril::StrTendril,
        _public_id: html5ever::tendril::StrTendril,
        _system_id: html5ever::tendril::StrTendril,
    ) {
        let did = self.doc.create_doctype(name.to_string());
        let root = self.doc.root;
        self.doc.append_child(root, did);
    }

    fn get_template_contents(&mut self, target: &Self::Handle) -> Self::Handle {
        *target
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        x == y
    }

    fn set_quirks_mode(&mut self, mode: QuirksMode) {
        self.quirks = mode;
    }

    fn append_before_sibling(
        &mut self,
        sibling: &Self::Handle,
        new_node: NodeOrText<Self::Handle>,
    ) {
        let Some(parent) = self.doc.node(*sibling).parent else {
            return;
        };
        let child_id = match new_node {
            NodeOrText::AppendNode(nid) => nid,
            NodeOrText::AppendText(txt) => self.doc.create_text(txt.to_string()),
        };
        if let Some(old_parent) = self.doc.node(child_id).parent {
            self.doc.node_mut(old_parent).children.retain(|&c| c != child_id);
        }
        self.doc.node_mut(child_id).parent = Some(parent);
        let children = &mut self.doc.node_mut(parent).children;
        if let Some(pos) = children.iter().position(|&c| c == *sibling) {
            children.insert(pos, child_id);
        } else {
            children.push(child_id);
        }
    }

    fn add_attrs_if_missing(&mut self, target: &Self::Handle, attrs: Vec<Attribute>) {
        if let NodeData::Element(el) = &mut self.doc.node_mut(*target).data {
            for a in attrs {
                el.attributes
                    .entry(a.name.local.to_string())
                    .or_insert_with(|| a.value.to_string());
            }
        }
    }

    fn remove_from_parent(&mut self, target: &Self::Handle) {
        if let Some(parent) = self.doc.node(*target).parent {
            self.doc.node_mut(parent).children.retain(|&c| c != *target);
            self.doc.node_mut(*target).parent = None;
        }
    }

    fn reparent_children(&mut self, node: &Self::Handle, new_parent: &Self::Handle) {
        let children = std::mem::take(&mut self.doc.node_mut(*node).children);
        for cid in children {
            self.doc.node_mut(cid).parent = Some(*new_parent);
            self.doc.node_mut(*new_parent).children.push(cid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_malformed_and_implicit_html5_per_spec() {
        let html = r#"<!doctype html>
        <title>Spec &amp; Recovery</title>
        <div id="main" class="card primary">
          <p>First<p>Second
          <span><b>Bold</span></b>
        </div>"#;
        let doc = parse(html);
        assert_eq!(doc.title(), "Spec & Recovery");
        assert!(doc.html_element().is_some());
        assert!(doc.body().is_some());
        assert_eq!(doc.elements_by_tag("p").len(), 2);
        let main = doc.get_element_by_id("main").unwrap();
        assert!(doc.text_content(main).contains("First"));
        assert!(doc.text_content(main).contains("Second"));
    }
}
