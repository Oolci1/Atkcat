//! Block, inline formatting context, full Flexbox, CSS Grid, positioned/sticky layout, and text/image sizing.

use std::collections::HashMap;
use std::sync::Arc;

use atkcat_css::{
    AlignItems, BoxSizing, Color, ComputedStyle, Display, EdgeSizes, FlexDirection, FlexWrap,
    Float, GridTrack, JustifyContent, Length, Position, StyleTree, TextAlign, ViewportSize,
};
use atkcat_dom::{DirtyFlags, Document, NodeData, NodeId};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Font measurement abstraction implemented by `atkcat-gfx` (`fontdue`) or a fallback metric.
pub trait FontMetrics {
    fn measure_width(&self, text: &str, font_size: f32, bold: bool) -> f32;
}

pub struct ApproxFontMetrics;

impl FontMetrics for ApproxFontMetrics {
    fn measure_width(&self, text: &str, font_size: f32, _bold: bool) -> f32 {
        (text.chars().count() as f32) * (font_size * 0.54).max(4.0)
    }
}

#[derive(Debug, Clone)]
pub enum BoxKind {
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    LineBreak,
    Text(Vec<TextLine>),
    Image(Arc<DecodedImage>),
}

#[derive(Debug, Clone)]
pub struct TextLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone)]
pub struct LayoutBox {
    pub node_id: NodeId,
    pub kind: BoxKind,
    pub style: ComputedStyle,
    pub content: Rect,
    pub padding: EdgeSizes,
    pub border: EdgeSizes,
    pub margin: EdgeSizes,
    pub children: Vec<LayoutBox>,
}

impl LayoutBox {
    pub fn border_box(&self) -> Rect {
        Rect {
            x: self.content.x - self.padding.left - self.border.left,
            y: self.content.y - self.padding.top - self.border.top,
            width: self.content.width
                + self.padding.left
                + self.padding.right
                + self.border.left
                + self.border.right,
            height: self.content.height
                + self.padding.top
                + self.padding.bottom
                + self.border.top
                + self.border.bottom,
        }
    }

    pub fn margin_box_width(&self) -> f32 {
        self.border_box().width + self.margin.left + self.margin.right
    }

    pub fn margin_box_height(&self) -> f32 {
        self.border_box().height + self.margin.top + self.margin.bottom
    }

    pub fn is_inline_level(&self) -> bool {
        matches!(
            self.kind,
            BoxKind::Inline
                | BoxKind::InlineBlock
                | BoxKind::InlineFlex
                | BoxKind::InlineGrid
                | BoxKind::LineBreak
                | BoxKind::Text(_)
                | BoxKind::Image(_)
        )
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
        if matches!(self.kind, BoxKind::Text(_)) {
            return None;
        }
        let mut ordered: Vec<&LayoutBox> = self.children.iter().collect();
        ordered.sort_by_key(|c| c.style.z_index);
        for child in ordered.into_iter().rev() {
            if let Some(hit) = child.hit_test(x, y) {
                return Some(hit);
            }
        }
        if self.border_box().contains(x, y) {
            Some(self.node_id)
        } else {
            None
        }
    }
}

pub fn build_and_layout(
    doc: &Document,
    styles: &StyleTree,
    viewport: ViewportSize,
) -> Option<LayoutBox> {
    build_and_layout_full(doc, styles, viewport, &ApproxFontMetrics, &HashMap::new(), None)
}

pub fn build_and_layout_with_metrics(
    doc: &Document,
    styles: &StyleTree,
    viewport: ViewportSize,
    metrics: &dyn FontMetrics,
) -> Option<LayoutBox> {
    build_and_layout_full(doc, styles, viewport, metrics, &HashMap::new(), None)
}

pub fn build_and_layout_full(
    doc: &Document,
    styles: &StyleTree,
    viewport: ViewportSize,
    metrics: &dyn FontMetrics,
    images: &HashMap<NodeId, Arc<DecodedImage>>,
    focused_node: Option<NodeId>,
) -> Option<LayoutBox> {
    let start_node = doc.html_element().unwrap_or(doc.root);
    let mut root_box = build_box(doc, start_node, styles, images, focused_node)?;
    let containing = Rect {
        x: 0.0,
        y: 0.0,
        width: viewport.width,
        height: viewport.height,
    };
    layout_box(&mut root_box, containing, viewport, metrics);
    Some(root_box)
}

/// Incrementally updates `existing` layout tree using DOM dirty bits.
/// Returns `true` if layout was recomputed, or `false` if the tree was completely clean.
pub fn update_layout_incremental(
    existing: &mut Option<LayoutBox>,
    last_viewport: &mut ViewportSize,
    doc: &Document,
    styles: &StyleTree,
    viewport: ViewportSize,
    metrics: &dyn FontMetrics,
    images: &HashMap<NodeId, Arc<DecodedImage>>,
    focused_node: Option<NodeId>,
) -> bool {
    let start_node = doc.html_element().unwrap_or(doc.root);
    let vp_changed = *last_viewport != viewport;

    let Some(root_box) = existing.as_mut() else {
        *last_viewport = viewport;
        *existing = build_and_layout_full(doc, styles, viewport, metrics, images, focused_node);
        return true;
    };

    if vp_changed || root_box.node_id != start_node {
        *last_viewport = viewport;
        *existing = build_and_layout_full(doc, styles, viewport, metrics, images, focused_node);
        return true;
    }

    let root_dirty = doc.node(start_node).dirty;
    if !root_dirty.intersects(DirtyFlags::LAYOUT | DirtyFlags::CHILD_LAYOUT) {
        return false;
    }

    let changed = sync_box_incremental(root_box, doc, styles, images, focused_node);
    if !changed {
        return false;
    }

    let containing = Rect {
        x: 0.0,
        y: 0.0,
        width: viewport.width,
        height: viewport.height,
    };
    layout_box(root_box, containing, viewport, metrics);
    true
}

fn sync_box_incremental(
    b: &mut LayoutBox,
    doc: &Document,
    styles: &StyleTree,
    images: &HashMap<NodeId, Arc<DecodedImage>>,
    focused_node: Option<NodeId>,
) -> bool {
    let dirty = doc.node(b.node_id).dirty;
    if dirty.contains(DirtyFlags::LAYOUT) {
        if let Some(rebuilt) = build_box(doc, b.node_id, styles, images, focused_node) {
            *b = rebuilt;
            return true;
        }
        return true;
    }
    if !dirty.contains(DirtyFlags::CHILD_LAYOUT) {
        return false;
    }

    // Check if child list structure changed (e.g. appendChild / removeChild / innerHTML).
    let expected_children: Vec<NodeId> = doc
        .children(b.node_id)
        .filter(|&cid| match &doc.node(cid).data {
            NodeData::Text(t) => !t.trim().is_empty(),
            NodeData::Element(_) => styles
                .get(cid)
                .map(|s| s.display != Display::None)
                .unwrap_or(false),
            _ => false,
        })
        .collect();

    if b.children.len() != expected_children.len()
        || b.children
            .iter()
            .zip(expected_children.iter())
            .any(|(cb, &eid)| cb.node_id != eid)
    {
        if let Some(rebuilt) = build_box(doc, b.node_id, styles, images, focused_node) {
            *b = rebuilt;
        }
        return true;
    }

    let mut any_child_changed = false;
    for cb in &mut b.children {
        if sync_box_incremental(cb, doc, styles, images, focused_node) {
            any_child_changed = true;
        }
    }
    any_child_changed
}

fn build_box(
    doc: &Document,
    node_id: NodeId,
    styles: &StyleTree,
    images: &HashMap<NodeId, Arc<DecodedImage>>,
    focused_node: Option<NodeId>,
) -> Option<LayoutBox> {
    let style = styles.get(node_id)?.clone();
    match &doc.node(node_id).data {
        NodeData::Document | NodeData::DocumentFragment => {
            let mut children = Vec::new();
            for cid in doc.children(node_id) {
                if let Some(cb) = build_box(doc, cid, styles, images, focused_node) {
                    children.push(cb);
                }
            }
            Some(LayoutBox {
                node_id,
                kind: BoxKind::Block,
                style,
                content: Rect::default(),
                padding: EdgeSizes::default(),
                border: EdgeSizes::default(),
                margin: EdgeSizes::default(),
                children,
            })
        }
        NodeData::Element(el) => {
            if style.display == Display::None {
                return None;
            }
            if el.tag_name == "br" {
                return Some(LayoutBox {
                    node_id,
                    kind: BoxKind::LineBreak,
                    padding: EdgeSizes::default(),
                    border: EdgeSizes::default(),
                    margin: EdgeSizes::default(),
                    style,
                    content: Rect::default(),
                    children: Vec::new(),
                });
            }
            if el.tag_name == "img" || (el.tag_name == "svg" && images.contains_key(&node_id)) {
                if let Some(img) = images.get(&node_id) {
                    return Some(LayoutBox {
                        node_id,
                        kind: BoxKind::Image(img.clone()),
                        padding: style.padding,
                        border: style.border_width,
                        margin: style.margin,
                        style,
                        content: Rect::default(),
                        children: Vec::new(),
                    });
                }
            }
            let kind = match style.display {
                Display::Flex => BoxKind::Flex,
                Display::InlineFlex => BoxKind::InlineFlex,
                Display::Grid => BoxKind::Grid,
                Display::InlineGrid => BoxKind::InlineGrid,
                Display::Inline => BoxKind::Inline,
                Display::InlineBlock => BoxKind::InlineBlock,
                _ => BoxKind::Block,
            };
            let mut children = Vec::new();
            for cid in doc.children(node_id) {
                if let Some(cb) = build_box(doc, cid, styles, images, focused_node) {
                    children.push(cb);
                }
            }
            if matches!(el.tag_name.as_str(), "input" | "button" | "textarea") && children.is_empty() {
                let is_focused = focused_node == Some(node_id);
                let val = el.attr("value").unwrap_or("");
                let placeholder = el.attr("placeholder").unwrap_or("");
                let (display_txt, txt_color) = if !val.is_empty() {
                    let s = if is_focused { format!("{val}|") } else { val.to_string() };
                    (s, style.color)
                } else if is_focused {
                    ("|".to_string(), style.color)
                } else if !placeholder.is_empty() {
                    (placeholder.to_string(), Color::rgb(156, 163, 175))
                } else {
                    (String::new(), style.color)
                };
                if !display_txt.is_empty() {
                    let mut text_style = style.clone();
                    text_style.color = txt_color;
                    children.push(LayoutBox {
                        node_id,
                        kind: BoxKind::Text(vec![TextLine {
                            text: display_txt,
                            x: 0.0,
                            y: 0.0,
                            width: 0.0,
                            height: 0.0,
                        }]),
                        style: text_style,
                        content: Rect::default(),
                        padding: EdgeSizes::default(),
                        border: EdgeSizes::default(),
                        margin: EdgeSizes::default(),
                        children: Vec::new(),
                    });
                }
            }
            Some(LayoutBox {
                node_id,
                kind,
                padding: style.padding,
                border: style.border_width,
                margin: style.margin,
                style,
                content: Rect::default(),
                children,
            })
        }
        NodeData::Text(text) => {
            let collapsed = collapse_whitespace(text);
            if collapsed.is_empty() {
                return None;
            }
            Some(LayoutBox {
                node_id,
                kind: BoxKind::Text(vec![TextLine {
                    text: collapsed,
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                }]),
                style,
                content: Rect::default(),
                padding: EdgeSizes::default(),
                border: EdgeSizes::default(),
                margin: EdgeSizes::default(),
                children: Vec::new(),
            })
        }
        _ => None,
    }
}

fn measure_intrinsic_width(b: &LayoutBox, metrics: &dyn FontMetrics) -> f32 {
    let horiz_pad_border = b.padding.left + b.padding.right + b.border.left + b.border.right;
    match &b.kind {
        BoxKind::Image(img) => {
            let w = match b.style.width {
                Length::Px(px) => px,
                _ => img.width as f32,
            };
            w + horiz_pad_border
        }
        BoxKind::Text(lines) => lines
            .first()
            .map(|l| metrics.measure_width(&l.text, b.style.font_size, b.style.font_bold))
            .unwrap_or(0.0),
        _ => {
            if let Length::Px(px) = b.style.width {
                return if b.style.box_sizing == BoxSizing::BorderBox {
                    px
                } else {
                    px + horiz_pad_border
                };
            }
            if matches!(b.kind, BoxKind::Flex | BoxKind::InlineFlex)
                && matches!(
                    b.style.flex_direction,
                    FlexDirection::Row | FlexDirection::RowReverse
                )
            {
                let gap = b.style.column_gap * (b.children.len().saturating_sub(1) as f32);
                let sum: f32 = b
                    .children
                    .iter()
                    .map(|c| measure_intrinsic_width(c, metrics) + c.margin.left + c.margin.right)
                    .sum();
                return sum + gap + horiz_pad_border;
            }
            let inline_gaps = b
                .children
                .iter()
                .filter(|c| c.is_inline_level() && !matches!(c.kind, BoxKind::LineBreak))
                .count()
                .saturating_sub(1) as f32
                * 6.0;
            let inner: f32 = b
                .children
                .iter()
                .map(|c| measure_intrinsic_width(c, metrics) + c.margin.left + c.margin.right)
                .sum();
            inner + inline_gaps + horiz_pad_border
        }
    }
}

fn resolve_content_width(b: &LayoutBox, containing_w: f32, metrics: &dyn FontMetrics) -> f32 {
    let horiz_pad_border = b.padding.left + b.padding.right + b.border.left + b.border.right;
    let horiz_edges = b.margin.left + b.margin.right + horiz_pad_border;
    let avail_w = (containing_w - horiz_edges).max(0.0);

    let mut w = match b.style.width {
        Length::Px(px) => {
            if b.style.box_sizing == BoxSizing::BorderBox {
                (px - horiz_pad_border).max(0.0)
            } else {
                px.max(0.0)
            }
        }
        Length::Percent(p) => {
            let raw = (containing_w * p / 100.0).max(0.0);
            if b.style.box_sizing == BoxSizing::BorderBox {
                (raw - horiz_pad_border).max(0.0)
            } else {
                raw
            }
        }
        Length::Auto => {
            if matches!(
                b.kind,
                BoxKind::Inline | BoxKind::InlineBlock | BoxKind::InlineFlex | BoxKind::InlineGrid
            ) || b.style.float != Float::None
            {
                let intrinsic = (measure_intrinsic_width(b, metrics) - horiz_pad_border).max(0.0);
                intrinsic.min(avail_w)
            } else {
                avail_w
            }
        }
    };

    if let Length::Px(min_w) = b.style.min_width {
        w = w.max(min_w);
    }
    if let Length::Px(max_w) = b.style.max_width {
        w = w.min(max_w);
    }
    w.max(0.0)
}

fn resolve_content_height(b: &LayoutBox, containing_h: f32, auto_h: f32) -> f32 {
    let vert_pad_border = b.padding.top + b.padding.bottom + b.border.top + b.border.bottom;
    let mut h = match b.style.height {
        Length::Px(px) => {
            if b.style.box_sizing == BoxSizing::BorderBox {
                (px - vert_pad_border).max(0.0)
            } else {
                px.max(0.0)
            }
        }
        Length::Percent(p) => {
            let raw = (containing_h * p / 100.0).max(0.0);
            if b.style.box_sizing == BoxSizing::BorderBox {
                (raw - vert_pad_border).max(0.0)
            } else {
                raw
            }
        }
        Length::Auto => auto_h,
    };

    if let Length::Px(min_h) = b.style.min_height {
        h = h.max(min_h);
    }
    if let Length::Px(max_h) = b.style.max_height {
        h = h.min(max_h);
    }
    h.max(0.0)
}

fn layout_box(
    b: &mut LayoutBox,
    containing: Rect,
    viewport: ViewportSize,
    metrics: &dyn FontMetrics,
) {
    match &b.kind {
        BoxKind::LineBreak => {
            b.content = Rect {
                x: containing.x,
                y: containing.y,
                width: 0.0,
                height: b.style.line_height.max(16.0),
            };
        }
        BoxKind::Text(_) => layout_text(b, containing, metrics),
        BoxKind::Image(img) => {
            let img_w = img.width as f32;
            let img_h = img.height as f32;
            let w = b.style.width.to_px_or(containing.width, img_w);
            let h = b
                .style
                .height
                .to_px_or(containing.height, img_h * (w / img_w.max(1.0)));
            b.content = Rect {
                x: containing.x + b.margin.left + b.border.left + b.padding.left,
                y: containing.y + b.margin.top + b.border.top + b.padding.top,
                width: w.max(0.0),
                height: h.max(0.0),
            };
        }
        BoxKind::Flex | BoxKind::InlineFlex => layout_flex(b, containing, viewport, metrics),
        BoxKind::Grid | BoxKind::InlineGrid => layout_grid(b, containing, viewport, metrics),
        BoxKind::Block | BoxKind::Inline | BoxKind::InlineBlock => {
            layout_block(b, containing, viewport, metrics);
        }
    }

    if matches!(b.style.position, Position::Relative | Position::Sticky) {
        let dx = match (b.style.left, b.style.right) {
            (Length::Px(l), _) => l,
            (_, Length::Px(r)) => -r,
            _ => 0.0,
        };
        let dy = if b.style.position == Position::Relative {
            match (b.style.top, b.style.bottom) {
                (Length::Px(t), _) => t,
                (_, Length::Px(bot)) => -bot,
                _ => 0.0,
            }
        } else {
            0.0
        };
        if dx != 0.0 || dy != 0.0 {
            shift_box(b, dx, dy);
        }
    }
}

fn layout_block(
    b: &mut LayoutBox,
    containing: Rect,
    viewport: ViewportSize,
    metrics: &dyn FontMetrics,
) {
    let content_w = resolve_content_width(b, containing.width, metrics);
    let total_box_w = content_w
        + b.padding.left
        + b.padding.right
        + b.border.left
        + b.border.right;

    let margin_left = if b.style.margin_left_auto && b.style.margin_right_auto {
        ((containing.width - total_box_w) / 2.0).max(0.0)
    } else {
        b.margin.left
    };

    b.content.x = containing.x + margin_left + b.border.left + b.padding.left;
    b.content.y = containing.y + b.margin.top + b.border.top + b.padding.top;
    b.content.width = content_w;

    let mut cursor_y = b.content.y;
    let mut i = 0usize;
    let n = b.children.len();

    while i < n {
        if matches!(
            b.children[i].style.position,
            Position::Absolute | Position::Fixed
        ) {
            let child = &mut b.children[i];
            let anchor = if child.style.position == Position::Fixed {
                Rect { x: 0.0, y: 0.0, width: viewport.width, height: viewport.height }
            } else {
                Rect { x: b.content.x, y: b.content.y, width: content_w, height: containing.height }
            };
            let cx = anchor.x + child.style.left.to_px_or(anchor.width, 0.0);
            let cy = anchor.y + child.style.top.to_px_or(anchor.height, 0.0);
            layout_box(
                child,
                Rect { x: cx, y: cy, width: anchor.width, height: anchor.height },
                viewport,
                metrics,
            );
            let mut shift_x = 0.0f32;
            let mut shift_y = 0.0f32;
            if child.style.left == Length::Auto {
                if let Length::Px(r) = child.style.right {
                    shift_x = (anchor.x + anchor.width - r - child.margin_box_width()) - cx;
                } else if let Length::Percent(p) = child.style.right {
                    let r = anchor.width * p / 100.0;
                    shift_x = (anchor.x + anchor.width - r - child.margin_box_width()) - cx;
                }
            }
            if child.style.top == Length::Auto {
                if let Length::Px(bot) = child.style.bottom {
                    shift_y = (anchor.y + anchor.height - bot - child.margin_box_height()) - cy;
                } else if let Length::Percent(p) = child.style.bottom {
                    let bot = anchor.height * p / 100.0;
                    shift_y = (anchor.y + anchor.height - bot - child.margin_box_height()) - cy;
                }
            }
            if shift_x != 0.0 || shift_y != 0.0 {
                shift_box(child, shift_x, shift_y);
            }
            i += 1;
            continue;
        }

        if b.children[i].style.float != Float::None {
            let mut left_x = b.content.x;
            let mut right_x = b.content.x + content_w;
            let mut row_h = 0.0f32;
            while i < n && b.children[i].style.float != Float::None {
                let child = &mut b.children[i];
                let fl = child.style.float;
                let est_w = measure_intrinsic_width(child, metrics).min(content_w);
                let cx = if fl == Float::Right {
                    (right_x - est_w).max(b.content.x)
                } else {
                    left_x
                };
                layout_box(
                    child,
                    Rect { x: cx, y: cursor_y, width: est_w, height: containing.height },
                    viewport,
                    metrics,
                );
                let actual_w = child.margin_box_width();
                if fl == Float::Right {
                    right_x = (right_x - actual_w).max(b.content.x);
                } else {
                    left_x += actual_w;
                }
                row_h = row_h.max(child.margin_box_height());
                i += 1;
            }
            cursor_y += row_h;
            continue;
        }

        if b.children[i].is_inline_level() {
            let run_start = i;
            while i < n
                && b.children[i].is_inline_level()
                && !matches!(
                    b.children[i].style.position,
                    Position::Absolute | Position::Fixed
                )
            {
                i += 1;
            }
            cursor_y = layout_inline_run(
                &mut b.children[run_start..i],
                b.content.x,
                cursor_y,
                content_w,
                containing.height,
                b.style.text_align,
                viewport,
                metrics,
            );
        } else {
            let child = &mut b.children[i];
            let child_containing = Rect {
                x: b.content.x,
                y: cursor_y,
                width: content_w,
                height: containing.height,
            };
            layout_box(child, child_containing, viewport, metrics);
            cursor_y += child.margin_box_height();
            i += 1;
        }
    }

    let auto_h = (cursor_y - b.content.y).max(0.0);
    b.content.height = resolve_content_height(b, containing.height, auto_h);
}

#[allow(clippy::too_many_arguments)]
fn layout_inline_run(
    children: &mut [LayoutBox],
    start_x: f32,
    start_y: f32,
    max_w: f32,
    containing_h: f32,
    text_align: TextAlign,
    viewport: ViewportSize,
    metrics: &dyn FontMetrics,
) -> f32 {
    let mut cursor_x = start_x;
    let mut cursor_y = start_y;
    let mut line_h = 0.0f32;
    let mut line_indices: Vec<usize> = Vec::new();
    let space_gap = 6.0f32;

    for idx in 0..children.len() {
        if matches!(children[idx].kind, BoxKind::LineBreak) {
            align_inline_line(
                children,
                &line_indices,
                start_x,
                max_w,
                (cursor_x - space_gap).max(start_x),
                line_h,
                text_align,
            );
            line_indices.clear();
            cursor_x = start_x;
            cursor_y += line_h.max(18.0);
            line_h = 0.0;
            continue;
        }

        let est_w = measure_intrinsic_width(&children[idx], metrics)
            + children[idx].margin.left
            + children[idx].margin.right;

        if !line_indices.is_empty() && cursor_x + est_w > start_x + max_w + 1.0 {
            align_inline_line(
                children,
                &line_indices,
                start_x,
                max_w,
                (cursor_x - space_gap).max(start_x),
                line_h,
                text_align,
            );
            line_indices.clear();
            cursor_x = start_x;
            cursor_y += line_h.max(20.0);
            line_h = 0.0;
        }

        let avail = (start_x + max_w - cursor_x).max(0.0);
        let child_rect = Rect {
            x: cursor_x,
            y: cursor_y,
            width: if matches!(children[idx].kind, BoxKind::Text(_)) {
                avail.max(40.0)
            } else {
                max_w
            },
            height: containing_h,
        };
        layout_box(&mut children[idx], child_rect, viewport, metrics);
        let cw = children[idx].margin_box_width();
        let ch = children[idx].margin_box_height();
        cursor_x += cw + space_gap;
        line_h = line_h.max(ch);
        line_indices.push(idx);
    }

    if !line_indices.is_empty() {
        align_inline_line(
            children,
            &line_indices,
            start_x,
            max_w,
            (cursor_x - space_gap).max(start_x),
            line_h,
            text_align,
        );
        cursor_y += line_h;
    }

    cursor_y
}

fn align_inline_line(
    children: &mut [LayoutBox],
    indices: &[usize],
    start_x: f32,
    max_w: f32,
    end_x: f32,
    line_h: f32,
    text_align: TextAlign,
) {
    let used_w = (end_x - start_x).max(0.0);
    let free = (max_w - used_w).max(0.0);
    let dx = match text_align {
        TextAlign::Center => free / 2.0,
        TextAlign::Right => free,
        TextAlign::Left => 0.0,
    };
    for &idx in indices {
        let ch = children[idx].margin_box_height();
        let dy = ((line_h - ch) / 2.0).max(0.0);
        if dx > 0.5 || dy > 0.5 {
            shift_box(&mut children[idx], dx, dy);
        }
    }
}

fn layout_flex(
    b: &mut LayoutBox,
    containing: Rect,
    viewport: ViewportSize,
    metrics: &dyn FontMetrics,
) {
    let content_w = resolve_content_width(b, containing.width, metrics);
    b.content.x = containing.x + b.margin.left + b.border.left + b.padding.left;
    b.content.y = containing.y + b.margin.top + b.border.top + b.padding.top;
    b.content.width = content_w;

    if b.children.is_empty() {
        b.content.height = resolve_content_height(b, containing.height, 0.0);
        return;
    }

    b.children.sort_by_key(|c| c.style.order);

    let col_gap = b.style.column_gap;
    let row_gap = b.style.row_gap;
    let is_row = matches!(
        b.style.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let is_reverse = matches!(
        b.style.flex_direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    );

    if is_row {
        let mut base_widths = Vec::with_capacity(b.children.len());
        for child in &b.children {
            let basis = match child.style.flex_basis {
                Length::Auto => child.style.width,
                other => other,
            };
            let w = match basis {
                Length::Px(px) => px,
                Length::Percent(p) => content_w * p / 100.0,
                Length::Auto => measure_intrinsic_width(child, metrics).min(content_w),
            };
            base_widths.push(w.max(0.0));
        }

        // Partition items into flex lines
        let mut lines: Vec<Vec<usize>> = Vec::new();
        if matches!(b.style.flex_wrap, FlexWrap::Wrap | FlexWrap::WrapReverse) {
            let mut cur_line = Vec::new();
            let mut cur_w = 0.0f32;
            for (idx, &bw) in base_widths.iter().enumerate() {
                let needed = if cur_line.is_empty() { bw } else { cur_w + col_gap + bw };
                if !cur_line.is_empty() && needed > content_w + 0.5 {
                    lines.push(cur_line);
                    cur_line = vec![idx];
                    cur_w = bw;
                } else {
                    cur_w = needed;
                    cur_line.push(idx);
                }
            }
            if !cur_line.is_empty() {
                lines.push(cur_line);
            }
        } else {
            lines.push((0..b.children.len()).collect());
        }

        if b.style.flex_wrap == FlexWrap::WrapReverse {
            lines.reverse();
        }

        let mut cursor_y = b.content.y;
        for (line_idx, line) in lines.iter().enumerate() {
            let total_gap = col_gap * (line.len().saturating_sub(1) as f32);
            let usable_w = (content_w - total_gap).max(0.0);
            let sum_base: f32 = line.iter().map(|&i| base_widths[i]).sum();
            let mut resolved_w: Vec<f32> = line.iter().map(|&i| base_widths[i]).collect();

            if sum_base < usable_w {
                let free = usable_w - sum_base;
                let total_grow: f32 = line.iter().map(|&i| b.children[i].style.flex_grow).sum();
                if total_grow > 0.0 {
                    for (k, &idx) in line.iter().enumerate() {
                        let g = b.children[idx].style.flex_grow;
                        if g > 0.0 {
                            resolved_w[k] += free * (g / total_grow);
                        }
                    }
                }
            } else if sum_base > usable_w {
                let overflow = sum_base - usable_w;
                let total_shrink_weight: f32 = line
                    .iter()
                    .enumerate()
                    .map(|(k, &idx)| b.children[idx].style.flex_shrink * resolved_w[k])
                    .sum();
                if total_shrink_weight > 0.0 {
                    for (k, &idx) in line.iter().enumerate() {
                        let sw = b.children[idx].style.flex_shrink * resolved_w[k];
                        resolved_w[k] = (resolved_w[k] - overflow * (sw / total_shrink_weight)).max(0.0);
                    }
                }
            }

            let used_total: f32 = resolved_w.iter().sum::<f32>() + total_gap;
            let free_space = (content_w - used_total).max(0.0);
            let auto_margins: usize = line
                .iter()
                .map(|&idx| {
                    usize::from(b.children[idx].style.margin_left_auto)
                        + usize::from(b.children[idx].style.margin_right_auto)
                })
                .sum();
            let auto_slot = if auto_margins > 0 {
                free_space / (auto_margins as f32)
            } else {
                0.0
            };

            let mut cursor_x = b.content.x;
            let mut extra_gap = 0.0f32;
            if auto_margins == 0 {
                match b.style.justify_content {
                    JustifyContent::Center => cursor_x += free_space / 2.0,
                    JustifyContent::FlexEnd => cursor_x += free_space,
                    JustifyContent::SpaceBetween if line.len() > 1 => {
                        extra_gap = free_space / ((line.len() - 1) as f32);
                    }
                    JustifyContent::SpaceAround if !line.is_empty() => {
                        let pad = free_space / (line.len() as f32);
                        cursor_x += pad / 2.0;
                        extra_gap = pad;
                    }
                    JustifyContent::SpaceEvenly if !line.is_empty() => {
                        let pad = free_space / ((line.len() + 1) as f32);
                        cursor_x += pad;
                        extra_gap = pad;
                    }
                    _ => {}
                }
            }

            let order_iter: Vec<usize> = if is_reverse {
                (0..line.len()).rev().collect()
            } else {
                (0..line.len()).collect()
            };

            let mut line_max_h = 0.0f32;
            for k in &order_iter {
                let idx = line[*k];
                let cw = resolved_w[*k];
                if b.children[idx].style.margin_left_auto {
                    cursor_x += auto_slot;
                }
                layout_box(
                    &mut b.children[idx],
                    Rect { x: cursor_x, y: cursor_y, width: cw, height: containing.height },
                    viewport,
                    metrics,
                );
                line_max_h = line_max_h.max(b.children[idx].margin_box_height());
                cursor_x += cw + col_gap + extra_gap;
                if b.children[idx].style.margin_right_auto {
                    cursor_x += auto_slot;
                }
            }

            for &idx in line {
                let ch = b.children[idx].margin_box_height();
                if ch < line_max_h {
                    let dy = match b.style.align_items {
                        AlignItems::Center => (line_max_h - ch) / 2.0,
                        AlignItems::FlexEnd => line_max_h - ch,
                        _ => 0.0,
                    };
                    if dy > 0.0 {
                        shift_box(&mut b.children[idx], 0.0, dy);
                    }
                }
            }

            cursor_y += line_max_h;
            if line_idx + 1 < lines.len() {
                cursor_y += row_gap;
            }
        }

        let auto_h = (cursor_y - b.content.y).max(0.0);
        b.content.height = resolve_content_height(b, containing.height, auto_h);
        if b.content.height > auto_h + 0.5 && b.style.align_items == AlignItems::Center {
            let dy = (b.content.height - auto_h) / 2.0;
            for child in &mut b.children {
                shift_box(child, 0.0, dy);
            }
        }
    } else {
        let mut cursor_y = b.content.y;
        let child_count = b.children.len();
        let indices: Vec<usize> = if is_reverse {
            (0..child_count).rev().collect()
        } else {
            (0..child_count).collect()
        };
        for (pos, idx) in indices.into_iter().enumerate() {
            layout_box(
                &mut b.children[idx],
                Rect { x: b.content.x, y: cursor_y, width: content_w, height: containing.height },
                viewport,
                metrics,
            );
            cursor_y += b.children[idx].margin_box_height();
            if pos + 1 < child_count {
                cursor_y += row_gap;
            }
        }
        let auto_h = (cursor_y - b.content.y).max(0.0);
        b.content.height = resolve_content_height(b, containing.height, auto_h);
        if b.content.height > auto_h + 0.5 && b.style.align_items == AlignItems::Center {
            let dy = (b.content.height - auto_h) / 2.0;
            for child in &mut b.children {
                shift_box(child, 0.0, dy);
            }
        }
    }
}

fn layout_grid(
    b: &mut LayoutBox,
    containing: Rect,
    viewport: ViewportSize,
    metrics: &dyn FontMetrics,
) {
    let content_w = resolve_content_width(b, containing.width, metrics);
    b.content.x = containing.x + b.margin.left + b.border.left + b.padding.left;
    b.content.y = containing.y + b.margin.top + b.border.top + b.padding.top;
    b.content.width = content_w;

    if b.children.is_empty() {
        b.content.height = resolve_content_height(b, containing.height, 0.0);
        return;
    }

    let col_gap = b.style.column_gap;
    let row_gap = b.style.row_gap;
    let col_tracks = if b.style.grid_template_columns.is_empty() {
        vec![GridTrack::Fr(1.0)]
    } else {
        b.style.grid_template_columns.clone()
    };
    let num_cols = col_tracks.len().max(1);
    let col_widths = resolve_grid_tracks(&col_tracks, content_w, col_gap);

    // Place each child in grid cells (1-based CSS line numbers -> 0-based grid coords)
    let mut placements: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(b.children.len());
    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let mut auto_row = 0usize;
    let mut auto_col = 0usize;

    for child in &b.children {
        let col_span = match (child.style.grid_column_start, child.style.grid_column_end) {
            (Some(s), Some(e)) => (e - s).max(1) as usize,
            (None, Some(neg_span)) if neg_span < 0 => (-neg_span) as usize,
            _ => 1,
        }
        .min(num_cols);
        let row_span = match (child.style.grid_row_start, child.style.grid_row_end) {
            (Some(s), Some(e)) => (e - s).max(1) as usize,
            (None, Some(neg_span)) if neg_span < 0 => (-neg_span) as usize,
            _ => 1,
        };

        let (c_start, r_start) = if let Some(cs) = child.style.grid_column_start {
            let c0 = ((cs - 1).max(0) as usize).min(num_cols.saturating_sub(col_span));
            let r0 = if let Some(rs) = child.style.grid_row_start {
                (rs - 1).max(0) as usize
            } else {
                let mut r = auto_row;
                loop {
                    ensure_grid_rows(&mut occupied, r + row_span, num_cols);
                    if is_cells_free(&occupied, r, c0, row_span, col_span) {
                        break r;
                    }
                    r += 1;
                }
            };
            (c0, r0)
        } else {
            loop {
                ensure_grid_rows(&mut occupied, auto_row + row_span, num_cols);
                if auto_col + col_span <= num_cols
                    && is_cells_free(&occupied, auto_row, auto_col, row_span, col_span)
                {
                    break (auto_col, auto_row);
                }
                auto_col += 1;
                if auto_col >= num_cols {
                    auto_col = 0;
                    auto_row += 1;
                }
            }
        };

        ensure_grid_rows(&mut occupied, r_start + row_span, num_cols);
        mark_cells(&mut occupied, r_start, c_start, row_span, col_span);
        placements.push((r_start, c_start, row_span, col_span));
    }

    let num_rows = occupied.len().max(1);
    let mut col_x = Vec::with_capacity(num_cols);
    let mut cx = b.content.x;
    for &cw in &col_widths {
        col_x.push(cx);
        cx += cw + col_gap;
    }

    // First pass: layout each item at its column width to measure row heights
    let mut row_heights = vec![0.0f32; num_rows];
    for (r_idx, track) in b.style.grid_template_rows.iter().enumerate() {
        if r_idx < num_rows {
            if let GridTrack::Px(px) = track {
                row_heights[r_idx] = *px;
            }
        }
    }

    for (idx, child) in b.children.iter_mut().enumerate() {
        let (r0, c0, r_span, c_span) = placements[idx];
        let item_w: f32 = col_widths[c0..(c0 + c_span).min(num_cols)]
            .iter()
            .sum::<f32>()
            + col_gap * (c_span.saturating_sub(1) as f32);
        layout_box(
            child,
            Rect { x: col_x[c0], y: b.content.y, width: item_w, height: containing.height },
            viewport,
            metrics,
        );
        if r_span == 1 {
            row_heights[r0] = row_heights[r0].max(child.margin_box_height());
        }
    }

    let mut row_y = Vec::with_capacity(num_rows);
    let mut cy = b.content.y;
    for &rh in &row_heights {
        row_y.push(cy);
        cy += rh + row_gap;
    }

    // Second pass: shift items vertically into their final row y-position
    for (idx, child) in b.children.iter_mut().enumerate() {
        let (r0, _, _, _) = placements[idx];
        let dy = row_y[r0] - b.content.y;
        if dy != 0.0 {
            shift_box(child, 0.0, dy);
        }
    }

    let total_h = (cy - row_gap - b.content.y).max(0.0);
    b.content.height = resolve_content_height(b, containing.height, total_h);
}

fn resolve_grid_tracks(tracks: &[GridTrack], avail: f32, gap: f32) -> Vec<f32> {
    let total_gap = gap * (tracks.len().saturating_sub(1) as f32);
    let usable = (avail - total_gap).max(0.0);
    let mut fixed = 0.0f32;
    let mut total_fr = 0.0f32;
    let mut out = vec![0.0f32; tracks.len()];

    for (i, t) in tracks.iter().enumerate() {
        match t {
            GridTrack::Px(px) => {
                out[i] = *px;
                fixed += *px;
            }
            GridTrack::Percent(p) => {
                let w = avail * p / 100.0;
                out[i] = w;
                fixed += w;
            }
            GridTrack::Fr(fr) => {
                total_fr += *fr;
            }
            GridTrack::Auto => {
                total_fr += 1.0;
            }
            GridTrack::MinMax(min_t, max_t) => {
                let min_px = match min_t.as_ref() {
                    GridTrack::Px(p) => *p,
                    _ => 0.0,
                };
                match max_t.as_ref() {
                    GridTrack::Fr(fr) => {
                        out[i] = min_px;
                        total_fr += *fr;
                    }
                    GridTrack::Px(p) => {
                        let w = (*p).max(min_px);
                        out[i] = w;
                        fixed += w;
                    }
                    _ => total_fr += 1.0,
                }
            }
        }
    }

    let rem = (usable - fixed).max(0.0);
    if total_fr > 0.0 {
        for (i, t) in tracks.iter().enumerate() {
            match t {
                GridTrack::Fr(fr) => out[i] = rem * (*fr / total_fr),
                GridTrack::Auto => out[i] = rem * (1.0 / total_fr),
                GridTrack::MinMax(_, max_t) => {
                    if let GridTrack::Fr(fr) = max_t.as_ref() {
                        out[i] = out[i].max(rem * (*fr / total_fr));
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn ensure_grid_rows(occupied: &mut Vec<Vec<bool>>, rows: usize, cols: usize) {
    while occupied.len() < rows {
        occupied.push(vec![false; cols]);
    }
}

fn is_cells_free(occupied: &[Vec<bool>], r0: usize, c0: usize, rs: usize, cs: usize) -> bool {
    for r in r0..r0 + rs {
        for c in c0..c0 + cs {
            if occupied[r][c] {
                return false;
            }
        }
    }
    true
}

fn mark_cells(occupied: &mut [Vec<bool>], r0: usize, c0: usize, rs: usize, cs: usize) {
    for r in r0..r0 + rs {
        for c in c0..c0 + cs {
            occupied[r][c] = true;
        }
    }
}

fn shift_box(b: &mut LayoutBox, dx: f32, dy: f32) {
    b.content.x += dx;
    b.content.y += dy;
    if let BoxKind::Text(lines) = &mut b.kind {
        for line in lines {
            line.x += dx;
            line.y += dy;
        }
    }
    for child in &mut b.children {
        shift_box(child, dx, dy);
    }
}

fn layout_text(b: &mut LayoutBox, containing: Rect, metrics: &dyn FontMetrics) {
    let raw = match &b.kind {
        BoxKind::Text(lines) => lines.first().map(|l| l.text.clone()).unwrap_or_default(),
        _ => return,
    };

    let line_h = b.style.line_height.max(b.style.font_size * 1.25);
    let space_w = metrics.measure_width(" ", b.style.font_size, b.style.font_bold);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_w = 0.0f32;

    for word in raw.split_whitespace() {
        let word_w = metrics.measure_width(word, b.style.font_size, b.style.font_bold);
        let needed_w = if current.is_empty() {
            word_w
        } else {
            current_w + space_w + word_w
        };
        if !b.style.nowrap && needed_w > containing.width && !current.is_empty() {
            let y = containing.y + (lines.len() as f32) * line_h;
            lines.push(TextLine {
                text: std::mem::take(&mut current),
                x: containing.x,
                y,
                width: current_w,
                height: line_h,
            });
            current.push_str(word);
            current_w = word_w;
        } else {
            if !current.is_empty() {
                current.push(' ');
                current_w += space_gap_or_space(space_w);
            }
            current.push_str(word);
            current_w += word_w;
        }
    }
    if !current.is_empty() {
        let y = containing.y + (lines.len() as f32) * line_h;
        lines.push(TextLine {
            text: current,
            x: containing.x,
            y,
            width: current_w,
            height: line_h,
        });
    }

    let total_h = (lines.len() as f32) * line_h;
    let max_w = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);

    b.content = Rect {
        x: containing.x,
        y: containing.y,
        width: max_w.min(containing.width),
        height: total_h,
    };
    b.kind = BoxKind::Text(lines);
}

#[inline]
fn space_gap_or_space(space_w: f32) -> f32 {
    space_w
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use atkcat_css::{compute_styles, parse_stylesheet};
    use atkcat_dom::parse_html;

    #[test]
    fn flows_inline_links_horizontally_on_same_line() {
        let doc = parse_html(
            r#"<html><body><div id="nav"><a id="a1" href="x">Gmail</a><a id="a2" href="y">Grafika</a></div></body></html>"#,
        );
        let sheet = parse_stylesheet("body { margin: 0; }");
        let vp = ViewportSize { width: 500.0, height: 300.0 };
        let styles = compute_styles(&doc, &[sheet], vp);
        let tree = build_and_layout(&doc, &styles, vp).unwrap();
        let a1 = doc.get_element_by_id("a1").unwrap();
        let a2 = doc.get_element_by_id("a2").unwrap();
        assert_eq!(tree.hit_test(10.0, 10.0), Some(a1));
        assert_eq!(tree.hit_test(60.0, 10.0), Some(a2));
    }

    #[test]
    fn inline_flex_and_buttons_shrink_to_fit_and_center() {
        let doc = parse_html(
            r#"<html><body>
                <div id="bar" style="display: flex; align-items: center; gap: 12px; justify-content: flex-end;">
                    <a id="lnk" href="x">Gmail</a>
                    <button id="btn" style="padding: 8px 16px; border-radius: 18px;">Zaloguj sie</button>
                </div>
            </body></html>"#,
        );
        let sheet = parse_stylesheet("body { margin: 0; }");
        let vp = ViewportSize { width: 600.0, height: 300.0 };
        let styles = compute_styles(&doc, &[sheet], vp);
        let tree = build_and_layout(&doc, &styles, vp).unwrap();
        let btn = doc.get_element_by_id("btn").unwrap();
        assert_eq!(tree.hit_test(560.0, 18.0), Some(btn));
        assert_ne!(tree.hit_test(100.0, 18.0), Some(btn));
    }

    #[test]
    fn css_grid_places_tracks_and_spans_accurately() {
        let doc = parse_html(
            r#"<html><body>
                <div id="g" style="display: grid; grid-template-columns: 100px 1fr 2fr; gap: 10px;">
                    <div id="c1" style="height: 40px;">A</div>
                    <div id="c2" style="height: 40px;">B</div>
                    <div id="c3" style="height: 40px;">C</div>
                    <div id="c4" style="grid-column: 1 / 3; height: 30px;">D</div>
                </div>
            </body></html>"#,
        );
        let sheet = parse_stylesheet("body { margin: 0; }");
        let vp = ViewportSize { width: 420.0, height: 300.0 };
        let styles = compute_styles(&doc, &[sheet], vp);
        let tree = build_and_layout(&doc, &styles, vp).unwrap();
        // 420 - 20(gaps) - 100(col1) = 300 -> col2 = 100, col3 = 200
        let c1 = doc.get_element_by_id("c1").unwrap();
        let c2 = doc.get_element_by_id("c2").unwrap();
        let c3 = doc.get_element_by_id("c3").unwrap();
        let c4 = doc.get_element_by_id("c4").unwrap();
        assert_eq!(tree.hit_test(50.0, 20.0), Some(c1));
        assert_eq!(tree.hit_test(150.0, 20.0), Some(c2));
        assert_eq!(tree.hit_test(300.0, 20.0), Some(c3));
        assert_eq!(tree.hit_test(150.0, 60.0), Some(c4));
    }

    #[test]
    fn incremental_layout_skips_clean_tree_and_updates_dirty_subtree() {
        let mut doc = parse_html(
            "<html><body><div id='a'>A</div><div id='b'>B</div></body></html>",
        );
        let sheet = parse_stylesheet(
            "body { margin: 0; } #a, #b { height: 40px; } #b.tall { height: 100px; }",
        );
        let vp = ViewportSize { width: 400.0, height: 300.0 };
        let mut styles = compute_styles(&doc, &[sheet.clone()], vp);
        let mut tree = None;
        let mut last_vp = ViewportSize { width: 0.0, height: 0.0 };

        assert!(update_layout_incremental(
            &mut tree,
            &mut last_vp,
            &doc,
            &styles,
            vp,
            &ApproxFontMetrics,
            &HashMap::new(),
            None,
        ));
        doc.clear_all_dirty();

        // Clean tree should be skipped (returns false)
        assert!(!update_layout_incremental(
            &mut tree,
            &mut last_vp,
            &doc,
            &styles,
            vp,
            &ApproxFontMetrics,
            &HashMap::new(),
            None,
        ));

        let b = doc.get_element_by_id("b").unwrap();
        doc.set_attribute(b, "class", "tall");
        styles.update_incremental(&doc, &[sheet], vp, atkcat_css::ColorScheme::Light);
        assert!(update_layout_incremental(
            &mut tree,
            &mut last_vp,
            &doc,
            &styles,
            vp,
            &ApproxFontMetrics,
            &HashMap::new(),
            None,
        ));
        assert_eq!(tree.as_ref().unwrap().hit_test(50.0, 120.0), Some(b));
    }
}
