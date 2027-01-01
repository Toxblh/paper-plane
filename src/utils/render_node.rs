//! Helpers for render node trees.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::cairo;
use gtk::gdk;
use gtk::glib;
use gtk::gsk;
use gtk::prelude::*;

/// (icon, size, scale and colour) → the icon and its picture.
type SymbolicTextures = HashMap<(usize, i32, i32, [u32; 4]), (gtk::IconPaintable, gdk::Texture)>;

thread_local! {
    static SYMBOLIC_TEXTURES: RefCell<SymbolicTextures> = RefCell::default();
}

/// Whether pictures drawn at another size than their own go into the render
/// tree as texture-scale nodes, as they did before
/// (`PAPER_PLANE_SCALED_TEXTURES=1`, to compare).
fn scaled_texture_nodes() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_SCALED_TEXTURES").is_some_and(|value| value == "1"))
}

/// Appends `texture` drawn into `bounds`, whatever its own size.
///
/// A texture-scale node (`append_scaled_texture`) is scaled at the size of
/// its bounds in logical pixels: on a surface with a scale the GPU renderers
/// first draw it into a texture of that size, in every frame, and then
/// enlarge the result
/// (`gsk_gpu_node_processor_add_texture_scale_node()`, GTK 4.24). At 2.5×
/// that is one more render pass per picture and frame and a picture with a
/// sixth of the pixels it could have. A plain texture node is sampled where
/// it lands, at the resolution of the surface, through its mipmaps when it
/// is shrunk to less than half; `filter` only matters for the old way.
pub(crate) fn append_texture_fitted(
    snapshot: &gtk::Snapshot,
    texture: &impl IsA<gdk::Texture>,
    filter: gsk::ScalingFilter,
    bounds: &gtk::graphene::Rect,
) {
    if scaled_texture_nodes() {
        snapshot.append_scaled_texture(texture, filter, bounds);
    } else {
        snapshot.append_texture(texture, bounds);
    }
}

/// The symbolic `icon` at `size` logical pixels in `color`, as a picture
/// drawn once per size, scale and colour.
///
/// GTK draws a symbolic icon in a translucent colour as an opacity node over
/// its paths; when the paths' bounds overlap (the double check mark), the
/// GPU renderers draw that into a texture of its own in every frame
/// (`gsk_gpu_node_processor_add_container_node()`), one more render pass per
/// icon on screen. A picture is one textured quad.
pub(crate) fn symbolic_texture(
    icon: &gtk::IconPaintable,
    size: i32,
    scale: i32,
    color: &gdk::RGBA,
) -> Option<gdk::Texture> {
    let key = (
        icon.as_ptr() as usize,
        size,
        scale,
        [color.red(), color.green(), color.blue(), color.alpha()].map(f32::to_bits),
    );
    if let Some(texture) =
        SYMBOLIC_TEXTURES.with(|textures| textures.borrow().get(&key).map(|entry| entry.1.clone()))
    {
        return Some(texture);
    }

    let pixels = size
        .checked_mul(scale)
        .filter(|pixels| (1..=512).contains(pixels))?;
    let snapshot = gtk::Snapshot::new();
    icon.snapshot_symbolic(&snapshot, f64::from(size), f64::from(size), &[*color]);
    let node = snapshot.to_node()?;
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, pixels, pixels).ok()?;
    {
        let context = cairo::Context::new(&surface).ok()?;
        context.scale(f64::from(scale), f64::from(scale));
        node.draw(&context);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let bytes = glib::Bytes::from(&*surface.data().ok()?);
    // Cairo's ARGB32 is premultiplied and native-endian.
    let format = if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    let texture: gdk::Texture =
        gdk::MemoryTexture::new(pixels, pixels, format, &bytes, stride).upcast();

    SYMBOLIC_TEXTURES.with(|textures| {
        let mut textures = textures.borrow_mut();
        // Colours change with the theme: do not keep the old ones for ever.
        if textures.len() >= 128 {
            textures.clear();
        }
        // The icon is kept so that its address stays its own.
        textures.insert(key, (icon.clone(), texture.clone()));
    });
    Some(texture)
}

/// `node` without the cairo nodes nothing was drawn into.
///
/// GtkLabel appends one cairo node as large as its whole text for every
/// Pango shape attribute nobody draws (`gsk_pango_renderer_draw_shape()` in
/// `gtk/gskpango.c`). The node is empty, but GTK's GPU renderers still make
/// a surface of that size for it and upload it in every frame that draws
/// the label. Only the wrappers a label is drawn with are looked into; any
/// other node is kept as it is.
pub(crate) fn without_empty_cairo_nodes(node: gsk::RenderNode) -> Option<gsk::RenderNode> {
    if has_empty_cairo_node(&node) {
        strip(&node)
    } else {
        Some(node)
    }
}

fn is_empty_cairo_node(node: &gsk::RenderNode) -> bool {
    node.downcast_ref::<gsk::CairoNode>().is_some_and(|node| {
        cairo::RecordingSurface::try_from(node.surface()).is_ok_and(|surface| {
            let (_, _, width, height) = surface.ink_extents();
            width <= 0.0 || height <= 0.0
        })
    })
}

/// The one child of the wrapper nodes that are looked into.
fn wrapped(node: &gsk::RenderNode) -> Option<gsk::RenderNode> {
    if let Some(node) = node.downcast_ref::<gsk::DebugNode>() {
        Some(node.child())
    } else if let Some(node) = node.downcast_ref::<gsk::TransformNode>() {
        Some(node.child())
    } else if let Some(node) = node.downcast_ref::<gsk::ClipNode>() {
        Some(node.child())
    } else {
        node.downcast_ref::<gsk::OpacityNode>()
            .map(|node| node.child())
    }
}

fn has_empty_cairo_node(node: &gsk::RenderNode) -> bool {
    if let Some(container) = node.downcast_ref::<gsk::ContainerNode>() {
        (0..container.n_children()).any(|index| has_empty_cairo_node(&container.child(index)))
    } else if let Some(child) = wrapped(node) {
        has_empty_cairo_node(&child)
    } else {
        is_empty_cairo_node(node)
    }
}

fn strip(node: &gsk::RenderNode) -> Option<gsk::RenderNode> {
    if is_empty_cairo_node(node) {
        return None;
    }
    if let Some(container) = node.downcast_ref::<gsk::ContainerNode>() {
        let children: Vec<gsk::RenderNode> = (0..container.n_children())
            .filter_map(|index| strip(&container.child(index)))
            .collect();
        return match children.len() {
            0 => None,
            _ => Some(gsk::ContainerNode::new(&children).upcast()),
        };
    }
    let Some(child) = wrapped(node) else {
        return Some(node.clone());
    };
    let child = strip(&child)?;
    Some(if let Some(node) = node.downcast_ref::<gsk::DebugNode>() {
        gsk::DebugNode::new(&child, node.message()).upcast()
    } else if let Some(node) = node.downcast_ref::<gsk::TransformNode>() {
        gsk::TransformNode::new(&child, Some(&node.transform())).upcast()
    } else if let Some(node) = node.downcast_ref::<gsk::ClipNode>() {
        gsk::ClipNode::new(&child, &node.clip()).upcast()
    } else if let Some(node) = node.downcast_ref::<gsk::OpacityNode>() {
        gsk::OpacityNode::new(&child, node.opacity()).upcast()
    } else {
        return Some(node.clone());
    })
}

#[cfg(test)]
mod tests {
    use gtk::gdk;
    use gtk::graphene;

    use super::*;

    fn color() -> gsk::RenderNode {
        gsk::ColorNode::new(&gdk::RGBA::RED, &graphene::Rect::new(0.0, 0.0, 4.0, 4.0)).upcast()
    }

    fn cairo_node(drawn: bool) -> gsk::RenderNode {
        let node = gsk::CairoNode::new(&graphene::Rect::new(0.0, 0.0, 8.0, 8.0));
        let context = node.draw_context();
        if drawn {
            context.rectangle(1.0, 1.0, 2.0, 2.0);
            context.fill().unwrap();
        }
        drop(context);
        node.upcast()
    }

    fn count(node: &gsk::RenderNode, node_type: gsk::RenderNodeType) -> usize {
        let own = usize::from(node.node_type() == node_type);
        if let Some(container) = node.downcast_ref::<gsk::ContainerNode>() {
            own + (0..container.n_children())
                .map(|index| count(&container.child(index), node_type))
                .sum::<usize>()
        } else {
            own + wrapped(node).map_or(0, |child| count(&child, node_type))
        }
    }

    #[test]
    fn empty_cairo_nodes_go_and_the_rest_stays() {
        let inner = gsk::ContainerNode::new(&[color(), cairo_node(false), cairo_node(true)]);
        let moved = gsk::TransformNode::new(
            &inner,
            Some(&gsk::Transform::new().translate(&graphene::Point::new(3.0, 5.0))),
        );
        let tree: gsk::RenderNode = gsk::ContainerNode::new(&[
            gsk::DebugNode::new(&moved, "label".into()).upcast(),
            color(),
        ])
        .upcast();
        assert_eq!(count(&tree, gsk::RenderNodeType::CairoNode), 2);

        let stripped = without_empty_cairo_nodes(tree.clone()).unwrap();
        assert_eq!(count(&stripped, gsk::RenderNodeType::CairoNode), 1);
        assert_eq!(count(&stripped, gsk::RenderNodeType::ColorNode), 2);
        assert_eq!(count(&stripped, gsk::RenderNodeType::TransformNode), 1);
        assert_eq!(count(&stripped, gsk::RenderNodeType::DebugNode), 1);
        assert_eq!(stripped.bounds(), tree.bounds());
    }

    #[test]
    fn a_tree_without_empty_cairo_nodes_is_returned_as_it_is() {
        let tree: gsk::RenderNode = gsk::ContainerNode::new(&[color(), cairo_node(true)]).upcast();
        let kept = without_empty_cairo_nodes(tree.clone()).unwrap();
        assert_eq!(kept.as_ptr(), tree.as_ptr());
    }

    #[test]
    fn nothing_is_left_of_only_empty_cairo_nodes() {
        let tree: gsk::RenderNode = gsk::DebugNode::new(
            &gsk::ContainerNode::new(&[cairo_node(false)]),
            "label".into(),
        )
        .upcast();
        assert!(without_empty_cairo_nodes(tree).is_none());
    }
}

/// The message of the debug node that says its child only moves from frame
/// to frame: a GTK with `build-aux/patches/gtk/0008` draws such a child
/// into an image once and draws the image after that. Any other GTK draws
/// the child as it is.
pub(crate) const CACHE_MARK: &str = "pp-cache";

/// What tells one content of a widget from another: the addresses of the
/// render nodes GTK keeps for its children. A snapshot takes a container
/// node apart and makes a new one of its children, and puts a new transform
/// node around what is not at the origin, so those two kinds are looked
/// through. Only valid while the caller holds on to `node`.
pub(crate) fn node_key(node: &gsk::RenderNode) -> u64 {
    fn mix(key: u64, node: &gsk::RenderNode) -> u64 {
        if let Some(transform) = node.downcast_ref::<gsk::TransformNode>() {
            mix(key, &transform.child())
        } else if let Some(container) = node.downcast_ref::<gsk::ContainerNode>() {
            (0..container.n_children()).fold(key.rotate_left(7) ^ 0x9e37, |key, index| mix(key, &container.child(index)))
        } else {
            (key ^ node.as_ptr() as u64).wrapping_mul(0x100_0000_01b3)
        }
    }
    mix(0xcbf2_9ce4_8422_2325, node)
}

/// The name of a node around marked nodes that frames draw: by it a
/// renderer with GTK patch 0019 knows where between the device pixels
/// such nodes lie, for the images it makes between frames.
pub(crate) const ROW_MARK: &str = "pp-row";

/// The name of the node a renderer is asked to make those images for, and
/// of the data it has when it knows how.
const BAKE: &str = "pp-bake";

/// `PAPER_PLANE_HISTORY_BAKE=0`: images are made in the frames that first
/// show them.
fn bake_between_frames() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_HISTORY_BAKE").is_none_or(|value| value != "0"))
}

/// The renderer of `widget`, when it makes images between frames.
pub(crate) fn baker(widget: &impl IsA<gtk::Widget>) -> Option<gsk::Renderer> {
    if !bake_between_frames() {
        return None;
    }
    let renderer = widget.as_ref().native()?.renderer()?;
    // SAFETY: only whether the data is there is looked at.
    let knows = unsafe { renderer.data::<u8>(BAKE).is_some() };
    knows.then_some(renderer)
}

/// Has the images of the marked nodes below `row` (a node named
/// [`ROW_MARK`]) made now, and its textures sent to the GPU: out of any
/// frame, so that the frame that first shows them finds them. `renderer`
/// comes from [`baker`].
pub(crate) fn bake(renderer: &gsk::Renderer, row: &gsk::RenderNode) {
    use glib::translate::ToGlibPtr;

    let root = gsk::DebugNode::new(row, BAKE.into());
    // SAFETY: the renderer and the node live through the call. A renderer
    // with the data `BAKE` makes no texture of such a node, it returns
    // none.
    unsafe {
        let texture = gsk::ffi::gsk_renderer_render_texture(
            renderer.to_glib_none().0,
            root.upcast_ref().to_glib_none().0,
            std::ptr::null(),
        );
        if !texture.is_null() {
            glib::gobject_ffi::g_object_unref(texture.cast());
        }
    }
}

thread_local! {
    /// The marks [`RestingImage`] made since they were last taken.
    static PENDING_BAKES: RefCell<Vec<gsk::RenderNode>> = const { RefCell::new(Vec::new()) };
}

const PENDING_BAKES_MOST: usize = 16;

/// Forgets the marks made so far: before something is drawn between
/// frames whose marks [`bake_pending`] is then called for.
pub(crate) fn forget_pending_bakes() {
    PENDING_BAKES.with_borrow_mut(Vec::clear);
}

/// Has the images made of what [`RestingImage`] marked since
/// [`forget_pending_bakes`]. Only between frames.
pub(crate) fn bake_pending(widget: &impl IsA<gtk::Widget>) {
    let pending = PENDING_BAKES.take();
    if let Some(renderer) = baker(widget) {
        for mark in &pending {
            bake(&renderer, mark);
        }
    }
}

/// Draws a widget from an image once what it draws has stopped changing:
/// for a bar that lies over something that scrolls and is drawn again in
/// every frame of the scroll, node by node, though it is the same.
#[derive(Debug, Default)]
pub(crate) struct RestingImage {
    /// What the widget last drew as it is, and since when (monotonic, µs).
    live: RefCell<Option<gsk::RenderNode>>,
    live_since: std::cell::Cell<i64>,
    /// The content that was marked, and the mark around it.
    marked: RefCell<Option<(gsk::RenderNode, gsk::RenderNode)>>,
    timer: std::rc::Rc<RefCell<Option<glib::SourceId>>>,
    /// Whether anything was drawn since the widget was last forgotten.
    seen: std::cell::Cell<bool>,
}

/// `PAPER_PLANE_BAR_CACHE=0`: bars are drawn as they are.
fn resting_images() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_BAR_CACHE").is_none_or(|value| value != "0"))
}

impl RestingImage {
    /// Appends what `draw` draws: as it is while it changes, and marked for
    /// an image once it has been the same for `rest_ms`. `widget` is drawn
    /// again when that time is over. With `first_at_once` what is drawn
    /// first (since `forget`) is marked without the wait: for a widget that
    /// comes on screen complete, like a list cell.
    pub(crate) fn snapshot(
        &self,
        widget: &impl IsA<gtk::Widget>,
        snapshot: &gtk::Snapshot,
        rest_ms: u32,
        first_at_once: bool,
        draw: impl FnOnce(&gtk::Snapshot),
    ) {
        if !resting_images() {
            draw(snapshot);
            return;
        }
        let content = gtk::Snapshot::new();
        draw(&content);
        let Some(node) = content.to_node() else {
            self.forget();
            return;
        };
        let key = node_key(&node);
        let same = |other: &gsk::RenderNode| node_key(other) == key && other.bounds() == node.bounds();
        if let Some((_, mark)) = self.marked.borrow().as_ref().filter(|(content, _)| same(content)) {
            // The same node as before, not one like it: that is what the
            // renderer knows its image by.
            snapshot.append_node(mark);
            return;
        }
        self.marked.take();
        let now = glib::monotonic_time();
        let first = first_at_once && !self.seen.replace(true);
        if first || self.live.borrow().as_ref().is_some_and(same) {
            if first || now - self.live_since.get() >= i64::from(rest_ms) * 1000 {
                let mark: gsk::RenderNode = gsk::DebugNode::new(&node, CACHE_MARK.into()).upcast();
                let mark: gsk::RenderNode = gsk::DebugNode::new(&mark, ROW_MARK.into()).upcast();
                PENDING_BAKES.with_borrow_mut(|pending| {
                    if pending.len() >= PENDING_BAKES_MOST {
                        pending.remove(0);
                    }
                    pending.push(mark.clone());
                });
                snapshot.append_node(&mark);
                self.marked.replace(Some((node, mark)));
                self.live.take();
                return;
            }
        } else {
            self.live_since.set(now);
        }
        snapshot.append_node(&node);
        // Holding the node keeps its address from being used again.
        self.live.replace(Some(node));
        if self.timer.borrow().is_none() {
            let widget = widget.as_ref().downgrade();
            let timer = self.timer.clone();
            let id = glib::timeout_add_local_once(std::time::Duration::from_millis(u64::from(rest_ms) + 30), move || {
                timer.take();
                if let Some(widget) = widget.upgrade() {
                    widget.queue_draw();
                }
            });
            self.timer.replace(Some(id));
        }
    }

    /// Lets go of the nodes (the widget is unmapped).
    pub(crate) fn forget(&self) {
        self.live.take();
        self.marked.take();
        self.seen.set(false);
        if let Some(id) = self.timer.take() {
            id.remove();
        }
    }
}

/// Whether `node` is more than one node that draws something.
fn has_several_leaves(node: &gsk::RenderNode) -> bool {
    fn count(node: &gsk::RenderNode, limit: usize) -> usize {
        if let Some(container) = node.downcast_ref::<gsk::ContainerNode>() {
            let mut found = 0;
            for index in 0..container.n_children() {
                found += count(&container.child(index), limit - found);
                if found >= limit {
                    break;
                }
            }
            found
        } else if let Some(transform) = node.downcast_ref::<gsk::TransformNode>() {
            count(&transform.child(), limit)
        } else if let Some(clip) = node.downcast_ref::<gsk::ClipNode>() {
            count(&clip.child(), limit)
        } else if let Some(clip) = node.downcast_ref::<gsk::RoundedClipNode>() {
            count(&clip.child(), limit)
        } else {
            1
        }
    }
    count(node, 2) >= 2
}

/// A copy of the tree of `node` with [`CACHE_MARK`] around its largest
/// parts of at most `max_pixels` device pixels (at `scale`) that are more
/// than a single node: for what is too large for one image, a photo with a
/// caption under it. The parts themselves are the nodes of `node`, not
/// copies. `None` when there is no such part.
///
/// Looks into containers, clips and translations; anything else (an
/// opacity, a scaled part) is taken or left as a whole. Neighbours in a
/// container that are single nodes (the lines of a long text) are marked
/// together, as many as fit.
pub(crate) fn mark_parts(node: &gsk::RenderNode, scale: f32, max_pixels: f32) -> Option<gsk::RenderNode> {
    let bounds = node.bounds();
    let pixels = bounds.width() * scale * bounds.height() * scale;
    if pixels <= max_pixels {
        return (pixels > 0.0 && has_several_leaves(node))
            .then(|| gsk::DebugNode::new(node, CACHE_MARK.into()).upcast());
    }
    if let Some(container) = node.downcast_ref::<gsk::ContainerNode>() {
        // Children that are marked themselves stay where they are. The
        // others that are small enough (the lines of a long text are one
        // node each) go into groups of neighbours that fit together.
        let mut parts: Vec<gsk::RenderNode> = Vec::new();
        let mut group: Vec<gsk::RenderNode> = Vec::new();
        let mut group_bounds: Option<gtk::graphene::Rect> = None;
        let mut any = false;
        let close = |group: &mut Vec<gsk::RenderNode>, parts: &mut Vec<gsk::RenderNode>, any: &mut bool| {
            if group.len() > 1 {
                let together = gsk::ContainerNode::new(group.as_slice());
                parts.push(gsk::DebugNode::new(&together, CACHE_MARK.into()).upcast());
                *any = true;
            } else {
                parts.append(group);
            }
            group.clear();
        };
        for index in 0..container.n_children() {
            let child = container.child(index);
            if let Some(marked) = mark_parts(&child, scale, max_pixels) {
                close(&mut group, &mut parts, &mut any);
                group_bounds = None;
                parts.push(marked);
                any = true;
                continue;
            }
            let bounds = child.bounds();
            let fits = |bounds: &gtk::graphene::Rect| {
                let pixels = bounds.width() * scale * bounds.height() * scale;
                pixels > 0.0 && pixels <= max_pixels
            };
            if !fits(&bounds) {
                close(&mut group, &mut parts, &mut any);
                group_bounds = None;
                parts.push(child);
                continue;
            }
            let joined = group_bounds.as_ref().map_or(bounds, |so_far| so_far.union(&bounds));
            if fits(&joined) {
                group_bounds = Some(joined);
            } else {
                close(&mut group, &mut parts, &mut any);
                group_bounds = Some(bounds);
            }
            group.push(child);
        }
        close(&mut group, &mut parts, &mut any);
        any.then(|| gsk::ContainerNode::new(&parts).upcast())
    } else if let Some(transform) = node.downcast_ref::<gsk::TransformNode>() {
        let by = transform.transform();
        if !matches!(by.category(), gsk::TransformCategory::Identity | gsk::TransformCategory::_2dTranslate) {
            return None;
        }
        let child = mark_parts(&transform.child(), scale, max_pixels)?;
        Some(gsk::TransformNode::new(&child, Some(&by)).upcast())
    } else if let Some(clip) = node.downcast_ref::<gsk::ClipNode>() {
        let child = mark_parts(&clip.child(), scale, max_pixels)?;
        Some(gsk::ClipNode::new(&child, &clip.clip()).upcast())
    } else if let Some(clip) = node.downcast_ref::<gsk::RoundedClipNode>() {
        let child = mark_parts(&clip.child(), scale, max_pixels)?;
        Some(gsk::RoundedClipNode::new(&child, &clip.clip()).upcast())
    } else {
        None
    }
}

#[cfg(test)]
mod mark_tests {
    use super::*;

    fn line(y: f32) -> gsk::RenderNode {
        gsk::ColorNode::new(&gdk::RGBA::BLACK, &gtk::graphene::Rect::new(0.0, y, 100.0, 10.0)).upcast()
    }

    fn marks(node: &gsk::RenderNode) -> usize {
        if node.downcast_ref::<gsk::DebugNode>().is_some() {
            1
        } else if let Some(container) = node.downcast_ref::<gsk::ContainerNode>() {
            (0..container.n_children()).map(|index| marks(&container.child(index))).sum()
        } else {
            0
        }
    }

    #[test]
    fn what_fits_is_marked_whole() {
        let text: gsk::RenderNode = gsk::ContainerNode::new(&[line(0.0), line(10.0), line(20.0)]).upcast();
        let marked = mark_parts(&text, 1.0, 1e6).unwrap();
        assert!(marked.downcast_ref::<gsk::DebugNode>().is_some());
        // One node alone is not worth an image.
        assert!(mark_parts(&line(0.0), 1.0, 1e6).is_none());
    }

    #[test]
    fn lines_of_a_long_text_are_marked_in_groups_that_fit() {
        let lines: Vec<gsk::RenderNode> = (0..5).map(|index| line(index as f32 * 10.0)).collect();
        let text: gsk::RenderNode = gsk::ContainerNode::new(&lines).upcast();
        // Two lines are 2000 pixels, three are 3000.
        let marked = mark_parts(&text, 1.0, 2500.0).unwrap();
        let container = marked.downcast_ref::<gsk::ContainerNode>().unwrap();
        // Two groups of two and the last line as it is.
        assert_eq!(container.n_children(), 3);
        assert_eq!(marks(&marked), 2);
        assert_eq!(marked.bounds(), text.bounds());
        // At twice the scale a line alone is 4000 pixels: nothing fits.
        assert!(mark_parts(&text, 2.0, 2500.0).is_none());
    }
}
