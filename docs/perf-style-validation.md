# What a touch costs in style validation

Measured on the touch rig ([dev-touch-rig.md](dev-touch-rig.md)) with GTK
4.24.2, read against its source (`gtk/gtkcssnode.c`, `gtkcssstaticstyle.c`,
`gtkcssselector.c`, `gtkwindow.c`, `gtkmain.c`). The numbers are from a laptop
core; a phone core is several times slower.

## How GTK restyles

- `gtk_css_node_invalidate_style` marks the whole subtree of the changed
  node, and its following siblings with theirs. The next frame's
  `gtk_css_node_validate` (update phase) visits every marked node whose
  `visible` is set. There is no "this change cannot matter below": a state
  or class change of the window is a walk over every CSS node of the window,
  whatever the style sheets say. About 0.2 µs per node visited.
- What the walk does at each node depends on the change. A class, name or id
  change of an ancestor is a "radical" change: every descendant's style is
  computed anew, whatever selectors exist. So the shape of `window.touch …`
  or `window:not(.touch) …` rules is irrelevant; only how often the class
  flips matters. A state change of an ancestor (`:hover`, `:active`,
  `:focus-within`, `:backdrop`) recomputes a node only if the node's change
  mask has "parent state" in it, about 3 µs per node recomputed.
- A touch changes the window's state by itself. `gtk_window_set_pointer_focus_grab`
  makes the touched widget and every ancestor up to the window `:active` on
  touch-down and takes it back on the lift; the focus moving flips
  `:focus-within` on the same chain; a pointer crossing takes `:hover` from
  the chain and gives it again. An app cannot stop this. So two full walks
  per tap are a given, and the app's levers are how many nodes are visible
  and how many of them are recomputed.
- A change mask is too wide for most widgets that are created during layout
  (list rows, everything made on demand). Their style is first computed by
  `gtk_css_node_get_style` outside validation, without the Bloom filter of
  ancestors, so every rule whose last compound matches counts, whatever its
  ancestors: a plain `row` gets "parent state" from libadwaita's
  `row.expander:checked list.nested > row:last-child`, a plain `widget` or
  `box` from `… banner > revealer > widget` and `columnview > header >
  button:active > box`. And `gtk_css_node_create_style` then keeps that mask
  for every later recomputation unless the change is a radical one. So such
  nodes are recomputed on every touch, forever. In the 2000-message chat
  that is all 114 history rows and some 30 other nodes at every lift.

## What the app does about it

- The `touch` class is on the window from the start on a touch-only seat,
  with `narrow` and `low-gfx` (`src/ui/touch_mode.rs`, `src/ui/window.rs`),
  so no class of the window changes after the first frame, where each change
  was a full recomputation (35–38 ms each at startup, three of them).
- Parts of the window that are not mapped are made invisible
  (`src/ui/style_scope.rs`, used in `src/ui/session/mod.rs`): the chat list
  behind an open chat, the chat behind the chat list, the closed emoji and
  sticker panel (2150 nodes by itself). With the long chat open the walk
  goes over about 1400 nodes instead of 4400–5200.

## What is left, and a GTK patch for it

Per tap in the long chat, style validation alone (instrumented GTK): 0.25 ms
at touch-down, 0.8 ms at the lift, of which 0.4 ms is the recomputation of
the 114 rows described above. One line in GTK takes that away:

```diff
--- a/gtk/gtkcssnode.c
+++ b/gtk/gtkcssnode.c
@@ gtk_css_node_create_style
-  if (change & GTK_CSS_CHANGE_NEEDS_RECOMPUTE)
+  if ((change & GTK_CSS_CHANGE_NEEDS_RECOMPUTE) || filter != NULL)
     {
       /* Need to recompute the change flags */
       style_change = 0;
```

With a filter at hand (that is, inside validation) the mask is computed
again, this time with the ancestors taken into account, so a node with a
too-wide mask is recomputed once more and then left alone. Measured in a
scratch build of GTK with exactly this change: the lift goes from 0.8 ms and
140 nodes recomputed to 0.3 ms and 7; chat open and back navigation lose about
40 % of their validation time. It is now
`build-aux/patches/gtk/0005-css-recompute-change-flags-in-validation.patch`
(with a switch, `PP_GTK_PATCHES_OFF=0005`) and part of the phone's patched
GTK. GTK's own test suite gives the same result for every test with and
without it (see `build-aux/patches/README.md`). On the phone it was measured
only in a scroll, where it changes nothing, as expected: no state of an
ancestor changes while the list moves. Its effect per touch has still been
seen on the rig only.

Without the patch the same could be had from the app by making GTK
recompute a row's style once after it was created (a class added to the row
one frame later), at the cost of styling every new row twice.

Other things that walk or recompute the whole window, not changed:

- `:backdrop` reaches every widget when the window loses or gains focus
  (GTK sets the flag on all of them). Once per focus change.
- The `custom-wallpaper` class on the chat history recomputes the history's
  subtree when a chat with another kind of background is opened.
- The emoji and sticker panel is built with the session although it is
  closed. It no longer costs anything per touch, but it is most of the
  style work at startup; building it on first use would take that away.
- The settings-driven CSS provider (`appearance_css`) is reloaded only when
  a setting changes.
