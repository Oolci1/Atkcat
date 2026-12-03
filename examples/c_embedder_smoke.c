#include <stdio.h>
#include "atkcat.h"

int main(void) {
    AtkcatEngine *engine = atkcat_engine_create(NULL);
    if (!engine) {
        fprintf(stderr, "Failed to create AtkcatEngine\n");
        return 1;
    }

    uint64_t view_id = 0;
    AtkcatWindowHandle win = { ATKCAT_WINDOW_HEADLESS, 0, 0 };
    if (atkcat_view_create(engine, 640, 480, win, &view_id) != ATKCAT_OK) {
        fprintf(stderr, "Failed to create view\n");
        atkcat_engine_destroy(engine);
        return 1;
    }

    const char *url =
        "data:text/html,<html><head><title>Atkcat C Embedder</title>"
        "<style>body{margin:0;background:#1e293b;color:#f8fafc}</style></head>"
        "<body><h1 id='h'>Hello</h1><script>"
        "const h = document.getElementById('h'); h.textContent = 'Embedded OK';"
        "</script></body></html>";

    if (atkcat_view_navigate(engine, view_id, url) != ATKCAT_OK) {
        fprintf(stderr, "Navigation failed\n");
        atkcat_engine_destroy(engine);
        return 1;
    }

    char *title = atkcat_view_get_title(engine, view_id);
    printf("Title: %s\n", title ? title : "(null)");
    atkcat_string_free(title);

    const uint8_t *pixels = NULL;
    uint32_t w = 0, h = 0;
    if (atkcat_view_render(engine, view_id, &pixels, &w, &h) != ATKCAT_OK) {
        fprintf(stderr, "Render failed\n");
        atkcat_engine_destroy(engine);
        return 1;
    }

    printf("Rendered %ux%u RGBA8888 (first pixel: %u,%u,%u,%u)\n",
           w, h, pixels[0], pixels[1], pixels[2], pixels[3]);

    atkcat_view_destroy(engine, view_id);
    atkcat_engine_destroy(engine);
    return 0;
}
