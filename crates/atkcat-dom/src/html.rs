//! Spec-compliant WHATWG HTML5 parser & fragment parser backed by `html5ever::interface::TreeSink`.

use std::borrow::Cow;
use std::collections::HashMap;

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::TendrilSink;
use html5ever::tree_builder::TreeBuilderOpts;
use html5ever::{parse_document, parse_fragment, Attribute, ExpandedName, LocalName, Namespace as HtmlNs, ParseOpts, QualName};

use crate::{Document, Namespace, NodeData, NodeId};

pub fn parse(input: &str) -> Document {
    let sink = ArenaSink {
        doc: Document::new(),
        names: HashMap::new(),
        quirks: QuirksMode::NoQuirks,
    };
    let opts = ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let parser = parse_document(sink, opts);
    let sink = parser.one(input);
    sink.doc
}

/// Parses an HTML5 fragment in the context of `context_tag` and appends the resulting nodes into `target_parent`.
pub fn parse_fragment_into(doc: &mut Document, target_parent: NodeId, context_tag: &str, input: &str) {
    let ctx_name = QualName::new(
        None,
        HtmlNs::from("http://www.w3.org/1999/xhtml"),
        LocalName::from(context_tag),
    );
    let temp_doc = Document::new();
    let sink = ArenaSink {
        doc: temp_doc,
        names: HashMap::new(),
        quirks: QuirksMode::NoQuirks,
    };
    let parser = parse_fragment(sink, ParseOpts::default(), ctx_name, Vec::new());
    let frag_doc = parser.one(input).doc;

    if let Some(html_id) = frag_doc.html_element() {
        copy_subtree(&frag_doc, html_id, doc, target_parent, true);
    } else {
        copy_subtree(&frag_doc, frag_doc.root, doc, target_parent, true);
    }
}

fn copy_subtree(
    src: &Document,
    src_node: NodeId,
    dst: &mut Document,
    dst_parent: NodeId,
    children_only: bool,
) {
    if children_only {
        for cid in src.children(src_node) {
            copy_subtree(src, cid, dst, dst_parent, false);
        }
        return;
    }
    let new_id = match &src.node(src_node).data {
        NodeData::Text(t) => dst.create_text(t.clone()),
        NodeData::Comment(c) => dst.create_comment(c.clone()),
        NodeData::Element(el) => {
            let id = dst.create_element_ns(el.namespace, &el.tag_name, el.attributes.clone());
            for cid in src.children(src_node) {
                copy_subtree(src, cid, dst, id, false);
            }
            id
        }
        _ => return,
    };
    dst.append_child(dst_parent, new_id);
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
        let ns = if name.ns.as_ref() == "http://www.w3.org/2000/svg" {
            Namespace::Svg
        } else if name.ns.as_ref() == "http://www.w3.org/1998/Math/MathML" {
            Namespace::MathMl
        } else {
            Namespace::Html
        };
        let tag = name.local.to_string();
        let id = self.doc.create_element_ns(ns, &tag, attr_map);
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
                if let Some(last_id) = self.doc.node(*parent).last_child {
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
        if let NodeData::Element(el) = &self.doc.node(*target).data {
            if let Some(frag_id) = el.template_content {
                return frag_id;
            }
        }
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
        self.doc.insert_before(parent, child_id, Some(*sibling));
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
            self.doc.remove_child(parent, *target);
        }
    }

    fn reparent_children(&mut self, node: &Self::Handle, new_parent: &Self::Handle) {
        self.doc.reparent_children(*node, *new_parent);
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

    #[test]
    fn supports_template_svg_and_inner_html_mutations() {
        let html = r#"<!doctype html><html><body>
            <template id="tpl"><span class="item">Templated</span></template>
            <svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>
            <div id="box"></div>
        </body></html>"#;
        let mut doc = parse(html);
        let tpl = doc.get_element_by_id("tpl").unwrap();
        let frag = match &doc.node(tpl).data {
            NodeData::Element(el) => el.template_content.unwrap(),
            _ => panic!("expected template element"),
        };
        assert_eq!(doc.text_content(frag).trim(), "Templated");
        // Template contents are inert (not direct children of <template>)
        assert!(!doc.has_children(tpl));

        let box_id = doc.get_element_by_id("box").unwrap();
        doc.set_inner_html(box_id, "<p class='x'>One</p><p class='y'>Two</p>");
        assert_eq!(doc.query_selector_all("#box > p.y").len(), 1);
        assert_eq!(doc.query_selector_all("#box:has(p.y)").len(), 1);
    }
}
