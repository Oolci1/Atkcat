//! CSS3/4 cascade, specificity, `@media` evaluation, `var()`/`calc()`, Flexbox/Grid/Visual properties.

use std::collections::HashMap;

use atkcat_dom::{DirtyFlags, Document, NodeData, NodeId};

use crate::parser::{
    parse_declarations, parse_selector, parse_stylesheet, split_top_level, AttrOp, Combinator,
    Rule, Selector, SimpleSelector, Specificity, Stylesheet,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportSize {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0, a: 255 };
    pub const WHITE: Color = Color { r: 255, g: 255, b: 255, a: 255 };

    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a: ((self.a as f32) * alpha.clamp(0.0, 1.0)).round() as u8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Auto,
    Px(f32),
    Percent(f32),
}

impl Length {
    pub fn to_px_or(self, basis: f32, fallback: f32) -> f32 {
        match self {
            Length::Px(v) => v,
            Length::Percent(p) => basis * (p / 100.0),
            Length::Auto => fallback,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeSizes {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
    WrapReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JustifyContent {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignItems {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
    Baseline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignContent {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Float {
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GridTrack {
    Px(f32),
    Percent(f32),
    Fr(f32),
    Auto,
    MinMax(Box<GridTrack>, Box<GridTrack>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_radius: f32,
    pub spread_radius: f32,
    pub color: Color,
    pub inset: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    pub color: Color,
    pub position: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Gradient {
    Linear {
        angle_deg: f32,
        stops: Vec<GradientStop>,
    },
    Radial {
        stops: Vec<GradientStop>,
    },
}

#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub display: Display,
    pub float: Float,
    pub box_sizing: BoxSizing,
    pub position: Position,
    pub overflow: Overflow,
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
    pub left: Length,
    pub z_index: i32,
    pub width: Length,
    pub height: Length,
    pub min_width: Length,
    pub max_width: Length,
    pub min_height: Length,
    pub max_height: Length,
    pub margin: EdgeSizes,
    pub margin_left_auto: bool,
    pub margin_right_auto: bool,
    pub padding: EdgeSizes,
    pub border_width: EdgeSizes,
    pub border_color: Color,
    pub border_radius: Length,
    pub border_radii: [f32; 4],
    pub color: Color,
    pub background_color: Color,
    pub background_gradient: Option<Gradient>,
    pub opacity: f32,
    pub visibility_hidden: bool,
    pub clip_hidden: bool,
    pub offscreen_transform: bool,
    pub box_shadows: Vec<BoxShadow>,
    pub font_size: f32,
    pub font_bold: bool,
    pub font_italic: bool,
    pub font_family: Vec<String>,
    pub line_height: f32,
    pub nowrap: bool,
    pub text_align: TextAlign,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub align_content: AlignContent,
    pub gap: f32,
    pub row_gap: f32,
    pub column_gap: f32,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Length,
    pub order: i32,
    pub grid_template_columns: Vec<GridTrack>,
    pub grid_template_rows: Vec<GridTrack>,
    pub grid_column_start: Option<i32>,
    pub grid_column_end: Option<i32>,
    pub grid_row_start: Option<i32>,
    pub grid_row_end: Option<i32>,
    pub grid_auto_flow_column: bool,
    pub custom_vars: HashMap<String, String>,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: Display::Inline,
            float: Float::None,
            box_sizing: BoxSizing::ContentBox,
            position: Position::Static,
            overflow: Overflow::Visible,
            top: Length::Auto,
            right: Length::Auto,
            bottom: Length::Auto,
            left: Length::Auto,
            z_index: 0,
            width: Length::Auto,
            height: Length::Auto,
            min_width: Length::Auto,
            max_width: Length::Auto,
            min_height: Length::Auto,
            max_height: Length::Auto,
            margin: EdgeSizes::default(),
            margin_left_auto: false,
            margin_right_auto: false,
            padding: EdgeSizes::default(),
            border_width: EdgeSizes::default(),
            border_color: Color::BLACK,
            border_radius: Length::Px(0.0),
            border_radii: [0.0; 4],
            color: Color::BLACK,
            background_color: Color::TRANSPARENT,
            background_gradient: None,
            opacity: 1.0,
            visibility_hidden: false,
            clip_hidden: false,
            offscreen_transform: false,
            box_shadows: Vec::new(),
            font_size: 16.0,
            font_bold: false,
            font_italic: false,
            font_family: Vec::new(),
            line_height: 20.0,
            nowrap: false,
            text_align: TextAlign::Left,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            align_content: AlignContent::Stretch,
            gap: 0.0,
            row_gap: 0.0,
            column_gap: 0.0,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Length::Auto,
            order: 0,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_column_start: None,
            grid_column_end: None,
            grid_row_start: None,
            grid_row_end: None,
            grid_auto_flow_column: false,
            custom_vars: HashMap::new(),
        }
    }
}

pub struct StyleTree {
    styles: HashMap<NodeId, ComputedStyle>,
    last_viewport: ViewportSize,
    last_scheme: ColorScheme,
}

impl StyleTree {
    pub fn get(&self, node_id: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(&node_id)
    }

    /// Incrementally updates only dirty subtrees when `viewport` and `scheme` are unchanged,
    /// reusing existing `ComputedStyle` entries for clean subtrees.
    pub fn update_incremental(
        &mut self,
        doc: &Document,
        author_sheets: &[Stylesheet],
        viewport: ViewportSize,
        scheme: ColorScheme,
    ) {
        if self.styles.is_empty() || self.last_viewport != viewport || self.last_scheme != scheme {
            *self = compute_styles_with_scheme(doc, author_sheets, viewport, scheme);
            return;
        }
        let ua = user_agent_stylesheet();
        let mut flat_rules = Vec::new();
        collect_active_rules(&ua, viewport, scheme, &mut flat_rules);
        for s in author_sheets {
            collect_active_rules(s, viewport, scheme, &mut flat_rules);
        }
        let root_style = ComputedStyle::default();
        update_node_incremental(
            doc,
            doc.root,
            &root_style,
            16.0,
            &flat_rules,
            viewport,
            false,
            &mut self.styles,
        );
    }
}

pub fn user_agent_stylesheet() -> Stylesheet {
    parse_stylesheet(
        r#"
        head, style, script, meta, link, title, template, noscript, [hidden], dialog:not([open]) { display: none; }
        html, body, div, p, section, article, header, footer, main, nav, aside, ul, ol, li, pre, form, table, tbody, thead, tfoot, td, th, center {
            display: block;
        }
        tr { display: flex; flex-direction: row; align-items: center; }
        td, th { padding: 2px; }
        center { text-align: center; }
        body { margin: 8px; background-color: #ffffff; color: #111827; font-size: 16px; }
        h1 { display: block; font-size: 32px; font-weight: bold; margin: 12px 0; }
        h2 { display: block; font-size: 24px; font-weight: bold; margin: 10px 0; }
        h3 { display: block; font-size: 20px; font-weight: bold; margin: 8px 0; }
        p { margin: 8px 0; }
        a { color: #1d4ed8; }
        b, strong { font-weight: bold; }
        em, i { font-style: italic; }
        img, svg, span, a, b, strong, em, i, small, label { display: inline; }
        input { display: inline-block; width: 220px; height: 28px; border: 1px #9ca3af; background-color: #ffffff; padding: 4px 8px; line-height: normal; box-sizing: border-box; }
        input[type=hidden] { display: none; }
        input[type=submit], button { display: inline-block; width: auto; height: auto; padding: 6px 14px; background-color: #f3f4f6; border: 1px #d1d5db; color: #111827; border-radius: 4px; line-height: normal; white-space: nowrap; box-sizing: border-box; }
        "#,
    )
}

pub fn compute_styles(
    doc: &Document,
    author_sheets: &[Stylesheet],
    viewport: ViewportSize,
) -> StyleTree {
    compute_styles_with_scheme(doc, author_sheets, viewport, ColorScheme::Light)
}

pub fn compute_styles_with_scheme(
    doc: &Document,
    author_sheets: &[Stylesheet],
    viewport: ViewportSize,
    scheme: ColorScheme,
) -> StyleTree {
    let ua = user_agent_stylesheet();
    let mut flat_rules = Vec::new();
    collect_active_rules(&ua, viewport, scheme, &mut flat_rules);
    for s in author_sheets {
        collect_active_rules(s, viewport, scheme, &mut flat_rules);
    }

    let mut styles = HashMap::with_capacity(doc.len());
    let root_style = ComputedStyle::default();
    let root_font_size = 16.0f32;
    compute_node(
        doc,
        doc.root,
        &root_style,
        root_font_size,
        &flat_rules,
        viewport,
        &mut styles,
    );
    StyleTree {
        styles,
        last_viewport: viewport,
        last_scheme: scheme,
    }
}

fn collect_active_rules<'a>(
    sheet: &'a Stylesheet,
    viewport: ViewportSize,
    scheme: ColorScheme,
    out: &mut Vec<&'a Rule>,
) {
    out.extend(sheet.rules.iter());
    for mr in &sheet.media_rules {
        if media_query_matches(&mr.query, viewport, scheme) {
            out.extend(mr.rules.iter());
        }
    }
}

fn media_query_matches(query: &str, viewport: ViewportSize, scheme: ColorScheme) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() || q == "all" || q == "screen" {
        return true;
    }
    for branch in q.split(',') {
        if media_branch_matches(branch.trim(), viewport, scheme) {
            return true;
        }
    }
    false
}

fn media_branch_matches(branch: &str, viewport: ViewportSize, scheme: ColorScheme) -> bool {
    if branch.is_empty() || branch == "all" || branch == "screen" {
        return true;
    }
    for cond in branch.split("and").map(|s| s.trim()) {
        if cond == "screen" || cond == "all" {
            continue;
        }
        if cond == "print" {
            return false;
        }
        let inner = cond.trim_start_matches('(').trim_end_matches(')');
        if let Some((k, v)) = inner.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            if k == "prefers-color-scheme" {
                let want_dark = v == "dark";
                let is_dark = scheme == ColorScheme::Dark;
                if want_dark != is_dark {
                    return false;
                }
                continue;
            }
            if let Some(px) = parse_media_px(v) {
                if k == "min-width" && viewport.width < px {
                    return false;
                }
                if k == "max-width" && viewport.width > px {
                    return false;
                }
                if k == "min-height" && viewport.height < px {
                    return false;
                }
                if k == "max-height" && viewport.height > px {
                    return false;
                }
            }
        }
    }
    true
}

fn parse_media_px(v: &str) -> Option<f32> {
    if let Some(px) = v.strip_suffix("px") {
        px.trim().parse::<f32>().ok()
    } else if let Some(rem) = v.strip_suffix("rem") {
        rem.trim().parse::<f32>().ok().map(|r| r * 16.0)
    } else if let Some(em) = v.strip_suffix("em") {
        em.trim().parse::<f32>().ok().map(|e| e * 16.0)
    } else {
        None
    }
}

fn update_node_incremental(
    doc: &Document,
    node_id: NodeId,
    parent_style: &ComputedStyle,
    root_font_size: f32,
    rules: &[&Rule],
    viewport: ViewportSize,
    force_subtree: bool,
    styles: &mut HashMap<NodeId, ComputedStyle>,
) {
    let dirty = doc.node(node_id).dirty;
    let self_dirty = force_subtree || dirty.contains(DirtyFlags::STYLE) || !styles.contains_key(&node_id);

    if !self_dirty && !dirty.contains(DirtyFlags::CHILD_STYLE) {
        return;
    }

    if self_dirty {
        compute_node(doc, node_id, parent_style, root_font_size, rules, viewport, styles);
        return;
    }

    let existing = styles.get(&node_id).unwrap().clone();
    let next_root_fs = match &doc.node(node_id).data {
        NodeData::Element(el) if el.tag_name == "html" => existing.font_size,
        _ => root_font_size,
    };
    for child in doc.children(node_id) {
        update_node_incremental(doc, child, &existing, next_root_fs, rules, viewport, false, styles);
    }
}

fn compute_node(
    doc: &Document,
    node_id: NodeId,
    parent_style: &ComputedStyle,
    root_font_size: f32,
    rules: &[&Rule],
    viewport: ViewportSize,
    out: &mut HashMap<NodeId, ComputedStyle>,
) {
    let mut next_root_fs = root_font_size;
    let style = match &doc.node(node_id).data {
        NodeData::Element(el) => {
            let mut style = ComputedStyle {
                color: parent_style.color,
                font_size: parent_style.font_size,
                font_bold: parent_style.font_bold,
                font_italic: parent_style.font_italic,
                font_family: parent_style.font_family.clone(),
                line_height: parent_style.line_height,
                text_align: parent_style.text_align,
                visibility_hidden: parent_style.visibility_hidden,
                custom_vars: parent_style.custom_vars.clone(),
                ..ComputedStyle::default()
            };

            let mut matched: Vec<(bool, Specificity, usize, &str, &str)> = Vec::new();
            let mut order = 0usize;

            for rule in rules {
                let best_spec = rule
                    .selectors
                    .iter()
                    .filter(|s| selector_matches(doc, node_id, s))
                    .map(|s| s.specificity())
                    .max();

                if let Some(spec) = best_spec {
                    for decl in &rule.declarations {
                        matched.push((decl.important, spec, order, &decl.name, &decl.value));
                        order += 1;
                    }
                }
            }

            matched.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));

            let inline_decls = el
                .attr("style")
                .map(parse_declarations)
                .unwrap_or_default();

            for &(_, _, _, name, val) in &matched {
                if name.starts_with("--") {
                    let resolved = resolve_vars(val, &style.custom_vars);
                    style.custom_vars.insert(name.to_string(), resolved);
                }
            }
            for decl in &inline_decls {
                if decl.name.starts_with("--") {
                    let resolved = resolve_vars(&decl.value, &style.custom_vars);
                    style.custom_vars.insert(decl.name.clone(), resolved);
                }
            }

            for &(_, _, _, name, val) in &matched {
                if !name.starts_with("--") {
                    let resolved = resolve_vars(val, &style.custom_vars);
                    apply_declaration(&mut style, name, &resolved, parent_style.font_size, next_root_fs, viewport);
                }
            }

            // HTML presentational attributes (lowest author priority, overridden by inline style)
            if let Some(align) = el.attr("align") {
                apply_declaration(&mut style, "text-align", align, parent_style.font_size, next_root_fs, viewport);
            }
            if let Some(bg) = el.attr("bgcolor") {
                apply_declaration(&mut style, "background-color", bg, parent_style.font_size, next_root_fs, viewport);
            }
            if matches!(el.tag_name.as_str(), "img" | "svg" | "table" | "td" | "th") {
                if let Some(w) = el.attr("width") {
                    let w_val = if w.chars().all(|c| c.is_ascii_digit()) {
                        format!("{w}px")
                    } else {
                        w.to_string()
                    };
                    apply_declaration(&mut style, "width", &w_val, parent_style.font_size, next_root_fs, viewport);
                }
                if let Some(h) = el.attr("height") {
                    let h_val = if h.chars().all(|c| c.is_ascii_digit()) {
                        format!("{h}px")
                    } else {
                        h.to_string()
                    };
                    apply_declaration(&mut style, "height", &h_val, parent_style.font_size, next_root_fs, viewport);
                }
            }

            for decl in &inline_decls {
                if !decl.name.starts_with("--") {
                    let resolved = resolve_vars(&decl.value, &style.custom_vars);
                    apply_declaration(&mut style, &decl.name, &resolved, parent_style.font_size, next_root_fs, viewport);
                }
            }

            if el.tag_name == "html" {
                next_root_fs = style.font_size;
            }
            style
        }
        _ => parent_style.clone(),
    };

    out.insert(node_id, style.clone());
    for child in doc.children(node_id) {
        compute_node(doc, child, &style, next_root_fs, rules, viewport, out);
    }
}

fn resolve_vars(val: &str, vars: &HashMap<String, String>) -> String {
    let mut visited = Vec::new();
    resolve_vars_guarded(val, vars, &mut visited, 0)
}

fn resolve_vars_guarded(
    val: &str,
    vars: &HashMap<String, String>,
    visited: &mut Vec<String>,
    depth: usize,
) -> String {
    if depth >= 16 || !val.contains("var(") {
        return val.to_string();
    }
    let mut out = val.to_string();
    for _ in 0..16 {
        let Some(start) = out.find("var(") else {
            break;
        };
        let open_paren = start + 3;
        let Some(close_paren) = find_matching_paren(&out, open_paren) else {
            break;
        };
        let inner = &out[open_paren + 1..close_paren];
        let (var_name, fallback) = split_var_args(inner);
        let replacement = if visited.iter().any(|v| v == var_name) {
            fallback
                .map(|fb| resolve_vars_guarded(fb, vars, visited, depth + 1))
                .unwrap_or_default()
        } else if let Some(raw) = vars.get(var_name) {
            visited.push(var_name.to_string());
            let res = resolve_vars_guarded(raw, vars, visited, depth + 1);
            visited.pop();
            if res.is_empty() {
                fallback
                    .map(|fb| resolve_vars_guarded(fb, vars, visited, depth + 1))
                    .unwrap_or_default()
            } else {
                res
            }
        } else {
            fallback
                .map(|fb| resolve_vars_guarded(fb, vars, visited, depth + 1))
                .unwrap_or_default()
        };
        out = format!("{}{}{}", &out[..start], replacement, &out[close_paren + 1..]);
    }
    out
}

fn split_var_args(inner: &str) -> (&str, Option<&str>) {
    let mut paren = 0usize;
    for (i, ch) in inner.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            ',' if paren == 0 => {
                return (inner[..i].trim(), Some(inner[i + 1..].trim()));
            }
            _ => {}
        }
    }
    (inner.trim(), None)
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

fn apply_declaration(
    style: &mut ComputedStyle,
    name: &str,
    val: &str,
    em_px: f32,
    rem_px: f32,
    viewport: ViewportSize,
) {
    let v = val.trim();
    match name {
        "display" => {
            style.display = match v.to_ascii_lowercase().as_str() {
                "block" => Display::Block,
                "inline" => Display::Inline,
                "inline-block" => Display::InlineBlock,
                "flex" => Display::Flex,
                "inline-flex" => Display::InlineFlex,
                "grid" => Display::Grid,
                "inline-grid" => Display::InlineGrid,
                "none" => Display::None,
                _ => style.display,
            };
        }
        "float" => {
            style.float = match v.to_ascii_lowercase().as_str() {
                "left" => Float::Left,
                "right" => Float::Right,
                _ => Float::None,
            };
        }
        "box-sizing" => {
            style.box_sizing = if v.eq_ignore_ascii_case("border-box") {
                BoxSizing::BorderBox
            } else {
                BoxSizing::ContentBox
            };
        }
        "position" => {
            style.position = match v.to_ascii_lowercase().as_str() {
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                "sticky" => Position::Sticky,
                _ => Position::Static,
            };
        }
        "overflow" | "overflow-x" | "overflow-y" => {
            style.overflow = match v.to_ascii_lowercase().as_str() {
                "hidden" => Overflow::Hidden,
                "scroll" => Overflow::Scroll,
                "auto" => Overflow::Auto,
                _ => Overflow::Visible,
            };
        }
        "z-index" => {
            if let Ok(z) = v.parse::<i32>() {
                style.z_index = z;
            }
        }
        "opacity" => {
            if let Ok(op) = v.parse::<f32>() {
                style.opacity = op.clamp(0.0, 1.0);
            }
        }
        "visibility" => {
            let lower = v.to_ascii_lowercase();
            if lower == "hidden" || lower == "collapse" {
                style.visibility_hidden = true;
            } else if lower == "visible" {
                style.visibility_hidden = false;
            }
        }
        "clip" => {
            let compact: String = v.chars().filter(|c| !c.is_whitespace()).collect();
            let lower = compact.to_ascii_lowercase();
            style.clip_hidden = lower.starts_with("rect(0") && (lower.contains("0,0,0,0") || lower.contains("0px,0px,0px,0px"));
        }
        "clip-path" => {
            let lower = v.to_ascii_lowercase();
            style.clip_hidden = lower.contains("inset(50%") || lower.contains("inset(100%") || lower == "polygon(0 0)";
        }
        "transform" => {
            let lower = v.to_ascii_lowercase();
            if lower == "none" {
                style.offscreen_transform = false;
            } else if lower.contains("scale(0)")
                || lower.contains("translatex(-")
                || lower.contains("translatey(-")
                || lower.contains("translate(-")
                || lower.contains("translate3d(-")
            {
                if lower.contains("-100%") || lower.contains("-200%") || lower.contains("-999") || lower.contains("-500") || lower.contains("scale(0)") {
                    style.offscreen_transform = true;
                }
            }
        }
        "top" => style.top = parse_length(v, em_px, rem_px, viewport),
        "right" => style.right = parse_length(v, em_px, rem_px, viewport),
        "bottom" => style.bottom = parse_length(v, em_px, rem_px, viewport),
        "left" => style.left = parse_length(v, em_px, rem_px, viewport),
        "width" => style.width = parse_length(v, em_px, rem_px, viewport),
        "height" => style.height = parse_length(v, em_px, rem_px, viewport),
        "min-width" => style.min_width = parse_length(v, em_px, rem_px, viewport),
        "max-width" => style.max_width = parse_length(v, em_px, rem_px, viewport),
        "min-height" => style.min_height = parse_length(v, em_px, rem_px, viewport),
        "max-height" => style.max_height = parse_length(v, em_px, rem_px, viewport),
        "color" => {
            if let Some(c) = parse_color(v) {
                style.color = c;
            }
        }
        "background-color" => {
            if let Some(c) = parse_color(v) {
                style.background_color = c;
            }
        }
        "background" | "background-image" => {
            let lower = v.to_ascii_lowercase();
            if lower == "none" || lower == "transparent" {
                style.background_color = Color::TRANSPARENT;
                style.background_gradient = None;
            } else if let Some(grad) = parse_gradient(v) {
                style.background_gradient = Some(grad);
            } else if let Some(c) = parse_color(v) {
                style.background_color = c;
                style.background_gradient = None;
            }
        }
        "box-shadow" => {
            if v.eq_ignore_ascii_case("none") {
                style.box_shadows.clear();
            } else {
                style.box_shadows = parse_box_shadows(v, em_px, rem_px, viewport);
            }
        }
        "font-size" => {
            if let Length::Px(px) = parse_length(v, em_px, rem_px, viewport) {
                style.font_size = px.max(6.0);
                style.line_height = (px * 1.35).round();
            }
        }
        "font-weight" => {
            style.font_bold = v.eq_ignore_ascii_case("bold")
                || v.parse::<u32>().map(|w| w >= 600).unwrap_or(false);
        }
        "font-style" => {
            style.font_italic = v.eq_ignore_ascii_case("italic") || v.eq_ignore_ascii_case("oblique");
        }
        "font-family" => {
            style.font_family = split_top_level(v, b',')
                .into_iter()
                .map(|s| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        "line-height" => {
            if v.eq_ignore_ascii_case("normal") {
                style.line_height = (style.font_size * 1.25).round();
            } else if let Ok(mult) = v.parse::<f32>() {
                style.line_height = (style.font_size * mult).max(8.0);
            } else if let Length::Px(px) = parse_length(v, em_px, rem_px, viewport) {
                style.line_height = px.max(8.0);
            }
        }
        "white-space" => {
            style.nowrap = v.eq_ignore_ascii_case("nowrap") || v.eq_ignore_ascii_case("pre");
        }
        "text-align" => {
            style.text_align = match v.to_ascii_lowercase().as_str() {
                "center" => TextAlign::Center,
                "right" => TextAlign::Right,
                _ => TextAlign::Left,
            };
        }
        "margin" => {
            style.margin = parse_edges(v, em_px, rem_px, viewport);
            let toks: Vec<&str> = v.split_whitespace().collect();
            if toks.len() >= 2 && toks[1].eq_ignore_ascii_case("auto") {
                style.margin_left_auto = true;
                style.margin_right_auto = true;
            }
        }
        "margin-top" => style.margin.top = parse_px(v, em_px, rem_px, viewport),
        "margin-right" => {
            style.margin_right_auto = v.eq_ignore_ascii_case("auto");
            style.margin.right = parse_px(v, em_px, rem_px, viewport);
        }
        "margin-bottom" => style.margin.bottom = parse_px(v, em_px, rem_px, viewport),
        "margin-left" => {
            style.margin_left_auto = v.eq_ignore_ascii_case("auto");
            style.margin.left = parse_px(v, em_px, rem_px, viewport);
        }
        "padding" => style.padding = parse_edges(v, em_px, rem_px, viewport),
        "padding-top" => style.padding.top = parse_px(v, em_px, rem_px, viewport),
        "padding-right" => style.padding.right = parse_px(v, em_px, rem_px, viewport),
        "padding-bottom" => style.padding.bottom = parse_px(v, em_px, rem_px, viewport),
        "padding-left" => style.padding.left = parse_px(v, em_px, rem_px, viewport),
        "border" => {
            let lower = v.to_ascii_lowercase();
            if lower == "none" || lower == "0" || lower == "0px" {
                style.border_width = EdgeSizes::default();
                style.border_color = Color::TRANSPARENT;
            } else {
                if let Some(rgb_start) = v.find("rgb") {
                    if let Some(c) = parse_color(&v[rgb_start..]) {
                        style.border_color = c;
                    }
                }
                for tok in v.split_whitespace() {
                    if tok.eq_ignore_ascii_case("none") || tok == "0" {
                        style.border_width = EdgeSizes::default();
                    } else if let Some(c) = parse_color(tok) {
                        style.border_color = c;
                    } else if tok.ends_with("px") || tok.ends_with("rem") || tok.ends_with("em") {
                        let px = parse_px(tok, em_px, rem_px, viewport);
                        style.border_width = EdgeSizes {
                            top: px,
                            right: px,
                            bottom: px,
                            left: px,
                        };
                    }
                }
            }
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let lower = v.to_ascii_lowercase();
            let px = if lower == "none" || lower == "0" || lower == "0px" {
                0.0
            } else {
                let mut w = 0.0f32;
                for tok in v.split_whitespace() {
                    if let Some(c) = parse_color(tok) {
                        style.border_color = c;
                    } else if tok.ends_with("px") || tok.ends_with("rem") || tok.ends_with("em") {
                        w = parse_px(tok, em_px, rem_px, viewport);
                    }
                }
                w
            };
            match name {
                "border-top" => style.border_width.top = px,
                "border-right" => style.border_width.right = px,
                "border-bottom" => style.border_width.bottom = px,
                "border-left" => style.border_width.left = px,
                _ => {}
            }
        }
        "border-width" => style.border_width = parse_edges(v, em_px, rem_px, viewport),
        "border-color" => {
            if let Some(c) = parse_color(v) {
                style.border_color = c;
            }
        }
        "border-radius" => {
            let parts: Vec<f32> = v
                .split_whitespace()
                .map(|t| {
                    if t.ends_with('%') {
                        let pct = t.trim_end_matches('%').parse::<f32>().unwrap_or(0.0);
                        if pct >= 50.0 { 9999.0 } else { pct * 2.0 }
                    } else {
                        parse_px(t, em_px, rem_px, viewport)
                    }
                })
                .collect();
            let first = v.split_whitespace().next().unwrap_or("0");
            style.border_radius = parse_length(first, em_px, rem_px, viewport);
            style.border_radii = match parts.as_slice() {
                [a] => [*a, *a, *a, *a],
                [a, b] => [*a, *b, *a, *b],
                [a, b, c] => [*a, *b, *c, *b],
                [a, b, c, d, ..] => [*a, *b, *c, *d],
                _ => [0.0; 4],
            };
        }
        "flex-direction" => {
            style.flex_direction = match v.to_ascii_lowercase().as_str() {
                "row-reverse" => FlexDirection::RowReverse,
                "column" => FlexDirection::Column,
                "column-reverse" => FlexDirection::ColumnReverse,
                _ => FlexDirection::Row,
            };
        }
        "flex-wrap" => {
            style.flex_wrap = match v.to_ascii_lowercase().as_str() {
                "wrap" => FlexWrap::Wrap,
                "wrap-reverse" => FlexWrap::WrapReverse,
                _ => FlexWrap::NoWrap,
            };
        }
        "justify-content" => {
            style.justify_content = match v.to_ascii_lowercase().as_str() {
                "center" => JustifyContent::Center,
                "flex-end" | "end" => JustifyContent::FlexEnd,
                "space-between" => JustifyContent::SpaceBetween,
                "space-around" => JustifyContent::SpaceAround,
                "space-evenly" => JustifyContent::SpaceEvenly,
                _ => JustifyContent::FlexStart,
            };
        }
        "align-items" => {
            style.align_items = match v.to_ascii_lowercase().as_str() {
                "center" => AlignItems::Center,
                "flex-start" | "start" => AlignItems::FlexStart,
                "flex-end" | "end" => AlignItems::FlexEnd,
                "baseline" => AlignItems::Baseline,
                _ => AlignItems::Stretch,
            };
        }
        "align-content" => {
            style.align_content = match v.to_ascii_lowercase().as_str() {
                "center" => AlignContent::Center,
                "flex-start" | "start" => AlignContent::FlexStart,
                "flex-end" | "end" => AlignContent::FlexEnd,
                "space-between" => AlignContent::SpaceBetween,
                "space-around" => AlignContent::SpaceAround,
                _ => AlignContent::Stretch,
            };
        }
        "gap" => {
            let parts: Vec<f32> = v
                .split_whitespace()
                .map(|t| parse_px(t, em_px, rem_px, viewport))
                .collect();
            match parts.as_slice() {
                [both] => {
                    style.gap = *both;
                    style.row_gap = *both;
                    style.column_gap = *both;
                }
                [r, c, ..] => {
                    style.row_gap = *r;
                    style.column_gap = *c;
                    style.gap = *c;
                }
                _ => {}
            }
        }
        "row-gap" => style.row_gap = parse_px(v, em_px, rem_px, viewport),
        "column-gap" => {
            let px = parse_px(v, em_px, rem_px, viewport);
            style.column_gap = px;
            style.gap = px;
        }
        "order" => {
            if let Ok(o) = v.parse::<i32>() {
                style.order = o;
            }
        }
        "flex-grow" => {
            if let Ok(g) = v.parse::<f32>() {
                style.flex_grow = g.max(0.0);
            }
        }
        "flex-shrink" => {
            if let Ok(s) = v.parse::<f32>() {
                style.flex_shrink = s.max(0.0);
            }
        }
        "flex-basis" => {
            style.flex_basis = parse_length(v, em_px, rem_px, viewport);
        }
        "flex" => {
            let parts: Vec<&str> = v.split_whitespace().collect();
            if parts.len() == 1 && parts[0].eq_ignore_ascii_case("none") {
                style.flex_grow = 0.0;
                style.flex_shrink = 0.0;
                style.flex_basis = Length::Auto;
            } else if parts.len() == 1 && parts[0].eq_ignore_ascii_case("auto") {
                style.flex_grow = 1.0;
                style.flex_shrink = 1.0;
                style.flex_basis = Length::Auto;
            } else {
                if let Some(g) = parts.first().and_then(|s| s.parse::<f32>().ok()) {
                    style.flex_grow = g.max(0.0);
                }
                if let Some(s) = parts.get(1).and_then(|s| s.parse::<f32>().ok()) {
                    style.flex_shrink = s.max(0.0);
                }
                if let Some(b) = parts.get(2) {
                    style.flex_basis = parse_length(b, em_px, rem_px, viewport);
                }
            }
        }
        "grid-template-columns" => {
            style.grid_template_columns = parse_grid_tracks(v, em_px, rem_px, viewport);
        }
        "grid-template-rows" => {
            style.grid_template_rows = parse_grid_tracks(v, em_px, rem_px, viewport);
        }
        "grid-column" => {
            let (s, e) = parse_grid_line_range(v);
            style.grid_column_start = s;
            style.grid_column_end = e;
        }
        "grid-row" => {
            let (s, e) = parse_grid_line_range(v);
            style.grid_row_start = s;
            style.grid_row_end = e;
        }
        "grid-auto-flow" => {
            style.grid_auto_flow_column = v.to_ascii_lowercase().contains("column");
        }
        _ => {}
    }
}

fn parse_grid_line_range(v: &str) -> (Option<i32>, Option<i32>) {
    if let Some((a, b)) = v.split_once('/') {
        let start = a.trim().parse::<i32>().ok();
        let b_trim = b.trim();
        let end = if let Some(span_str) = b_trim.strip_prefix("span ") {
            match (start, span_str.trim().parse::<i32>()) {
                (Some(s), Ok(sp)) => Some(s + sp),
                _ => None,
            }
        } else {
            b_trim.parse::<i32>().ok()
        };
        (start, end)
    } else if let Some(span_str) = v.trim().strip_prefix("span ") {
        let span = span_str.trim().parse::<i32>().ok().unwrap_or(1);
        (None, Some(-span)) // negative sentinel for span-only
    } else {
        let start = v.trim().parse::<i32>().ok();
        (start, start.map(|s| s + 1))
    }
}

fn parse_grid_tracks(v: &str, em_px: f32, rem_px: f32, viewport: ViewportSize) -> Vec<GridTrack> {
    if v.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut tracks = Vec::new();
    for tok in split_whitespace_top_level(v) {
        let lower = tok.to_ascii_lowercase();
        if let Some(inner) = lower.strip_prefix("repeat(").and_then(|s| s.strip_suffix(')')) {
            if let Some((cnt_str, pat_str)) = inner.split_once(',') {
                let count = cnt_str.trim().parse::<usize>().unwrap_or(1).min(64);
                let pat = parse_grid_tracks(pat_str.trim(), em_px, rem_px, viewport);
                for _ in 0..count {
                    tracks.extend(pat.clone());
                }
            }
        } else {
            tracks.push(parse_single_track(&lower, em_px, rem_px, viewport));
        }
    }
    tracks
}

fn parse_single_track(tok: &str, em_px: f32, rem_px: f32, viewport: ViewportSize) -> GridTrack {
    if tok == "auto" {
        return GridTrack::Auto;
    }
    if let Some(fr_str) = tok.strip_suffix("fr") {
        if let Ok(fr) = fr_str.trim().parse::<f32>() {
            return GridTrack::Fr(fr.max(0.0));
        }
    }
    if let Some(inner) = tok.strip_prefix("minmax(").and_then(|s| s.strip_suffix(')')) {
        if let Some((a, b)) = inner.split_once(',') {
            return GridTrack::MinMax(
                Box::new(parse_single_track(a.trim(), em_px, rem_px, viewport)),
                Box::new(parse_single_track(b.trim(), em_px, rem_px, viewport)),
            );
        }
    }
    match parse_length(tok, em_px, rem_px, viewport) {
        Length::Px(px) => GridTrack::Px(px),
        Length::Percent(p) => GridTrack::Percent(p),
        Length::Auto => GridTrack::Auto,
    }
}

fn split_whitespace_top_level(input: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut paren = 0usize;
    for (idx, ch) in input.char_indices() {
        match ch {
            '(' => {
                if start.is_none() {
                    start = Some(idx);
                }
                paren += 1;
            }
            ')' => paren = paren.saturating_sub(1),
            c if c.is_ascii_whitespace() && paren == 0 => {
                if let Some(s) = start.take() {
                    out.push(&input[s..idx]);
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(idx);
                }
            }
        }
    }
    if let Some(s) = start {
        out.push(&input[s..]);
    }
    out
}

fn parse_box_shadows(v: &str, em_px: f32, rem_px: f32, viewport: ViewportSize) -> Vec<BoxShadow> {
    let mut shadows = Vec::new();
    for item in split_top_level(v, b',') {
        let mut inset = false;
        let mut color = Color { r: 0, g: 0, b: 0, a: 64 };
        let mut nums = Vec::new();
        for tok in split_whitespace_top_level(item.trim()) {
            if tok.eq_ignore_ascii_case("inset") {
                inset = true;
            } else if let Some(c) = parse_color(tok) {
                color = c;
            } else {
                nums.push(parse_px(tok, em_px, rem_px, viewport));
            }
        }
        if nums.len() >= 2 {
            shadows.push(BoxShadow {
                offset_x: nums[0],
                offset_y: nums[1],
                blur_radius: nums.get(2).copied().unwrap_or(0.0).max(0.0),
                spread_radius: nums.get(3).copied().unwrap_or(0.0),
                color,
                inset,
            });
        }
    }
    shadows
}

fn parse_gradient(v: &str) -> Option<Gradient> {
    let lower = v.trim();
    if let Some(inner) = lower
        .strip_prefix("linear-gradient(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts = split_top_level(inner, b',');
        if parts.len() < 2 {
            return None;
        }
        let mut idx = 0usize;
        let mut angle_deg = 180.0f32;
        let first = parts[0].trim().to_ascii_lowercase();
        if let Some(deg_str) = first.strip_suffix("deg") {
            if let Ok(d) = deg_str.trim().parse::<f32>() {
                angle_deg = d;
                idx = 1;
            }
        } else if first.starts_with("to ") {
            angle_deg = match first.as_str() {
                "to right" => 90.0,
                "to left" => 270.0,
                "to top" => 0.0,
                "to bottom right" => 135.0,
                _ => 180.0,
            };
            idx = 1;
        }
        let stops = parse_gradient_stops(&parts[idx..]);
        if stops.len() >= 2 {
            return Some(Gradient::Linear { angle_deg, stops });
        }
    } else if let Some(inner) = lower
        .strip_prefix("radial-gradient(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts = split_top_level(inner, b',');
        let stops = parse_gradient_stops(&parts);
        if stops.len() >= 2 {
            return Some(Gradient::Radial { stops });
        }
    }
    None
}

fn parse_gradient_stops(parts: &[&str]) -> Vec<GradientStop> {
    let mut raw = Vec::new();
    for p in parts {
        let toks = split_whitespace_top_level(p.trim());
        if let Some(first) = toks.first() {
            if let Some(color) = parse_color(first) {
                let pos = toks
                    .get(1)
                    .and_then(|s| s.strip_suffix('%'))
                    .and_then(|s| s.parse::<f32>().ok())
                    .map(|pct| (pct / 100.0).clamp(0.0, 1.0));
                raw.push((color, pos));
            }
        }
    }
    let len = raw.len();
    raw.into_iter()
        .enumerate()
        .map(|(i, (color, pos))| GradientStop {
            color,
            position: pos.unwrap_or_else(|| {
                if len <= 1 {
                    0.0
                } else {
                    i as f32 / (len - 1) as f32
                }
            }),
        })
        .collect()
}

fn parse_length(v: &str, em_px: f32, rem_px: f32, viewport: ViewportSize) -> Length {
    let s = v.trim().to_ascii_lowercase();
    if s == "auto" {
        return Length::Auto;
    }
    if let Some(inner) = s.strip_prefix("calc(").and_then(|x| x.strip_suffix(')')) {
        return eval_calc(inner, em_px, rem_px, viewport);
    }
    if let Some(num) = s.strip_suffix("px") {
        if let Ok(px) = num.trim().parse::<f32>() {
            return Length::Px(px);
        }
    }
    if let Some(num) = s.strip_suffix("rem") {
        if let Ok(rem) = num.trim().parse::<f32>() {
            return Length::Px(rem * rem_px);
        }
    }
    if let Some(num) = s.strip_suffix("em") {
        if let Ok(em) = num.trim().parse::<f32>() {
            return Length::Px(em * em_px);
        }
    }
    if let Some(num) = s.strip_suffix("vw") {
        if let Ok(vw) = num.trim().parse::<f32>() {
            return Length::Px(viewport.width * (vw / 100.0));
        }
    }
    if let Some(num) = s.strip_suffix("vh") {
        if let Ok(vh) = num.trim().parse::<f32>() {
            return Length::Px(viewport.height * (vh / 100.0));
        }
    }
    if let Some(num) = s.strip_suffix('%') {
        if let Ok(pct) = num.trim().parse::<f32>() {
            return Length::Percent(pct);
        }
    }
    if s == "0" {
        return Length::Px(0.0);
    }
    Length::Auto
}

fn eval_calc(expr: &str, em_px: f32, rem_px: f32, viewport: ViewportSize) -> Length {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() == 3 {
        if let (Length::Px(a), Length::Px(b)) = (
            parse_length(parts[0], em_px, rem_px, viewport),
            parse_length(parts[2], em_px, rem_px, viewport),
        ) {
            return match parts[1] {
                "+" => Length::Px(a + b),
                "-" => Length::Px(a - b),
                _ => Length::Auto,
            };
        }
        if let (Length::Px(a), Ok(scalar)) = (
            parse_length(parts[0], em_px, rem_px, viewport),
            parts[2].parse::<f32>(),
        ) {
            return match parts[1] {
                "*" => Length::Px(a * scalar),
                "/" if scalar != 0.0 => Length::Px(a / scalar),
                _ => Length::Auto,
            };
        }
    }
    Length::Auto
}

fn parse_px(v: &str, em_px: f32, rem_px: f32, viewport: ViewportSize) -> f32 {
    match parse_length(v, em_px, rem_px, viewport) {
        Length::Px(px) => px,
        _ => 0.0,
    }
}

fn parse_edges(v: &str, em_px: f32, rem_px: f32, viewport: ViewportSize) -> EdgeSizes {
    let vals: Vec<f32> = v
        .split_whitespace()
        .map(|t| parse_px(t, em_px, rem_px, viewport))
        .collect();
    match vals.as_slice() {
        [a] => EdgeSizes { top: *a, right: *a, bottom: *a, left: *a },
        [v, h] => EdgeSizes { top: *v, right: *h, bottom: *v, left: *h },
        [t, h, b] => EdgeSizes { top: *t, right: *h, bottom: *b, left: *h },
        [t, r, b, l, ..] => EdgeSizes { top: *t, right: *r, bottom: *b, left: *l },
        _ => EdgeSizes::default(),
    }
}

pub fn parse_color(v: &str) -> Option<Color> {
    let s = v.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                Some(Color::rgb(r, g, b))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Color::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Color { r, g, b, a })
            }
            _ => None,
        };
    }
    if let Some(inner) = s
        .strip_prefix("rgb(")
        .or_else(|| s.strip_prefix("rgba("))
        .and_then(|x| x.strip_suffix(')'))
    {
        if inner.contains(',') {
            let parts: Vec<&str> = inner.split(',').collect();
            if parts.len() == 3 {
                let r = parts[0].trim().parse::<u8>().ok()?;
                let g = parts[1].trim().parse::<u8>().ok()?;
                let b = parts[2].trim().parse::<u8>().ok()?;
                return Some(Color::rgb(r, g, b));
            }
            if parts.len() == 4 {
                let r = parts[0].trim().parse::<u8>().ok()?;
                let g = parts[1].trim().parse::<u8>().ok()?;
                let b = parts[2].trim().parse::<u8>().ok()?;
                let a_f = parts[3].trim().parse::<f32>().ok()?.clamp(0.0, 1.0);
                return Some(Color { r, g, b, a: (a_f * 255.0).round() as u8 });
            }
        } else {
            // Modern CSS Color 4 space-separated syntax: rgb(37 99 235 / 0.5)
            let (rgb_part, alpha_part) = match inner.split_once('/') {
                Some((rgb, a)) => (rgb.trim(), Some(a.trim())),
                None => (inner.trim(), None),
            };
            let parts: Vec<&str> = rgb_part.split_whitespace().collect();
            if parts.len() == 3 {
                let r = parts[0].parse::<u8>().ok()?;
                let g = parts[1].parse::<u8>().ok()?;
                let b = parts[2].parse::<u8>().ok()?;
                let a = if let Some(a_str) = alpha_part {
                    let af = if let Some(pct) = a_str.strip_suffix('%') {
                        pct.parse::<f32>().ok()? / 100.0
                    } else {
                        a_str.parse::<f32>().ok()?
                    };
                    (af.clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    255
                };
                return Some(Color { r, g, b, a });
            }
        }
    }
    match s.as_str() {
        "black" => Some(Color::BLACK),
        "white" => Some(Color::WHITE),
        "red" => Some(Color::rgb(220, 38, 38)),
        "green" => Some(Color::rgb(22, 163, 74)),
        "blue" => Some(Color::rgb(37, 99, 235)),
        "gray" | "grey" => Some(Color::rgb(107, 114, 128)),
        "transparent" => Some(Color::TRANSPARENT),
        _ => None,
    }
}

fn selector_matches(doc: &Document, node_id: NodeId, sel: &Selector) -> bool {
    let Some((_, last)) = sel.parts.last() else {
        return false;
    };
    if !simple_matches(doc, node_id, last) {
        return false;
    }

    let mut cur = node_id;
    for idx in (0..sel.parts.len() - 1).rev() {
        let comb = sel.parts[idx + 1]
            .0
            .as_ref()
            .unwrap_or(&Combinator::Descendant);
        let target_simple = &sel.parts[idx].1;
        match comb {
            Combinator::Child => {
                let Some(parent) = doc.node(cur).parent else {
                    return false;
                };
                if !simple_matches(doc, parent, target_simple) {
                    return false;
                }
                cur = parent;
            }
            Combinator::Descendant => {
                let mut found = None;
                let mut p = doc.node(cur).parent;
                while let Some(pid) = p {
                    if simple_matches(doc, pid, target_simple) {
                        found = Some(pid);
                        break;
                    }
                    p = doc.node(pid).parent;
                }
                let Some(matched_pid) = found else {
                    return false;
                };
                cur = matched_pid;
            }
            Combinator::AdjacentSibling => {
                let Some(prev) = doc.prev_element_sibling(cur) else {
                    return false;
                };
                if !simple_matches(doc, prev, target_simple) {
                    return false;
                }
                cur = prev;
            }
            Combinator::GeneralSibling => {
                let mut found = None;
                let mut prev = doc.prev_element_sibling(cur);
                while let Some(sid) = prev {
                    if simple_matches(doc, sid, target_simple) {
                        found = Some(sid);
                        break;
                    }
                    prev = doc.prev_element_sibling(sid);
                }
                let Some(matched_sid) = found else {
                    return false;
                };
                cur = matched_sid;
            }
        }
    }
    true
}

fn simple_matches(doc: &Document, node_id: NodeId, simple: &SimpleSelector) -> bool {
    let NodeData::Element(el) = &doc.node(node_id).data else {
        return false;
    };
    if let Some(tag) = &simple.tag {
        if tag != "*" && el.tag_name != *tag {
            return false;
        }
    }
    if let Some(id) = &simple.id {
        if el.id() != Some(id.as_str()) {
            return false;
        }
    }
    for cls in &simple.classes {
        if !el.has_class(cls) {
            return false;
        }
    }
    for attr_sel in &simple.attrs {
        let actual = el.attr(&attr_sel.name);
        let ok = match (actual, attr_sel.op, attr_sel.value.as_deref()) {
            (None, _, _) => false,
            (Some(_), AttrOp::Exists, _) => true,
            (Some(a), AttrOp::Exact, Some(v)) => a == v,
            (Some(a), AttrOp::Includes, Some(v)) => a.split_whitespace().any(|w| w == v),
            (Some(a), AttrOp::DashMatch, Some(v)) => a == v || a.starts_with(&format!("{v}-")),
            (Some(a), AttrOp::Prefix, Some(v)) => !v.is_empty() && a.starts_with(v),
            (Some(a), AttrOp::Suffix, Some(v)) => !v.is_empty() && a.ends_with(v),
            (Some(a), AttrOp::Substring, Some(v)) => !v.is_empty() && a.contains(v),
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    for pseudo in &simple.pseudos {
        match pseudo.as_str() {
            "root" => {
                if el.tag_name != "html" {
                    return false;
                }
            }
            "hover" => {
                if doc.hover_node != Some(node_id) {
                    return false;
                }
            }
            "focus" => {
                if doc.focus_node != Some(node_id) {
                    return false;
                }
            }
            "first-child" => {
                if doc.element_index_in_parent(node_id).map(|(i, _)| i) != Some(0) {
                    return false;
                }
            }
            "last-child" => {
                let is_last = doc
                    .element_index_in_parent(node_id)
                    .map(|(i, total)| total > 0 && i + 1 == total)
                    .unwrap_or(false);
                if !is_last {
                    return false;
                }
            }
            "only-child" => {
                if doc.element_index_in_parent(node_id).map(|(_, t)| t) != Some(1) {
                    return false;
                }
            }
            "empty" => {
                if doc.has_children(node_id) {
                    return false;
                }
            }
            _ => {
                if let Some(inner) = pseudo.strip_prefix("not(").and_then(|s| s.strip_suffix(')')) {
                    let any_matched = split_top_level(inner, b',')
                        .into_iter()
                        .filter_map(|s| parse_selector(s.trim()))
                        .any(|sub| selector_matches(doc, node_id, &sub));
                    if any_matched {
                        return false;
                    }
                } else if let Some(inner) = pseudo.strip_prefix("has(").and_then(|s| s.strip_suffix(')')) {
                    let subs: Vec<Selector> = split_top_level(inner, b',')
                        .into_iter()
                        .filter_map(|s| parse_selector(s.trim()))
                        .collect();
                    if !matches_has_descendant(doc, node_id, &subs) {
                        return false;
                    }
                } else if let Some(inner) = pseudo.strip_prefix("nth-child(").and_then(|s| s.strip_suffix(')')) {
                    let Some((idx, _)) = doc.element_index_in_parent(node_id) else {
                        return false;
                    };
                    if !match_nth_expr(idx + 1, inner.trim()) {
                        return false;
                    }
                } else {
                    return false;
                }
            }
        }
    }
    true
}

fn matches_has_descendant(doc: &Document, scope_id: NodeId, subs: &[Selector]) -> bool {
    let mut found = false;
    for cid in doc.children(scope_id) {
        doc.walk_elements(cid, &mut |desc| {
            if !found && subs.iter().any(|s| selector_matches(doc, desc, s)) {
                found = true;
            }
        });
        if found {
            break;
        }
    }
    found
}

fn match_nth_expr(one_based: usize, expr: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use atkcat_dom::parse_html;

    #[test]
    fn resolves_media_queries_calc_rem_and_border_radius() {
        let doc = parse_html(
            r#"<html><body><div id="card">Hi</div></body></html>"#,
        );
        let sheet = parse_stylesheet(
            r#"
            :root { font-size: 20px; --pad: 1rem; }
            #card { padding: var(--pad); border-radius: 8px; width: calc(100px + 20px); }
            @media screen and (min-width: 600px) {
                #card { background-color: rgba(37, 99, 235, 1.0); }
            }
            "#,
        );
        let tree = compute_styles(
            &doc,
            &[sheet],
            ViewportSize {
                width: 800.0,
                height: 600.0,
            },
        );
        let card = doc.get_element_by_id("card").unwrap();
        let style = tree.get(card).unwrap();
        assert_eq!(style.padding.left, 20.0);
        assert_eq!(style.border_radius, Length::Px(8.0));
        assert_eq!(style.width, Length::Px(120.0));
        assert_eq!(style.background_color, Color::rgb(37, 99, 235));
    }

    #[test]
    fn supports_modern_selectors_grid_dark_mode_and_visuals() {
        let mut doc = parse_html(
            r#"<html><body>
                <div id="grid" data-role="main-layout">
                    <span class="badge active">One</span>
                    <span class="badge">Two</span>
                </div>
            </body></html>"#,
        );
        let grid_id = doc.get_element_by_id("grid").unwrap();
        doc.hover_node = Some(grid_id);

        let sheet = parse_stylesheet(
            r#"
            [data-role^="main"]:has(.active) {
                display: grid;
                grid-template-columns: repeat(2, 1fr);
                gap: 12px;
                opacity: 0.9;
                box-shadow: 0 4px 12px rgba(0, 0, 0, 0.25);
                background: linear-gradient(90deg, #111827 0%, #1d4ed8 100%);
            }
            [data-role^="main"]:hover { border-radius: 10px; }
            span:not(.active):nth-child(even) { color: #dc2626; }
            @media (prefers-color-scheme: dark) {
                body { background-color: #0f172a; }
            }
            "#,
        );
        let tree = compute_styles_with_scheme(
            &doc,
            &[sheet],
            ViewportSize { width: 1024.0, height: 768.0 },
            ColorScheme::Dark,
        );
        let g = tree.get(grid_id).unwrap();
        assert_eq!(g.display, Display::Grid);
        assert_eq!(g.grid_template_columns.len(), 2);
        assert_eq!(g.column_gap, 12.0);
        assert_eq!(g.box_shadows.len(), 1);
        assert!(g.background_gradient.is_some());
        assert_eq!(g.border_radii, [10.0; 4]);

        let body_id = doc.body().unwrap();
        assert_eq!(tree.get(body_id).unwrap().background_color, Color::rgb(15, 23, 42));
    }

    #[test]
    fn incremental_style_reuses_clean_nodes_and_guards_var_cycles() {
        let mut doc = atkcat_dom::parse_html(
            "<html><body><div id='a'>one</div><div id='b'>two</div></body></html>",
        );
        let sheet = parse_stylesheet(
            r#"
            :root { --x: var(--y); --y: var(--x); }
            #a { color: var(--x, #16a34a); }
            #b { color: #111827; }
            #b.hot { color: #dc2626; }
            "#,
        );
        let vp = ViewportSize { width: 800.0, height: 600.0 };
        let mut tree = compute_styles(&doc, &[sheet.clone()], vp);
        doc.clear_all_dirty();

        let a = doc.get_element_by_id("a").unwrap();
        let b = doc.get_element_by_id("b").unwrap();
        assert_eq!(tree.get(a).unwrap().color, Color::rgb(22, 163, 74));
        assert_eq!(tree.get(b).unwrap().color, Color::rgb(17, 24, 39));

        doc.set_attribute(b, "class", "hot");
        tree.update_incremental(&doc, &[sheet], vp, ColorScheme::Light);
        assert_eq!(tree.get(b).unwrap().color, Color::rgb(220, 38, 38));
        assert_eq!(tree.get(a).unwrap().color, Color::rgb(22, 163, 74));
    }
}
