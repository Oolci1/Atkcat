"""
Minimal cross-platform (Windows + Linux) desktop browser powered by Atkcat C-ABI.
Uses only Python's standard library (tkinter + ctypes) — no external dependencies.

Run:
    python examples/python_browser.py
"""

import ctypes
import platform
import sys
import threading
import tkinter as tk
from pathlib import Path
from tkinter import ttk


# --- C-ABI definitions matching include/atkcat.h ---

ATKCAT_OK = 0
ATKCAT_WINDOW_HEADLESS = 0


class AtkcatWindowHandle(ctypes.Structure):
    _fields_ = [
        ("kind", ctypes.c_int),
        ("handle_a", ctypes.c_size_t),
        ("handle_b", ctypes.c_uint64),
    ]


def find_atkcat_library() -> Path:
    root = Path(__file__).resolve().parent.parent
    is_win = platform.system() == "Windows"
    lib_name = "atkcat_capi.dll" if is_win else "libatkcat_capi.so"

    candidates = [
        root / "target" / "release" / lib_name,
        root / "target" / "debug" / lib_name,
        root / "target" / "x86_64-pc-windows-gnu" / "release" / lib_name,
        root / "target" / "x86_64-pc-windows-gnu" / "debug" / lib_name,
        root / "target" / "x86_64-pc-windows-msvc" / "release" / lib_name,
        root / "target" / "x86_64-pc-windows-msvc" / "debug" / lib_name,
        root / lib_name,
    ]
    for path in candidates:
        if path.exists():
            return path
    raise FileNotFoundError(
        f"Could not find {lib_name}. Build it first with:\n"
        "  cargo build -p atkcat-capi"
    )


class AtkcatBindings:
    def __init__(self, lib_path: Path):
        self.lib = ctypes.CDLL(str(lib_path))

        self.lib.atkcat_engine_create.argtypes = [ctypes.c_char_p]
        self.lib.atkcat_engine_create.restype = ctypes.c_void_p

        self.lib.atkcat_engine_destroy.argtypes = [ctypes.c_void_p]
        self.lib.atkcat_engine_destroy.restype = None

        self.lib.atkcat_view_create.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint32,
            ctypes.c_uint32,
            AtkcatWindowHandle,
            ctypes.POINTER(ctypes.c_uint64),
        ]
        self.lib.atkcat_view_create.restype = ctypes.c_int

        self.lib.atkcat_view_destroy.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
        self.lib.atkcat_view_destroy.restype = ctypes.c_int

        self.lib.atkcat_view_resize.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.c_uint32,
            ctypes.c_uint32,
        ]
        self.lib.atkcat_view_resize.restype = ctypes.c_int

        self.lib.atkcat_view_navigate.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.c_char_p,
        ]
        self.lib.atkcat_view_navigate.restype = ctypes.c_int

        self.lib.atkcat_view_reload.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
        self.lib.atkcat_view_reload.restype = ctypes.c_int

        self.lib.atkcat_view_get_title.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
        self.lib.atkcat_view_get_title.restype = ctypes.c_void_p

        self.lib.atkcat_view_get_url.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
        self.lib.atkcat_view_get_url.restype = ctypes.c_void_p

        self.lib.atkcat_string_free.argtypes = [ctypes.c_void_p]
        self.lib.atkcat_string_free.restype = None

        self.lib.atkcat_view_click.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.c_float,
            ctypes.c_float,
            ctypes.POINTER(ctypes.c_void_p),
        ]
        self.lib.atkcat_view_click.restype = ctypes.c_int

        self.lib.atkcat_view_cursor_at.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.c_float,
            ctypes.c_float,
            ctypes.POINTER(ctypes.c_uint8),
        ]
        self.lib.atkcat_view_cursor_at.restype = ctypes.c_int

        self.lib.atkcat_view_dispatch_key_text.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.c_uint32,
            ctypes.c_char_p,
            ctypes.c_bool,
            ctypes.POINTER(ctypes.c_void_p),
        ]
        self.lib.atkcat_view_dispatch_key_text.restype = ctypes.c_int

        self.lib.atkcat_view_dispatch_wheel.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.c_float,
            ctypes.c_float,
        ]
        self.lib.atkcat_view_dispatch_wheel.restype = ctypes.c_int

        self.lib.atkcat_view_render.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.POINTER(ctypes.POINTER(ctypes.c_uint8)),
            ctypes.POINTER(ctypes.c_uint32),
            ctypes.POINTER(ctypes.c_uint32),
        ]
        self.lib.atkcat_view_render.restype = ctypes.c_int


DEMO_URL = (
    "data:text/html,"
    "<html><head><title>Atkcat Browser</title>"
    "<style>"
    ":root { --accent: #2563eb; --bg: #0f172a; --card: #1e293b; }"
    "body { margin: 0; padding: 24px; background: var(--bg); color: #f8fafc; }"
    ".hero { background: var(--accent); padding: 20px; border-radius: 10px; }"
    ".row { display: flex; gap: 16px; margin-top: 16px; }"
    ".card { flex-grow: 1; background: var(--card); padding: 16px; border: 1px #334155; border-radius: 8px; }"
    "a { color: #93c5fd; }"
    "</style></head><body>"
    "<div class='hero'><h1 id='h'>Atkcat Engine</h1>"
    "<p id='sub'>Loading...</p></div>"
    "<div class='row'>"
    "<div class='card'><h2>Cross-Platform</h2><p>Windows + Linux C-ABI</p>"
    "<p><a href='about:version'>Check Engine Version</a></p></div>"
    "<div class='card'><h2>Live Pipeline</h2><p>TLS 1.3 + HTML5 + CSS3 + TrueType + Images</p>"
    "<p><a href='http://example.com'>Open example.com</a></p></div>"
    "</div>"
    "<script>"
    "const sub = document.getElementById('sub');"
    "sub.textContent = 'Rendered by Atkcat C-ABI + Python tkinter (clickable links enabled)!';"
    "</script></body></html>"
)


class AtkcatBrowserApp:
    def __init__(self, root: tk.Tk, api: AtkcatBindings):
        self.root = root
        self.api = api
        self.root.title("Atkcat Browser")
        self.root.geometry("1024x680")

        self.engine = api.lib.atkcat_engine_create(None)
        if not self.engine:
            raise RuntimeError("Failed to create AtkcatEngine")

        self.view_id = ctypes.c_uint64(0)
        handle = AtkcatWindowHandle(ATKCAT_WINDOW_HEADLESS, 0, 0)
        status = api.lib.atkcat_view_create(
            self.engine, 1024, 610, handle, ctypes.byref(self.view_id)
        )
        if status != ATKCAT_OK:
            raise RuntimeError(f"atkcat_view_create failed: {status}")

        self.history: list[str] = []
        self.history_idx = -1
        self._photo: tk.PhotoImage | None = None
        self._resize_after_id: str | None = None
        self._last_size = (1024, 610)
        self._busy = False
        self._lock = threading.Lock()

        self._build_ui()
        self.navigate(DEMO_URL)

    def _build_ui(self) -> None:
        toolbar = ttk.Frame(self.root, padding=(6, 6))
        toolbar.pack(side=tk.TOP, fill=tk.X)

        self.back_btn = ttk.Button(toolbar, text="<", width=3, command=self.go_back)
        self.back_btn.pack(side=tk.LEFT, padx=2)
        self.fwd_btn = ttk.Button(toolbar, text=">", width=3, command=self.go_forward)
        self.fwd_btn.pack(side=tk.LEFT, padx=2)
        ttk.Button(toolbar, text="Reload", command=self.reload).pack(side=tk.LEFT, padx=2)

        self.url_var = tk.StringVar()
        self.url_entry = ttk.Entry(toolbar, textvariable=self.url_var)
        self.url_entry.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=6)
        self.url_entry.bind("<Return>", lambda _e: self.on_go())

        ttk.Button(toolbar, text="Go", command=self.on_go).pack(side=tk.LEFT, padx=2)
        ttk.Button(toolbar, text="Home", command=lambda: self.navigate(DEMO_URL)).pack(
            side=tk.LEFT, padx=2
        )
        ttk.Button(
            toolbar, text="Version", command=lambda: self.navigate("about:version")
        ).pack(side=tk.LEFT, padx=2)

        self.status_var = tk.StringVar(value="Ready")
        status_bar = ttk.Label(
            self.root, textvariable=self.status_var, anchor=tk.W, padding=(8, 3)
        )
        status_bar.pack(side=tk.BOTTOM, fill=tk.X)

        self.canvas = tk.Canvas(
            self.root, bg="#0f172a", highlightthickness=0, cursor="arrow", takefocus=1
        )
        self.canvas.pack(side=tk.TOP, fill=tk.BOTH, expand=True)
        self.canvas.bind("<Configure>", self.on_resize)
        self.canvas.bind("<Motion>", self.on_mouse_move)
        self.canvas.bind("<Button-1>", self.on_mouse_click)
        self.canvas.bind("<Key>", self.on_canvas_key)
        self.canvas.bind("<MouseWheel>", self.on_mouse_wheel)
        self.canvas.bind("<Button-4>", lambda _e: self.scroll_by(40.0))
        self.canvas.bind("<Button-5>", lambda _e: self.scroll_by(-40.0))

        self.root.bind("<Control-l>", self._focus_url_bar)
        self.root.bind("<Control-r>", lambda _e: self.reload())
        self.root.bind("<F5>", lambda _e: self.reload())
        self.root.bind("<Alt-Left>", lambda _e: self.go_back())
        self.root.bind("<Alt-Right>", lambda _e: self.go_forward())
        self.root.protocol("WM_DELETE_WINDOW", self.on_close)

    def _focus_url_bar(self, _event=None) -> str:
        self.url_entry.focus_set()
        self.url_entry.selection_range(0, tk.END)
        return "break"

    def on_go(self) -> None:
        raw = self.url_var.get().strip()
        if not raw:
            return
        if "://" not in raw and not raw.startswith(("about:", "data:")):
            raw = "https://" + raw if "." in raw else "http://" + raw
        self.navigate(raw)

    def navigate(self, url: str, record_history: bool = True) -> None:
        if self._busy:
            return
        self._busy = True
        self.url_var.set(url)
        self.status_var.set(f"Loading {url[:80]}...")
        self.root.config(cursor="watch")

        def worker() -> None:
            with self._lock:
                st = self.api.lib.atkcat_view_navigate(
                    self.engine, self.view_id, url.encode("utf-8")
                )
            self.root.after(0, lambda: self._on_navigate_done(url, st, record_history))

        threading.Thread(target=worker, daemon=True).start()

    def _on_navigate_done(self, req_url: str, st: int, record_history: bool) -> None:
        self._busy = False
        self.root.config(cursor="")
        if st != ATKCAT_OK:
            self.status_var.set(f"Navigation error (code {st}) for {req_url[:80]}")
            return

        final_url = self._get_c_string(self.api.lib.atkcat_view_get_url) or req_url
        self.url_var.set(final_url)

        if record_history:
            self.history = self.history[: self.history_idx + 1]
            self.history.append(final_url)
            self.history_idx = len(self.history) - 1

        self._update_title()
        self.render_view()
        self.status_var.set(f"Loaded: {final_url[:100]}")

    def reload(self) -> None:
        if self._busy:
            return
        self._busy = True
        self.status_var.set("Reloading...")
        self.root.config(cursor="watch")

        def worker() -> None:
            with self._lock:
                st = self.api.lib.atkcat_view_reload(self.engine, self.view_id)
            self.root.after(0, lambda: self._on_reload_done(st))

        threading.Thread(target=worker, daemon=True).start()

    def _on_reload_done(self, st: int) -> None:
        self._busy = False
        self.root.config(cursor="")
        if st == ATKCAT_OK:
            self._update_title()
            self.render_view()
            self.status_var.set("Reloaded")

    def go_back(self) -> None:
        if self.history_idx > 0 and not self._busy:
            self.history_idx -= 1
            self.navigate(self.history[self.history_idx], record_history=False)

    def go_forward(self) -> None:
        if self.history_idx + 1 < len(self.history) and not self._busy:
            self.history_idx += 1
            self.navigate(self.history[self.history_idx], record_history=False)

    def _get_c_string(self, fn) -> str:
        ptr = fn(self.engine, self.view_id)
        if not ptr:
            return ""
        try:
            raw = ctypes.cast(ptr, ctypes.c_char_p).value
            return raw.decode("utf-8", "replace") if raw else ""
        finally:
            self.api.lib.atkcat_string_free(ptr)

    def _update_title(self) -> None:
        title = self._get_c_string(self.api.lib.atkcat_view_get_title)
        self.root.title(f"{title} — Atkcat Browser" if title else "Atkcat Browser")

    def on_resize(self, event: tk.Event) -> None:
        w = max(1, int(event.width))
        h = max(1, int(event.height))
        if (w, h) == self._last_size:
            return
        self._last_size = (w, h)
        if self._resize_after_id is not None:
            self.root.after_cancel(self._resize_after_id)
        self._resize_after_id = self.root.after(40, lambda: self._apply_resize(w, h))

    def _apply_resize(self, w: int, h: int) -> None:
        self._resize_after_id = None
        if self._busy:
            return
        with self._lock:
            st = self.api.lib.atkcat_view_resize(self.engine, self.view_id, w, h)
        if st == ATKCAT_OK:
            self.render_view()

    def on_mouse_move(self, event: tk.Event) -> None:
        if self._busy:
            return
        cur = ctypes.c_uint8(0)
        if self._lock.acquire(blocking=False):
            try:
                self.api.lib.atkcat_view_cursor_at(
                    self.engine, self.view_id, float(event.x), float(event.y), ctypes.byref(cur)
                )
            finally:
                self._lock.release()
            cursor_name = {0: "arrow", 1: "hand2", 2: "xterm"}.get(cur.value, "arrow")
            self.canvas.config(cursor=cursor_name)

    def on_mouse_click(self, event: tk.Event) -> None:
        self.canvas.focus_set()
        if self._busy:
            return
        self._busy = True
        self.root.config(cursor="watch")
        x, y = float(event.x), float(event.y)

        def worker() -> None:
            out_url = ctypes.c_void_p(0)
            with self._lock:
                st = self.api.lib.atkcat_view_click(
                    self.engine, self.view_id, x, y, ctypes.byref(out_url)
                )
            navigated = None
            if out_url.value:
                try:
                    raw = ctypes.cast(out_url.value, ctypes.c_char_p).value
                    navigated = raw.decode("utf-8", "replace") if raw else None
                finally:
                    self.api.lib.atkcat_string_free(out_url.value)
            self.root.after(0, lambda: self._on_click_done(st, navigated))

        threading.Thread(target=worker, daemon=True).start()

    def _on_click_done(self, st: int, navigated: str | None) -> None:
        self._busy = False
        self.root.config(cursor="")
        if st == ATKCAT_OK and navigated:
            final_url = self._get_c_string(self.api.lib.atkcat_view_get_url) or navigated
            self.url_var.set(final_url)
            self.history = self.history[: self.history_idx + 1]
            self.history.append(final_url)
            self.history_idx = len(self.history) - 1
            self._update_title()
            self.render_view()
            self.status_var.set(f"Loaded: {final_url[:100]}")
        elif st == ATKCAT_OK:
            # Focused an <input> — repaint to show caret
            self.render_view()

    def on_canvas_key(self, event: tk.Event) -> None:
        if self._busy:
            return
        if event.keysym == "BackSpace":
            key_code = 8
            text_bytes = None
        elif event.keysym in ("Return", "KP_Enter"):
            key_code = 13
            text_bytes = None
        elif event.char and len(event.char) == 1 and ord(event.char) >= 32:
            key_code = ord(event.char)
            text_bytes = event.char.encode("utf-8")
        else:
            return

        if key_code == 13:
            self._busy = True
            self.root.config(cursor="watch")

            def worker() -> None:
                out_url = ctypes.c_void_p(0)
                with self._lock:
                    st = self.api.lib.atkcat_view_dispatch_key_text(
                        self.engine, self.view_id, 13, None, True, ctypes.byref(out_url)
                    )
                navigated = None
                if out_url.value:
                    try:
                        raw = ctypes.cast(out_url.value, ctypes.c_char_p).value
                        navigated = raw.decode("utf-8", "replace") if raw else None
                    finally:
                        self.api.lib.atkcat_string_free(out_url.value)
                self.root.after(0, lambda: self._on_click_done(st, navigated))

            threading.Thread(target=worker, daemon=True).start()
            return

        out_url = ctypes.c_void_p(0)
        with self._lock:
            self.api.lib.atkcat_view_dispatch_key_text(
                self.engine, self.view_id, key_code, text_bytes, True, ctypes.byref(out_url)
            )
        if out_url.value:
            self.api.lib.atkcat_string_free(out_url.value)
        self.render_view()

    def on_mouse_wheel(self, event: tk.Event) -> None:
        self.scroll_by(float(event.delta) / 3.0)

    def scroll_by(self, dy: float) -> None:
        if self._busy:
            return
        with self._lock:
            st = self.api.lib.atkcat_view_dispatch_wheel(self.engine, self.view_id, 0.0, dy)
        if st == ATKCAT_OK:
            self.render_view()

    def render_view(self) -> None:
        pixels_ptr = ctypes.POINTER(ctypes.c_uint8)()
        width = ctypes.c_uint32(0)
        height = ctypes.c_uint32(0)

        with self._lock:
            st = self.api.lib.atkcat_view_render(
                self.engine,
                self.view_id,
                ctypes.byref(pixels_ptr),
                ctypes.byref(width),
                ctypes.byref(height),
            )
            if st != ATKCAT_OK or not pixels_ptr:
                return

            w, h = int(width.value), int(height.value)
            rgba_len = w * h * 4
            rgba_buf = (ctypes.c_uint8 * rgba_len).from_address(
                ctypes.addressof(pixels_ptr.contents)
            )
            mv = memoryview(rgba_buf).cast("B")
            rgb = bytearray(w * h * 3)
            rgb[0::3] = mv[0::4]
            rgb[1::3] = mv[1::4]
            rgb[2::3] = mv[2::4]

        ppm = f"P6\n{w} {h}\n255\n".encode("ascii") + rgb
        self._photo = tk.PhotoImage(data=ppm, format="PPM")
        self.canvas.delete("all")
        self.canvas.create_image(0, 0, anchor=tk.NW, image=self._photo)

    def on_close(self) -> None:
        if self.engine:
            with self._lock:
                self.api.lib.atkcat_view_destroy(self.engine, self.view_id)
                self.api.lib.atkcat_engine_destroy(self.engine)
                self.engine = None
        self.root.destroy()


def main() -> int:
    lib_path = find_atkcat_library()
    api = AtkcatBindings(lib_path)

    if "--smoke" in sys.argv:
        eng = api.lib.atkcat_engine_create(None)
        vid = ctypes.c_uint64(0)
        api.lib.atkcat_view_create(
            eng, 320, 200, AtkcatWindowHandle(ATKCAT_WINDOW_HEADLESS, 0, 0), ctypes.byref(vid)
        )
        api.lib.atkcat_view_navigate(eng, vid, DEMO_URL.encode("utf-8"))
        px = ctypes.POINTER(ctypes.c_uint8)()
        w, h = ctypes.c_uint32(0), ctypes.c_uint32(0)
        api.lib.atkcat_view_render(eng, vid, ctypes.byref(px), ctypes.byref(w), ctypes.byref(h))
        print(f"Python C-ABI smoke OK: {w.value}x{h.value} from {lib_path.name}")
        api.lib.atkcat_view_destroy(eng, vid)
        api.lib.atkcat_engine_destroy(eng)
        return 0

    root = tk.Tk()
    AtkcatBrowserApp(root, api)
    root.mainloop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
