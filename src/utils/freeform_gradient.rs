//! The freeform ("motion") gradient of Telegram chat backgrounds: three or
//! four colours anchored at points that rotate through eight positions, mixed
//! by distance on a slightly swirled plane.
//!
//! Ported from the Android client (`Utilities.generateGradient`,
//! `TMessagesProj/jni/image.cpp`); the iOS client
//! (`GradientBackgroundNode/Sources/SoftwareGradientBackground.swift`) uses the
//! same anchors and swirl.

/// The eight anchor positions the colours travel through, in the order of
/// the animation phases (y grows upwards, as in the reference).
const POSITIONS: [(f32, f32); 8] = [
    (0.80, 0.10),
    (0.60, 0.20),
    (0.35, 0.25),
    (0.25, 0.60),
    (0.20, 0.90),
    (0.40, 0.80),
    (0.65, 0.75),
    (0.75, 0.40),
];

/// The number of animation phases; after eight steps every colour is back at
/// its first anchor.
pub(crate) const PHASES: u32 = POSITIONS.len() as u32;

/// Splits a TDLib `0xRRGGBB` colour into `[r, g, b]` in `0.0..=1.0`.
pub(crate) fn rgb(color: i32) -> [f32; 3] {
    [
        ((color >> 16) & 0xff) as f32 / 255.0,
        ((color >> 8) & 0xff) as f32 / 255.0,
        (color & 0xff) as f32 / 255.0,
    ]
}

/// The anchors of the four colours in `phase` (`gatherPositions`): every
/// second position starting at `phase`, with y flipped to image coordinates.
fn gather_positions(phase: u32) -> [(f32, f32); 4] {
    let mut result = [(0.0, 0.0); 4];
    for (i, slot) in result.iter_mut().enumerate() {
        let (x, y) = POSITIONS[(phase as usize + i * 2) % POSITIONS.len()];
        *slot = (x, 1.0 - y);
    }
    result
}

/// The anchors while moving from `phase + 1` to `phase`; `progress` runs
/// `0.0..=1.0` (the reference animates towards the lower phase).
pub(crate) fn anchors(phase: u32, progress: f32) -> [(f32, f32); 4] {
    let previous = gather_positions((phase + 1) % PHASES);
    let current = gather_positions(phase % PHASES);
    let mut result = [(0.0, 0.0); 4];
    for i in 0..4 {
        result[i] = (
            previous[i].0 + (current[i].0 - previous[i].0) * progress,
            previous[i].1 + (current[i].1 - previous[i].1) * progress,
        );
    }
    result
}

/// Renders the gradient into a `width`×`height` buffer of `R8G8B8A8` pixels
/// (opaque). `colors` holds three or four colours; more are ignored, fewer
/// than one yields black. The picture is smooth, so a small buffer (tens of
/// pixels a side) scaled up by the renderer is what the official clients do.
pub(crate) fn generate(
    width: usize,
    height: usize,
    colors: &[[f32; 3]],
    phase: u32,
    progress: f32,
) -> Vec<u8> {
    let anchors = anchors(phase, progress);
    let count = colors.len().min(4);
    let mut pixels = vec![0u8; width * height * 4];

    for y in 0..height {
        let center_y = y as f32 / height as f32 - 0.5;
        for x in 0..width {
            let center_x = x as f32 / width as f32 - 0.5;

            // The swirl: the plane is rotated more the farther from the centre.
            let center_distance = (center_x * center_x + center_y * center_y).sqrt();
            let swirl = 0.35 * center_distance;
            let theta = swirl * swirl * 0.8 * 8.0;
            let (sin, cos) = theta.sin_cos();
            let pixel_x = (0.5 + center_x * cos - center_y * sin).clamp(0.0, 1.0);
            let pixel_y = (0.5 + center_x * sin + center_y * cos).clamp(0.0, 1.0);

            let mut sum = 0.0f32;
            let mut mixed = [0.0f32; 3];
            // Out of reach of every anchor (possible near a corner) the
            // reference divides by zero; the nearest colour is used instead.
            let mut nearest = (f32::MAX, [0.0f32; 3]);
            for (color, anchor) in colors[..count].iter().zip(anchors) {
                let dx = pixel_x - anchor.0;
                let dy = pixel_y - anchor.1;
                let distance = (dx * dx + dy * dy).sqrt();
                if distance < nearest.0 {
                    nearest = (distance, *color);
                }
                let mut weight = (0.9 - distance).max(0.0);
                weight *= weight;
                weight *= weight;
                sum += weight;
                for channel in 0..3 {
                    mixed[channel] += weight * color[channel];
                }
            }

            let offset = (y * width + x) * 4;
            for channel in 0..3 {
                let value = if sum > 0.0 {
                    mixed[channel] / sum
                } else {
                    nearest.1[channel]
                };
                pixels[offset + channel] = (value * 255.0).clamp(0.0, 255.0) as u8;
            }
            pixels[offset + 3] = 0xff;
        }
    }

    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_splits_channels() {
        assert_eq!(rgb(0xff8000), [1.0, 128.0 / 255.0, 0.0]);
        // The alpha byte TDLib never sets must not leak into red.
        assert_eq!(rgb(0x7f00_00ff_u32 as i32), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn anchors_take_every_second_position_and_flip_y() {
        let anchors = anchors(0, 1.0);
        assert_eq!(anchors[0], (0.80, 1.0 - 0.10));
        assert_eq!(anchors[1], (0.35, 1.0 - 0.25));
        assert_eq!(anchors[2], (0.20, 1.0 - 0.90));
        assert_eq!(anchors[3], (0.65, 1.0 - 0.75));
    }

    #[test]
    fn anchors_wrap_around_the_phases() {
        // Progress 0 of a phase is the end of the next one.
        assert_eq!(anchors(0, 0.0), anchors(1, 1.0));
        assert_eq!(anchors(7, 0.0), anchors(0, 1.0));
    }

    #[test]
    fn single_colour_fills_the_buffer() {
        let pixels = generate(8, 6, &[[1.0, 0.0, 0.5]], 0, 1.0);
        assert_eq!(pixels.len(), 8 * 6 * 4);
        for pixel in pixels.as_chunks::<4>().0 {
            assert_eq!(*pixel, [255, 0, 127, 255]);
        }
    }

    #[test]
    fn each_anchor_is_dominated_by_its_colour() {
        let colors = [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
        ];
        let size = 64;
        let pixels = generate(size, size, &colors, 0, 1.0);
        // In image space the first colour is anchored at (0.8, 0.9) and the
        // third at (0.2, 0.1).
        let at = |x: f32, y: f32| {
            let offset = ((y * size as f32) as usize * size + (x * size as f32) as usize) * 4;
            [pixels[offset], pixels[offset + 1], pixels[offset + 2]]
        };
        let first = at(0.85, 0.92);
        assert!(first[0] > first[1] && first[0] > first[2], "{first:?}");
        let third = at(0.15, 0.08);
        assert!(third[2] > third[0] && third[2] > third[1], "{third:?}");
    }

    #[test]
    fn three_colours_ignore_the_fourth_anchor() {
        let colors = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let pixels = generate(16, 16, &colors, 3, 0.5);
        // Every pixel is a convex mix of the three colours: channels sum to
        // about one, and nothing is left black.
        for pixel in pixels.as_chunks::<4>().0 {
            let sum = pixel[0] as u32 + pixel[1] as u32 + pixel[2] as u32;
            assert!((252..=256).contains(&sum), "{pixel:?}");
        }
    }
}
