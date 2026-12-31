# Media viewer (gallery): official behaviour and our gaps

Audit date: 2026-12-30. Read-only audit; no source was changed.

## Sources and conventions

- **Android** = DrKLO/Telegram. Paths are relative to
  `TMessagesProj/src/main/java/org/telegram/`. `PV` = `ui/PhotoViewer.java`.
  Numbers after a colon are line numbers in the checkout that was read.
  `dp` equals one logical pixel of ours.
- **iOS** = Telegram-iOS, `submodules/GalleryUI/Sources/`.
- **Ours** = `src/ui/session/content/media_viewer.{rs,blp}`,
  `src/ui/session/content/media/zoom_picture.rs`, `src/utils/viewer_math.rs`,
  `data/resources/style.css` (`.image-viewer …`). Verified by reading the code
  and by running the demo build at 432×889 (chat "Picture News": a video, an
  album photo, the More menu, a zoomed photo; profile → Shared Media grid).
- "not verified" = the reference code for that point was not read in this
  pass; "inferred" = derived from what was read, not from an explicit constant.
- Effort: S ≤ 1 day, M = a few days, L = a week or more / needs new
  infrastructure.

## 1. Opening and closing

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| Open transition | Shared-element zoom: a `ClippingImageView` (`animatingImageView`, PV:896, 4858) starts at the bubble thumb's rect, scale and corner radius (`setRadius(object.radius)`, PV:17790) and animates to the fitted rect; background alpha 0→255 and chrome alpha 0→1 run in the same set (PV:17985-17988), duration **200 ms** (PV:17992 region, `animatorSet.setDuration(200)`) | Same idea (`GalleryItemTransitionNode`) | Whole viewer fades in and scales 0.96→1 about the bottom-centre with a spring (damping 0.82, mass 1, stiffness 260; `media_viewer.rs` `animate_open`, `snapshot`). The picture does not start from the thumb | No shared-element transition; the picture "pops" in the middle instead of growing out of the tapped thumb | M |
| Close transition | Reverse zoom back to the thumb rect if it is still on screen, otherwise slide off by one screen height in the drag direction with background alpha →0, **200 ms** (PV `closePhoto`, 18243 ff.; `View.TRANSLATION_Y, translationY >= 0 ? h : -h`) | Same idea | `close()` hides the widget at once (`set_visible(false)`), no animation | No close animation at all | S (fade) / M (zoom to thumb) |
| Drag to dismiss: start | One finger, zoom = 1, vertical travel `dy >= dp(30)` and `dy / 2 > dx` starts `draggingDown`; works **both up and down** (PV:19316). The chrome hides when the drag starts (PV:19321-19322) | Vertical overscroll of the item scroll view, both directions | Recognised only when the drag **ends**: `dy >= 120` px and `dy > 1.5·|dx|`, **down only** (`viewer_math::classify_swipe`). Nothing moves while the finger is down (at zoom 1 `drag_update` does not pan) | The picture does not follow the finger; no upward dismiss; no feedback before release | M |
| Drag to dismiss: background fade | While dragging, background alpha = `max(127, 255·(1 − min(|ty|, W/4)/(W/4)))` (PV:19923-19924): fades to 50 % over a quarter of the container width | Background fades over 80 pt, chrome over 50 pt of travel (`GalleryControllerNode.swift`:598-599) | None | No fade | S once the drag is live |
| Drag to dismiss: release threshold | Closes when `|drag| > containerHeight / 6` (PV:19448); otherwise springs back with `animateTo(1, 0, 0)` in 250 ms (PV:19455, 19557). No velocity term on Android | Closes when `|velocity.y| > 1.0` or distance > `contentSize.height / 12` (`GalleryControllerNode.swift`:637-638) | 120 px fixed, no velocity, no spring back (nothing moved) | Threshold is fixed, not relative to the height (889/6 = 148 px on the large phone, 673/6 = 112 px on the small one); no flick dismissal | S |
| Back / Esc | System back closes | Swipe from edge / Done | `Esc` closes; a tap on the backdrop outside the picture closes (`connect_clicked`, `!on_image`) | Fine on desktop. On a phone the backdrop tap replaces the official "tap toggles chrome" (see §4) | — |

## 2. Paging between media

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| What is in the list | Opened from a chat: the chat's photos and videos, `sharedMediaType = MediaDataController.MEDIA_PHOTOVIDEO` (PV:14101). First page `loadMedia(dialogId, 50, …)` (PV:14545), then pages of 40 in either direction (PV:14871, 14880), 80 when opened from the media tab (PV:14899). Total from `getMediaCount` (PV:14578) | Same set | `searchChatMessages` with `SearchMessagesFilter::PhotoAndVideo`, page 40 (`GALLERY_PAGE`), around the opened message, more when ≤ 3 items remain on a side (`GALLERY_MARGIN`). Always the whole chat, also when opened from a topic or thread. GIFs get no gallery (`open()`: `reached_start = reached_end = true`) | Same content. Topic/thread scope is ignored (Android passes `topicId`). GIF (animation) messages cannot be paged | S (topic scope) |
| Order | Message order of the chat | Same | Ascending message id; swipe right / Left key = older | Same | — |
| Swipe gesture | Horizontal move starts when `|dy| + dp(12) < |dx|` at zoom 1 (PV:19335). The current page follows the finger; the neighbour page slides in with a `dp(30)` gap (PV:19520, 19965) and scales from 0.7 to 1 while it comes in (`scaleDiff = (1 − alpha)·0.3`, PV:19964). Pulling past the first/last item is damped ×1/3 (PV:19347-19348) | `GalleryPagerNode`, a paging scroll view with `pageGap = 20` (`GalleryControllerNode.swift`:91) | Recognised at drag end only: `|dx| >= 80` px and `|dx| > 1.5·|dy|`. The picture does not move during the gesture; the next item replaces the current one without any transition (`navigate` → `show_item`) | No interactive paging, no neighbour preview, no edge resistance. This is the largest difference in feel | L |
| Swipe commit threshold | Commits when the page moved more than `containerWidth / 3` **or** the fling velocity exceeds `dp(650)` per second (PV:19471, 19475); otherwise snaps back in 250 ms | UIScrollView paging | 80 px fixed, no velocity | A short quick flick under 80 px does nothing; a slow 80 px drag switches | S once paging is interactive |
| Tap on the screen edge to page | Optional (`SharedConfig.nextMediaTap`): a tap within `min(135 px, width/8)` of the left/right edge pages (PV:21011-21023) | Tap navigation on the edges (`disableTapNavigation` flag) | Two round arrow buttons (40×40 px, `.viewer-arrow`, 12 px from the edge, vertically centred) | Arrows cover the picture permanently and are under the 44 px touch minimum; the official clients have no visible arrows on a phone | S (hide arrows on touch, add edge taps) |
| Album members | Each album member is its own page; the album additionally gets the thumbnail strip (below) | Same | Each member is its own page (run: "Next" from the video lands on the first photo of the following album, date changes accordingly). The album caption shows only on the member that carries it | No sign that the item belongs to an album | — |
| Album thumbnail strip | `GroupedPhotosListView` at the bottom, strip height **68 dp** (PV:6103-6104); items **42×56 dp**, spacing **1 dp** (`ui/Components/GroupedPhotosListView.java`:89-91), the current item is drawn wider (up to 2× width, :689) with 8 dp padding (:690); tapping or dragging the strip pages | `GalleryThumbnailContainerNode` | None | Missing | M |
| Loading more | See first row; a spinner is not shown, the counter total comes from the server count | Same | Loads silently; arrows appear when a neighbour exists | OK | — |
| Counter | Title shows "N of M" via the animated count view (`R.string.Of`, PV:748; `countView.set(…)`, PV:14851-14855), hidden for sponsored and quick-reply media | `GalleryTitleView` | No counter for chat media. Only profile-photo galleries put "N of M" into the sender label (`show_plain_photo`) | Missing for chat media. Needs the total (`getChatMessageCount` with the same filter) and the position (`getChatMessagePosition`) | S–M |

## 3. Zoom, pan, rotate

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| Pinch zoom | Two fingers; scale follows the finger distance about the pinch centre (PV:19281-19283). On release, below 1 animates back to 1, above **3.0** animates back to 3.0 (PV:19406-19425). Elastic while the fingers are down | Scroll-view zoom; max = max(fill scale, 4× fit) (`ZoomableContentGalleryItemNode.swift`:211-212) | `GestureZoom`, anchor = bounding-box centre, hard clamp 1…**8** (`MIN_ZOOM`/`MAX_ZOOM`), no elasticity, no animation | Limit differs (8 vs 3); no rubber-band under 1 or over max. A pinch does not also pan (Android keeps the pinch centre under the fingers only in paint/sticker mode, so this matches for viewing) | S |
| Double tap | At zoom 1: animates to **3.0×** about the tap point, clamped to the pan limits, 250 ms; otherwise animates back to 1 (PV:21184-21200). Not on the centre play button (within `dp(40)`, PV:21181) | Zooms to the maximum scale about the tap point, back to fit otherwise (`ZoomableContentGalleryItemNode.swift`:87-100) | Jumps (no animation) to **2.5×** about the click point, or back to 1 (`DOUBLE_CLICK_ZOOM`). The first click of the pair still fires the single-click action: on a video it toggles playback, on the backdrop it closes the viewer (`GestureClick::released` handles `n_press == 1` immediately) | Level 2.5 vs 3; not animated; single-click side effect before the zoom | S |
| Pan while zoomed | One finger; beyond the edge the movement is divided by 3 (PV:19347-19361) and springs back on release (`animateTo`, 250 ms); fling with a scroller when zoomed (PV:20994-20999) | Scroll view bounce and deceleration | Hard clamp to the overflow (`clamp_pan`), no resistance, no inertia | No rubber-band, no fling | M |
| Zoom + swipe conflict | When zoomed, a horizontal drag pans; if it ends more than `W/3` past the edge (or faster than 650 dp/s at zoom 1 only) it pages (PV:19465-19479). Drag-to-dismiss only at zoom 1 (PV:19316) | Pager is disabled while zoomed in; edge overscroll hands over | When zoomed, swipes are ignored entirely (`drag_end` returns if `zoom > MIN_ZOOM`); paging needs the arrows, the keyboard, or zooming out first | Cannot leave a zoomed picture by swiping | S once paging is interactive |
| Mouse wheel | — | — | Wheel zooms about the pointer, ×1.1 per step (`scroll_zoom`) | Desktop addition, keep | — |
| Rotation | No rotate control when viewing (rotation exists only in the editor / sticker mode, PV:19278-19280) | None | Header button and `R`: 90° steps | Extra. On a phone it takes header space; move it into the menu | S |
| Zoom buttons | None | None | Two header buttons (zoom out / zoom in, ×1.25 per press) | Extra. Useless with touch, they crowd the header (five 34 px buttons = 200 of 432 px) | S (hide on touch) |

## 4. Single tap and chrome

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| Single tap | Toggles the whole chrome (action bar, caption, bottom bar, strip): `toggleActionBar(!isActionBarVisible, true)` (PV:21091-21092). A tap on the 100×100 dp centre toggles play/pause or starts the download when the progress button shows such a state (PV:21069-21086) | `toggleControlsVisibility()` (`ZoomableContentGalleryItemNode.swift`:81) | Tap on the picture: toggles playback for a video, nothing for a photo. Tap outside the picture: closes. The header, arrows, caption and controls can never be hidden | No immersive view: the caption pill and the arrows always cover the picture (see the zoomed capture, where the caption sits on the photo) | S–M |
| Chrome auto-hide during video | 3000 ms after playback starts or after the last interaction, 1000 ms when the user started it (PV:10239-10246, 10847) | Similar | Never | Missing | S |
| Chrome hides when a drag-dismiss starts | Yes (PV:19321-19322) | Fades with the distance | No | Missing | S |

## 5. Top bar and menu

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| Title | Sender name / chat title (`FilteredSearchView.createFromInfoString`, PV:14700); title 20 sp portrait, 18 sp landscape (`ui/ActionBar/ActionBar.java`:1622-1634) | Centered title view | `sender_label`, class `heading` (bold, default size), left-aligned | Similar | — |
| Subtitle | Date and time, `LocaleController.formatDateAudio(date, false)` (PV:14703); 14–16 sp | Date under the name | `date_label`, class `caption`, 70 % opacity; format "December 29, 07:04" | Format is not relative ("today at …", "yesterday at …") | S |
| Counter "N of M" | In the bar (§2) | In the title | Missing for chat media | — | see §2 |
| Back / close | Back arrow at the left | "Done"/back at the left | Close (×) button at the **right** end of the header, 34×34 px | Position differs; target under 44 px | S |
| Always-visible actions | Bar icons: delete (`gallery_menu_delete2`), masks, edit/draw (`gallery_menu_paint`), **forward/share** (`gallery_menu_send`, icon `msg_header_share`), video settings (quality/speed/loop/cast) (PV:5883-5894), then the ⋮ menu | Bottom bar: forward, delete, share | zoom out, zoom in, rotate, ⋮, close | No forward, no delete, no share anywhere in the viewer | M |
| ⋮ menu items | In order (PV:5994-6062): **Save to Gallery** (with a quality sub-page when the video has several qualities), Open in…, Minimize (PiP), Live captions, Show all media, Save to GIFs, **Show in chat**, Create sticker, **Reply**, Edit caption, Report (profile photo), **Share**, Show stickers, Set as main (profile photo), **Translate** / Hide translation, **Delete**, Stop download | Action sheet from the share button | `Save As…` (file chooser), `Copy Image`, `Open In…`, `Show in Chat` (`media_viewer.blp` `more_menu`) | Missing: one-tap save to Downloads/Pictures, share, forward, reply, delete, translate caption, show all media (jump to the shared-media grid), stop download, save to GIFs, set as main photo | M |
| Conditions | No forward/share/save when the chat or message has `noforwards`, in secret chats, or when the message self-destructs in under an hour (PV:14945-14958); delete only if `canDeleteMessage` (PV:14770-14772); edit caption if editable (PV:14775); translate if the caption is translatable (PV:14724-14763); show-in-chat / reply hidden for avatars (PV:14141-14153) | Same policy | `save-as` and `copy-image` are disabled when `!message.can_be_saved()`. **`open-external` is never disabled** (`media_viewer.rs` `show_item`; `actions::open_external` → `launch` has no check): a protected photo or video can be handed to another application | Protected-content leak through "Open In…" | S |
| Video settings | Speed slider 0.2×–3.0× with stops 0.5/1/1.5/2/2.5 (`ui/ActionBar/ActionBarMenuSlider.java`:561-562, PV:5901-5902), quality, loop (`gallery_menu_loop`), Chromecast | Speed and quality in the ⋯ menu | None. The file header states the reason: `GtkMediaStream` has no rate API | Missing; needs a direct GStreamer pipeline | L |
| QR scan, text recognition | Not found in `PhotoViewer.java` (not verified) | Recognised-text selection (`RecognizedTextSelectionNode.swift`) | None | Low priority | L |

## 6. Caption

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| Placement | Bottom, full width over a gradient, above the bottom bar / video controls; part of the chrome (hides with it) | Footer node above the toolbar | A rounded pill (`.viewer-caption`: padding 10×16, radius 14, background `rgba(22,22,22,0.86)`), centred, 12 px margins, above the video controls; always visible | Never hides; covers the lower part of tall photos | S (with §4) |
| Collapsed / expanded | Collapsed to a few lines; `CaptionScrollView` (PV:3862 ff., created at 16262) lets the caption be pulled up and scrolled, with a spring (stiffness 100, PV:3899) and a 12 dp fading edge (PV:3894) | Collapsed with "more", expands | `lines: 6`, `ellipsize: end`, not scrollable, not expandable (`media_viewer.blp` `caption_label`) | Long captions are cut for good — in the demo channel most captions exceed six lines at 432 px | M |
| Text size | 16 sp (PV:8950, inferred to be the caption text view) | 16 pt (inferred) | Default body, 11 pt = 14.7 px | −1.3 px | S |
| Links, mentions, hashtags | Clickable; URLs open with confirmation | Same | Markup with links; `passive_links::install` is called for the plain-photo gallery; label is `selectable` | Not verified that links in message captions activate; selection and tap compete on touch | S |
| Translate | Menu item toggles the translated caption (PV:14724-14763) | Same | None | Missing | M |
| Caption above media | Not found in the viewer code (not verified) | — | None | — | — |
| Edit caption | Menu item (`gallery_menu_edit_caption`) | — | None | Missing | M |

## 7. Video

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| Start of playback | Streams while downloading when `SharedConfig.streamMedia && canStreamVideo()` and the chat is not secret (PV:16594); playback starts as soon as there is data | Streams | **The whole file is downloaded first** (`show_video` doc comment; `with_local_file`). During that the viewer shows a progress bar and "0 bytes / 24.0 MB" over the thumbnail (run, 24 MB demo video) | A long video cannot be watched until it is fully on disk | L |
| Controls bar | Bottom bar 48 dp high (PV:9677): play/pause at the centre of the picture, current time, seek bar, duration, fullscreen/rotate button (48×48 dp, PV:9779) | Scrubber in the footer + play/±15 s buttons | A centred rounded bar: play (34×34), position, `GtkScale` (width 120 px under 500 px, 260 px above), duration, volume `ScaleButton` (34×34), fullscreen (34×34). At 432 px the seek bar is about 100 px of track (capture) | The seek bar is far too short to scrub with a finger; every target is 34 px | S–M |
| Scrubbing preview | Frame preview above the seek bar while dragging (`VideoSeekPreviewImage`, PV:9744-9764, placed 58 dp above the bottom) | Preview frames | None | Missing | L |
| Tap on video | Toggles the chrome; the centre button toggles play/pause | Same | Toggles play/pause anywhere on the picture | Different mapping; with no chrome toggle there is no way to watch without overlays | S |
| Double tap ±10 s | Left third −10 s, right third +10 s, only for videos longer than 15 s and while the controls are visible; shows the ripple with the accumulated time (PV:21123-21172) | Double tap seeks ±15 s (not verified) | Double tap zooms to 2.5× (and the first tap toggles playback) | Missing | S |
| Long press | After 300 ms (PV:19249) on a video longer than 8 s at scale ≤ 1.35: rewind/fast-forward while held; for videos over 180 s only the outer thirds react (PV:20963-20986). The speed-up factor itself was not read (not verified; the released builds show "2x") | Hold for 2× (`GalleryRateToastComponent`) | None | Missing; needs a rate API | L (same blocker as speed) |
| Playback speed | 0.2×–3.0× (see §5) | 0.5–2× | None | Missing | L |
| Mute / volume | Hardware volume keys; mute button only for GIF-like videos | Same | Volume popup button in the bar; in the run its icon showed "muted" although `volume` starts at 1.0 (cause not investigated) | Wrong initial icon; on a phone a volume slider is unnecessary (hardware keys) | S |
| PiP | Menu "Minimize" (`gallery_menu_pip`), `switchToPip()` (PV:9125) | PiP button | None | Missing | L |
| Fullscreen / rotation | Button rotates to landscape and back (`exitFullscreenButton`, PV:9773-9780) | Rotates with the device | `F`/`F11`/button toggles the **window** fullscreen | On a phone shell the window is already maximised, so the button does nothing useful; there is no content rotation for landscape video | M |
| Autoplay, loop | GIF-like videos loop; ordinary videos play once; a "loop" toggle in the video menu | Same | Video starts as soon as the file is local; GIFs loop muted | OK apart from streaming | — |
| Quality | Quality picker when the message has alternative qualities (PV:5894, 5994-5998) | Same | None (TDLib `alternative_videos` unused) | Missing | L |
| Pause when hidden | Pauses on background | Same | Pauses when the window is not looked at and resumes (`ui::activity::bind_animate`) | OK | — |

## 8. Other media kinds

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| GIF (animation) | Opens in the viewer, loops, "Save to GIFs" in the menu | Same | Opens, loops muted, no controls; no gallery; menu has no "Save to GIFs" | Minor | S |
| Round video | Plays in place in the chat (not in the gallery) | Same | Not handled by the viewer (`show_item` returns `false` for other content, which closes it) | OK | — |
| Live photo | Tap plays the motion (`centerImageIsLivePhoto`, PV:21071) | — | Not supported | Low priority | M |
| Spoiler media | Not read in this pass (not verified) | — | No spoiler handling in `media_viewer.rs` | To check when spoilers are revealed from the bubble | — |
| Self-destructing media | Separate viewer (`SecretMediaViewer`, not read; not verified) with a countdown; screenshots blocked | `SecretMediaPreviewController.swift` | Opened in the ordinary viewer; `openMessageContent` is sent so the timer starts; no countdown, no auto-close when the content expires, and the item can be reached again by paging | No timer UI, no auto-close | M |
| Paid media | `hasRevealedExtendedMedia()` forces the secure flag (PV:17621) | — | No paid-media handling in the viewer | Not verified | — |
| Protected content | `FLAG_SECURE` on the viewer window for secret chats, `noforwards` chats/messages, protected avatars, revealed paid media (PV:17618-17625); save/share/forward hidden (PV:14945-14958) | Screenshot detection, no export | Save and copy disabled; "Open In…" still works (see §5); no screenshot protection (no portable way on Wayland) | Close the "Open In…" hole | S |
| Profile / chat photos | Same viewer, list = the peer's photos (`avatarsDialogId`), counter, menu: Save, Set as main (`gallery_menu_set_as_main`), Delete, Report (PV:5809, 6054, 6058) | `PeerAvatarGalleryUI` | `open_photos(photos, index)`: "N of M" in the title, no date, Save / Copy / Open In, "Show in Chat" disabled | No date, no set-as-main / delete for own photos; video avatars are not played (plain `Photo` only) | M |
| Shared-media grid → viewer | Opens at the tapped item; paging walks the grid's list; "Show in chat" available | Same | Grid cell opens the viewer on that message (`shared_media.rs`:298); the gallery is rebuilt from the chat search | OK | — |
| Stories | Separate viewer | Separate | Separate (`story-viewer`) | Excluded | — |

## 9. Loading and error states

| Behaviour | Android | iOS (if different) | Ours today | Gap | Effort |
| --- | --- | --- | --- | --- | --- |
| Placeholder | The bubble's thumb is carried over by the open animation, then the blurred/low-res version, then the full image | Same | Blurred minithumbnail at once, then the full-size decode replaces it in place (`show_photo`); for video: minithumbnail → the chat's still → first frame | OK (once the open transition exists the thumb should be the same texture as in the bubble) | — |
| Progress | Round progress ring in the centre (`PhotoProgressView`, PV:6228) that is also the cancel / play button; hit area 100×100 dp (PV:21069-21070) | Radial progress | A horizontal `GtkProgressBar` (160 px) with "x MB / y MB" in a pill in the centre; not tappable; no cancel | Different look; no cancel/retry | S–M |
| Error | Ring turns into a retry/download button | Same | Toast "Could not download the media" / "This video cannot be played here"; the placeholder stays, nothing to tap | No retry affordance | S |

## 10. Desktop equivalents (keep)

| Input | Ours today |
| --- | --- |
| `Esc` | close |
| `←` `→`, `PgUp` `PgDn` | previous / next |
| `+` `=` `−` `0` | zoom in / out / reset |
| mouse wheel | zoom about the pointer |
| double click | zoom 2.5× / reset |
| drag | pan when zoomed |
| `R` | rotate 90° |
| `F`, `F11` | window fullscreen |
| `Space` | play / pause (video) |
| `Ctrl+C`, `Ctrl+S` | copy image, save as |

Missing on desktop: `←`/`→` to seek ±5–10 s while a video is focused (they
page instead), `M` mute, `Delete`, `Ctrl+wheel` vs wheel choice (Telegram
Desktop pages with the wheel and zooms with `Ctrl+wheel`; not verified here).

## 11. What makes ours inconvenient on a phone today (by priority)

1. **Paging is not interactive.** The picture does not follow the finger, there
   is no neighbour sliding in, a quick flick under 80 px is ignored, and a
   zoomed picture cannot be swiped away at all. (§2, §3)
2. **Dismiss is not interactive.** Nothing moves during the pull, only a
   downward drag of ≥ 120 px counts, there is no background fade and no close
   animation. (§1)
3. **The chrome never hides.** Header, two arrow buttons, caption pill and
   video bar stay on top of the picture; a tap on the photo does nothing, a
   tap beside it closes the viewer. (§4)
4. **Header is built for a mouse.** Zoom −/+, rotate, ⋮ and × are five 34 px
   buttons; there is no back arrow at the left, no forward/share/delete. (§5)
5. **Video cannot be scrubbed.** About 100 px of seek track at 432 px, 34 px buttons,
   no double-tap ±10 s, no speed, no preview, and the whole file must download
   before the first frame. (§7)
6. **Long captions are cut** at six lines with no way to read the rest. (§6)
7. **No counter and no album strip**, so there is no sense of position. (§2)
8. **Menu lacks the everyday actions**: one-tap save, share, forward, reply,
   delete. (§5)
9. **Open and close are abrupt**: no zoom from / to the tapped thumb. (§1)
10. **Double tap** jumps without animation, to 2.5× instead of 3×, and the
    first tap of the pair already toggles playback or closes. (§3)
11. **Pan has no rubber-band or inertia** when zoomed. (§3)
12. **"Open In…" ignores content protection.** (§5, §8)
