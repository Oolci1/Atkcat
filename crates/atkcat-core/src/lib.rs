//! Embeddable cross-platform browser engine core (`atkcat-core`).
//!
//! Coordinates networking, HTML5/DOM parsing, CSS3 cascade, JS execution,
//! layout, display-list generation, input dispatch, and framebuffer output.

mod svg;

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use atkcat_css::{compute_styles, parse_stylesheet, ColorScheme, StyleTree, Stylesheet, ViewportSize};
use atkcat_dom::{parse_html, Document, NodeData, NodeId};
use atkcat_gfx::{CompositorScene, Framebuffer, SystemFontRasterizer};
use atkcat_js::JsRuntime;
use atkcat_layout::{update_layout_incremental, DecodedImage, LayoutBox};
use atkcat_net::{
    AsyncResourceLoader, HttpClient, NetError, ResourceKind, ResourceRequest, Url,
};
use atkcat_platform::{default_platform, NativeWindowHandle, PlatformBackend, PlatformInfo};

pub type ViewId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEventKind {
    Move,
    Down,
    Up,
}

#[derive(Debug, Clone, Copy)]
pub struct MouseEvent {
    pub kind: MouseEventKind,
    pub button: MouseButton,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct WheelEvent {
    pub delta_x: f32,
    pub delta_y: f32,
}

#[derive(Debug, Clone)]
pub struct KeyEvent {
    pub key_code: u32,
    pub text: Option<String>,
    pub pressed: bool,
}

#[derive(Debug)]
pub enum EngineError {
    ViewNotFound(ViewId),
    Network(NetError),
    InvalidDimensions,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::ViewNotFound(id) => write!(f, "view {id} not found"),
            EngineError::Network(e) => write!(f, "network error: {e}"),
            EngineError::InvalidDimensions => write!(f, "view dimensions must be non-zero"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<NetError> for EngineError {
    fn from(value: NetError) -> Self {
        EngineError::Network(value)
    }
}

pub struct EngineConfig {
    pub user_agent: Option<String>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self { user_agent: None }
    }
}

pub struct WebView {
    pub id: ViewId,
    pub width: u32,
    pub height: u32,
    pub window: NativeWindowHandle,
    pub current_url: Option<Url>,
    pub title: String,
    pub focused: bool,
    pub focused_node: Option<NodeId>,
    pub scroll_y: f32,
    pub last_hit_node: Option<NodeId>,
    pub document: Document,
    pub stylesheets: Vec<Stylesheet>,
    pub images: HashMap<NodeId, Arc<DecodedImage>>,
    pub style_tree: Option<StyleTree>,
    pub last_viewport: ViewportSize,
    pub layout_tree: Option<LayoutBox>,
    pub compositor_scene: CompositorScene,
    pub framebuffer: Framebuffer,
    pub js: JsRuntime,
    pub net: HttpClient,
    pub loading: bool,
    pub needs_repaint: bool,
}

impl WebView {
    fn new(id: ViewId, width: u32, height: u32, window: NativeWindowHandle, user_agent: &str) -> Self {
        Self {
            id,
            width,
            height,
            window,
            current_url: None,
            title: String::new(),
            focused: false,
            focused_node: None,
            scroll_y: 0.0,
            last_hit_node: None,
            document: Document::new(),
            stylesheets: Vec::new(),
            images: HashMap::new(),
            style_tree: None,
            last_viewport: ViewportSize {
                width: width as f32,
                height: height as f32,
            },
            layout_tree: None,
            compositor_scene: CompositorScene::default(),
            framebuffer: Framebuffer::new(width, height),
            js: JsRuntime::new(),
            net: HttpClient::new(user_agent),
            loading: false,
            needs_repaint: true,
        }
    }

    fn relayout_and_paint(&mut self) {
        let vp = ViewportSize {
            width: self.width as f32,
            height: self.height as f32,
        };
        if let Some(st) = &mut self.style_tree {
            st.update_incremental(&self.document, &self.stylesheets, vp, ColorScheme::Light);
        } else {
            self.style_tree = Some(compute_styles(&self.document, &self.stylesheets, vp));
        }
        let style_tree = self.style_tree.as_ref().unwrap();

        let layout_changed = update_layout_incremental(
            &mut self.layout_tree,
            &mut self.last_viewport,
            &self.document,
            style_tree,
            vp,
            SystemFontRasterizer::global(),
            &self.images,
            self.focused_node,
        );
        if layout_changed || self.compositor_scene.root.is_none() || self.needs_repaint {
            if let Some(layout) = &self.layout_tree {
                self.compositor_scene = CompositorScene::from_layout(layout);
                self.compositor_scene.composite_into(
                    self.scroll_y,
                    self.width,
                    self.height,
                    &mut self.framebuffer,
                    None,
                );
            } else {
                self.compositor_scene = CompositorScene::default();
                self.framebuffer.resize(self.width, self.height);
                self.framebuffer.clear(atkcat_css::Color::WHITE);
            }
        }
        self.document.clear_all_dirty();
        self.needs_repaint = false;
    }

    fn repaint_only(&mut self) {
        if self.compositor_scene.root.is_some() {
            self.compositor_scene.composite_into(
                self.scroll_y,
                self.width,
                self.height,
                &mut self.framebuffer,
                None,
            );
            self.needs_repaint = false;
        } else {
            self.relayout_and_paint();
        }
    }
}

pub struct Engine {
    platform: Arc<dyn PlatformBackend>,
    user_agent: String,
    next_view_id: ViewId,
    views: HashMap<ViewId, WebView>,
    loader: AsyncResourceLoader,
}

impl Engine {
    pub fn init(config: EngineConfig) -> Self {
        let platform = default_platform();
        let info = platform.info();
        let user_agent = config.user_agent.unwrap_or_else(|| {
            format!(
                "Mozilla/5.0 ({}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Atkcat/0.2.0",
                info.user_agent_platform
            )
        });
        let loader = AsyncResourceLoader::new(&user_agent, 4);
        Self {
            platform,
            user_agent,
            next_view_id: 1,
            views: HashMap::new(),
            loader,
        }
    }

    pub fn platform_info(&self) -> PlatformInfo {
        self.platform.info()
    }

    pub fn create_view(
        &mut self,
        width: u32,
        height: u32,
        window: NativeWindowHandle,
    ) -> Result<ViewId, EngineError> {
        if width == 0 || height == 0 {
            return Err(EngineError::InvalidDimensions);
        }
        let id = self.next_view_id;
        self.next_view_id += 1;
        let view = WebView::new(id, width, height, window, &self.user_agent);
        self.views.insert(id, view);
        Ok(id)
    }

    pub fn destroy_view(&mut self, view_id: ViewId) -> Result<(), EngineError> {
        self.views
            .remove(&view_id)
            .map(|_| ())
            .ok_or(EngineError::ViewNotFound(view_id))
    }

    pub fn resize(&mut self, view_id: ViewId, width: u32, height: u32) -> Result<(), EngineError> {
        if width == 0 || height == 0 {
            return Err(EngineError::InvalidDimensions);
        }
        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;
        view.width = width;
        view.height = height;
        view.relayout_and_paint();
        Ok(())
    }

    pub fn navigate(&mut self, view_id: ViewId, raw_url: &str) -> Result<(), EngineError> {
        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;

        view.loading = true;
        let resp = view.net.fetch_url(raw_url)?;
        let base_url = resp.final_url.clone();
        let html = resp.body_text();

        let mut doc = parse_html(&html);
        let mut sheets = Vec::new();

        // Extract inline <style> blocks
        for style_id in doc.elements_by_tag("style") {
            let css_text = doc.text_content(style_id);
            if !css_text.trim().is_empty() {
                sheets.push(parse_stylesheet(&css_text));
            }
        }

        // Batch-fetch external CSS, scripts, and images concurrently via AsyncResourceLoader
        let mut batch = Vec::new();
        let mut next_req_id = 1u64;
        let mut img_req_map: HashMap<u64, (NodeId, String)> = HashMap::new();
        let mut script_req_map: HashMap<u64, usize> = HashMap::new();

        for lid in doc.elements_by_tag("link") {
            let NodeData::Element(el) = &doc.node(lid).data else {
                continue;
            };
            let Some(rel) = el.attr("rel").map(|s| s.to_ascii_lowercase()) else {
                continue;
            };
            if rel.split_whitespace().any(|r| r == "stylesheet") {
                if let Some(href) = el.attr("href") {
                    if let Ok(css_url) = base_url.resolve(href) {
                        batch.push(ResourceRequest {
                            id: next_req_id,
                            kind: ResourceKind::Stylesheet,
                            url: css_url.to_string(),
                        });
                        next_req_id += 1;
                    }
                }
            }
        }

        let mut script_slots: Vec<Option<String>> = Vec::new();
        for sid in doc.elements_by_tag("script") {
            let NodeData::Element(el) = &doc.node(sid).data else {
                continue;
            };
            let slot_idx = script_slots.len();
            if let Some(src) = el.attr("src") {
                script_slots.push(None);
                if let Ok(js_url) = base_url.resolve(src) {
                    script_req_map.insert(next_req_id, slot_idx);
                    batch.push(ResourceRequest {
                        id: next_req_id,
                        kind: ResourceKind::Script,
                        url: js_url.to_string(),
                    });
                    next_req_id += 1;
                }
            } else {
                script_slots.push(Some(doc.text_content(sid)));
            }
        }

        for iid in doc.elements_by_tag("img") {
            let NodeData::Element(el) = &doc.node(iid).data else {
                continue;
            };
            if let Some(src) = el.attr("src") {
                if let Ok(img_url) = base_url.resolve(src) {
                    img_req_map.insert(next_req_id, (iid, src.to_string()));
                    batch.push(ResourceRequest {
                        id: next_req_id,
                        kind: ResourceKind::Image,
                        url: img_url.to_string(),
                    });
                    next_req_id += 1;
                }
            }
        }

        let results = self.loader.fetch_batch(batch);
        let mut images = HashMap::new();

        for res in results {
            let Ok(ok_resp) = res.response else {
                continue;
            };
            match res.kind {
                ResourceKind::Stylesheet => {
                    sheets.push(parse_stylesheet(&ok_resp.body_text()));
                }
                ResourceKind::Script => {
                    if let Some(&slot) = script_req_map.get(&res.id) {
                        script_slots[slot] = Some(ok_resp.body_text());
                    }
                }
                ResourceKind::Image => {
                    if let Some((iid, src)) = img_req_map.remove(&res.id) {
                        let ct = ok_resp.content_type().to_ascii_lowercase();
                        let is_svg = ct.contains("svg")
                            || src.to_ascii_lowercase().ends_with(".svg")
                            || ok_resp.body_text().trim_start().starts_with("<svg");
                        if is_svg {
                            if let Some(decoded) = svg::rasterize_svg_str(&ok_resp.body_text(), 24, 24) {
                                images.insert(iid, Arc::new(decoded));
                            }
                        } else if let Ok(dyn_img) = image::load_from_memory(&ok_resp.body) {
                            let rgba = dyn_img.to_rgba8();
                            images.insert(
                                iid,
                                Arc::new(DecodedImage {
                                    width: rgba.width(),
                                    height: rgba.height(),
                                    rgba: rgba.into_raw(),
                                }),
                            );
                        }
                    }
                }
                ResourceKind::Font => {
                    let _ = SystemFontRasterizer::global().register_web_font(&ok_resp.body);
                }
                _ => {}
            }
        }

        let mut js = JsRuntime::new();
        js.viewport = (view.width as f32, view.height as f32);
        js.current_url = base_url.to_string();
        let fetch_base = base_url.clone();
        let fetch_ua = self.user_agent.clone();
        js.fetch_handler = Some(Box::new(move |raw_target: &str| {
            let resolved = fetch_base
                .resolve(raw_target)
                .map(|u| u.to_string())
                .unwrap_or_else(|_| raw_target.to_string());
            let mut client = HttpClient::new(&fetch_ua);
            client
                .fetch_url(&resolved)
                .map(|r| r.body_text())
                .map_err(|e| e.to_string())
        }));
        for src in script_slots.into_iter().flatten() {
            if !src.trim().is_empty() {
                let _ = js.eval(&src, &mut doc);
            }
        }

        for svg_id in doc.elements_by_tag("svg") {
            if let Some(decoded) = svg::rasterize_svg_node(&doc, svg_id, 24, 24) {
                images.insert(svg_id, Arc::new(decoded));
            }
        }

        view.current_url = Some(base_url);
        view.title = doc.title();
        view.document = doc;
        view.stylesheets = sheets;
        view.images = images;
        view.style_tree = None;
        view.layout_tree = None;
        view.js = js;
        view.focused_node = None;
        view.scroll_y = 0.0;
        view.loading = false;
        view.relayout_and_paint();
        Ok(())
    }

    /// Advances JS timers, `requestAnimationFrame` callbacks, and microtasks,
    /// incrementally re-laying out and repainting if the DOM mutated.
    pub fn tick(&mut self, view_id: ViewId) -> Result<bool, EngineError> {
        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;
        let gen_before = view.document.mutation_generation;
        view.js.tick_frames(&mut view.document);
        let dirty = view.document.mutation_generation != gen_before || view.needs_repaint;
        if dirty {
            view.relayout_and_paint();
        }
        Ok(dirty)
    }

    pub fn reload(&mut self, view_id: ViewId) -> Result<(), EngineError> {
        let url = self
            .views
            .get(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?
            .current_url
            .as_ref()
            .map(|u| u.to_string())
            .unwrap_or_else(|| "about:blank".to_string());
        self.navigate(view_id, &url)
    }

    pub fn stop(&mut self, view_id: ViewId) -> Result<(), EngineError> {
        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;
        view.loading = false;
        Ok(())
    }

    pub fn dispatch_mouse(
        &mut self,
        view_id: ViewId,
        event: MouseEvent,
    ) -> Result<Option<NodeId>, EngineError> {
        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;
        let hit = view
            .layout_tree
            .as_ref()
            .and_then(|tree| tree.hit_test(event.x, event.y + view.scroll_y));
        view.last_hit_node = hit;
        let gen_before = view.document.mutation_generation;
        let hover_changed = view.document.set_hover_node(hit);
        if event.kind == MouseEventKind::Move {
            view.js.dispatch_event(hit, "mousemove", &mut view.document);
        }
        if hover_changed || view.document.mutation_generation != gen_before {
            view.relayout_and_paint();
        }
        Ok(hit)
    }

    /// Hit-tests `(x, y)`: focuses text inputs, submits `<form>` on submit buttons,
    /// or navigates `<a href="...">` links.
    pub fn click(
        &mut self,
        view_id: ViewId,
        x: f32,
        y: f32,
    ) -> Result<Option<String>, EngineError> {
        let target_url = {
            let view = self
                .views
                .get_mut(&view_id)
                .ok_or(EngineError::ViewNotFound(view_id))?;
            let hit = view
                .layout_tree
                .as_ref()
                .and_then(|tree| tree.hit_test(x, y + view.scroll_y));
            view.last_hit_node = hit;

            let mut found_href: Option<String> = None;
            let mut new_focus: Option<NodeId> = None;
            let mut submit_node: Option<NodeId> = None;
            let mut cur = hit;

            while let Some(nid) = cur {
                if let NodeData::Element(el) = &view.document.node(nid).data {
                    if el.tag_name == "a" {
                        if let Some(href) = el.attr("href") {
                            found_href = Some(href.to_string());
                            break;
                        }
                    } else if el.tag_name == "input" {
                        let ty = el.attr("type").unwrap_or("text").to_ascii_lowercase();
                        if matches!(ty.as_str(), "submit" | "button") {
                            submit_node = Some(nid);
                            break;
                        } else if !matches!(ty.as_str(), "hidden") {
                            new_focus = Some(nid);
                            break;
                        }
                    } else if el.tag_name == "textarea" {
                        new_focus = Some(nid);
                        break;
                    } else if el.tag_name == "button" {
                        submit_node = Some(nid);
                        break;
                    } else if el.tag_name == "form" && new_focus.is_none() {
                        new_focus = find_first_text_input(&view.document, nid);
                        break;
                    }
                }
                cur = view.document.node(nid).parent;
            }

            if new_focus != view.focused_node {
                view.focused_node = new_focus;
                view.document.set_focus_node(new_focus);
            }

            let gen_before = view.document.mutation_generation;
            let mut bubble = hit;
            while let Some(nid) = bubble {
                view.js.dispatch_event(Some(nid), "click", &mut view.document);
                bubble = view.document.node(nid).parent;
            }
            view.js.dispatch_event(None, "click", &mut view.document);
            if view.document.mutation_generation != gen_before || !view.document.node(view.document.root).dirty.is_clean() {
                view.relayout_and_paint();
            }

            if let Some(sub_id) = submit_node {
                build_form_submit_url(&view.document, sub_id, view.current_url.as_ref())
            } else {
                match (found_href, &view.current_url) {
                    (Some(href), Some(base)) => base.resolve(&href).ok().map(|u| u.to_string()),
                    (Some(href), None) => Some(href),
                    _ => None,
                }
            }
        };

        if let Some(url) = target_url {
            self.navigate(view_id, &url)?;
            return Ok(Some(url));
        }
        Ok(None)
    }

    /// Returns cursor hint at `(x, y)`: `0` = arrow, `1` = pointer/hand, `2` = text I-beam.
    pub fn cursor_at(&self, view_id: ViewId, x: f32, y: f32) -> Result<u8, EngineError> {
        let view = self
            .views
            .get(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;
        let mut cur = view
            .layout_tree
            .as_ref()
            .and_then(|tree| tree.hit_test(x, y + view.scroll_y));
        while let Some(nid) = cur {
            if let NodeData::Element(el) = &view.document.node(nid).data {
                if el.tag_name == "a" && el.attr("href").is_some() {
                    return Ok(1);
                }
                if el.tag_name == "button" {
                    return Ok(1);
                }
                if el.tag_name == "input" {
                    let ty = el.attr("type").unwrap_or("text").to_ascii_lowercase();
                    return Ok(if matches!(ty.as_str(), "submit" | "button") {
                        1
                    } else {
                        2
                    });
                }
                if el.tag_name == "textarea" {
                    return Ok(2);
                }
            }
            cur = view.document.node(nid).parent;
        }
        Ok(0)
    }

    /// Handles keyboard input for focused `<input>` / `<textarea>`, submitting enclosing `<form>`
    /// on Enter (`key_code == 13`). Returns `Some(url)` if a form submission triggered navigation.
    pub fn dispatch_key_and_submit(
        &mut self,
        view_id: ViewId,
        event: KeyEvent,
    ) -> Result<Option<String>, EngineError> {
        if !event.pressed {
            return Ok(None);
        }
        let submit_url = {
            let view = self
                .views
                .get_mut(&view_id)
                .ok_or(EngineError::ViewNotFound(view_id))?;
            let Some(fid) = view.focused_node else {
                return Ok(None);
            };
            let is_input = matches!(
                &view.document.node(fid).data,
                NodeData::Element(el) if matches!(el.tag_name.as_str(), "input" | "textarea")
            );
            if !is_input {
                return Ok(None);
            }

            if event.key_code == 13 {
                build_form_submit_url(&view.document, fid, view.current_url.as_ref())
            } else if event.key_code == 8 {
                let mut cur_val = match &view.document.node(fid).data {
                    NodeData::Element(el) => el.attr("value").unwrap_or("").to_string(),
                    _ => String::new(),
                };
                cur_val.pop();
                view.document.set_attribute(fid, "value", &cur_val);
                view.relayout_and_paint();
                None
            } else if let Some(txt) = &event.text {
                if !txt.is_empty() && !txt.chars().all(|c| c.is_control()) {
                    let mut cur_val = match &view.document.node(fid).data {
                        NodeData::Element(el) => el.attr("value").unwrap_or("").to_string(),
                        _ => String::new(),
                    };
                    cur_val.push_str(txt);
                    view.document.set_attribute(fid, "value", &cur_val);
                    view.relayout_and_paint();
                }
                None
            } else {
                None
            }
        };

        if let Some(url) = submit_url {
            self.navigate(view_id, &url)?;
            return Ok(Some(url));
        }
        Ok(None)
    }

    pub fn dispatch_wheel(&mut self, view_id: ViewId, event: WheelEvent) -> Result<(), EngineError> {
        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;
        let max_scroll = view
            .layout_tree
            .as_ref()
            .map(|l| (l.margin_box_height() - view.height as f32).max(0.0))
            .unwrap_or(0.0);
        view.scroll_y = (view.scroll_y - event.delta_y).clamp(0.0, max_scroll);
        view.repaint_only();
        Ok(())
    }

    pub fn dispatch_key(&mut self, view_id: ViewId, _event: KeyEvent) -> Result<(), EngineError> {
        if !self.views.contains_key(&view_id) {
            return Err(EngineError::ViewNotFound(view_id));
        }
        Ok(())
    }

    pub fn set_focus(&mut self, view_id: ViewId, focused: bool) -> Result<(), EngineError> {
        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;
        view.focused = focused;
        Ok(())
    }

    pub fn render(&mut self, view_id: ViewId) -> Result<&Framebuffer, EngineError> {
        let view = self
            .views
            .get_mut(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))?;
        if view.needs_repaint {
            view.relayout_and_paint();
        }
        Ok(&view.framebuffer)
    }

    pub fn view(&self, view_id: ViewId) -> Result<&WebView, EngineError> {
        self.views
            .get(&view_id)
            .ok_or(EngineError::ViewNotFound(view_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn vnext_incremental_tick_and_fetch_integration() {
        let mut engine = Engine::init(EngineConfig::default());
        let view_id = engine
            .create_view(320, 200, NativeWindowHandle::Headless)
            .unwrap();
        let html = "<!doctype html><html><head><title>vNext</title><style>body{margin:0}div{width:100px;height:40px;background:red}</style></head><body><div id='box'>hi</div><script>setTimeout(function(){ document.getElementById('box').setAttribute('data-ticked','1'); }, 0);</script></body></html>";
        let data_url = format!("data:text/html,{}", html);
        engine.navigate(view_id, &data_url).unwrap();
        assert!(engine.tick(view_id).unwrap());
        let view = engine.view(view_id).unwrap();
        let box_id = view.document.get_element_by_id("box").unwrap();
        let NodeData::Element(el) = &view.document.node(box_id).data else {
            panic!("expected element");
        };
        assert_eq!(el.attr("data-ticked"), Some("1"));
        assert!(view.document.node(view.document.root).dirty.is_clean());
    }

    #[test]
    fn full_vertical_slice_http_html_css_js_layout_render() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            let body = r#"<!doctype html>
            <html>
              <head>
                <title>Atkcat Vertical Slice</title>
                <style>
                  :root { --bg: #0f172a; }
                  body { margin: 0; background-color: var(--bg); }
                  #card { width: 200px; height: 80px; background-color: #2563eb; color: #ffffff; }
                </style>
              </head>
              <body>
                <div id="card">Initial</div>
                <script>
                  const c = document.getElementById("card");
                  c.textContent = "JS Updated";
                </script>
              </body>
            </html>"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });

        let mut engine = Engine::init(EngineConfig::default());
        let view_id = engine
            .create_view(320, 240, NativeWindowHandle::Headless)
            .unwrap();
        let url = format!("http://127.0.0.1:{port}/");
        engine.navigate(view_id, &url).unwrap();

        let view = engine.view(view_id).unwrap();
        assert_eq!(view.title, "Atkcat Vertical Slice");
        let card_id = view.document.get_element_by_id("card").unwrap();
        assert_eq!(view.document.text_content(card_id), "JS Updated");

        let fb = engine.render(view_id).unwrap();
        assert_eq!(fb.width, 320);
        assert_eq!(fb.height, 240);
        // Top-left pixel is inside #card (#2563eb -> RGB 37, 99, 235)
        assert_eq!(&fb.pixels[0..4], &[37, 99, 235, 255]);

        server.join().unwrap();
    }
}

fn build_form_submit_url(
    doc: &Document,
    control_id: NodeId,
    base_url: Option<&Url>,
) -> Option<String> {
    let mut form_id = None;
    let mut cur = Some(control_id);
    while let Some(nid) = cur {
        if let NodeData::Element(el) = &doc.node(nid).data {
            if el.tag_name == "form" {
                form_id = Some(nid);
                break;
            }
        }
        cur = doc.node(nid).parent;
    }
    let fid = form_id?;
    let action = match &doc.node(fid).data {
        NodeData::Element(el) => el.attr("action").unwrap_or("").to_string(),
        _ => String::new(),
    };

    let mut params = Vec::new();
    collect_form_inputs(doc, fid, &mut params);
    let query = params
        .into_iter()
        .map(|(k, v)| format!("{}={}", percent_encode(&k), percent_encode(&v)))
        .collect::<Vec<_>>()
        .join("&");

    let resolved = if action.is_empty() {
        base_url?.clone()
    } else if let Some(base) = base_url {
        base.resolve(&action).ok()?
    } else {
        Url::parse(&action).ok()?
    };

    let mut next = resolved;
    if !query.is_empty() {
        next.query = Some(query);
    }
    Some(next.to_string())
}

fn find_first_text_input(doc: &Document, node_id: NodeId) -> Option<NodeId> {
    if let NodeData::Element(el) = &doc.node(node_id).data {
        if el.tag_name == "textarea" {
            return Some(node_id);
        }
        if el.tag_name == "input" {
            let ty = el.attr("type").unwrap_or("text").to_ascii_lowercase();
            if !matches!(ty.as_str(), "hidden" | "submit" | "button" | "reset") {
                return Some(node_id);
            }
        }
    }
    for cid in doc.children(node_id) {
        if let Some(found) = find_first_text_input(doc, cid) {
            return Some(found);
        }
    }
    None
}

fn collect_form_inputs(doc: &Document, node_id: NodeId, out: &mut Vec<(String, String)>) {
    if let NodeData::Element(el) = &doc.node(node_id).data {
        if matches!(el.tag_name.as_str(), "input" | "textarea") {
            let ty = el.attr("type").unwrap_or("text").to_ascii_lowercase();
            if !matches!(ty.as_str(), "submit" | "button" | "reset") {
                if let Some(name) = el.attr("name").filter(|n| !n.is_empty()) {
                    let val = el.attr("value").unwrap_or("");
                    out.push((name.to_string(), val.to_string()));
                }
            }
        }
    }
    for cid in doc.children(node_id) {
        collect_form_inputs(doc, cid, out);
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}
