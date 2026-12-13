#ifndef ATKCAT_H
#define ATKCAT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AtkcatEngine AtkcatEngine;

typedef enum AtkcatStatus {
    ATKCAT_OK = 0,
    ATKCAT_INVALID_ARGUMENT = 1,
    ATKCAT_VIEW_NOT_FOUND = 2,
    ATKCAT_NETWORK_ERROR = 3,
} AtkcatStatus;

typedef enum AtkcatWindowKind {
    ATKCAT_WINDOW_HEADLESS = 0,
    ATKCAT_WINDOW_WIN32 = 1,
    ATKCAT_WINDOW_X11 = 2,
    ATKCAT_WINDOW_WAYLAND = 3,
} AtkcatWindowKind;

typedef struct AtkcatWindowHandle {
    AtkcatWindowKind kind;
    uintptr_t handle_a; /* HWND on Win32, Display* on X11, wl_display* on Wayland */
    uint64_t handle_b;  /* 0 on Win32, Window on X11, wl_surface* on Wayland */
} AtkcatWindowHandle;

AtkcatEngine *atkcat_engine_create(const char *user_agent);
void atkcat_engine_destroy(AtkcatEngine *engine);

AtkcatStatus atkcat_view_create(
    AtkcatEngine *engine,
    uint32_t width,
    uint32_t height,
    AtkcatWindowHandle window,
    uint64_t *out_view_id
);
AtkcatStatus atkcat_view_destroy(AtkcatEngine *engine, uint64_t view_id);
AtkcatStatus atkcat_view_resize(AtkcatEngine *engine, uint64_t view_id, uint32_t width, uint32_t height);

AtkcatStatus atkcat_view_navigate(AtkcatEngine *engine, uint64_t view_id, const char *url);
AtkcatStatus atkcat_view_reload(AtkcatEngine *engine, uint64_t view_id);
AtkcatStatus atkcat_view_stop(AtkcatEngine *engine, uint64_t view_id);

char *atkcat_view_get_title(AtkcatEngine *engine, uint64_t view_id);
char *atkcat_view_get_url(AtkcatEngine *engine, uint64_t view_id);
void atkcat_string_free(char *s);

AtkcatStatus atkcat_view_click(
    AtkcatEngine *engine,
    uint64_t view_id,
    float x,
    float y,
    char **out_url
);
AtkcatStatus atkcat_view_cursor_at(
    AtkcatEngine *engine,
    uint64_t view_id,
    float x,
    float y,
    uint8_t *out_cursor
);
AtkcatStatus atkcat_view_dispatch_key_text(
    AtkcatEngine *engine,
    uint64_t view_id,
    uint32_t key_code,
    const char *text,
    bool pressed,
    char **out_url
);

AtkcatStatus atkcat_view_dispatch_mouse(
    AtkcatEngine *engine,
    uint64_t view_id,
    uint8_t kind,
    uint8_t button,
    float x,
    float y
);
AtkcatStatus atkcat_view_dispatch_wheel(
    AtkcatEngine *engine,
    uint64_t view_id,
    float delta_x,
    float delta_y
);
AtkcatStatus atkcat_view_dispatch_key(
    AtkcatEngine *engine,
    uint64_t view_id,
    uint32_t key_code,
    bool pressed
);
AtkcatStatus atkcat_view_set_focus(AtkcatEngine *engine, uint64_t view_id, bool focused);

/* Advances JS timers / rAF callbacks and sets *out_repainted if the DOM/framebuffer changed. */
AtkcatStatus atkcat_view_tick(AtkcatEngine *engine, uint64_t view_id, bool *out_repainted);

/* Renders the view into an RGBA8888 buffer owned by the view until next render/resize/destroy. */
AtkcatStatus atkcat_view_render(
    AtkcatEngine *engine,
    uint64_t view_id,
    const uint8_t **out_pixels,
    uint32_t *out_width,
    uint32_t *out_height
);

#ifdef __cplusplus
}
#endif

#endif /* ATKCAT_H */
