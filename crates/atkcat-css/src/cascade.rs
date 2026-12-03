//! CSS3 cascade, specificity, `@media` evaluation, `var()`/`calc()`, and inheritance.

use std::collections::HashMap;

use atkcat_dom::{Document, NodeData, NodeId};

use crate::parser::{
    parse_declarations, parse_stylesheet, Combinator, Rule, Selector, SimpleSelector, Specificity,
    Stylesheet,
};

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
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JustifyContent {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignItems {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub display: Display,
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
    pub border_radius: f32,
    pub color: Color,
    pub background_color: Color,
    pub font_size: f32,
    pub font_bold: bool,
    pub line_height: f32,
    pub text_align: TextAlign,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub gap: f32,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Length,
    pub custom_vars: HashMap<String, String>,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: Display::Inline,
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
            border_radius: 0.0,
            color: Color::BLACK,
            background_color: Color::TRANSPARENT,
            font_size: 16.0,
            font_bold: false,
            line_height: 22.0,
            text_align: TextAlign::Left,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            gap: 0.0,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Length::Auto,
            custom_vars: HashMap::new(),
        }
    }
}

pub struct StyleTree {
    styles: HashMap<NodeId, ComputedStyle>,
}

impl StyleTree {
    pub fn get(&self, node_id: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(&node_id)
    }
}

pub fn user_agent_stylesheet() -> Stylesheet {
    parse_stylesheet(
        r#"
        head, style, script, meta, link, title, template, noscript { display: none; }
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
        img, svg, span, a, b, strong, em, i, small, label { display: inline; }
        input { display: inline-block; width: 220px; height: 28px; border: 1px #9ca3af; background-color: #ffffff; padding: 4px 8px; }
        input[type=hidden] { display: none; }
        input[type=submit], button { display: inline-block; width: auto; height: auto; padding: 6px 14px; background-color: #f3f4f6; border: 1px #d1d5db; color: #111827; border-radius: 4px; }
        "#,
    )
}

pub fn compute_styles(
    doc: &Document,
    author_sheets: &[Stylesheet],
    viewport: ViewportSize,
) -> StyleTree {
    let ua = user_agent_stylesheet();
    let mut all_sheets = Vec::with_capacity(1 + author_sheets.len());
    all_sheets.push(&ua);
    for s in author_sheets {
        all_sheets.push(s);
    }

    let mut styles = HashMap::new();
    let root_style = ComputedStyle::default();
    let root_font_size = 16.0f32;
    compute_node(
        doc,
        doc.root,
        &root_style,
        root_font_size,
        &all_sheets,
        viewport,
        &mut styles,
    );
    StyleTree { styles }
}

fn active_rules<'a>(sheet: &'a Stylesheet, viewport: ViewportSize) -> Vec<&'a Rule> {
    let mut out: Vec<&'a Rule> = sheet.rules.iter().collect();
    for mr in &sheet.media_rules {
        if media_query_matches(&mr.query, viewport) {
            out.extend(mr.rules.iter());
        }
    }
    out
}

fn media_query_matches(query: &str, viewport: ViewportSize) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() || q == "all" || q == "screen" {
        return true;
    }
    for cond in q.split("and").map(|s| s.trim()) {
        if cond == "screen" || cond == "all" {
            continue;
        }
        let inner = cond.trim_start_matches('(').trim_end_matches(')');
        if let Some((k, v)) = inner.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            if let Some(px_str) = v.strip_suffix("px") {
                if let Ok(px) = px_str.trim().parse::<f32>() {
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
    }
    true
}

fn compute_node(
    doc: &Document,
    node_id: NodeId,
    parent_style: &ComputedStyle,
    root_font_size: f32,
    sheets: &[&Stylesheet],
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
                line_height: parent_style.line_height,
                text_align: parent_style.text_align,
                custom_vars: parent_style.custom_vars.clone(),
                ..ComputedStyle::default()
            };

            let mut matched: Vec<(bool, Specificity, usize, &str, &str)> = Vec::new();
            let mut order = 0usize;

            for sheet in sheets {
                for rule in active_rules(sheet, viewport) {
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
            }

            matched.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));

            let inline_decls = el
                .attr("style")
                .map(parse_declarations)
                .unwrap_or_default();

            for &(_, _, _, name, val) in &matched {
                if name.starts_with("--") {
                    style.custom_vars.insert(name.to_string(), val.to_string());
                }
            }
            for decl in &inline_decls {
                if decl.name.starts_with("--") {
                    style
                        .custom_vars
                        .insert(decl.name.clone(), decl.value.clone());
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
                    let w_val = if w.chars().all(|c| c.is_ascii_digit()) { format!("{w}px") } else { w.to_string() };
                    apply_declaration(&mut style, "width", &w_val, parent_style.font_size, next_root_fs, viewport);
                }
                if let Some(h) = el.attr("height") {
                    let h_val = if h.chars().all(|c| c.is_ascii_digit()) { format!("{h}px") } else { h.to_string() };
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
    for &child in &doc.node(node_id).children {
        compute_node(doc, child, &style, next_root_fs, sheets, viewport, out);
    }
}

fn resolve_vars(val: &str, vars: &HashMap<String, String>) -> String {
    let mut out = val.to_string();
    for _ in 0..8 {
        let Some(start) = out.find("var(") else {
            break;
        };
        let rest = &out[start + 4..];
        let Some(end) = rest.find(')') else {
            break;
        };
        let inner = &rest[..end];
        let (var_name, fallback) = match inner.split_once(',') {
            Some((n, f)) => (n.trim(), Some(f.trim())),
            None => (inner.trim(), None),
        };
        let replacement = vars
            .get(var_name)
            .map(|s| s.as_str())
            .or(fallback)
            .unwrap_or("");
        out = format!("{}{}{}", &out[..start], replacement, &rest[end + 1..]);
    }
    out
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
                "none" => Display::None,
                _ => style.display,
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
                _ => Position::Static,
            };
        }
        "overflow" => {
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
        "background-color" | "background" => {
            if let Some(c) = parse_color(v) {
                style.background_color = c;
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
        "line-height" => {
            if let Ok(mult) = v.parse::<f32>() {
                style.line_height = (style.font_size * mult).max(8.0);
            } else if let Length::Px(px) = parse_length(v, em_px, rem_px, viewport) {
                style.line_height = px.max(8.0);
            }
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
            for tok in v.split_whitespace() {
                if let Some(c) = parse_color(tok) {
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
        "border-width" => style.border_width = parse_edges(v, em_px, rem_px, viewport),
        "border-color" => {
            if let Some(c) = parse_color(v) {
                style.border_color = c;
            }
        }
        "border-radius" => {
            style.border_radius = parse_px(v.split_whitespace().next().unwrap_or("0"), em_px, rem_px, viewport);
        }
        "flex-direction" => {
            style.flex_direction = if v.eq_ignore_ascii_case("column") {
                FlexDirection::Column
            } else {
                FlexDirection::Row
            };
        }
        "flex-wrap" => {
            style.flex_wrap = if v.eq_ignore_ascii_case("wrap") {
                FlexWrap::Wrap
            } else {
                FlexWrap::NoWrap
            };
        }
        "justify-content" => {
            style.justify_content = match v.to_ascii_lowercase().as_str() {
                "center" => JustifyContent::Center,
                "flex-end" | "end" => JustifyContent::FlexEnd,
                "space-between" => JustifyContent::SpaceBetween,
                "space-around" => JustifyContent::SpaceAround,
                _ => JustifyContent::FlexStart,
            };
        }
        "align-items" => {
            style.align_items = match v.to_ascii_lowercase().as_str() {
                "center" => AlignItems::Center,
                "flex-start" | "start" => AlignItems::FlexStart,
                "flex-end" | "end" => AlignItems::FlexEnd,
                _ => AlignItems::Stretch,
            };
        }
        "gap" => style.gap = parse_px(v, em_px, rem_px, viewport),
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
        _ => {}
    }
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
    if let Some(inner) = s.strip_prefix("rgb(").and_then(|x| x.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() == 3 {
            let r = parts[0].trim().parse::<u8>().ok()?;
            let g = parts[1].trim().parse::<u8>().ok()?;
            let b = parts[2].trim().parse::<u8>().ok()?;
            return Some(Color::rgb(r, g, b));
        }
    }
    if let Some(inner) = s.strip_prefix("rgba(").and_then(|x| x.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() == 4 {
            let r = parts[0].trim().parse::<u8>().ok()?;
            let g = parts[1].trim().parse::<u8>().ok()?;
            let b = parts[2].trim().parse::<u8>().ok()?;
            let a_f = parts[3].trim().parse::<f32>().ok()?.clamp(0.0, 1.0);
            return Some(Color { r, g, b, a: (a_f * 255.0).round() as u8 });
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
                let Some(prev) = prev_element_sibling(doc, cur) else {
                    return false;
                };
                if !simple_matches(doc, prev, target_simple) {
                    return false;
                }
                cur = prev;
            }
            Combinator::GeneralSibling => {
                let mut found = None;
                let mut prev = prev_element_sibling(doc, cur);
                while let Some(sid) = prev {
                    if simple_matches(doc, sid, target_simple) {
                        found = Some(sid);
                        break;
                    }
                    prev = prev_element_sibling(doc, sid);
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

fn prev_element_sibling(doc: &Document, node_id: NodeId) -> Option<NodeId> {
    let pid = doc.node(node_id).parent?;
    let children = &doc.node(pid).children;
    let pos = children.iter().position(|&c| c == node_id)?;
    children[..pos]
        .iter()
        .rev()
        .copied()
        .find(|&cid| matches!(doc.node(cid).data, NodeData::Element(_)))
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
    for (attr, val) in &simple.attrs {
        match (el.attr(attr), val) {
            (None, _) => return false,
            (Some(actual), Some(expected)) if actual != expected => return false,
            _ => {}
        }
    }
    for pseudo in &simple.pseudos {
        if pseudo == "root" {
            if el.tag_name != "html" {
                return false;
            }
        } else if pseudo == "first-child" {
            if element_index(doc, node_id) != Some(1) {
                return false;
            }
        } else if pseudo == "last-child" {
            if !is_last_element_child(doc, node_id) {
                return false;
            }
        } else if pseudo == "empty" {
            if !doc.node(node_id).children.is_empty() {
                return false;
            }
        } else if let Some(inner) = pseudo.strip_prefix("not(").and_then(|s| s.strip_suffix(')')) {
            if let Some(sub) = crate::parser::parse_selector(inner) {
                if selector_matches(doc, node_id, &sub) {
                    return false;
                }
            }
        } else if let Some(inner) = pseudo.strip_prefix("nth-child(").and_then(|s| s.strip_suffix(')')) {
            if let Ok(n) = inner.trim().parse::<usize>() {
                if element_index(doc, node_id) != Some(n) {
                    return false;
                }
            }
        } else {
            return false;
        }
    }
    true
}

fn element_index(doc: &Document, node_id: NodeId) -> Option<usize> {
    let pid = doc.node(node_id).parent?;
    let mut idx = 0usize;
    for &cid in &doc.node(pid).children {
        if matches!(doc.node(cid).data, NodeData::Element(_)) {
            idx += 1;
            if cid == node_id {
                return Some(idx);
            }
        }
    }
    None
}

fn is_last_element_child(doc: &Document, node_id: NodeId) -> bool {
    let Some(pid) = doc.node(node_id).parent else {
        return false;
    };
    doc.node(pid)
        .children
        .iter()
        .rev()
        .copied()
        .find(|&cid| matches!(doc.node(cid).data, NodeData::Element(_)))
        == Some(node_id)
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
        assert_eq!(style.border_radius, 8.0);
        assert_eq!(style.width, Length::Px(120.0));
        assert_eq!(style.background_color, Color::rgb(37, 99, 235));
    }
}
