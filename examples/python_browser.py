"""
Atkcat Browser — przeglądarka desktopowa (Windows + Linux) oparta o Atkcat C-ABI.
Tylko biblioteka standardowa Pythona (tkinter + ctypes), zero zależności.

Silnik (C-ABI, bindingi ctypes, wywołania atkcat_*) pozostaje BEZ ZMIAN.
Zmieniony jest wyłącznie interfejs.

Uruchomienie:
    python examples/python_browser.py
    python examples/python_browser.py --smoke
"""

import ctypes
import json
import os
import platform
import queue
import sys
import threading
import tkinter as tk
from pathlib import Path
from tkinter import ttk
from urllib.parse import quote_plus


# --- C-ABI definitions matching include/atkcat.h (BEZ ZMIAN) ---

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
    env = os.environ.get("ATKCAT_LIB")
    if env:
        candidates.insert(0, Path(env))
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

        self.lib.atkcat_view_dispatch_mouse.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.c_uint8,
            ctypes.c_uint8,
            ctypes.c_float,
            ctypes.c_float,
        ]
        self.lib.atkcat_view_dispatch_mouse.restype = ctypes.c_int

        self.lib.atkcat_view_tick.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.POINTER(ctypes.c_bool),
        ]
        self.lib.atkcat_view_tick.restype = ctypes.c_int

        self.lib.atkcat_view_render.argtypes = [
            ctypes.c_void_p,
            ctypes.c_uint64,
            ctypes.POINTER(ctypes.POINTER(ctypes.c_uint8)),
            ctypes.POINTER(ctypes.c_uint32),
            ctypes.POINTER(ctypes.c_uint32),
        ]
        self.lib.atkcat_view_render.restype = ctypes.c_int


# --- Strona startowa ---

HOME_URL = "https://www.google.com"

# Mała strona tylko do trybu --smoke (bez internetu)
SMOKE_URL = "data:text/html,<html><head><title>Smoke</title></head><body><h1>OK</h1></body></html>"

SEARCH_URL = "https://www.google.com/search?q={}"

VNEXT_DEMO_URL = (
    "data:text/html,<!doctype html><html><head><title>Atkcat vNext Demo</title><style>"
    ":root{--card:%231e293b;--accent:%236366f1}"
    "body{margin:0;padding:24px;background:%230f172a;color:%23e2e8f0;font-size:15px}"
    ".hero{padding:20px;border-radius:12px;background:linear-gradient(135deg,%23312e81 0%,%231e1b4b 100%);"
    "box-shadow:0 8px 24px rgba(0,0,0,0.4);margin-bottom:18px}"
    ".grid{display:grid;grid-template-columns:1fr 1fr 1fr;gap:14px}"
    ".card{background:var(--card);padding:16px;border-radius:10px;border:1px %23334155}"
    ".card:hover{background:%23334155;border-color:var(--accent)}"
    ".btn{display:inline-block;margin-top:10px;padding:8px 14px;background:var(--accent);color:%23ffffff;border-radius:6px}"
    ".btn:hover{background:%23818cf8}"
    "</style></head><body>"
    "<div class='hero'><h1>Atkcat vNext Engine</h1>"
    "<p>Incremental DOM/CSS/Layout, Damage-Tracked Compositor, HTTP/2 ALPN, JS Event/Frame Loop.</p></div>"
    "<div class='grid'>"
    "<div class='card'><h3>JS Timer Tick</h3><p id='tick'>Ticks: 0</p></div>"
    "<div class='card'><h3>Click Event</h3><p id='clicks'>Clicks: 0</p><div id='btn' class='btn'>Click me</div></div>"
    "<div class='card'><h3>Hover &amp; SVG</h3><p>Najedz kursorem na karte!</p>"
    "<svg width='36' height='36' viewBox='0 0 36 36'><circle cx='18' cy='18' r='15' fill='%236366f1'/></svg></div>"
    "</div>"
    "<script>"
    "let t=0; let c=0;"
    "setInterval(function(){ t=t+1; document.getElementById('tick').textContent='Ticks: '+t; }, 100);"
    "document.getElementById('btn').addEventListener('click', function(){ c=c+1; document.getElementById('clicks').textContent='Clicks: '+c; });"
    "</script></body></html>"
)

DEFAULT_BOOKMARKS = [
    {"title": "vNext Demo", "url": VNEXT_DEMO_URL},
    {"title": "Google", "url": "https://www.google.com"},
    {"title": "Wersja silnika", "url": "about:version"},
    {"title": "example.com", "url": "http://example.com"},
]

CONFIG_PATH = Path.home() / ".atkcat_browser.json"

# --- Paleta ---

C = {
    "bg": "#0f1424",
    "toolbar": "#161c30",
    "field": "#0b1020",
    "field_focus": "#1b2340",
    "border": "#2a3354",
    "accent": "#6366f1",
    "accent_hover": "#818cf8",
    "text": "#e2e8f0",
    "muted": "#8b95b5",
    "btn_hover": "#232b47",
    "danger": "#f87171",
}
FONT = ("Segoe UI", 10) if platform.system() == "Windows" else ("DejaVu Sans", 10)
FONT_ICON = ("Segoe UI Symbol", 13) if platform.system() == "Windows" else ("DejaVu Sans", 13)


class IconButton(tk.Label):
    """Płaski przycisk z efektem hover i stanem disabled."""

    def __init__(self, master, text, command, width=3):
        super().__init__(
            master, text=text, font=FONT_ICON, fg=C["text"], bg=C["toolbar"],
            width=width, pady=3, cursor="hand2",
        )
        self._command = command
        self._enabled = True
        self.bind("<Enter>", lambda _e: self._enabled and self.config(bg=C["btn_hover"]))
        self.bind("<Leave>", lambda _e: self.config(bg=C["toolbar"]))
        self.bind("<Button-1>", lambda _e: self._enabled and self._command())

    def set_enabled(self, enabled: bool) -> None:
        self._enabled = enabled
        self.config(fg=C["text"] if enabled else C["border"],
                    cursor="hand2" if enabled else "arrow",
                    bg=C["toolbar"])


def enable_high_dpi() -> None:
    if platform.system() == "Windows":
        try:
            ctypes.windll.shcore.SetProcessDpiAwareness(1)
        except Exception:
            try:
                ctypes.windll.user32.SetProcessDPIAware()
            except Exception:
                pass


class AtkcatBrowserApp:
    def __init__(self, root: tk.Tk, api: AtkcatBindings):
        self.root = root
        self.api = api
        self.root.title("Atkcat Browser")
        self.root.geometry("1100x720")
        self.root.minsize(520, 360)
        self.root.configure(bg=C["bg"])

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
        self._closing = False
        self._pending_url: str | None = None
        self._progress_pos = 0.0
        self._lock = threading.Lock()
        self._ui_queue: "queue.Queue" = queue.Queue()
        self.bookmarks = self._load_bookmarks()

        self._build_ui()
        self.root.after(16, self._pump_ui_queue)
        self.navigate(HOME_URL)

    # ------------------------------------------------------------------ UI

    def _build_ui(self) -> None:
        # Toolbar
        toolbar = tk.Frame(self.root, bg=C["toolbar"], padx=8, pady=7)
        toolbar.pack(side=tk.TOP, fill=tk.X)

        self.back_btn = IconButton(toolbar, "←", self.go_back)
        self.back_btn.pack(side=tk.LEFT, padx=1)
        self.fwd_btn = IconButton(toolbar, "→", self.go_forward)
        self.fwd_btn.pack(side=tk.LEFT, padx=1)
        self.reload_btn = IconButton(toolbar, "⟳", self.reload)
        self.reload_btn.pack(side=tk.LEFT, padx=1)
        self.home_btn = IconButton(toolbar, "⌂", lambda: self.navigate(HOME_URL))
        self.home_btn.pack(side=tk.LEFT, padx=(1, 8))

        # Omnibox
        self.omni = tk.Frame(toolbar, bg=C["field"], highlightthickness=1,
                             highlightbackground=C["border"], highlightcolor=C["accent"])
        self.omni.pack(side=tk.LEFT, fill=tk.X, expand=True, ipady=3)
        self.site_icon = tk.Label(self.omni, text="◉", font=FONT, fg=C["muted"], bg=C["field"])
        self.site_icon.pack(side=tk.LEFT, padx=(10, 4))

        self.url_var = tk.StringVar()
        self.url_entry = tk.Entry(
            self.omni, textvariable=self.url_var, font=FONT, relief=tk.FLAT, bd=0,
            bg=C["field"], fg=C["text"], insertbackground=C["text"],
            selectbackground=C["accent"], selectforeground="#ffffff",
        )
        self.url_entry.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(0, 6), ipady=2)
        self.url_entry.bind("<Return>", lambda _e: self.on_go())
        self.url_entry.bind("<FocusIn>", self._omni_focus_in)
        self.url_entry.bind("<FocusOut>", self._omni_focus_out)
        self.url_entry.bind("<Escape>", lambda _e: self.canvas.focus_set())

        self.star_btn = IconButton(toolbar, "☆", self.toggle_bookmark, width=2)
        self.star_btn.pack(side=tk.LEFT, padx=(8, 1))

        # Pasek postępu (cienka linia pod toolbarem)
        self.progress = tk.Canvas(self.root, height=2, bg=C["bg"], highlightthickness=0)
        self.progress.pack(side=tk.TOP, fill=tk.X)

        # Pasek zakładek
        self.bm_bar = tk.Frame(self.root, bg=C["bg"], padx=8, pady=3)
        self.bm_bar.pack(side=tk.TOP, fill=tk.X)
        self._rebuild_bookmark_bar()

        # Status bar
        status_bar = tk.Frame(self.root, bg=C["toolbar"])
        status_bar.pack(side=tk.BOTTOM, fill=tk.X)
        self.status_var = tk.StringVar(value="Gotowe")
        tk.Label(status_bar, textvariable=self.status_var, anchor=tk.W, font=("TkDefaultFont", 9),
                 fg=C["muted"], bg=C["toolbar"], padx=10, pady=3).pack(side=tk.LEFT)
        self.size_var = tk.StringVar(value="")
        tk.Label(status_bar, textvariable=self.size_var, anchor=tk.E, font=("TkDefaultFont", 9),
                 fg=C["muted"], bg=C["toolbar"], padx=10).pack(side=tk.RIGHT)

        # Canvas z widokiem silnika
        self.canvas = tk.Canvas(self.root, bg=C["bg"], highlightthickness=0,
                                cursor="arrow", takefocus=1)
        self.canvas.pack(side=tk.TOP, fill=tk.BOTH, expand=True)
        self.canvas.bind("<Configure>", self.on_resize)
        self.canvas.bind("<Motion>", self.on_mouse_move)
        self.canvas.bind("<Button-1>", self.on_mouse_click)
        self.canvas.bind("<Key>", self.on_canvas_key)
        self.canvas.bind("<MouseWheel>", self.on_mouse_wheel)
        self.canvas.bind("<Button-4>", lambda _e: self.scroll_by(40.0))
        self.canvas.bind("<Button-5>", lambda _e: self.scroll_by(-40.0))

        self.root.bind("<Control-l>", self._focus_url_bar)
        self.root.bind("<F6>", self._focus_url_bar)
        self.root.bind("<Control-d>", lambda _e: self.toggle_bookmark())
        self.root.bind("<Control-r>", lambda _e: self.reload())
        self.root.bind("<F5>", lambda _e: self.reload())
        self.root.bind("<Alt-Left>", lambda _e: self.go_back())
        self.root.bind("<Alt-Right>", lambda _e: self.go_forward())
        self.root.protocol("WM_DELETE_WINDOW", self.on_close)
        self._update_nav_buttons()
        self.root.after(33, self._tick_loop)

    def _omni_focus_in(self, _e) -> None:
        self.omni.config(highlightbackground=C["accent"])
        self.omni.config(bg=C["field_focus"])
        for w in (self.url_entry, self.site_icon):
            w.config(bg=C["field_focus"])

    def _omni_focus_out(self, _e) -> None:
        self.omni.config(highlightbackground=C["border"])
        self.omni.config(bg=C["field"])
        for w in (self.url_entry, self.site_icon):
            w.config(bg=C["field"])

    def _focus_url_bar(self, _event=None) -> str:
        self.url_entry.focus_set()
        self.url_entry.selection_range(0, tk.END)
        return "break"

    def _update_nav_buttons(self) -> None:
        self.back_btn.set_enabled(self.history_idx > 0)
        self.fwd_btn.set_enabled(self.history_idx + 1 < len(self.history))
        url = self.url_var.get()
        self.star_btn.config(text="★" if self._is_bookmarked(url) else "☆",
                             fg="#fbbf24" if self._is_bookmarked(url) else C["text"])
        secure = url.startswith("https://")
        self.site_icon.config(text="🔒" if secure else "◉",
                              fg="#4ade80" if secure else C["muted"])

    # ----------------------------------------------------------- Postęp

    def _set_loading(self, loading: bool) -> None:
        self.root.config(cursor="watch" if loading else "")
        if loading:
            self._animate_progress()
        else:
            self.progress.delete("all")

    def _animate_progress(self) -> None:
        if not self._busy or self._closing:
            self.progress.delete("all")
            return
        w = max(1, self.progress.winfo_width())
        seg = w * 0.3
        self._progress_pos = (self._progress_pos + w * 0.025) % (w + seg)
        self.progress.delete("all")
        self.progress.create_rectangle(self._progress_pos - seg, 0, self._progress_pos, 2,
                                       fill=C["accent_hover"], outline="")
        self.root.after(16, self._animate_progress)

    # ----------------------------------------------------------- Zakładki

    def _load_bookmarks(self) -> list[dict]:
        try:
            data = json.loads(CONFIG_PATH.read_text(encoding="utf-8"))
            items = data.get("bookmarks")
            if isinstance(items, list):
                return [b for b in items if isinstance(b, dict) and "url" in b and "title" in b]
        except Exception:
            pass
        return [dict(b) for b in DEFAULT_BOOKMARKS]

    def _save_bookmarks(self) -> None:
        try:
            CONFIG_PATH.write_text(json.dumps({"bookmarks": self.bookmarks}, indent=2,
                                              ensure_ascii=False), encoding="utf-8")
        except Exception:
            pass

    def _bm_url(self, url: str) -> str:
        return HOME_URL if url == "__home__" else url

    def _is_bookmarked(self, url: str) -> bool:
        return any(self._bm_url(b["url"]) == url for b in self.bookmarks)

    def toggle_bookmark(self) -> None:
        url = self.url_var.get().strip()
        if not url:
            return
        if self._is_bookmarked(url):
            self.bookmarks = [b for b in self.bookmarks if self._bm_url(b["url"]) != url]
            self.status_var.set("Usunięto zakładkę")
        else:
            title = self.root.title().replace(" — Atkcat Browser", "") or url
            self.bookmarks.append({"title": title[:24], "url": url})
            self.status_var.set("Dodano zakładkę")
        self._save_bookmarks()
        self._rebuild_bookmark_bar()
        self._update_nav_buttons()

    def _rebuild_bookmark_bar(self) -> None:
        for child in self.bm_bar.winfo_children():
            child.destroy()
        for bm in self.bookmarks:
            lbl = tk.Label(self.bm_bar, text=f"  {bm['title']}  ", font=("TkDefaultFont", 9),
                           fg=C["text"], bg=C["bg"], cursor="hand2", pady=2)
            lbl.pack(side=tk.LEFT, padx=1)
            lbl.bind("<Enter>", lambda _e, w=lbl: w.config(bg=C["btn_hover"]))
            lbl.bind("<Leave>", lambda _e, w=lbl: w.config(bg=C["bg"]))
            lbl.bind("<Button-1>", lambda _e, u=bm["url"]: self.navigate(self._bm_url(u)))
            lbl.bind("<Button-3>", lambda _e, b=bm: self._remove_bookmark(b))

    def _remove_bookmark(self, bm: dict) -> None:
        if bm in self.bookmarks:
            self.bookmarks.remove(bm)
            self._save_bookmarks()
            self._rebuild_bookmark_bar()
            self._update_nav_buttons()

    # ----------------------------------------------- Kolejka UI (wątki → Tk)

    def _post(self, fn) -> None:
        self._ui_queue.put(fn)

    def _pump_ui_queue(self) -> None:
        if self._closing:
            return
        try:
            while True:
                self._ui_queue.get_nowait()()
        except queue.Empty:
            pass
        self.root.after(16, self._pump_ui_queue)

    # ------------------------------------------------------------ Nawigacja

    def _normalize(self, raw: str) -> str:
        if raw.startswith(("about:", "data:")) or "://" in raw:
            return raw
        looks_like_host = "." in raw and " " not in raw
        if looks_like_host or raw.startswith("localhost"):
            return ("https://" if looks_like_host else "http://") + raw
        return SEARCH_URL.format(quote_plus(raw))

    def on_go(self) -> None:
        raw = self.url_var.get().strip()
        if not raw:
            return
        self.canvas.focus_set()
        self.navigate(self._normalize(raw))

    def navigate(self, url: str, record_history: bool = True) -> None:
        if self._busy:
            self._pending_url = url
            return
        self._busy = True
        self._pending_url = None
        self.url_var.set(url)
        self.status_var.set(f"Ładowanie {url[:80]}…")
        self._set_loading(True)

        def worker() -> None:
            with self._lock:
                st = self.api.lib.atkcat_view_navigate(
                    self.engine, self.view_id, url.encode("utf-8")
                )
            self._post(lambda: self._on_navigate_done(url, st, record_history))

        threading.Thread(target=worker, daemon=True).start()

    def _finish_busy(self) -> None:
        self._busy = False
        self._set_loading(False)
        if self._pending_url:
            nxt, self._pending_url = self._pending_url, None
            self.navigate(nxt)

    def _on_navigate_done(self, req_url: str, st: int, record_history: bool) -> None:
        if st != ATKCAT_OK:
            self.status_var.set(f"Błąd nawigacji (kod {st}): {req_url[:80]}")
            self._show_error(req_url, st)
            self._finish_busy()
            return

        final_url = self._get_c_string(self.api.lib.atkcat_view_get_url) or req_url
        self.url_var.set(final_url)

        if record_history:
            self.history = self.history[: self.history_idx + 1]
            self.history.append(final_url)
            self.history_idx = len(self.history) - 1

        self._update_title()
        self.render_view()
        self.status_var.set(f"Załadowano: {final_url[:100]}")
        self._update_nav_buttons()
        self._finish_busy()

    def reload(self) -> None:
        if self._busy:
            return
        self._busy = True
        self.status_var.set("Odświeżanie…")
        self._set_loading(True)

        def worker() -> None:
            with self._lock:
                st = self.api.lib.atkcat_view_reload(self.engine, self.view_id)
            self._post(lambda: self._on_reload_done(st))

        threading.Thread(target=worker, daemon=True).start()

    def _on_reload_done(self, st: int) -> None:
        if st == ATKCAT_OK:
            self._update_title()
            self.render_view()
            self.status_var.set("Odświeżono")
        else:
            self.status_var.set(f"Błąd odświeżania (kod {st})")
        self._finish_busy()

    def go_back(self) -> None:
        if self.history_idx > 0 and not self._busy:
            self.history_idx -= 1
            self.navigate(self.history[self.history_idx], record_history=False)

    def go_forward(self) -> None:
        if self.history_idx + 1 < len(self.history) and not self._busy:
            self.history_idx += 1
            self.navigate(self.history[self.history_idx], record_history=False)

    def _show_error(self, url: str, code: int) -> None:
        """Ekran błędu rysowany na canvasie (nie dotyka silnika)."""
        self.canvas.delete("all")
        w = max(self.canvas.winfo_width(), 200)
        h = max(self.canvas.winfo_height(), 200)
        cx, cy = w // 2, h // 2 - 20
        self.canvas.create_text(cx, cy - 50, text="⚠", font=("TkDefaultFont", 40),
                                fill=C["danger"])
        self.canvas.create_text(cx, cy + 10, text="Nie można załadować strony",
                                font=("TkDefaultFont", 18, "bold"), fill=C["text"])
        self.canvas.create_text(cx, cy + 45, text=url[:90], font=("TkDefaultFont", 10),
                                fill=C["muted"])
        self.canvas.create_text(cx, cy + 70, text=f"Kod błędu silnika: {code}",
                                font=("TkDefaultFont", 10), fill=C["muted"])
        self.canvas.create_text(cx, cy + 100, text="Sprawdź adres lub połączenie i spróbuj ponownie (F5).",
                                font=("TkDefaultFont", 10), fill=C["muted"])

    # ------------------------------------------------------------- Pomocnicze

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

    # ----------------------------------------------------------- Zdarzenia

    def on_resize(self, event: tk.Event) -> None:
        w = max(1, int(event.width))
        h = max(1, int(event.height))
        if (w, h) == self._last_size:
            return
        self._last_size = (w, h)
        self.size_var.set(f"{w}×{h}")
        if self._resize_after_id is not None:
            self.root.after_cancel(self._resize_after_id)
        self._resize_after_id = self.root.after(40, lambda: self._apply_resize(w, h))

    def _apply_resize(self, w: int, h: int) -> None:
        self._resize_after_id = None
        if self._busy:  # spróbuj ponownie, gdy silnik skończy
            self._resize_after_id = self.root.after(80, lambda: self._apply_resize(w, h))
            return
        with self._lock:
            st = self.api.lib.atkcat_view_resize(self.engine, self.view_id, w, h)
        if st == ATKCAT_OK:
            self.render_view()

    def _tick_loop(self) -> None:
        if not self._busy and self.engine and self.view_id:
            repainted = ctypes.c_bool(False)
            if self._lock.acquire(blocking=False):
                try:
                    self.api.lib.atkcat_view_tick(
                        self.engine, self.view_id, ctypes.byref(repainted)
                    )
                finally:
                    self._lock.release()
                if repainted.value:
                    self.render_view()
        self.root.after(33, self._tick_loop)

    def on_mouse_move(self, event: tk.Event) -> None:
        if self._busy:
            return
        cur = ctypes.c_uint8(0)
        if self._lock.acquire(blocking=False):
            try:
                self.api.lib.atkcat_view_dispatch_mouse(
                    self.engine, self.view_id, 0, 0, float(event.x), float(event.y)
                )
                self.api.lib.atkcat_view_cursor_at(
                    self.engine, self.view_id, float(event.x), float(event.y), ctypes.byref(cur)
                )
            finally:
                self._lock.release()
            cursor_name = {0: "arrow", 1: "hand2", 2: "xterm"}.get(cur.value, "arrow")
            self.canvas.config(cursor=cursor_name)
            self.render_view()

    def _take_url(self, out_url: ctypes.c_void_p) -> str | None:
        if not out_url.value:
            return None
        try:
            raw = ctypes.cast(out_url.value, ctypes.c_char_p).value
            return raw.decode("utf-8", "replace") if raw else None
        finally:
            self.api.lib.atkcat_string_free(out_url.value)

    def on_mouse_click(self, event: tk.Event) -> None:
        self.canvas.focus_set()
        if self._busy:
            return
        self._busy = True
        self._set_loading(True)
        x, y = float(event.x), float(event.y)

        def worker() -> None:
            out_url = ctypes.c_void_p(0)
            with self._lock:
                st = self.api.lib.atkcat_view_click(
                    self.engine, self.view_id, x, y, ctypes.byref(out_url)
                )
            navigated = self._take_url(out_url)
            self._post(lambda: self._on_click_done(st, navigated))

        threading.Thread(target=worker, daemon=True).start()

    def _on_click_done(self, st: int, navigated: str | None) -> None:
        if st == ATKCAT_OK and navigated:
            final_url = self._get_c_string(self.api.lib.atkcat_view_get_url) or navigated
            self.url_var.set(final_url)
            self.history = self.history[: self.history_idx + 1]
            self.history.append(final_url)
            self.history_idx = len(self.history) - 1
            self._update_title()
            self.render_view()
            self.status_var.set(f"Załadowano: {final_url[:100]}")
            self._update_nav_buttons()
        elif st == ATKCAT_OK:
            self.render_view()  # np. fokus na <input> — pokaż kursor
        self._finish_busy()

    def on_canvas_key(self, event: tk.Event) -> None:
        if self._busy:
            return
        scroll_keys = {"Up": 40.0, "Down": -40.0, "Prior": 300.0, "Next": -300.0,
                       "Home": 100000.0, "End": -100000.0}
        if event.keysym in scroll_keys:
            self.scroll_by(scroll_keys[event.keysym])
            return

        if event.keysym == "BackSpace":
            key_code, text_bytes = 8, None
        elif event.keysym in ("Return", "KP_Enter"):
            key_code, text_bytes = 13, None
        elif event.char and len(event.char) == 1 and ord(event.char) >= 32:
            key_code, text_bytes = ord(event.char), event.char.encode("utf-8")
        else:
            return

        if key_code == 13:
            self._busy = True
            self._set_loading(True)

            def worker() -> None:
                out_url = ctypes.c_void_p(0)
                with self._lock:
                    st = self.api.lib.atkcat_view_dispatch_key_text(
                        self.engine, self.view_id, 13, None, True, ctypes.byref(out_url)
                    )
                navigated = self._take_url(out_url)
                self._post(lambda: self._on_click_done(st, navigated))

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

    # ------------------------------------------------------------- Render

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
        self._closing = True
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
        api.lib.atkcat_view_navigate(eng, vid, SMOKE_URL.encode("utf-8"))
        px = ctypes.POINTER(ctypes.c_uint8)()
        w, h = ctypes.c_uint32(0), ctypes.c_uint32(0)
        api.lib.atkcat_view_render(eng, vid, ctypes.byref(px), ctypes.byref(w), ctypes.byref(h))
        print(f"Python C-ABI smoke OK: {w.value}x{h.value} from {lib_path.name}")
        api.lib.atkcat_view_destroy(eng, vid)
        api.lib.atkcat_engine_destroy(eng)
        return 0

    enable_high_dpi()
    root = tk.Tk()
    AtkcatBrowserApp(root, api)
    root.mainloop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())