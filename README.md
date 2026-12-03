# Atkcat

Atkcat is a standalone, embeddable web browser engine written from scratch in Rust with a C-ABI (`include/atkcat.h`), targeting **Windows** and **Linux** desktop browsers.

## Status

**Work in progress (Milestone 1 — Early Foundation).** The engine is under active development and is **not ready for production use or complex modern SPAs** (such as YouTube, TikTok, Messenger, or Facebook) yet. APIs, file formats, and internal architecture are subject to change without notice.

## Current Module Maturity & Honest Gaps

| Crate | Current Implementation | Known Gaps / Next Work |
|---|---|---|
| `atkcat-platform` | Conditional `win.rs` & `linux.rs` backends (`Win32`/`X11`/`Wayland`/`Headless` handles, system font discovery, cache/data paths, memory clipboard). | Native OS clipboard FFI, input IME, and GPU swapchain/surface presenter traits. |
| `atkcat-net` | `rustls` + `rustls-rustcrypto` HTTPS (TLS 1.3/1.2) with `webpki-roots`, HTTP/1.1 over TCP, chunked + `Content-Length` framing, `flate2` `gzip`/`deflate` decompression, redirects, `CookieJar`, `HttpCache` (`ETag`, `Cache-Control`), `about:`, `data:`, `file://`. | HTTP/2 (ALPN/HPACK), HTTP/3 (QUIC), Brotli (`br`), connection pooling, CORS/CSP enforcement, WebSocket/SSE. |
| `atkcat-dom` | Spec-compliant WHATWG HTML5 parser via `html5ever::interface::TreeSink` backed by an arena `Document`. | MutationObservers, Shadow DOM, `<template>` cloning, full DOM Events & bubbling. |
| `atkcat-css` | String/paren-aware CSS3 parser, `@media` queries (`min-width`/`max-width`), specificity cascade, inheritance, `var()`, `calc()`, `rem`/`em`/`vw`/`vh`/`%`, `box-sizing`, `border-radius`, `position`, `overflow`, sibling combinators, `:nth-child()`/`:not()`. | `@font-face`, `@keyframes`, CSS Grid syntax, `box-shadow`, `transform`, `hsla()`, complex selector edge cases. |
| `atkcat-layout` | Block, text-wrapping with `FontMetrics`, `box-sizing: border-box`, `position: relative/absolute/fixed`, Flexbox (`row`/`column`, `flex-wrap`, `flex-basis`, `justify-content`, `align-items`, `gap`, `flex-grow`), and hit-testing. | True inline formatting context (`<span>`/inline-block side-by-side flow), CSS Grid, `flex-shrink` redistribution, sticky positioning. |
| `atkcat-gfx` | Display list + `fontdue` TrueType/OpenType system font rasterization (`Segoe UI`/`Arial` on Windows, `DejaVu Sans`/`Liberation Sans` on Linux), anti-aliased `border-radius`, `overflow` clip stack, `z-index` ordering, RGBA8/BGRA8 framebuffer. | Image decoding (`PNG`/`JPEG`/`WebP`/`SVG`), GPU-accelerated compositor (`wgpu`/D3D12/Vulkan), HarfBuzz complex script shaping. |
| `atkcat-js` | **Pre-Milestone-2 minimal subset** (only basic `var`/`let`/`const`, simple DOM `getElementById`/`textContent`/`setAttribute`). **Breaks on modern JS.** | **Milestone 2:** Replace with a real ECMAScript engine (`boa_engine` or QuickJS) + `Promise`/microtask/macrotask event loop + `fetch()`. |
| `atkcat-core` & `atkcat-capi` | `Engine` + `WebView` lifecycle, navigation, input dispatch, and C-ABI (`cdylib`/`staticlib`). | Async multi-resource loading (`<script src>`, `<img>`), per-profile storage isolation, DevTools hooks. |

## Repository Structure

```text
Atkcat/
├── Cargo.toml                   # Rust workspace manifest
├── include/atkcat.h             # C/C++ embedder header
├── examples/
│   ├── c_embedder_smoke.c       # Minimal C host embedder example
│   └── python_browser.py        # Minimal Python (tkinter + ctypes) browser UI
└── crates/
    ├── atkcat-platform/         # Windows & Linux OS abstractions
    ├── atkcat-net/              # TLS 1.3, HTTP/1.1, gzip, cookies, cache
    ├── atkcat-dom/              # html5ever HTML5 parser & arena DOM
    ├── atkcat-css/              # CSS3 parser, @media, cascade, var(), calc()
    ├── atkcat-layout/           # Block, Flexbox, positioning & hit-testing
    ├── atkcat-gfx/              # DisplayList & fontdue TrueType rasterizer
    ├── atkcat-js/               # Pre-Milestone-2 JS subset (to be replaced)
    ├── atkcat-core/             # Engine & WebView orchestrator
    └── atkcat-capi/             # cdylib + staticlib C-ABI bindings
```

## Building & Testing

### Windows (MinGW-GNU or MSVC)

```powershell
# MinGW-w64 GNU toolchain:
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "C:\mingw64\bin\g++.exe"
cargo +stable-x86_64-pc-windows-gnu test --workspace
cargo +stable-x86_64-pc-windows-gnu build -p atkcat-capi --target x86_64-pc-windows-gnu

# MSVC toolchain (requires Visual Studio C++ Build Tools):
cargo test --workspace
cargo build -p atkcat-capi --release
```

### Linux (`x86_64` / `aarch64`)

```bash
cargo test --workspace
cargo build -p atkcat-capi --release
```

### Running the Python Desktop Browser Example

```powershell
python examples/python_browser.py
```

## Multi-Phase Roadmap

1. **Milestone 1 (Complete):** Real TLS 1.3 (`rustls`) + `gzip`/`deflate` networking, spec-compliant WHATWG HTML5 parsing (`html5ever`), CSS3 `@media`/`calc()`/`var()`/`box-sizing`/`border-radius`, `FontMetrics`-driven Flexbox/positioning layout, and `fontdue` TrueType system font rasterization.
2. **Milestone 2 (Next):** Real ECMAScript engine (`boa_engine`) in `atkcat-js`, `Promise`/microtask/macrotask event loop, external `<script src>` fetching, `fetch()`, `EventTarget`/`addEventListener`, and `localStorage`.
3. **Milestone 3:** Inline formatting context + CSS Grid (`taffy`) + HarfBuzz text shaping + `PNG`/`JPEG`/`WebP` image decoding.
4. **Milestone 4:** HTTP/2 (`ALPN`/`HPACK`), GPU-accelerated compositing (`wgpu` over Win32 DX12 & Linux Vulkan/Wayland/X11), and `<video>`/`<audio>` media pipeline (`atkcat-media`).

## Contributing

Contributions are welcome, but please keep in mind that the codebase is changing rapidly. Before opening a pull request:

- Open an issue to discuss larger changes.
- Keep pull requests focused and small.
- Follow the coding style used in the surrounding code.
- Include tests where applicable.
