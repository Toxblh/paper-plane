/* What a frame costs: a window that redraws every frame.
 * floor SCENE N SECONDS; scenes: dot colour tex rows text bubbles rowsclip */
#include <gtk/gtk.h>
#include <stdlib.h>
#include <string.h>

static const char *scene = "dot";
static int count = 1;
static double offset = 0;
static GdkTexture *textures[64];
static PangoLayout *layouts[64];
static gint64 update_time;
static GArray *work;

#define FLOOR_TYPE_VIEW (floor_view_get_type ())
G_DECLARE_FINAL_TYPE (FloorView, floor_view, FLOOR, VIEW, GtkWidget)
struct _FloorView { GtkWidget parent; };
G_DEFINE_TYPE (FloorView, floor_view, GTK_TYPE_WIDGET)

static GdkTexture *
make_texture (int width, int height, guint seed)
{
  gsize size = (gsize) width * height * 4;
  guchar *data = g_malloc (size);
  GBytes *bytes;
  GdkTexture *texture;
  for (int y = 0; y < height; y++)
    for (int x = 0; x < width; x++)
      {
        guchar *p = data + ((gsize) y * width + x) * 4;
        p[0] = (x + seed * 37) & 0xff; p[1] = (y * 2 + seed * 91) & 0xff; p[2] = ((x ^ y) + seed) & 0xff; p[3] = 0xff;
      }
  bytes = g_bytes_new_take (data, size);
  texture = gdk_memory_texture_new (width, height, GDK_MEMORY_R8G8B8X8, bytes, (gsize) width * 4);
  g_bytes_unref (bytes);
  return texture;
}

static void
floor_view_snapshot (GtkWidget *widget, GtkSnapshot *snapshot)
{
  float w = gtk_widget_get_width (widget), h = gtk_widget_get_height (widget);
  double scale = gdk_surface_get_scale (gtk_native_get_surface (gtk_widget_get_native (widget)));
  int step = (int) offset;
  GdkRGBA bg = { 0.93, 0.93, 0.95, 1 };

  if (g_str_equal (scene, "dot"))
    {
      gtk_snapshot_append_color (snapshot, &(GdkRGBA) { (step % 100) / 100.0, 0.3, 0.6, 1 }, &GRAPHENE_RECT_INIT (10, 10, 4, 4));
      return;
    }
  if (g_str_equal (scene, "colour"))
    {
      for (int i = 0; i < count; i++)
        gtk_snapshot_append_color (snapshot, &(GdkRGBA) { (step % 100) / 100.0, 0.3 + 0.1 * i, 0.6, i ? 0.5 : 1 }, &GRAPHENE_RECT_INIT (0, 0, w, h));
      return;
    }
  if (g_str_equal (scene, "tex"))
    {
      for (int i = 0; i < count; i++)
        {
          if (!textures[i])
            textures[i] = make_texture (w * scale, h * scale, i);
          gtk_snapshot_append_texture (snapshot, textures[i], &GRAPHENE_RECT_INIT (0, (step % 50) / scale, w, h));
        }
      return;
    }

  /* rows over a plain background, scrolled */
  gtk_snapshot_append_color (snapshot, &bg, &GRAPHENE_RECT_INIT (0, 0, w, h));
  {
    float row = h / count;
    float shift = fmod (offset / scale, row);
    for (int i = -1; i <= count; i++)
      {
        int k = ((i % 64) + 64) % 64;
        graphene_rect_t r = GRAPHENE_RECT_INIT (8, i * row + shift + 2, w - 16, row - 4);
        if (g_str_equal (scene, "rows") || g_str_equal (scene, "rowsclip"))
          {
            if (!textures[k])
              textures[k] = make_texture ((w - 16) * scale, (row - 4) * scale, k);
            if (g_str_equal (scene, "rowsclip"))
              {
                GskRoundedRect rr;
                gsk_rounded_rect_init_from_rect (&rr, &r, 12);
                gtk_snapshot_push_rounded_clip (snapshot, &rr);
                gtk_snapshot_append_texture (snapshot, textures[k], &r);
                gtk_snapshot_pop (snapshot);
              }
            else
              gtk_snapshot_append_texture (snapshot, textures[k], &r);
          }
        else
          {
            if (!layouts[k])
              {
                char *text = g_strdup_printf ("Row %d: the quick brown fox jumps over the lazy dog, and then once more over the fence and the hedge, to see what the frame costs", k);
                layouts[k] = gtk_widget_create_pango_layout (widget, text);
                pango_layout_set_width (layouts[k], (w - 40) * PANGO_SCALE);
                pango_layout_set_height (layouts[k], MAX (row - 12, 16) * PANGO_SCALE);
                pango_layout_set_ellipsize (layouts[k], PANGO_ELLIPSIZE_END);
                pango_layout_set_wrap (layouts[k], PANGO_WRAP_WORD_CHAR);
                g_free (text);
              }
            if (g_str_equal (scene, "bubbles"))
              {
                GskRoundedRect rr;
                gsk_rounded_rect_init_from_rect (&rr, &r, 12);
                gtk_snapshot_push_rounded_clip (snapshot, &rr);
                gtk_snapshot_append_color (snapshot, &(GdkRGBA) { 1, 1, 1, 1 }, &r);
                gtk_snapshot_pop (snapshot);
              }
            gtk_snapshot_save (snapshot);
            gtk_snapshot_translate (snapshot, &GRAPHENE_POINT_INIT (r.origin.x + 12, r.origin.y + 6));
            gtk_snapshot_append_layout (snapshot, layouts[k], &(GdkRGBA) { 0, 0, 0, 1 });
            gtk_snapshot_restore (snapshot);
          }
      }
  }
}

static void floor_view_class_init (FloorViewClass *klass) { GTK_WIDGET_CLASS (klass)->snapshot = floor_view_snapshot; }
static void floor_view_init (FloorView *self) {}

static gboolean
tick (GtkWidget *widget, GdkFrameClock *clock, gpointer data)
{
  offset += 8.0;
  gtk_widget_queue_draw (widget);
  return G_SOURCE_CONTINUE;
}

static void on_update (GdkFrameClock *clock, gpointer data) { update_time = g_get_monotonic_time (); }
static void on_after_paint (GdkFrameClock *clock, gpointer data)
{
  double ms = (g_get_monotonic_time () - update_time) / 1000.0;
  g_array_append_val (work, ms);
}

static int cmp (gconstpointer a, gconstpointer b) { double x = *(const double *) a, y = *(const double *) b; return x < y ? -1 : x > y; }

static gboolean
done (gpointer app)
{
  guint n = work->len, skip = MIN (n / 4, 60);
  GArray *w = g_array_new (FALSE, FALSE, sizeof (double));
  int over4 = 0;
  g_array_append_vals (w, &g_array_index (work, double, skip), n - skip);
  for (guint i = 0; i < w->len; i++) over4 += g_array_index (w, double, i) > 4.0;
  g_array_sort (w, cmp);
  if (w->len)
    g_print ("floor scene=%s n=%d frames=%u work_ms p50=%.2f p95=%.2f max=%.2f over4=%d\n", scene, count, w->len,
             g_array_index (w, double, w->len / 2), g_array_index (w, double, w->len * 95 / 100), g_array_index (w, double, w->len - 1), over4);
  g_application_quit (app);
  return G_SOURCE_REMOVE;
}

static void
on_realize (GtkWidget *window, gpointer data)
{
  GdkFrameClock *clock = gtk_widget_get_frame_clock (window);
  g_signal_connect (clock, "update", G_CALLBACK (on_update), NULL);
  g_signal_connect (clock, "after-paint", G_CALLBACK (on_after_paint), NULL);
}

static void
activate (GtkApplication *app, gpointer seconds)
{
  GtkWidget *window = gtk_application_window_new (app);
  GtkWidget *view = g_object_new (FLOOR_TYPE_VIEW, NULL);
  gtk_window_set_decorated (GTK_WINDOW (window), FALSE);
  gtk_window_set_child (GTK_WINDOW (window), view);
  gtk_window_fullscreen (GTK_WINDOW (window));
  g_signal_connect (window, "realize", G_CALLBACK (on_realize), NULL);
  gtk_widget_add_tick_callback (view, tick, NULL, NULL);
  gtk_window_present (GTK_WINDOW (window));
  g_timeout_add_seconds (GPOINTER_TO_INT (seconds), done, app);
}

int
main (int argc, char **argv)
{
  GtkApplication *app = gtk_application_new ("io.github.toxblh.StrizhFloor", G_APPLICATION_NON_UNIQUE);
  int seconds = 6;
  if (argc > 1) scene = argv[1];
  if (argc > 2) count = CLAMP (atoi (argv[2]), 1, 64);
  if (argc > 3) seconds = atoi (argv[3]);
  work = g_array_new (FALSE, FALSE, sizeof (double));
  g_signal_connect (app, "activate", G_CALLBACK (activate), GINT_TO_POINTER (seconds));
  return g_application_run (G_APPLICATION (app), 1, argv);
}
