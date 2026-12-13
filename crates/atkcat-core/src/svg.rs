//! Basic pure-Rust SVG rasterizer for `<svg>` icons and `data:image/svg+xml` resources.

use atkcat_css::cascade::parse_color;
use atkcat_dom::{parse_html, Document, NodeData, NodeId};
use atkcat_layout::DecodedImage;

/// Rasterizes an SVG document string into an RGBA8888 `DecodedImage`.
pub fn rasterize_svg_str(svg_src: &str, fallback_w: u32, fallback_h: u32) -> Option<DecodedImage> {
    let doc = parse_html(svg_src);
    let svg_id = doc.elements_by_tag("svg").into_iter().next()?;
    rasterize_svg_node(&doc, svg_id, fallback_w, fallback_h)
}

/// Rasterizes an `<svg>` DOM subtree into an RGBA8888 `DecodedImage`.
pub fn rasterize_svg_node(
    doc: &Document,
    svg_id: NodeId,
    fallback_w: u32,
    fallback_h: u32,
) -> Option<DecodedImage> {
    let NodeData::Element(el) = &doc.node(svg_id).data else {
        return None;
    };

    let (mut vb_x, mut vb_y, mut vb_w, mut vb_h) = (0.0f32, 0.0f32, 24.0f32, 24.0f32);
    let mut has_vb = false;
    if let Some(vb) = el.attr("viewbox") {
        let nums: Vec<f32> = vb
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if nums.len() == 4 {
            vb_x = nums[0];
            vb_y = nums[1];
            vb_w = nums[2].max(1.0);
            vb_h = nums[3].max(1.0);
            has_vb = true;
        }
    }

    let attr_w = el
        .attr("width")
        .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok());
    let attr_h = el
        .attr("height")
        .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok());

    let (raw_w, raw_h) = match (attr_w, attr_h) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) if has_vb => (w, w * (vb_h / vb_w)),
        (None, Some(h)) if has_vb => (h * (vb_w / vb_h), h),
        (Some(w), None) => (w, fallback_h as f32),
        (None, Some(h)) => (fallback_w as f32, h),
        (None, None) if has_vb => (vb_w, vb_h),
        (None, None) => (fallback_w as f32, fallback_h as f32),
    };

    let out_w = raw_w.round().clamp(1.0, 512.0) as u32;
    let out_h = raw_h.round().clamp(1.0, 512.0) as u32;

    let sx = out_w as f32 / vb_w;
    let sy = out_h as f32 / vb_h;
    let mut rgba = vec![0u8; (out_w * out_h * 4) as usize];

    let default_has_fill = el.attr("fill").map(|f| f.trim() != "none").unwrap_or(true);
    let default_fill = el
        .attr("fill")
        .and_then(parse_svg_color)
        .unwrap_or([31, 41, 55, 255]);
    let default_stroke = el.attr("stroke").and_then(parse_svg_color);

    render_children(
        doc,
        svg_id,
        vb_x,
        vb_y,
        sx,
        sy,
        default_fill,
        default_has_fill,
        default_stroke,
        out_w,
        out_h,
        &mut rgba,
    );

    Some(DecodedImage {
        width: out_w,
        height: out_h,
        rgba,
    })
}

#[allow(clippy::too_many_arguments)]
fn render_children(
    doc: &Document,
    parent: NodeId,
    vb_x: f32,
    vb_y: f32,
    sx: f32,
    sy: f32,
    inherited_fill: [u8; 4],
    inherited_has_fill: bool,
    inherited_stroke: Option<[u8; 4]>,
    w: u32,
    h: u32,
    rgba: &mut [u8],
) {
    for cid in doc.children(parent) {
        let NodeData::Element(el) = &doc.node(cid).data else {
            continue;
        };
        let mut fill = el
            .attr("fill")
            .and_then(parse_svg_color)
            .unwrap_or(inherited_fill);
        if let Some(fo) = el.attr("fill-opacity").and_then(|s| s.parse::<f32>().ok()) {
            fill[3] = ((fill[3] as f32) * fo.clamp(0.0, 1.0)).round() as u8;
        }
        let has_fill = match el.attr("fill") {
            Some(f) => f.trim() != "none",
            None => inherited_has_fill,
        };
        let stroke = match el.attr("stroke") {
            Some(s) => parse_svg_color(s),
            None => inherited_stroke,
        };
        let stroke_w = el
            .attr("stroke-width")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1.5)
            * sx.min(sy);

        match el.tag_name.as_str() {
            "g" => {
                render_children(doc, cid, vb_x, vb_y, sx, sy, fill, has_fill, stroke, w, h, rgba);
            }
            "rect" => {
                let rx = (attr_f32(el, "x", 0.0) - vb_x) * sx;
                let ry = (attr_f32(el, "y", 0.0) - vb_y) * sy;
                let rw = attr_f32(el, "width", 0.0) * sx;
                let rh = attr_f32(el, "height", 0.0) * sy;
                if has_fill {
                    fill_rect(rgba, w, h, rx, ry, rw, rh, fill);
                }
                if let Some(sc) = stroke {
                    draw_line(rgba, w, h, rx, ry, rx + rw, ry, stroke_w, sc);
                    draw_line(rgba, w, h, rx + rw, ry, rx + rw, ry + rh, stroke_w, sc);
                    draw_line(rgba, w, h, rx + rw, ry + rh, rx, ry + rh, stroke_w, sc);
                    draw_line(rgba, w, h, rx, ry + rh, rx, ry, stroke_w, sc);
                }
            }
            "circle" => {
                let cx = (attr_f32(el, "cx", 0.0) - vb_x) * sx;
                let cy = (attr_f32(el, "cy", 0.0) - vb_y) * sy;
                let r = attr_f32(el, "r", 0.0) * sx.min(sy);
                if has_fill {
                    fill_circle(rgba, w, h, cx, cy, r, fill);
                }
                if let Some(sc) = stroke {
                    stroke_circle(rgba, w, h, cx, cy, r, stroke_w, sc);
                }
            }
            "ellipse" => {
                let cx = (attr_f32(el, "cx", 0.0) - vb_x) * sx;
                let cy = (attr_f32(el, "cy", 0.0) - vb_y) * sy;
                let rx = attr_f32(el, "rx", 0.0) * sx;
                let ry = attr_f32(el, "ry", 0.0) * sy;
                if has_fill && rx > 0.0 && ry > 0.0 {
                    let x0 = (cx - rx - 1.0).floor() as i32;
                    let x1 = (cx + rx + 1.0).ceil() as i32;
                    let y0 = (cy - ry - 1.0).floor() as i32;
                    let y1 = (cy + ry + 1.0).ceil() as i32;
                    for py in y0..=y1 {
                        for px in x0..=x1 {
                            let dx = (px as f32 + 0.5 - cx) / rx;
                            let dy = (py as f32 + 0.5 - cy) / ry;
                            if dx * dx + dy * dy <= 1.0 {
                                put_pixel(rgba, w, h, px, py, fill, 1.0);
                            }
                        }
                    }
                }
            }
            "line" => {
                let x1 = (attr_f32(el, "x1", 0.0) - vb_x) * sx;
                let y1 = (attr_f32(el, "y1", 0.0) - vb_y) * sy;
                let x2 = (attr_f32(el, "x2", 0.0) - vb_x) * sx;
                let y2 = (attr_f32(el, "y2", 0.0) - vb_y) * sy;
                let sc = stroke.unwrap_or(fill);
                draw_line(rgba, w, h, x1, y1, x2, y2, stroke_w, sc);
            }
            "polygon" | "polyline" => {
                if let Some(pts) = el.attr("points") {
                    let coords: Vec<f32> = pts
                        .split(|c: char| c.is_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f32>().ok())
                        .collect();
                    let poly: Vec<(f32, f32)> = coords
                        .chunks_exact(2)
                        .map(|p| ((p[0] - vb_x) * sx, (p[1] - vb_y) * sy))
                        .collect();
                    if poly.len() >= 2 {
                        if el.tag_name == "polygon" && has_fill {
                            fill_polygon(rgba, w, h, &poly, fill);
                        }
                        if let Some(sc) = stroke {
                            for pair in poly.windows(2) {
                                draw_line(rgba, w, h, pair[0].0, pair[0].1, pair[1].0, pair[1].1, stroke_w, sc);
                            }
                            if el.tag_name == "polygon" {
                                let last = poly[poly.len() - 1];
                                draw_line(rgba, w, h, last.0, last.1, poly[0].0, poly[0].1, stroke_w, sc);
                            }
                        }
                    }
                }
            }
            "path" => {
                if let Some(d) = el.attr("d") {
                    let subpaths = parse_svg_path(d, vb_x, vb_y, sx, sy);
                    for poly in subpaths {
                        if poly.len() >= 3 && has_fill {
                            fill_polygon(rgba, w, h, &poly, fill);
                        }
                        if let Some(sc) = stroke {
                            for pair in poly.windows(2) {
                                draw_line(rgba, w, h, pair[0].0, pair[0].1, pair[1].0, pair[1].1, stroke_w, sc);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn attr_f32(el: &atkcat_dom::ElementData, name: &str, default: f32) -> f32 {
    el.attr(name)
        .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
        .unwrap_or(default)
}

fn parse_svg_color(s: &str) -> Option<[u8; 4]> {
    if s.trim().eq_ignore_ascii_case("none") {
        return None;
    }
    if s.trim().eq_ignore_ascii_case("currentcolor") {
        return Some([31, 41, 55, 255]);
    }
    parse_color(s).map(|c| [c.r, c.g, c.b, c.a])
}

fn parse_svg_path(d: &str, vb_x: f32, vb_y: f32, sx: f32, sy: f32) -> Vec<Vec<(f32, f32)>> {
    let mut tokens = Vec::new();
    let mut num = String::new();
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() {
            if !num.is_empty() {
                tokens.push(std::mem::take(&mut num));
            }
            tokens.push(ch.to_string());
        } else if ch.is_ascii_digit() || ch == '.' || (ch == '-' && num.is_empty()) {
            num.push(ch);
        } else if ch == '-' {
            tokens.push(std::mem::take(&mut num));
            num.push('-');
        } else if !num.is_empty() {
            tokens.push(std::mem::take(&mut num));
        }
    }
    if !num.is_empty() {
        tokens.push(num);
    }

    let mut subpaths = Vec::new();
    let mut current: Vec<(f32, f32)> = Vec::new();
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let mut i = 0usize;
    let mut cmd = 'M';

    while i < tokens.len() {
        if tokens[i].len() == 1 && tokens[i].chars().next().unwrap().is_ascii_alphabetic() {
            cmd = tokens[i].chars().next().unwrap();
            i += 1;
            if cmd == 'Z' || cmd == 'z' {
                if !current.is_empty() {
                    current.push(current[0]);
                    subpaths.push(std::mem::take(&mut current));
                }
                continue;
            }
        }
        let next_f32 = |idx: &mut usize| -> Option<f32> {
            let v = tokens.get(*idx)?.parse::<f32>().ok()?;
            *idx += 1;
            Some(v)
        };
        match cmd {
            'M' => {
                if let (Some(x), Some(y)) = (next_f32(&mut i), next_f32(&mut i)) {
                    if !current.is_empty() {
                        subpaths.push(std::mem::take(&mut current));
                    }
                    cx = x;
                    cy = y;
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                    cmd = 'L';
                } else {
                    break;
                }
            }
            'm' => {
                if let (Some(dx), Some(dy)) = (next_f32(&mut i), next_f32(&mut i)) {
                    if !current.is_empty() {
                        subpaths.push(std::mem::take(&mut current));
                    }
                    cx += dx;
                    cy += dy;
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                    cmd = 'l';
                } else {
                    break;
                }
            }
            'L' => {
                if let (Some(x), Some(y)) = (next_f32(&mut i), next_f32(&mut i)) {
                    cx = x;
                    cy = y;
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                } else {
                    break;
                }
            }
            'l' => {
                if let (Some(dx), Some(dy)) = (next_f32(&mut i), next_f32(&mut i)) {
                    cx += dx;
                    cy += dy;
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                } else {
                    break;
                }
            }
            'H' => {
                if let Some(x) = next_f32(&mut i) {
                    cx = x;
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                } else {
                    break;
                }
            }
            'h' => {
                if let Some(dx) = next_f32(&mut i) {
                    cx += dx;
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                } else {
                    break;
                }
            }
            'V' => {
                if let Some(y) = next_f32(&mut i) {
                    cy = y;
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                } else {
                    break;
                }
            }
            'v' => {
                if let Some(dy) = next_f32(&mut i) {
                    cy += dy;
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                } else {
                    break;
                }
            }
            'C' | 'c' => {
                let rel = cmd == 'c';
                if let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                ) {
                    let (ax1, ay1, ax2, ay2, ax, ay) = if rel {
                        (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                    } else {
                        (x1, y1, x2, y2, x, y)
                    };
                    for step in 1..=8 {
                        let t = step as f32 / 8.0;
                        let u = 1.0 - t;
                        let px = u * u * u * cx + 3.0 * u * u * t * ax1 + 3.0 * u * t * t * ax2 + t * t * t * ax;
                        let py = u * u * u * cy + 3.0 * u * u * t * ay1 + 3.0 * u * t * t * ay2 + t * t * t * ay;
                        current.push(((px - vb_x) * sx, (py - vb_y) * sy));
                    }
                    cx = ax;
                    cy = ay;
                } else {
                    break;
                }
            }
            'S' | 's' | 'Q' | 'q' => {
                let rel = cmd == 's' || cmd == 'q';
                if let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                ) {
                    let (ax1, ay1, ax, ay) = if rel {
                        (cx + x1, cy + y1, cx + x, cy + y)
                    } else {
                        (x1, y1, x, y)
                    };
                    for step in 1..=6 {
                        let t = step as f32 / 6.0;
                        let u = 1.0 - t;
                        let px = u * u * cx + 2.0 * u * t * ax1 + t * t * ax;
                        let py = u * u * cy + 2.0 * u * t * ay1 + t * t * ay;
                        current.push(((px - vb_x) * sx, (py - vb_y) * sy));
                    }
                    cx = ax;
                    cy = ay;
                } else {
                    break;
                }
            }
            'T' | 't' => {
                let rel = cmd == 't';
                if let (Some(x), Some(y)) = (next_f32(&mut i), next_f32(&mut i)) {
                    if rel {
                        cx += x;
                        cy += y;
                    } else {
                        cx = x;
                        cy = y;
                    }
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                } else {
                    break;
                }
            }
            'A' | 'a' => {
                let rel = cmd == 'a';
                if let (Some(_rx), Some(_ry), Some(_rot), Some(_la), Some(_sw), Some(x), Some(y)) = (
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                    next_f32(&mut i),
                ) {
                    if rel {
                        cx += x;
                        cy += y;
                    } else {
                        cx = x;
                        cy = y;
                    }
                    current.push(((cx - vb_x) * sx, (cy - vb_y) * sy));
                } else {
                    break;
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    if !current.is_empty() {
        subpaths.push(current);
    }
    subpaths
}

fn put_pixel(rgba: &mut [u8], w: u32, h: u32, x: i32, y: i32, c: [u8; 4], cov: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let a = ((c[3] as f32) * cov.clamp(0.0, 1.0)).round() as u32;
    if a == 0 {
        return;
    }
    let idx = ((y as u32 * w + x as u32) as usize) * 4;
    let inv = 255 - a;
    rgba[idx] = ((c[0] as u32 * a + rgba[idx] as u32 * inv + 127) / 255) as u8;
    rgba[idx + 1] = ((c[1] as u32 * a + rgba[idx + 1] as u32 * inv + 127) / 255) as u8;
    rgba[idx + 2] = ((c[2] as u32 * a + rgba[idx + 2] as u32 * inv + 127) / 255) as u8;
    rgba[idx + 3] = rgba[idx + 3].max(a as u8);
}

fn fill_rect(rgba: &mut [u8], w: u32, h: u32, x: f32, y: f32, rw: f32, rh: f32, c: [u8; 4]) {
    for py in (y.floor() as i32)..=((y + rh).ceil() as i32) {
        for px in (x.floor() as i32)..=((x + rw).ceil() as i32) {
            if px as f32 + 0.5 >= x
                && (px as f32 + 0.5) <= x + rw
                && py as f32 + 0.5 >= y
                && (py as f32 + 0.5) <= y + rh
            {
                put_pixel(rgba, w, h, px, py, c, 1.0);
            }
        }
    }
}

fn fill_circle(rgba: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, r: f32, c: [u8; 4]) {
    let x0 = (cx - r - 1.0).floor() as i32;
    let y0 = (cy - r - 1.0).floor() as i32;
    let x1 = (cx + r + 1.0).ceil() as i32;
    let y1 = (cy + r + 1.0).ceil() as i32;
    for py in y0..=y1 {
        for px in x0..=x1 {
            let d = ((px as f32 + 0.5 - cx).powi(2) + (py as f32 + 0.5 - cy).powi(2)).sqrt() - r;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                put_pixel(rgba, w, h, px, py, c, cov);
            }
        }
    }
}

fn stroke_circle(rgba: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, r: f32, sw: f32, c: [u8; 4]) {
    let half = sw * 0.5;
    let x0 = (cx - r - half - 1.0).floor() as i32;
    let y0 = (cy - r - half - 1.0).floor() as i32;
    let x1 = (cx + r + half + 1.0).ceil() as i32;
    let y1 = (cy + r + half + 1.0).ceil() as i32;
    for py in y0..=y1 {
        for px in x0..=x1 {
            let d = (((px as f32 + 0.5 - cx).powi(2) + (py as f32 + 0.5 - cy).powi(2)).sqrt() - r).abs() - half;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                put_pixel(rgba, w, h, px, py, c, cov);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    sw: f32,
    c: [u8; 4],
) {
    let half = (sw * 0.5).max(0.5);
    let x0 = x1.min(x2) - half - 1.0;
    let y0 = y1.min(y2) - half - 1.0;
    let x_max = x1.max(x2) + half + 1.0;
    let y_max = y1.max(y2) + half + 1.0;
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len_sq = dx * dx + dy * dy;

    for py in (y0.floor() as i32)..=(y_max.ceil() as i32) {
        for px in (x0.floor() as i32)..=(x_max.ceil() as i32) {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let t = if len_sq > 0.0 {
                (((fx - x1) * dx + (fy - y1) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let proj_x = x1 + t * dx;
            let proj_y = y1 + t * dy;
            let dist = ((fx - proj_x).powi(2) + (fy - proj_y).powi(2)).sqrt() - half;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                put_pixel(rgba, w, h, px, py, c, cov);
            }
        }
    }
}

fn fill_polygon(rgba: &mut [u8], w: u32, h: u32, poly: &[(f32, f32)], c: [u8; 4]) {
    if poly.len() < 3 || w == 0 || h == 0 {
        return;
    }
    let mut xs = Vec::with_capacity(16);
    let mut cov_row = vec![0u8; w as usize];
    for py in 0..h as i32 {
        cov_row.fill(0);
        for sy in [0.25f32, 0.75f32] {
            let fy = py as f32 + sy;
            xs.clear();
            for i in 0..poly.len() {
                let (x1, y1) = poly[i];
                let (x2, y2) = poly[(i + 1) % poly.len()];
                if (y1 <= fy && y2 > fy) || (y2 <= fy && y1 > fy) {
                    xs.push(x1 + (fy - y1) * (x2 - x1) / (y2 - y1));
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for pair in xs.chunks_exact(2) {
                let x_start = (pair[0].floor() as i32).max(0);
                let x_end = (pair[1].ceil() as i32).min(w as i32 - 1);
                for px in x_start..=x_end {
                    let fx = px as f32;
                    if fx + 0.25 >= pair[0] && fx + 0.25 <= pair[1] {
                        cov_row[px as usize] += 1;
                    }
                    if fx + 0.75 >= pair[0] && fx + 0.75 <= pair[1] {
                        cov_row[px as usize] += 1;
                    }
                }
            }
        }
        for (px, &hits) in cov_row.iter().enumerate() {
            if hits > 0 {
                put_pixel(rgba, w, h, px as i32, py, c, hits as f32 * 0.25);
            }
        }
    }
}
