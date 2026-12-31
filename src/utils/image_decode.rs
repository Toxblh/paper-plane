use gtk::gdk;
use gtk::glib;
use image::DynamicImage;
use image::ImageDecoder;
use image::ImageError;
use image::ImageReader;
use image::ImageResult;
use image::Limits;
use image::error::LimitError;
use image::error::LimitErrorKind;
use thiserror::Error;

const MAX_IMAGE_DIMENSION: u32 = 32 * 1024;
const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
const MAX_DECODE_ALLOC: u64 = MAX_IMAGE_PIXELS * 4;

#[derive(Error, Debug)]
pub(crate) enum DecodeError {
    #[error("I/O error: {0:?}")]
    IoError(std::io::Error),
    #[error("Image decoding error: {0:?}")]
    ImageError(image::error::ImageError),
    #[error("Decoding for this image format is not currently implemented")]
    Unimplemented,
}

/// How a decoded image is reduced before it becomes a texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resize {
    /// Keep the decoded size (the media viewer).
    None,
    /// Fit inside a square of this many pixels.
    Max(u32),
    /// The smallest size that still covers a `width × height` pixel box with
    /// the image's own aspect ratio (a cell that crops or fits its picture).
    Cover(u32, u32),
}

/// A downscale below this ratio is not worth a resampling pass: the texture
/// would shrink by less than a fifth.
const MIN_USEFUL_SHRINK: f64 = 0.9;

/// The size an image of `source` pixels is reduced to so that it still covers
/// a `target` pixel box; `None` when it is kept as decoded (already smaller,
/// or the gain is negligible). Never upscales.
pub(crate) fn cover_dimensions(source: (u32, u32), target: (u32, u32)) -> Option<(u32, u32)> {
    let (width, height) = source;
    let (target_width, target_height) = target;
    if width == 0 || height == 0 || target_width == 0 || target_height == 0 {
        return None;
    }
    let scale = (f64::from(target_width) / f64::from(width))
        .max(f64::from(target_height) / f64::from(height));
    if scale >= MIN_USEFUL_SHRINK {
        return None;
    }
    let scaled = |side: u32| ((f64::from(side) * scale).ceil() as u32).clamp(1, side);
    Some((scaled(width), scaled(height)))
}

/// How far below the wanted size a stored size may be and still be chosen:
/// upscaling by up to 10 % is not visible, and it often saves a whole step of
/// TDLib's size ladder (90, 320, 800, 1280, 2560).
const SIZE_TOLERANCE: f64 = 1.1;

fn covers(size: (i32, i32), target: (i32, i32)) -> bool {
    f64::from(size.0) * SIZE_TOLERANCE >= f64::from(target.0)
        && f64::from(size.1) * SIZE_TOLERANCE >= f64::from(target.1)
}

fn area(size: (i32, i32)) -> i64 {
    i64::from(size.0.max(0)) * i64::from(size.1.max(0))
}

/// Chooses among stored `sizes` (width, height) the one to show in a `target`
/// pixel box: the smallest that covers the box (within [`SIZE_TOLERANCE`]),
/// else the largest there is.
pub(crate) fn pick_size_index(sizes: &[(i32, i32)], target: (i32, i32)) -> Option<usize> {
    sizes
        .iter()
        .enumerate()
        .filter(|(_, size)| covers(**size, target))
        .min_by_key(|(_, size)| area(**size))
        .or_else(|| {
            sizes
                .iter()
                .enumerate()
                .max_by_key(|(_, size)| area(**size))
        })
        .map(|(index, _)| index)
}

/// Like [`pick_size_index`], preferring a size that is already on disk
/// (`local`) and covers the box over downloading the ideal one.
pub(crate) fn pick_size_index_local(
    sizes: &[(i32, i32)],
    local: &[bool],
    target: (i32, i32),
) -> Option<usize> {
    let ideal = pick_size_index(sizes, target)?;
    if local.get(ideal).copied().unwrap_or_default() {
        return Some(ideal);
    }
    sizes
        .iter()
        .enumerate()
        .filter(|(index, size)| {
            local.get(*index).copied().unwrap_or_default() && covers(**size, target)
        })
        .min_by_key(|(_, size)| area(**size))
        .map(|(index, _)| index)
        .or(Some(ideal))
}

/// The size of a TDLib photo to show in a `target` pixel box (see
/// [`pick_size_index_local`]). The full-resolution size is left to the media
/// viewer.
pub(crate) fn pick_photo_size(
    sizes: &[tdlib::types::PhotoSize],
    target: (i32, i32),
) -> Option<&tdlib::types::PhotoSize> {
    let dimensions = sizes
        .iter()
        .map(|size| (size.width, size.height))
        .collect::<Vec<_>>();
    let local = sizes
        .iter()
        .map(|size| size.photo.local.is_downloading_completed && !size.photo.local.path.is_empty())
        .collect::<Vec<_>>();
    pick_size_index_local(&dimensions, &local, target).map(|index| &sizes[index])
}

pub(crate) fn decode_image_from_path(path: &str) -> Result<gdk::MemoryTexture, DecodeError> {
    decode_image_from_path_resized(path, Resize::None)
}

pub(crate) fn decode_image_from_path_at_size(
    path: &str,
    maximum_size: Option<u32>,
) -> Result<gdk::MemoryTexture, DecodeError> {
    decode_image_from_path_resized(path, maximum_size.map_or(Resize::None, Resize::Max))
}

/// Decodes an image and reduces it as `resize` says. Blocking: call it from a
/// worker thread (`gio::spawn_blocking`), never from the main loop.
///
/// The `image` crate has no scaled (DCT) JPEG decode, so the file is decoded
/// in full and reduced on the same worker; only the reduced pixels outlive the
/// call. Choosing the stored size by the cell (see [`pick_photo_size`]) keeps
/// that transient small.
pub(crate) fn decode_image_from_path_resized(
    path: &str,
    resize: Resize,
) -> Result<gdk::MemoryTexture, DecodeError> {
    use image::DynamicImage::*;

    let _timer = super::stall_stats::scope_main("image.decode.on-main-thread");
    let mut reader = ImageReader::open(path).map_err(DecodeError::IoError)?;
    reader.limits(decode_limits());

    let mut decoder = reader.into_decoder().map_err(DecodeError::ImageError)?;
    let (width, height) = decoder.dimensions();
    let maximum_size = match resize {
        Resize::None => None,
        Resize::Max(size) => Some(size),
        Resize::Cover(..) => None,
    };
    let remaining_limits =
        validate_image_resources(width, height, decoder.total_bytes(), maximum_size)
            .map_err(DecodeError::ImageError)?;
    decoder
        .set_limits(remaining_limits)
        .map_err(DecodeError::ImageError)?;

    let mut dynamic_image = DynamicImage::from_decoder(decoder).map_err(DecodeError::ImageError)?;
    match resize {
        Resize::None => {}
        Resize::Max(maximum_size) => {
            if dynamic_image.width() > maximum_size || dynamic_image.height() > maximum_size {
                dynamic_image = dynamic_image.thumbnail(maximum_size, maximum_size);
            }
        }
        Resize::Cover(target_width, target_height) => {
            if let Some((width, height)) = cover_dimensions(
                (dynamic_image.width(), dynamic_image.height()),
                (target_width, target_height),
            ) {
                dynamic_image = dynamic_image.thumbnail_exact(width, height);
            }
        }
    }
    let (memory_format, layout, data) = match dynamic_image {
        ImageLuma8(_) | ImageLumaA8(_) | ImageRgb8(_) | ImageRgba8(_) if upload_format() => {
            // Four bytes a pixel, the layout the renderer sends to the GPU:
            // its upload is then a copy. Three bytes a pixel went through
            // GDK's conversion by way of floats inside the frame that first
            // drew the picture (25 ns a pixel on a OnePlus 6T: 20 ms for a
            // photo as wide as the screen).
            let format = if dynamic_image.color().has_alpha() {
                gdk::MemoryFormat::R8g8b8a8
            } else {
                gdk::MemoryFormat::R8g8b8x8
            };
            let buffer = dynamic_image.into_rgba8();
            (format, buffer.sample_layout(), buffer.into_raw())
        }
        ImageLuma8(_) => {
            let buffer = dynamic_image.to_rgb8();
            (
                gdk::MemoryFormat::R8g8b8,
                buffer.sample_layout(),
                buffer.into_raw(),
            )
        }
        ImageLumaA8(_) => {
            let buffer = dynamic_image.to_rgba8();
            (
                gdk::MemoryFormat::R8g8b8a8,
                buffer.sample_layout(),
                buffer.into_raw(),
            )
        }
        ImageRgb8(buffer) => (
            gdk::MemoryFormat::R8g8b8,
            buffer.sample_layout(),
            buffer.into_raw(),
        ),
        ImageRgba8(buffer) => (
            gdk::MemoryFormat::R8g8b8a8,
            buffer.sample_layout(),
            buffer.into_raw(),
        ),
        _ => return Err(DecodeError::Unimplemented),
    };

    let bytes = glib::Bytes::from_owned(data);
    let texture = gdk::MemoryTexture::new(
        layout.width as i32,
        layout.height as i32,
        memory_format,
        &bytes,
        layout.height_stride,
    );

    Ok(texture)
}

/// Whether pictures are decoded to the layout the renderer uploads
/// (`PAPER_PLANE_UPLOAD_FORMAT=0` keeps three bytes for an opaque one, to
/// compare).
fn upload_format() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_UPLOAD_FORMAT").is_none_or(|value| value != "0"))
}

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits
}

fn validate_image_resources(
    width: u32,
    height: u32,
    decoded_bytes: u64,
    maximum_size: Option<u32>,
) -> ImageResult<Limits> {
    let mut limits = decode_limits();
    limits.check_dimensions(width, height)?;

    if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
        return Err(ImageError::Limits(LimitError::from_kind(
            LimitErrorKind::InsufficientMemory,
        )));
    }

    // Resizing and color conversion can temporarily coexist with the decoded source.
    // Reserve four bytes per output pixel so peak memory remains within the budget.
    let output_width = maximum_size.map_or(width, |size| width.min(size));
    let output_height = maximum_size.map_or(height, |size| height.min(size));
    let output_bytes = u64::from(output_width) * u64::from(output_height) * 4;
    if decoded_bytes.saturating_add(output_bytes) > MAX_DECODE_ALLOC {
        return Err(ImageError::Limits(LimitError::from_kind(
            LimitErrorKind::InsufficientMemory,
        )));
    }

    limits.reserve(decoded_bytes)?;
    Ok(limits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit_error_kind(result: ImageResult<Limits>) -> LimitErrorKind {
        match result.unwrap_err() {
            ImageError::Limits(error) => error.kind(),
            error => panic!("expected a resource limit error, got {error:?}"),
        }
    }

    #[test]
    fn pictures_are_decoded_to_four_bytes_a_pixel() {
        let directory = std::env::temp_dir().join(format!("strizh-decode-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let decoded = |name: &str, image: DynamicImage| {
            let path = directory.join(name);
            image.save(&path).unwrap();
            decode_image_from_path(path.to_str().unwrap()).unwrap()
        };
        use gtk::prelude::TextureExt;

        let opaque = decoded("opaque.png", DynamicImage::ImageRgb8(image::RgbImage::new(3, 2)));
        assert_eq!(opaque.format(), gdk::MemoryFormat::R8g8b8x8);
        assert_eq!((opaque.width(), opaque.height()), (3, 2));

        let grey = decoded("grey.png", DynamicImage::ImageLuma8(image::GrayImage::new(3, 2)));
        assert_eq!(grey.format(), gdk::MemoryFormat::R8g8b8x8);

        let clear = decoded("clear.png", DynamicImage::ImageRgba8(image::RgbaImage::new(3, 2)));
        assert_eq!(clear.format(), gdk::MemoryFormat::R8g8b8a8);

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn accepts_images_at_resource_limits() {
        assert!(
            validate_image_resources(
                MAX_IMAGE_DIMENSION,
                MAX_IMAGE_PIXELS as u32 / MAX_IMAGE_DIMENSION,
                MAX_DECODE_ALLOC / 2,
                Some(1),
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_oversized_dimensions_before_decode() {
        assert_eq!(
            limit_error_kind(validate_image_resources(
                MAX_IMAGE_DIMENSION + 1,
                1,
                4,
                None,
            )),
            LimitErrorKind::DimensionError
        );
    }

    #[test]
    fn rejects_excessive_pixel_count_before_decode() {
        assert_eq!(
            limit_error_kind(validate_image_resources(
                MAX_IMAGE_DIMENSION,
                MAX_IMAGE_PIXELS as u32 / MAX_IMAGE_DIMENSION + 1,
                4,
                None,
            )),
            LimitErrorKind::InsufficientMemory
        );
    }

    #[test]
    fn rejects_excessive_decoded_allocation_before_decode() {
        assert_eq!(
            limit_error_kind(validate_image_resources(1, 1, MAX_DECODE_ALLOC + 1, None,)),
            LimitErrorKind::InsufficientMemory
        );
    }

    #[test]
    fn accounts_for_conversion_peak_memory() {
        assert_eq!(
            limit_error_kind(validate_image_resources(
                MAX_IMAGE_DIMENSION,
                MAX_IMAGE_PIXELS as u32 / MAX_IMAGE_DIMENSION,
                MAX_DECODE_ALLOC / 2,
                None,
            )),
            LimitErrorKind::InsufficientMemory
        );
    }

    #[test]
    fn cover_keeps_small_and_nearly_fitting_images() {
        // Already smaller than the box, or within 10 % of it.
        assert_eq!(cover_dimensions((600, 800), (656, 875)), None);
        assert_eq!(cover_dimensions((800, 600), (760, 570)), None);
        assert_eq!(cover_dimensions((0, 600), (100, 100)), None);
        assert_eq!(cover_dimensions((800, 600), (0, 0)), None);
    }

    #[test]
    fn cover_shrinks_to_the_box_keeping_the_aspect_ratio() {
        // PinePhone Pro: a 4:3 photo in a 360 px wide viewport at scale 2.
        assert_eq!(cover_dimensions((1280, 960), (720, 540)), Some((720, 540)));
        // A square avatar file in an 80 px slot.
        assert_eq!(cover_dimensions((160, 160), (80, 80)), Some((80, 80)));
        // A cropping cell: the image must cover both sides of the box.
        assert_eq!(cover_dimensions((1280, 960), (300, 300)), Some((400, 300)));
        assert_eq!(cover_dimensions((960, 1280), (300, 300)), Some((300, 400)));
    }

    const LADDER: [(i32, i32); 5] = [(90, 68), (320, 240), (800, 600), (1280, 960), (2560, 1920)];

    #[test]
    fn picks_the_smallest_stored_size_covering_the_cell() {
        // PinePhone Pro, 360 logical px at scale 2: "x" instead of "y".
        assert_eq!(pick_size_index(&LADDER, (720, 540)), Some(2));
        // OnePlus 6T, 432 logical px at scale 2.5: "y" instead of "w".
        assert_eq!(pick_size_index(&LADDER, (1080, 810)), Some(3));
        // A sidebar-sized thumbnail.
        assert_eq!(pick_size_index(&LADDER, (80, 60)), Some(0));
        // Nothing covers: the largest there is.
        assert_eq!(pick_size_index(&LADDER, (4000, 3000)), Some(4));
        assert_eq!(pick_size_index(&[], (100, 100)), None);
    }

    #[test]
    fn size_choice_tolerates_a_ten_percent_upscale() {
        let portrait = [(240, 320), (600, 800), (960, 1280)];
        assert_eq!(pick_size_index(&portrait, (656, 875)), Some(1));
        assert_eq!(pick_size_index(&portrait, (700, 933)), Some(2));
    }

    #[test]
    fn size_choice_is_independent_of_the_ladder_order() {
        let shuffled = [(1280, 960), (90, 68), (800, 600)];
        assert_eq!(pick_size_index(&shuffled, (720, 540)), Some(2));
    }

    #[test]
    fn a_covering_size_on_disk_beats_a_download() {
        let none = [false; 5];
        assert_eq!(pick_size_index_local(&LADDER, &none, (720, 540)), Some(2));
        // "y" is on disk, "x" is not: no download.
        let y_local = [false, false, false, true, false];
        assert_eq!(
            pick_size_index_local(&LADDER, &y_local, (720, 540)),
            Some(3)
        );
        // A local size that does not cover the cell does not win.
        let m_local = [false, true, false, false, false];
        assert_eq!(
            pick_size_index_local(&LADDER, &m_local, (720, 540)),
            Some(2)
        );
        // The ideal one is on disk.
        let both = [false, false, true, true, false];
        assert_eq!(pick_size_index_local(&LADDER, &both, (720, 540)), Some(2));
    }
}
