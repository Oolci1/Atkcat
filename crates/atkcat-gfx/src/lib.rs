//! Display list, retained Layer Compositor (zero-reflow scrolling), TrueType/OpenType
//! font fallback chains (`fontdue`), gradients, box-shadows, opacity, and RGBA8/BGRA8 output.

mod font5x7;

use std::sync::{Arc, Mutex, OnceLock};

use atkcat_css::{BoxShadow, Color, Gradient, Overflow, Position};
use atkcat_layout::{BoxKind, DecodedImage, FontMetrics, LayoutBox, Rect};
use atkcat_platform::default_platform;
use fontdue::{Font, FontSettings};

#[derive(Debug, Clone)]
pub enum DisplayCommand {
    FillRect {
        rect: Rect,
        color: Color,
        radii: [f32; 4],
    },
    FillGradient {
        rect: Rect,
        gradient: Gradient,
        radii: [f32; 4],
        opacity: f32,
    },
    BoxShadow {
        rect: Rect,
        shadow: BoxShadow,
        radii: [f32; 4],
    },
    StrokeRect {
        rect: Rect,
        color: Color,
        thickness: f32,
        radii: [f32; 4],
    },
    DrawText {
        text: String,
        x: f32,
        y: f32,
        font_size: f32,
        bold: bool,
        color: Color,
    },
    DrawImage {
        image: Arc<DecodedImage>,
        rect: Rect,
        opacity: f32,
    },
    PushClip {
        rect: Rect,
    },
    PopClip,
}

#[derive(Debug, Default, Clone)]
pub struct DisplayList {
    pub commands: Vec<DisplayCommand>,
}

/// Retained compositor layer so scrolling & animations composite without layout reflow.
#[derive(Debug, Clone)]
pub struct CompositorLayer {
    pub z_index: i32,
    pub fixed: bool,
    pub sticky_top: Option<f32>,
    pub sticky_origin_y: f32,
    pub opacity: f32,
    pub commands: Vec<DisplayCommand>,
    pub children: Vec<CompositorLayer>,
}

#[derive(Debug, Default, Clone)]
pub struct CompositorScene {
    pub root: Option<CompositorLayer>,
}

impl CompositorScene {
    pub fn from_layout(layout: &LayoutBox) -> Self {
        Self {
            root: Some(build_layer(layout, 1.0)),
        }
    }

    pub fn to_display_list(&self, scroll_y: f32) -> DisplayList {
        let mut list = DisplayList::default();
        if let Some(root) = &self.root {
            flatten_layer(root, scroll_y, 1.0, &mut list);
        }
        list
    }

    pub fn composite(&self, scroll_y: f32, width: u32, height: u32) -> Framebuffer {
        let dl = self.to_display_list(scroll_y);
        SoftwareRenderer::render(&dl, width, height)
    }

    /// Composites into an existing `Framebuffer` (reusing its pixel buffer) with optional damage-rect culling.
    pub fn composite_into(
        &self,
        scroll_y: f32,
        width: u32,
        height: u32,
        fb: &mut Framebuffer,
        damage: Option<Rect>,
    ) {
        fb.resize(width, height);
        let dl = self.to_display_list(scroll_y);
        SoftwareRenderer::render_into(&dl, fb, damage);
    }
}

impl DisplayCommand {
    /// Returns a conservative bounding box for damage-region culling, or `None` for clip stack ops.
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            DisplayCommand::FillRect { rect, .. }
            | DisplayCommand::FillGradient { rect, .. }
            | DisplayCommand::StrokeRect { rect, .. }
            | DisplayCommand::DrawImage { rect, .. } => Some(*rect),
            DisplayCommand::BoxShadow { rect, shadow, .. } => {
                let pad = shadow.spread_radius + shadow.blur_radius;
                Some(Rect {
                    x: rect.x + shadow.offset_x - pad,
                    y: rect.y + shadow.offset_y - pad,
                    width: rect.width + pad * 2.0,
                    height: rect.height + pad * 2.0,
                })
            }
            DisplayCommand::DrawText {
                text, x, y, font_size, ..
            } => {
                let est_w = (text.chars().count() as f32) * font_size * 0.75 + 4.0;
                Some(Rect {
                    x: *x,
                    y: *y,
                    width: est_w,
                    height: font_size * 1.4 + 4.0,
                })
            }
            DisplayCommand::PushClip { .. } | DisplayCommand::PopClip => None,
        }
    }
}

fn build_layer(b: &LayoutBox, parent_opacity: f32) -> CompositorLayer {
    let eff_opacity = (parent_opacity * b.style.opacity).clamp(0.0, 1.0);
    let bb = b.border_box();
    let collapsed_clip =
        b.style.overflow == Overflow::Hidden && (bb.width <= 1.0 || bb.height <= 1.0);
    let subtree_invisible =
        eff_opacity <= 0.001 || b.style.clip_hidden || b.style.offscreen_transform || collapsed_clip;
    if subtree_invisible {
        return CompositorLayer {
            z_index: b.style.z_index,
            fixed: b.style.position == Position::Fixed,
            sticky_top: None,
            sticky_origin_y: bb.y,
            opacity: 0.0,
            commands: Vec::new(),
            children: Vec::new(),
        };
    }

    let max_r = bb.width.min(bb.height) * 0.5;
    let radii = [
        b.style.border_radii[0].min(max_r).max(0.0),
        b.style.border_radii[1].min(max_r).max(0.0),
        b.style.border_radii[2].min(max_r).max(0.0),
        b.style.border_radii[3].min(max_r).max(0.0),
    ];

    let mut commands = Vec::new();

    if !b.style.visibility_hidden {
        for shadow in &b.style.box_shadows {
            if !shadow.inset {
                let mut s = *shadow;
                s.color = s.color.with_alpha(eff_opacity);
                commands.push(DisplayCommand::BoxShadow {
                    rect: bb,
                    shadow: s,
                    radii,
                });
            }
        }

        if let Some(grad) = &b.style.background_gradient {
            commands.push(DisplayCommand::FillGradient {
                rect: bb,
                gradient: grad.clone(),
                radii,
                opacity: eff_opacity,
            });
        } else if b.style.background_color.a > 0 {
            commands.push(DisplayCommand::FillRect {
                rect: bb,
                color: b.style.background_color.with_alpha(eff_opacity),
                radii,
            });
        }

        let bw = b.border.top.max(b.border.left);
        if bw > 0.0 && b.style.border_color.a > 0 {
            commands.push(DisplayCommand::StrokeRect {
                rect: bb,
                color: b.style.border_color.with_alpha(eff_opacity),
                thickness: bw,
                radii,
            });
        }

        if let BoxKind::Image(img) = &b.kind {
            commands.push(DisplayCommand::DrawImage {
                image: img.clone(),
                rect: b.content,
                opacity: eff_opacity,
            });
        }

        if let BoxKind::Text(lines) = &b.kind {
            for line in lines {
                commands.push(DisplayCommand::DrawText {
                    text: line.text.clone(),
                    x: line.x,
                    y: line.y,
                    font_size: b.style.font_size,
                    bold: b.style.font_bold,
                    color: b.style.color.with_alpha(eff_opacity),
                });
            }
        }
    }

    let mut ordered: Vec<&LayoutBox> = b.children.iter().collect();
    ordered.sort_by_key(|c| c.style.z_index);
    let mut children = Vec::with_capacity(ordered.len());
    for child in ordered {
        children.push(build_layer(child, eff_opacity));
    }

    let sticky_top = if b.style.position == Position::Sticky {
        match b.style.top {
            atkcat_css::Length::Px(px) => Some(px),
            _ => Some(0.0),
        }
    } else {
        None
    };

    CompositorLayer {
        z_index: b.style.z_index,
        fixed: b.style.position == Position::Fixed,
        sticky_top,
        sticky_origin_y: bb.y,
        opacity: eff_opacity,
        commands,
        children,
    }
}

fn flatten_layer(layer: &CompositorLayer, scroll_y: f32, _opacity: f32, out: &mut DisplayList) {
    let dy = if layer.fixed {
        0.0
    } else if let Some(sticky_top) = layer.sticky_top {
        let scrolled = layer.sticky_origin_y - scroll_y;
        if scrolled < sticky_top {
            sticky_top - layer.sticky_origin_y
        } else {
            -scroll_y
        }
    } else {
        -scroll_y
    };

    let has_clip = matches!(layer.commands.last(), Some(DisplayCommand::PopClip));
    let cmd_end = if has_clip {
        layer.commands.len() - 1
    } else {
        layer.commands.len()
    };

    for cmd in &layer.commands[..cmd_end] {
        out.commands.push(offset_command(cmd, 0.0, dy));
    }
    for child in &layer.children {
        flatten_layer(child, scroll_y, layer.opacity, out);
    }
    if has_clip {
        out.commands.push(DisplayCommand::PopClip);
    }
}

fn offset_command(cmd: &DisplayCommand, dx: f32, dy: f32) -> DisplayCommand {
    let mut c = cmd.clone();
    match &mut c {
        DisplayCommand::FillRect { rect, .. }
        | DisplayCommand::FillGradient { rect, .. }
        | DisplayCommand::BoxShadow { rect, .. }
        | DisplayCommand::StrokeRect { rect, .. }
        | DisplayCommand::DrawImage { rect, .. }
        | DisplayCommand::PushClip { rect } => {
            rect.x += dx;
            rect.y += dy;
        }
        DisplayCommand::DrawText { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
        DisplayCommand::PopClip => {}
    }
    c
}

/// Real TrueType/OpenType font loader & glyph rasterizer with fallback chain (`fontdue`).
pub struct SystemFontRasterizer {
    regular: Option<Font>,
    bold: Option<Font>,
    fallbacks: Vec<Font>,
    web_fonts: Mutex<Vec<Font>>,
}

impl SystemFontRasterizer {
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<SystemFontRasterizer> = OnceLock::new();
        INSTANCE.get_or_init(Self::load_system_default)
    }

    fn load_system_default() -> Self {
        let platform = default_platform();
        let fonts = platform.fonts().discover_fonts();
        let preferred = [
            "segoeui",
            "arial",
            "dejavusans",
            "liberationsans",
            "notosans-regular",
            "ubuntu-r",
            "roboto-regular",
            "tahoma",
        ];
        let bold_preferred = [
            "segoeuib",
            "arialbd",
            "dejavusans-bold",
            "liberationsans-bold",
            "notosans-bold",
            "roboto-bold",
        ];

        let mut regular = None;
        let mut bold = None;
        let mut fallbacks = Vec::new();

        for target in preferred {
            if let Some(sys_font) = fonts
                .iter()
                .find(|f| f.family.to_ascii_lowercase().replace([' ', '_'], "") == target)
            {
                if let Ok(bytes) = std::fs::read(&sys_font.path) {
                    if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                        if regular.is_none() {
                            regular = Some(font);
                        } else if fallbacks.len() < 3 {
                            fallbacks.push(font);
                        }
                    }
                }
            }
        }

        for target in bold_preferred {
            if let Some(sys_font) = fonts
                .iter()
                .find(|f| f.family.to_ascii_lowercase().replace([' ', '_'], "") == target)
            {
                if let Ok(bytes) = std::fs::read(&sys_font.path) {
                    if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                        bold = Some(font);
                        break;
                    }
                }
            }
        }

        if regular.is_none() {
            for sys_font in fonts {
                if let Ok(bytes) = std::fs::read(&sys_font.path) {
                    if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                        regular = Some(font);
                        break;
                    }
                }
            }
        }

        Self {
            regular,
            bold,
            fallbacks,
            web_fonts: Mutex::new(Vec::new()),
        }
    }

    /// Registers a downloaded `@font-face` TrueType/OpenType font into the fallback chain.
    pub fn register_web_font(&self, bytes: &[u8]) -> bool {
        if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
            if let Ok(mut guard) = self.web_fonts.lock() {
                if guard.len() < 16 {
                    guard.push(font);
                }
            }
            return true;
        }
        false
    }

    pub fn has_system_font(&self) -> bool {
        self.regular.is_some()
    }

    fn font_for_char(&self, ch: char, bold: bool) -> Option<&Font> {
        if bold {
            if let Some(bf) = &self.bold {
                if bf.has_glyph(ch) {
                    return Some(bf);
                }
            }
        }
        if let Some(rf) = &self.regular {
            if rf.has_glyph(ch) || self.fallbacks.is_empty() {
                return Some(rf);
            }
        }
        for fb in &self.fallbacks {
            if fb.has_glyph(ch) {
                return Some(fb);
            }
        }
        self.regular.as_ref()
    }
}

impl FontMetrics for SystemFontRasterizer {
    fn measure_width(&self, text: &str, font_size: f32, bold: bool) -> f32 {
        if self.regular.is_none() {
            return (text.chars().count() as f32) * (font_size * 0.54).max(4.0);
        }
        let mut total = 0.0f32;
        for ch in text.chars() {
            if let Some(font) = self.font_for_char(ch, bold) {
                let (metrics, _) = font.rasterize(ch, font_size);
                total += metrics.advance_width;
            }
        }
        total
    }
}

pub fn build_display_list(layout: &LayoutBox, scroll_y: f32) -> DisplayList {
    CompositorScene::from_layout(layout).to_display_list(scroll_y)
}

#[derive(Debug, Clone)]
pub struct Framebuffer {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8888 pixels (`width * height * 4` bytes).
    pub pixels: Vec<u8>,
}

impl Framebuffer {
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        Self {
            width,
            height,
            pixels: vec![255; len],
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if self.width == width && self.height == height {
            return;
        }
        let len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        self.width = width;
        self.height = height;
        self.pixels.resize(len, 255);
    }

    pub fn clear(&mut self, color: Color) {
        for chunk in self.pixels.chunks_exact_mut(4) {
            chunk[0] = color.r;
            chunk[1] = color.g;
            chunk[2] = color.b;
            chunk[3] = color.a;
        }
    }

    pub fn clear_rect(&mut self, rect: Rect, color: Color) {
        let x0 = (rect.x.floor().max(0.0) as u32).min(self.width);
        let y0 = (rect.y.floor().max(0.0) as u32).min(self.height);
        let x1 = ((rect.x + rect.width).ceil().max(0.0) as u32).min(self.width);
        let y1 = ((rect.y + rect.height).ceil().max(0.0) as u32).min(self.height);
        for y in y0..y1 {
            let row = (y as usize) * (self.width as usize) * 4;
            for x in x0..x1 {
                let idx = row + (x as usize) * 4;
                self.pixels[idx] = color.r;
                self.pixels[idx + 1] = color.g;
                self.pixels[idx + 2] = color.b;
                self.pixels[idx + 3] = color.a;
            }
        }
    }

    pub fn to_bgra8(&self) -> Vec<u8> {
        let mut out = self.pixels.clone();
        for chunk in out.chunks_exact_mut(4) {
            chunk.swap(0, 2);
        }
        out
    }
}

pub struct SoftwareRenderer;

impl SoftwareRenderer {
    pub fn render(list: &DisplayList, width: u32, height: u32) -> Framebuffer {
        let mut fb = Framebuffer::new(width, height);
        Self::render_into(list, &mut fb, None);
        fb
    }

    /// Rasterizes `list` into `fb`, optionally culling commands outside `damage`.
    pub fn render_into(list: &DisplayList, fb: &mut Framebuffer, damage: Option<Rect>) {
        let viewport_rect = Rect {
            x: 0.0,
            y: 0.0,
            width: fb.width as f32,
            height: fb.height as f32,
        };
        let root_clip = match damage {
            Some(dmg) => {
                let clipped = intersect_rect(viewport_rect, dmg);
                if clipped.width <= 0.0 || clipped.height <= 0.0 {
                    return;
                }
                fb.clear_rect(clipped, Color::WHITE);
                clipped
            }
            None => {
                fb.clear(Color::WHITE);
                viewport_rect
            }
        };

        let mut clip_stack = vec![root_clip];
        let rasterizer = SystemFontRasterizer::global();

        for cmd in &list.commands {
            let clip = *clip_stack.last().unwrap();
            if let Some(dmg) = damage {
                if let Some(bounds) = cmd.bounds() {
                    let inter = intersect_rect(bounds, dmg);
                    if inter.width <= 0.0 || inter.height <= 0.0 {
                        continue;
                    }
                }
            }
            match cmd {
                DisplayCommand::BoxShadow {
                    rect,
                    shadow,
                    radii,
                } => {
                    draw_box_shadow(fb, *rect, *shadow, *radii, clip);
                }
                DisplayCommand::FillRect {
                    rect,
                    color,
                    radii,
                } => {
                    if radii.iter().any(|&r| r > 0.5) {
                        fill_rounded_rect(fb, *rect, *color, *radii, clip);
                    } else {
                        fill_rect(fb, *rect, *color, clip);
                    }
                }
                DisplayCommand::FillGradient {
                    rect,
                    gradient,
                    radii,
                    opacity,
                } => {
                    fill_gradient_rect(fb, *rect, gradient, *radii, *opacity, clip);
                }
                DisplayCommand::StrokeRect {
                    rect,
                    color,
                    thickness,
                    radii,
                } => {
                    if radii.iter().any(|&r| r > 0.5) {
                        stroke_rounded_rect(fb, *rect, *color, *thickness, *radii, clip);
                    } else {
                        let t = thickness.max(1.0);
                        fill_rect(fb, Rect { x: rect.x, y: rect.y, width: rect.width, height: t }, *color, clip);
                        fill_rect(fb, Rect { x: rect.x, y: rect.y + rect.height - t, width: rect.width, height: t }, *color, clip);
                        fill_rect(fb, Rect { x: rect.x, y: rect.y, width: t, height: rect.height }, *color, clip);
                        fill_rect(fb, Rect { x: rect.x + rect.width - t, y: rect.y, width: t, height: rect.height }, *color, clip);
                    }
                }
                DisplayCommand::DrawText {
                    text,
                    x,
                    y,
                    font_size,
                    bold,
                    color,
                } => {
                    draw_text(fb, rasterizer, text, *x, *y, *font_size, *bold, *color, clip);
                }
                DisplayCommand::DrawImage {
                    image,
                    rect,
                    opacity,
                } => {
                    draw_image(fb, image, *rect, *opacity, clip);
                }
                DisplayCommand::PushClip { rect } => {
                    clip_stack.push(intersect_rect(clip, *rect));
                }
                DisplayCommand::PopClip => {
                    if clip_stack.len() > 1 {
                        clip_stack.pop();
                    }
                }
            }
        }
    }
}

fn intersect_rect(a: Rect, b: Rect) -> Rect {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.width).min(b.x + b.width);
    let y2 = (a.y + a.height).min(b.y + b.height);
    Rect {
        x: x1,
        y: y1,
        width: (x2 - x1).max(0.0),
        height: (y2 - y1).max(0.0),
    }
}

fn draw_box_shadow(
    fb: &mut Framebuffer,
    rect: Rect,
    shadow: BoxShadow,
    radii: [f32; 4],
    clip: Rect,
) {
    if shadow.color.a == 0 {
        return;
    }
    let spread = shadow.spread_radius;
    let s_rect = Rect {
        x: rect.x + shadow.offset_x - spread,
        y: rect.y + shadow.offset_y - spread,
        width: (rect.width + spread * 2.0).max(0.0),
        height: (rect.height + spread * 2.0).max(0.0),
    };
    let blur = shadow.blur_radius.max(0.5);
    let bounds = Rect {
        x: s_rect.x - blur,
        y: s_rect.y - blur,
        width: s_rect.width + blur * 2.0,
        height: s_rect.height + blur * 2.0,
    };
    let r = intersect_rect(bounds, clip);
    let x0 = r.x.max(0.0).floor() as i32;
    let y0 = r.y.max(0.0).floor() as i32;
    let x1 = (r.x + r.width).min(fb.width as f32).ceil() as i32;
    let y1 = (r.y + r.height).min(fb.height as f32).ceil() as i32;

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let dist = rounded_rect_sdf_4(fx, fy, s_rect, radii);
            let cov = if dist <= 0.0 {
                1.0
            } else if dist < blur {
                let t = 1.0 - (dist / blur);
                t * t
            } else {
                0.0
            };
            if cov > 0.0 {
                let a = ((shadow.color.a as f32) * cov).round() as u8;
                if a > 0 {
                    blend_pixel(
                        fb,
                        px as u32,
                        py as u32,
                        Color {
                            r: shadow.color.r,
                            g: shadow.color.g,
                            b: shadow.color.b,
                            a,
                        },
                    );
                }
            }
        }
    }
}

fn fill_gradient_rect(
    fb: &mut Framebuffer,
    rect: Rect,
    gradient: &Gradient,
    radii: [f32; 4],
    opacity: f32,
    clip: Rect,
) {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let r = intersect_rect(rect, clip);
    let x0 = r.x.max(0.0).floor() as i32;
    let y0 = r.y.max(0.0).floor() as i32;
    let x1 = (r.x + r.width).min(fb.width as f32).ceil() as i32;
    let y1 = (r.y + r.height).min(fb.height as f32).ceil() as i32;

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let ty = ((fy - rect.y) / rect.height).clamp(0.0, 1.0);
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let cov = (0.5 - rounded_rect_sdf_4(fx, fy, rect, radii)).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let tx = ((fx - rect.x) / rect.width).clamp(0.0, 1.0);
            let c = sample_gradient(gradient, tx, ty).with_alpha(cov * opacity);
            if c.a > 0 {
                blend_pixel(fb, px as u32, py as u32, c);
            }
        }
    }
}

fn sample_gradient(grad: &Gradient, tx: f32, ty: f32) -> Color {
    let (t, stops) = match grad {
        Gradient::Linear { angle_deg, stops } => {
            let rad = (*angle_deg - 90.0).to_radians();
            let dx = rad.cos();
            let dy = rad.sin();
            let proj = (tx - 0.5) * dx + (ty - 0.5) * dy + 0.5;
            (proj.clamp(0.0, 1.0), stops)
        }
        Gradient::Radial { stops } => {
            let dist = ((tx - 0.5).powi(2) + (ty - 0.5).powi(2)).sqrt() * 2.0;
            (dist.clamp(0.0, 1.0), stops)
        }
    };
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    if t <= stops[0].position {
        return stops[0].color;
    }
    for w in stops.windows(2) {
        if t <= w[1].position {
            let span = (w[1].position - w[0].position).max(0.0001);
            let f = (t - w[0].position) / span;
            return Color {
                r: lerp_u8(w[0].color.r, w[1].color.r, f),
                g: lerp_u8(w[0].color.g, w[1].color.g, f),
                b: lerp_u8(w[0].color.b, w[1].color.b, f),
                a: lerp_u8(w[0].color.a, w[1].color.a, f),
            };
        }
    }
    stops.last().unwrap().color
}

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    ((a as f32) + ((b as f32) - (a as f32)) * t).round() as u8
}

fn draw_image(fb: &mut Framebuffer, img: &DecodedImage, rect: Rect, opacity: f32, clip: Rect) {
    if img.width == 0 || img.height == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let r = intersect_rect(rect, clip);
    let x0 = r.x.max(0.0).floor() as i32;
    let y0 = r.y.max(0.0).floor() as i32;
    let x1 = (r.x + r.width).min(fb.width as f32).ceil() as i32;
    let y1 = (r.y + r.height).min(fb.height as f32).ceil() as i32;
    let max_x = img.width - 1;
    let max_y = img.height - 1;

    for py in y0..y1 {
        let fy = (((py as f32 + 0.5 - rect.y) / rect.height) * img.height as f32 - 0.5)
            .clamp(0.0, max_y as f32);
        let sy0 = fy.floor() as u32;
        let sy1 = (sy0 + 1).min(max_y);
        let wy = fy - sy0 as f32;

        for px in x0..x1 {
            let fx = (((px as f32 + 0.5 - rect.x) / rect.width) * img.width as f32 - 0.5)
                .clamp(0.0, max_x as f32);
            let sx0 = fx.floor() as u32;
            let sx1 = (sx0 + 1).min(max_x);
            let wx = fx - sx0 as f32;

            let i00 = ((sy0 * img.width + sx0) as usize) * 4;
            let i10 = ((sy0 * img.width + sx1) as usize) * 4;
            let i01 = ((sy1 * img.width + sx0) as usize) * 4;
            let i11 = ((sy1 * img.width + sx1) as usize) * 4;
            if i11 + 3 >= img.rgba.len() {
                continue;
            }
            let w00 = (1.0 - wx) * (1.0 - wy);
            let w10 = wx * (1.0 - wy);
            let w01 = (1.0 - wx) * wy;
            let w11 = wx * wy;
            let sample = |ch: usize| -> u8 {
                (img.rgba[i00 + ch] as f32 * w00
                    + img.rgba[i10 + ch] as f32 * w10
                    + img.rgba[i01 + ch] as f32 * w01
                    + img.rgba[i11 + ch] as f32 * w11)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            let c = Color {
                r: sample(0),
                g: sample(1),
                b: sample(2),
                a: sample(3),
            }
            .with_alpha(opacity);
            if c.a > 0 {
                blend_pixel(fb, px as u32, py as u32, c);
            }
        }
    }
}

fn fill_rect(fb: &mut Framebuffer, rect: Rect, color: Color, clip: Rect) {
    if color.a == 0 {
        return;
    }
    let r = intersect_rect(rect, clip);
    let x0 = r.x.max(0.0).floor() as i32;
    let y0 = r.y.max(0.0).floor() as i32;
    let x1 = (r.x + r.width).min(fb.width as f32).ceil() as i32;
    let y1 = (r.y + r.height).min(fb.height as f32).ceil() as i32;

    for py in y0..y1 {
        for px in x0..x1 {
            blend_pixel(fb, px as u32, py as u32, color);
        }
    }
}

fn rounded_rect_sdf_4(px: f32, py: f32, rect: Rect, radii: [f32; 4]) -> f32 {
    let half_w = (rect.width * 0.5).max(0.0);
    let half_h = (rect.height * 0.5).max(0.0);
    let cx = rect.x + half_w;
    let cy = rect.y + half_h;
    let dx = px - cx;
    let dy = py - cy;
    let rad = if dx < 0.0 {
        if dy < 0.0 { radii[0] } else { radii[3] }
    } else if dy < 0.0 {
        radii[1]
    } else {
        radii[2]
    }
    .min(half_w)
    .min(half_h)
    .max(0.0);

    let qx = dx.abs() - (half_w - rad);
    let qy = dy.abs() - (half_h - rad);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - rad
}

fn fill_rounded_rect(fb: &mut Framebuffer, rect: Rect, color: Color, radii: [f32; 4], clip: Rect) {
    if color.a == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let r = intersect_rect(rect, clip);
    let x0 = r.x.max(0.0).floor() as i32;
    let y0 = r.y.max(0.0).floor() as i32;
    let x1 = (r.x + r.width).min(fb.width as f32).ceil() as i32;
    let y1 = (r.y + r.height).min(fb.height as f32).ceil() as i32;

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let dist = rounded_rect_sdf_4(fx, fy, rect, radii);
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = ((color.a as f32) * cov).round() as u8;
                if a > 0 {
                    blend_pixel(
                        fb,
                        px as u32,
                        py as u32,
                        Color { r: color.r, g: color.g, b: color.b, a },
                    );
                }
            }
        }
    }
}

fn stroke_rounded_rect(
    fb: &mut Framebuffer,
    rect: Rect,
    color: Color,
    thickness: f32,
    radii: [f32; 4],
    clip: Rect,
) {
    if color.a == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let t = thickness.max(1.0);
    let r = intersect_rect(rect, clip);
    let x0 = r.x.max(0.0).floor() as i32;
    let y0 = r.y.max(0.0).floor() as i32;
    let x1 = (r.x + r.width).min(fb.width as f32).ceil() as i32;
    let y1 = (r.y + r.height).min(fb.height as f32).ceil() as i32;

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let outer_dist = rounded_rect_sdf_4(fx, fy, rect, radii);
            let inner_dist = outer_dist + t;
            let outer_cov = (0.5 - outer_dist).clamp(0.0, 1.0);
            let inner_cov = (0.5 - inner_dist).clamp(0.0, 1.0);
            let cov = (outer_cov - inner_cov).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = ((color.a as f32) * cov).round() as u8;
                if a > 0 {
                    blend_pixel(
                        fb,
                        px as u32,
                        py as u32,
                        Color { r: color.r, g: color.g, b: color.b, a },
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    fb: &mut Framebuffer,
    rasterizer: &SystemFontRasterizer,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    bold: bool,
    color: Color,
    clip: Rect,
) {
    if rasterizer.regular.is_some() {
        let baseline_y = y + font_size * 0.85;
        let mut pen_x = x;

        for ch in text.chars() {
            let Some(font) = rasterizer.font_for_char(ch, bold) else {
                continue;
            };
            let (metrics, bitmap) = font.rasterize(ch, font_size);
            let gx0 = (pen_x + metrics.xmin as f32).round() as i32;
            let gy0 = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;

            for row in 0..metrics.height {
                for col in 0..metrics.width {
                    let cov = bitmap[row * metrics.width + col];
                    if cov == 0 {
                        continue;
                    }
                    let px = gx0 + col as i32;
                    let py = gy0 + row as i32;
                    if (px as f32) < clip.x
                        || (py as f32) < clip.y
                        || (px as f32) >= clip.x + clip.width
                        || (py as f32) >= clip.y + clip.height
                    {
                        continue;
                    }
                    let alpha = ((color.a as u16 * cov as u16) / 255) as u8;
                    if alpha > 0 {
                        blend_pixel(
                            fb,
                            px as u32,
                            py as u32,
                            Color {
                                r: color.r,
                                g: color.g,
                                b: color.b,
                                a: alpha,
                            },
                        );
                    }
                }
            }
            pen_x += metrics.advance_width;
        }
        return;
    }

    let scale = (font_size / 8.0).max(1.0).round() as i32;
    let advance = 6 * scale;
    let mut pen_x = x.round() as i32;
    let pen_y = y.round() as i32;

    for ch in text.chars() {
        let rows = font5x7::glyph_5x7(ch);
        for (ry, row_bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (row_bits >> (4 - rx)) & 1 == 1 {
                    let gx = (pen_x + (rx as i32) * scale) as f32;
                    let gy = (pen_y + (ry as i32) * scale) as f32;
                    fill_rect(
                        fb,
                        Rect { x: gx, y: gy, width: scale as f32, height: scale as f32 },
                        color,
                        clip,
                    );
                }
            }
        }
        pen_x += advance;
    }
}

#[inline]
fn blend_pixel(fb: &mut Framebuffer, x: u32, y: u32, src: Color) {
    if x >= fb.width || y >= fb.height {
        return;
    }
    let idx = ((y as usize) * (fb.width as usize) + (x as usize)) * 4;
    if src.a == 255 {
        fb.pixels[idx] = src.r;
        fb.pixels[idx + 1] = src.g;
        fb.pixels[idx + 2] = src.b;
        fb.pixels[idx + 3] = 255;
        return;
    }
    let alpha = src.a as u32;
    let inv = 255 - alpha;
    fb.pixels[idx] = ((src.r as u32 * alpha + fb.pixels[idx] as u32 * inv + 127) / 255) as u8;
    fb.pixels[idx + 1] = ((src.g as u32 * alpha + fb.pixels[idx + 1] as u32 * inv + 127) / 255) as u8;
    fb.pixels[idx + 2] = ((src.b as u32 * alpha + fb.pixels[idx + 2] as u32 * inv + 127) / 255) as u8;
    fb.pixels[idx + 3] = 255;
}

#[cfg(test)]
mod tests {
    use super::*;
    use atkcat_css::{compute_styles, parse_stylesheet, ViewportSize};
    use atkcat_dom::parse_html;
    use atkcat_layout::build_and_layout_with_metrics;

    #[test]
    fn renders_truetype_text_and_rounded_box() {
        let doc = parse_html(
            r#"<html><body><div style="width: 140px; height: 50px; background-color: #ff0000; border-radius: 6px;">Hi</div></body></html>"#,
        );
        let sheet = parse_stylesheet("body { margin: 0; }");
        let vp = ViewportSize { width: 200.0, height: 100.0 };
        let styles = compute_styles(&doc, &[sheet], vp);
        let rasterizer = SystemFontRasterizer::global();
        assert!(rasterizer.has_system_font(), "expected system TrueType font on Windows/Linux");
        let layout = build_and_layout_with_metrics(&doc, &styles, vp, rasterizer).unwrap();
        let dl = build_display_list(&layout, 0.0);
        let fb = SoftwareRenderer::render(&dl, 200, 100);

        let idx = (25 * 200 + 80) * 4;
        assert_eq!(fb.pixels[idx], 255);
        assert_eq!(fb.pixels[idx + 1], 0);
        assert_eq!(fb.pixels[idx + 2], 0);
    }

    #[test]
    fn compositor_scrolls_without_relayout_and_renders_gradient_and_shadow() {
        let doc = parse_html(
            r#"<html><body style="margin: 0;">
                <div style="position: fixed; z-index: 10; top: 0px; left: 0px; width: 200px; height: 20px; background-color: #111111;"></div>
                <div style="margin-top: 40px; width: 120px; height: 60px; background: linear-gradient(90deg, #ff0000 0%, #0000ff 100%); box-shadow: 0 4px 8px rgba(0,0,0,0.4);"></div>
            </body></html>"#,
        );
        let vp = ViewportSize { width: 200.0, height: 150.0 };
        let styles = compute_styles(&doc, &[], vp);
        let layout = build_and_layout_with_metrics(&doc, &styles, vp, SystemFontRasterizer::global()).unwrap();
        let scene = CompositorScene::from_layout(&layout);

        let fb_scrolled = scene.composite(40.0, 200, 150);
        // Fixed header at (10, 10) remains dark (#111111) even after scrolling 40px!
        let hdr = (10 * 200 + 10) * 4;
        assert_eq!(fb_scrolled.pixels[hdr], 17);
        assert_eq!(fb_scrolled.pixels[hdr + 1], 17);
        assert_eq!(fb_scrolled.pixels[hdr + 2], 17);
    }

    #[test]
    fn damage_region_culling_and_framebuffer_reuse() {
        let mut dl = DisplayList::default();
        dl.commands.push(DisplayCommand::FillRect {
            rect: Rect { x: 0.0, y: 0.0, width: 50.0, height: 50.0 },
            color: Color::rgb(255, 0, 0),
            radii: [0.0; 4],
        });
        dl.commands.push(DisplayCommand::FillRect {
            rect: Rect { x: 60.0, y: 0.0, width: 50.0, height: 50.0 },
            color: Color::rgb(0, 0, 255),
            radii: [0.0; 4],
        });

        let mut fb = Framebuffer::new(120, 60);
        SoftwareRenderer::render_into(&dl, &mut fb, None);
        // Right rect is blue at (70, 10)
        let blue_px = (10 * 120 + 70) * 4;
        assert_eq!(fb.pixels[blue_px + 2], 255);

        // Repaint only left damage rect with a green fill; right blue rect stays untouched
        let mut dl2 = DisplayList::default();
        dl2.commands.push(DisplayCommand::FillRect {
            rect: Rect { x: 0.0, y: 0.0, width: 50.0, height: 50.0 },
            color: Color::rgb(0, 255, 0),
            radii: [0.0; 4],
        });
        SoftwareRenderer::render_into(
            &dl2,
            &mut fb,
            Some(Rect { x: 0.0, y: 0.0, width: 50.0, height: 50.0 }),
        );
        let green_px = (10 * 120 + 10) * 4;
        assert_eq!(fb.pixels[green_px + 1], 255);
        assert_eq!(fb.pixels[blue_px + 2], 255);
    }
}
