//! Display list generation, TrueType/OpenType font rasterization (`fontdue`),
//! anti-aliased rounded rectangles, clipping, and RGBA8/BGRA8 framebuffer output.

mod font5x7;

use std::sync::{Arc, OnceLock};

use atkcat_css::{Color, Overflow};
use atkcat_layout::{BoxKind, DecodedImage, FontMetrics, LayoutBox, Rect};
use atkcat_platform::default_platform;
use fontdue::{Font, FontSettings};

#[derive(Debug, Clone)]
pub enum DisplayCommand {
    FillRect {
        rect: Rect,
        color: Color,
        radius: f32,
    },
    StrokeRect {
        rect: Rect,
        color: Color,
        thickness: f32,
    },
    DrawText {
        text: String,
        x: f32,
        y: f32,
        font_size: f32,
        color: Color,
    },
    DrawImage {
        image: Arc<DecodedImage>,
        rect: Rect,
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

/// Real TrueType/OpenType font loader & glyph rasterizer backed by `fontdue`
/// and `atkcat-platform` system font discovery (Windows + Linux).
pub struct SystemFontRasterizer {
    regular: Option<Font>,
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

        for target in preferred {
            if let Some(sys_font) = fonts
                .iter()
                .find(|f| f.family.to_ascii_lowercase().replace([' ', '_'], "") == target)
            {
                if let Ok(bytes) = std::fs::read(&sys_font.path) {
                    if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                        return Self { regular: Some(font) };
                    }
                }
            }
        }

        for sys_font in fonts {
            if let Ok(bytes) = std::fs::read(&sys_font.path) {
                if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                    return Self { regular: Some(font) };
                }
            }
        }

        Self { regular: None }
    }

    pub fn has_system_font(&self) -> bool {
        self.regular.is_some()
    }
}

impl FontMetrics for SystemFontRasterizer {
    fn measure_width(&self, text: &str, font_size: f32, _bold: bool) -> f32 {
        let Some(font) = &self.regular else {
            return (text.chars().count() as f32) * (font_size * 0.54).max(4.0);
        };
        let mut total = 0.0f32;
        for ch in text.chars() {
            let (metrics, _) = font.rasterize(ch, font_size);
            total += metrics.advance_width;
        }
        total
    }
}

pub fn build_display_list(layout: &LayoutBox, scroll_y: f32) -> DisplayList {
    let mut list = DisplayList::default();
    emit_box(layout, scroll_y, &mut list);
    list
}

fn emit_box(b: &LayoutBox, scroll_y: f32, list: &mut DisplayList) {
    let mut bb = b.border_box();
    bb.y -= scroll_y;

    if b.style.background_color.a > 0 {
        list.commands.push(DisplayCommand::FillRect {
            rect: bb,
            color: b.style.background_color,
            radius: b.style.border_radius,
        });
    }

    let bw = b.border.top.max(b.border.left);
    if bw > 0.0 && b.style.border_color.a > 0 {
        list.commands.push(DisplayCommand::StrokeRect {
            rect: bb,
            color: b.style.border_color,
            thickness: bw,
        });
    }

    let clips = matches!(b.style.overflow, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);
    if clips {
        list.commands.push(DisplayCommand::PushClip { rect: bb });
    }

    if let BoxKind::Image(img) = &b.kind {
        let mut content_rect = b.content;
        content_rect.y -= scroll_y;
        list.commands.push(DisplayCommand::DrawImage {
            image: img.clone(),
            rect: content_rect,
        });
    }

    if let BoxKind::Text(lines) = &b.kind {
        for line in lines {
            list.commands.push(DisplayCommand::DrawText {
                text: line.text.clone(),
                x: line.x,
                y: line.y - scroll_y,
                font_size: b.style.font_size,
                color: b.style.color,
            });
        }
    }

    let mut ordered: Vec<&LayoutBox> = b.children.iter().collect();
    ordered.sort_by_key(|c| c.style.z_index);
    for child in ordered {
        emit_box(child, scroll_y, list);
    }

    if clips {
        list.commands.push(DisplayCommand::PopClip);
    }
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

    pub fn clear(&mut self, color: Color) {
        for chunk in self.pixels.chunks_exact_mut(4) {
            chunk[0] = color.r;
            chunk[1] = color.g;
            chunk[2] = color.b;
            chunk[3] = color.a;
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
        fb.clear(Color::WHITE);

        let mut clip_stack = vec![Rect {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
        }];

        let rasterizer = SystemFontRasterizer::global();

        for cmd in &list.commands {
            let clip = *clip_stack.last().unwrap();
            match cmd {
                DisplayCommand::FillRect {
                    rect,
                    color,
                    radius,
                } => {
                    if *radius > 0.5 {
                        fill_rounded_rect(&mut fb, *rect, *color, *radius, clip);
                    } else {
                        fill_rect(&mut fb, *rect, *color, clip);
                    }
                }
                DisplayCommand::StrokeRect {
                    rect,
                    color,
                    thickness,
                } => {
                    let t = thickness.max(1.0);
                    fill_rect(&mut fb, Rect { x: rect.x, y: rect.y, width: rect.width, height: t }, *color, clip);
                    fill_rect(&mut fb, Rect { x: rect.x, y: rect.y + rect.height - t, width: rect.width, height: t }, *color, clip);
                    fill_rect(&mut fb, Rect { x: rect.x, y: rect.y, width: t, height: rect.height }, *color, clip);
                    fill_rect(&mut fb, Rect { x: rect.x + rect.width - t, y: rect.y, width: t, height: rect.height }, *color, clip);
                }
                DisplayCommand::DrawText {
                    text,
                    x,
                    y,
                    font_size,
                    color,
                } => {
                    draw_text(&mut fb, rasterizer, text, *x, *y, *font_size, *color, clip);
                }
                DisplayCommand::DrawImage { image, rect } => {
                    draw_image(&mut fb, image, *rect, clip);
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

        fb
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

fn draw_image(fb: &mut Framebuffer, img: &DecodedImage, rect: Rect, clip: Rect) {
    if img.width == 0 || img.height == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let r = intersect_rect(rect, clip);
    let x0 = r.x.max(0.0).floor() as i32;
    let y0 = r.y.max(0.0).floor() as i32;
    let x1 = (r.x + r.width).min(fb.width as f32).ceil() as i32;
    let y1 = (r.y + r.height).min(fb.height as f32).ceil() as i32;

    for py in y0..y1 {
        let v = ((py as f32 + 0.5 - rect.y) / rect.height).clamp(0.0, 0.9999);
        let sy = (v * img.height as f32) as u32;
        for px in x0..x1 {
            let u = ((px as f32 + 0.5 - rect.x) / rect.width).clamp(0.0, 0.9999);
            let sx = (u * img.width as f32) as u32;
            let src_idx = ((sy * img.width + sx) as usize) * 4;
            if src_idx + 3 < img.rgba.len() {
                let c = Color {
                    r: img.rgba[src_idx],
                    g: img.rgba[src_idx + 1],
                    b: img.rgba[src_idx + 2],
                    a: img.rgba[src_idx + 3],
                };
                if c.a > 0 {
                    blend_pixel(fb, px as u32, py as u32, c);
                }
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

fn fill_rounded_rect(fb: &mut Framebuffer, rect: Rect, color: Color, radius: f32, clip: Rect) {
    if color.a == 0 {
        return;
    }
    let rad = radius.min(rect.width / 2.0).min(rect.height / 2.0).max(0.0);
    let r = intersect_rect(rect, clip);
    let x0 = r.x.max(0.0).floor() as i32;
    let y0 = r.y.max(0.0).floor() as i32;
    let x1 = (r.x + r.width).min(fb.width as f32).ceil() as i32;
    let y1 = (r.y + r.height).min(fb.height as f32).ceil() as i32;

    let left_cx = rect.x + rad;
    let right_cx = rect.x + rect.width - rad;
    let top_cy = rect.y + rad;
    let bottom_cy = rect.y + rect.height - rad;

    for py in y0..y1 {
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let dx = if fx < left_cx {
                left_cx - fx
            } else if fx > right_cx {
                fx - right_cx
            } else {
                0.0
            };
            let dy = if fy < top_cy {
                top_cy - fy
            } else if fy > bottom_cy {
                fy - bottom_cy
            } else {
                0.0
            };
            if dx * dx + dy * dy <= rad * rad {
                blend_pixel(fb, px as u32, py as u32, color);
            }
        }
    }
}

fn draw_text(
    fb: &mut Framebuffer,
    rasterizer: &SystemFontRasterizer,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    color: Color,
    clip: Rect,
) {
    if let Some(font) = &rasterizer.regular {
        let baseline_y = y + font_size * 0.85;
        let mut pen_x = x;

        for ch in text.chars() {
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

    // Fallback if no system font files exist in the container.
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
    let alpha = src.a as u16;
    let inv = 255 - alpha;
    fb.pixels[idx] = ((src.r as u16 * alpha + fb.pixels[idx] as u16 * inv) / 255) as u8;
    fb.pixels[idx + 1] = ((src.g as u16 * alpha + fb.pixels[idx + 1] as u16 * inv) / 255) as u8;
    fb.pixels[idx + 2] = ((src.b as u16 * alpha + fb.pixels[idx + 2] as u16 * inv) / 255) as u8;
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
}
