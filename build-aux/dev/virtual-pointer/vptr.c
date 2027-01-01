/* vptr W H cmd...: pointer input for a headless compositor through wlr-virtual-pointer.
 * Build (needs wayland-client and wayland-scanner):
 *   wayland-scanner client-header vp.xml vp-client.h && wayland-scanner private-code vp.xml vp.c
 *   cc -o vptr vptr.c vp.c $(pkg-config --cflags --libs wayland-client)
 * Run with WAYLAND_DISPLAY of that compositor; `dev-drive.sh click where:LABEL` gives a widget's place.
 * tap X Y | rtap X Y (secondary button) | press X Y MS | drag X1 Y1 X2 Y2 MS | sleep MS   (X, Y in output pixels of W x H) */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include "vp-client.h"
static struct zwlr_virtual_pointer_manager_v1 *mgr; static struct wl_seat *seat; static struct wl_display *dpy;
static struct zwlr_virtual_pointer_v1 *p; static unsigned W, H;
static void global(void *d, struct wl_registry *r, uint32_t name, const char *iface, uint32_t v) {
  if (!strcmp(iface, "zwlr_virtual_pointer_manager_v1")) mgr = wl_registry_bind(r, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
  else if (!strcmp(iface, "wl_seat") && !seat) seat = wl_registry_bind(r, name, &wl_seat_interface, 1);
}
static void gone(void *d, struct wl_registry *r, uint32_t name) {}
static const struct wl_registry_listener listener = { global, gone };
static uint32_t now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000 + t.tv_nsec / 1000000; }
static void ms(int n) { wl_display_flush(dpy); usleep(n * 1000); }
static void at(int x, int y) { zwlr_virtual_pointer_v1_motion_absolute(p, now(), x, y, W, H); zwlr_virtual_pointer_v1_frame(p); }
static int button = 0x110;
static void btn(int down) { zwlr_virtual_pointer_v1_button(p, now(), button, down); zwlr_virtual_pointer_v1_frame(p); }
int main(int argc, char **argv) {
  if (argc < 4) return 2;
  dpy = wl_display_connect(NULL); if (!dpy) { fprintf(stderr, "no display\n"); return 1; }
  struct wl_registry *reg = wl_display_get_registry(dpy); wl_registry_add_listener(reg, &listener, NULL); wl_display_roundtrip(dpy);
  if (!mgr) { fprintf(stderr, "no virtual pointer manager\n"); return 3; }
  p = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(mgr, seat); W = atoi(argv[1]); H = atoi(argv[2]);
  wl_display_roundtrip(dpy);
  for (int i = 3; i < argc; ) {
    if (!strcmp(argv[i], "tap")) { at(atoi(argv[i+1]), atoi(argv[i+2])); ms(30); btn(1); ms(60); btn(0); ms(30); i += 3; }
    else if (!strcmp(argv[i], "rtap")) { button = 0x111; at(atoi(argv[i+1]), atoi(argv[i+2])); ms(30); btn(1); ms(60); btn(0); ms(30); button = 0x110; i += 3; }
    else if (!strcmp(argv[i], "press")) { at(atoi(argv[i+1]), atoi(argv[i+2])); ms(30); btn(1); ms(atoi(argv[i+3])); btn(0); ms(30); i += 4; }
    else if (!strcmp(argv[i], "drag")) { int x1 = atoi(argv[i+1]), y1 = atoi(argv[i+2]), x2 = atoi(argv[i+3]), y2 = atoi(argv[i+4]), t = atoi(argv[i+5]), n = t / 8 + 1;
      at(x1, y1); ms(30); btn(1); ms(16); for (int k = 1; k <= n; k++) { at(x1 + (x2 - x1) * k / n, y1 + (y2 - y1) * k / n); ms(8); } btn(0); ms(30); i += 6; }
    else if (!strcmp(argv[i], "sleep")) { ms(atoi(argv[i+1])); i += 2; }
    else return 2;
  }
  wl_display_roundtrip(dpy); return 0;
}
