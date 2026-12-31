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
