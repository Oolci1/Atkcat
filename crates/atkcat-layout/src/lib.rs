//! Block, inline formatting context, Flexbox, positioned layout, and image/text sizing.

use std::collections::HashMap;
use std::sync::Arc;

use atkcat_css::{
    AlignItems, BoxSizing, Color, ComputedStyle, Display, EdgeSizes, FlexDirection, FlexWrap,
    JustifyContent, Length, Position, StyleTree, TextAlign, ViewportSize,
};
use atkcat_dom::{Document, NodeData, NodeId};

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
            BoxKind::Inline | BoxKind::InlineBlock | BoxKind::Text(_) | BoxKind::Image(_)
        )
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
        if matches!(self.kind, BoxKind::Text(_)) {
            return None;
        }
        for child in self.children.iter().rev() {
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

fn build_box(
    doc: &Document,
    node_id: NodeId,
    styles: &StyleTree,
    images: &HashMap<NodeId, Arc<DecodedImage>>,
    focused_node: Option<NodeId>,
) -> Option<LayoutBox> {
    let style = styles.get(node_id)?.clone();
    match &doc.node(node_id).data {
        NodeData::Document => {
            let mut children = Vec::new();
            for &cid in &doc.node(node_id).children {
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
            if el.tag_name == "img" {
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
                Display::Inline => BoxKind::Inline,
                Display::InlineBlock => BoxKind::InlineBlock,
                _ => BoxKind::Block,
            };
            let mut children = Vec::new();
            for &cid in &doc.node(node_id).children {
                if let Some(cb) = build_box(doc, cid, styles, images, focused_node) {
                    children.push(cb);
                }
            }
            // Synthesize <input>/<button>/<textarea> value, caret, or placeholder text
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
            let inner: f32 = b
                .children
                .iter()
                .map(|c| measure_intrinsic_width(c, metrics) + c.margin.left + c.margin.right)
                .sum();
            inner + horiz_pad_border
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
            if matches!(b.kind, BoxKind::Inline | BoxKind::InlineBlock) {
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
        BoxKind::Text(_) => layout_text(b, containing, metrics),
        BoxKind::Image(img) => {
            let img_w = img.width as f32;
            let img_h = img.height as f32;
            let w = b.style.width.to_px_or(containing.width, img_w);
            let h = b.style.height.to_px_or(containing.height, img_h * (w / img_w.max(1.0)));
            b.content = Rect {
                x: containing.x + b.margin.left + b.border.left + b.padding.left,
                y: containing.y + b.margin.top + b.border.top + b.padding.top,
                width: w.max(0.0),
                height: h.max(0.0),
            };
        }
        BoxKind::Flex => layout_flex(b, containing, viewport, metrics),
        BoxKind::Block | BoxKind::Inline | BoxKind::InlineBlock => {
            layout_block(b, containing, viewport, metrics);
        }
    }

    if b.style.position == Position::Relative {
        let dx = match (b.style.left, b.style.right) {
            (Length::Px(l), _) => l,
            (_, Length::Px(r)) => -r,
            _ => 0.0,
        };
        let dy = match (b.style.top, b.style.bottom) {
            (Length::Px(t), _) => t,
            (_, Length::Px(bot)) => -bot,
            _ => 0.0,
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
            i += 1;
            continue;
        }

        if b.children[i].is_inline_level() {
            // Collect consecutive inline-level siblings into a horizontal inline run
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
        let est_w = measure_intrinsic_width(&children[idx], metrics)
            + children[idx].margin.left
            + children[idx].margin.right;

        if !line_indices.is_empty() && cursor_x + est_w > start_x + max_w {
            align_inline_line(children, &line_indices, start_x, max_w, cursor_x, text_align);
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
    text_align: TextAlign,
) {
    let used_w = (end_x - start_x).max(0.0);
    let free = (max_w - used_w).max(0.0);
    let dx = match text_align {
        TextAlign::Center => free / 2.0,
        TextAlign::Right => free,
        TextAlign::Left => 0.0,
    };
    if dx > 0.5 {
        for &idx in indices {
            shift_box(&mut children[idx], dx, 0.0);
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

    let gap = b.style.gap;
    let total_gap = gap * (b.children.len().saturating_sub(1) as f32);

    match b.style.flex_direction {
        FlexDirection::Row => {
            let total_grow: f32 = b.children.iter().map(|c| c.style.flex_grow).sum();
            let usable_w = (content_w - total_gap).max(0.0);
            let mut fixed_used = 0.0f32;
            let mut auto_count = 0usize;

            for child in &b.children {
                let basis = match child.style.flex_basis {
                    Length::Auto => child.style.width,
                    other => other,
                };
                match basis {
                    Length::Px(px) => fixed_used += px,
                    Length::Percent(p) => fixed_used += content_w * p / 100.0,
                    Length::Auto => {
                        if child.style.flex_grow == 0.0 {
                            auto_count += 1;
                        }
                    }
                }
            }

            let remaining = (usable_w - fixed_used).max(0.0);
            let mut child_widths = Vec::with_capacity(b.children.len());
            for child in &b.children {
                let basis = match child.style.flex_basis {
                    Length::Auto => child.style.width,
                    other => other,
                };
                let w = match basis {
                    Length::Px(px) => px,
                    Length::Percent(p) => content_w * p / 100.0,
                    Length::Auto => {
                        if total_grow > 0.0 && child.style.flex_grow > 0.0 {
                            remaining * (child.style.flex_grow / total_grow)
                        } else if auto_count > 0 {
                            (remaining / (auto_count as f32))
                                .min(measure_intrinsic_width(child, metrics).max(40.0))
                        } else {
                            0.0
                        }
                    }
                };
                child_widths.push(w.max(0.0));
            }

            let mut cursor_x = b.content.x;
            let mut cursor_y = b.content.y;
            let mut line_max_h = 0.0f32;

            if b.style.flex_wrap == FlexWrap::Wrap {
                for (idx, child) in b.children.iter_mut().enumerate() {
                    let cw = child_widths[idx];
                    if cursor_x > b.content.x && cursor_x + cw > b.content.x + content_w {
                        cursor_x = b.content.x;
                        cursor_y += line_max_h + gap;
                        line_max_h = 0.0;
                    }
                    layout_box(
                        child,
                        Rect { x: cursor_x, y: cursor_y, width: cw, height: containing.height },
                        viewport,
                        metrics,
                    );
                    line_max_h = line_max_h.max(child.margin_box_height());
                    cursor_x += cw + gap;
                }
                let auto_h = (cursor_y - b.content.y + line_max_h).max(0.0);
                b.content.height = resolve_content_height(b, containing.height, auto_h);
                return;
            }

            let used_total: f32 = child_widths.iter().sum::<f32>() + total_gap;
            let free_space = (content_w - used_total).max(0.0);
            let mut extra_gap = 0.0f32;
            match b.style.justify_content {
                JustifyContent::Center => cursor_x += free_space / 2.0,
                JustifyContent::FlexEnd => cursor_x += free_space,
                JustifyContent::SpaceBetween if b.children.len() > 1 => {
                    extra_gap = free_space / ((b.children.len() - 1) as f32);
                }
                JustifyContent::SpaceAround if !b.children.is_empty() => {
                    let pad = free_space / (b.children.len() as f32);
                    cursor_x += pad / 2.0;
                    extra_gap = pad;
                }
                _ => {}
            }

            let mut max_h = 0.0f32;
            for (idx, child) in b.children.iter_mut().enumerate() {
                let cw = child_widths[idx];
                layout_box(
                    child,
                    Rect { x: cursor_x, y: b.content.y, width: cw, height: containing.height },
                    viewport,
                    metrics,
                );
                max_h = max_h.max(child.margin_box_height());
                cursor_x += cw + gap + extra_gap;
            }

            if b.style.align_items == AlignItems::Center {
                for child in &mut b.children {
                    let ch = child.margin_box_height();
                    if ch < max_h {
                        shift_box(child, 0.0, (max_h - ch) / 2.0);
                    }
                }
            }

            b.content.height = resolve_content_height(b, containing.height, max_h);
        }
        FlexDirection::Column => {
            let mut cursor_y = b.content.y;
            let child_count = b.children.len();
            for (idx, child) in b.children.iter_mut().enumerate() {
                layout_box(
                    child,
                    Rect { x: b.content.x, y: cursor_y, width: content_w, height: containing.height },
                    viewport,
                    metrics,
                );
                cursor_y += child.margin_box_height();
                if idx + 1 < child_count {
                    cursor_y += gap;
                }
            }
            let auto_h = (cursor_y - b.content.y).max(0.0);
            b.content.height = resolve_content_height(b, containing.height, auto_h);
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
        if needed_w > containing.width && !current.is_empty() {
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
                current_w += space_w;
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
        // Both links sit at y=10 on the same horizontal row, a2 to the right of a1
        assert_eq!(tree.hit_test(10.0, 10.0), Some(a1));
        assert_eq!(tree.hit_test(60.0, 10.0), Some(a2));
    }
}
