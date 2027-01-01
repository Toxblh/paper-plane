# Navigation: back, search, profile

What a page change costs, where the cost comes from, and what was done about
it. All numbers here are from the Mac (demo mode, 432×889, GTK 4.24.2 with
patches 0002–0022 built for measuring). The Mac's times are noise for this
question, a visited CSS node costs about 0.4 µs there, so the measure is the
count: nodes visited, styles computed, rows made per action. The counts carry
over to the phone; the times have to be taken there.

## The count before

One action, all its frames together:

| action | CSS nodes visited | styles computed |
| --- | --- | --- |
| back from a chat | 9 400–13 900 | 3–40 |
| open a chat already built | 10 000–12 200 | 11–18 |
| open the search (second time) | 10 100–12 500 | 510–590 |
| close the search | 10 700–13 800 | 55–100 |
| first letter in the search | 1 800–2 100 | 830–1 230 |
| open the profile | 7 400–12 400 | 820–930 |
| close the profile | 3 300–7 000 | 35–65 |

The window has 1 870–2 070 visible CSS nodes, so a back walks the whole
window five to seven times and computes almost nothing.

## Why a page change walks the window

`AdwNavigationView` keeps its pages as siblings and changes their order at
every transition: the shield is inserted, and the page shown is moved to the
end when the transition is done. `gtk_css_node_reposition` answers a changed
place with sibling and position flags on the node and its neighbours, and
with an invalidation of the next sibling that carries no flags at all, which
GTK reads as "everything". `gtk_css_node_invalidate` then marks the whole
subtree and every later sibling with its subtree at once, and validation
visits each of them to find that its style does not depend on the change.

A census of the change flags of the styles in the window
(`PP_GTK_MASK_CENSUS` in the measuring build) says how little can depend on
it: 0–37 nodes have a style that a place or a sibling of an ancestor can
reach (50–62 nodes on the paths to them), and 700–726 nodes depend on a state
of an ancestor (about 800 with the paths).

So the bound for a place change is under 100 visits per validation, and for
a state change of the window about 800.

## 0023: a change stops where nothing can tell

`build-aux/patches/gtk/0023-css-changes-stop-where-nothing-can-tell.patch`.
In the build since the tenth round of `docs/perf-scroll-frame.md`, which has
the phone's numbers, GTK's suite and the style check for it and for 0024.

Each node keeps the union of the change flags of the styles below it. A
change is marked on the node alone and handed down during validation, and it
is not handed to a child when neither the child's style nor any below it has
one of its bits. The flagless invalidation of the next sibling is gone. The
style cache of a parent, which was safe only because every child was looked
up again, is dropped when something changed at or above the parent after it
was filled.

Measured, nodes visited per action, old code → 0023 (`PP_GTK_PATCHES_OFF=0023`
on the same build; styles computed stay the same):

| action | off | on |
| --- | --- | --- |
| back | 9 400–13 900 | 540–960 |
| open a chat already built | 10 000–12 200 | 600–960 |
| open the search | 10 100–12 500 | 650–1 700 |
| close the search | 10 700–13 800 | 550–1 500 |
| first letter | 1 800–2 100 | 600–760 |
| open the profile | 7 400–12 400 | 1 300–2 900 |
| close the profile | 3 300–7 000 | 550–1 200 |

One validation now visits 120–160 nodes; 77–126 of them are the nodes that
depend on an ancestor's state, which is the part the bound of "under 100"
did not count. The prediction held for the place change and missed the state
changes that travel with it (focus, `:backdrop`-like flags of the pages).

Checks: `PP_GTK_STYLE_CHECK=2` computes every visible node's style afresh
after each validation and compares it with the kept one. Through open/back ×3,
search ×2, profile ×2 the patched run differs from a fresh computation only
in `revealer.top-bar` (one property), and the old code differs in the same
node in the same way, so nothing new. The GTK suites css, reftest, gtk, a11y
and focus (599 tests) give the same results with the patch on and off, apart
from `gtk:flowbox`, which fails on this Mac in both when run alone. Not run:
the suites on Linux, anything with Vulkan or touch.

What it does not change: the time on the Mac (no difference outside the
noise), and the styles that are really computed.

## Search rows

The search list got a new model at every letter and GtkListView made every
row again: 31–96 rows per letter, each an avatar, labels and a box, 830–2 100
styles.

Two things were tried in the app, and neither reaches the bound alone:

1. A permanent model that is spliced to the new results. No gain: GtkListView
   keeps a row widget only for the same item; for a new item it makes a row
   and destroys the old one.
2. A permanent model of places (`search/slot.rs`): the list holds `Slot`
   objects that stay, and a result is put into a place, so the row of a
   place stays and only shows another item. Results arriving in one turn are
   shown once, between frames; a list that does not fill its view yet gets
   only as many places as fit, the rest after the layout. This is in the
   tree, with `PAPER_PLANE_KEEP_OFF=search-rows` as its switch and
   `keep.search-rows.hit/.miss` as counters. It halves the work of opening
   the search a second time (510–590 → 200–400 styles) and of a letter whose
   list keeps its length, but the list still shrinks and grows between
   queries, and each row that goes is destroyed.

The rest needs GTK:
`build-aux/patches/gtk/0024-list-keep-released-rows.patch` keeps up
to 48 released row widgets, hidden, and gives them to the next rows. With it
and the places, rows made per letter:

| step | rows made, old | with 0024 | styles computed, old | with 0024 |
| --- | --- | --- | --- | --- |
| first letter after start | 48 | 24 | 1 059 | 739 |
| second letter | 62 | 0 | 1 493 | 484 |
| letter after reopening | 31 | 0 | 731 | 304 |
| next letter | 96 | 0 | 2 112 | 777 |

The bound was "about 15 rows rebound, none made, under 200 styles". Rows
made: reached after the first letter. Styles: not reached. A hidden widget
has no style, so showing a kept row computes its styles again (from the
cache, but each node is looked up), and the layout of the letter's frame is
still 4–9 ms on the Mac. The next shape is the one the chat list has
(`sidebar/canvas_list.rs`): rows that are never hidden, only given other
content and another place. That is a rewrite of the search list, not done
here.

The screenshots of the results with everything on and everything off are
the same picture.

## Not done

- Profile: it is built again at every open (820–930 styles computed, open 1
  and open 2 alike). Nothing was changed.
- Start-up: not taken apart. First frame 0.9–1.5 s on the Mac in demo mode.
- Picker, archive, Preferences, media viewer, folder swipe: not measured.

## For the phone

- `PP_GTK_STYLE_COUNT` with `PP_GTK_PATCHES_OFF=0023` and without: visits and
  frame times of back, search open and close, open of a built chat.
- `PP_GTK_STYLE_CHECK=1` for a session: any line that is not the
  `revealer.top-bar` one is a wrong style.
- Taps: 0023 also cuts the walk of `:active` and of the focus chain; watch
  pressed and focused looks.
- Search letters with `PAPER_PLANE_KEEP_OFF=search-rows` and without, and
  with `PP_GTK_PATCHES_OFF=0024`; `PP_GTK_ROW_POOL=50` prints rows taken and
  made. Scroll the results far and back, open a result, rotate.
