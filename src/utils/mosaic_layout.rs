//! Album mosaic geometry: a port of Telegram iOS
//! `chatMessageBubbleMosaicLayout(maxSize:itemSizes:spacing:fillWidth:)`
//! (`submodules/MosaicLayout/Sources/ChatMessageBubbleMosaicLayout.swift`).
//!
//! Pure maths, no GTK. The result may be slightly wider or taller than
//! `max_size` (the original rounds line widths up); callers scale the frames
//! into whatever width they are given.

/// Which outer edges of the album a cell touches (bit flags, same values as
/// `MosaicItemPosition` on iOS).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MosaicPosition(pub(crate) u8);

impl MosaicPosition {
    pub(crate) const TOP: Self = Self(1);
    pub(crate) const BOTTOM: Self = Self(2);
    pub(crate) const LEFT: Self = Self(4);
    pub(crate) const RIGHT: Self = Self(8);
    /// A cell of a middle line that touches no horizontal edge.
    pub(crate) const INSIDE: Self = Self(16);

    pub(crate) const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// A cell rectangle in the album's coordinate space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct MosaicFrame {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) position: MosaicPosition,
}

impl MosaicFrame {
    fn new(x: f64, y: f64, width: f64, height: f64, position: MosaicPosition) -> Self {
        Self {
            x,
            y,
            width,
            height,
            position,
        }
    }

    fn max_x(&self) -> f64 {
        self.x + self.width
    }

    fn max_y(&self) -> f64 {
        self.y + self.height
    }
}

/// The frames of an album, in item order, and the bounding size.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MosaicLayout {
    pub(crate) frames: Vec<MosaicFrame>,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

const MIN_WIDTH: f64 = 68.0;
const MIN_HEIGHT: f64 = 81.0;

struct Attempt {
    line_counts: Vec<usize>,
    heights: Vec<f64>,
}

/// Lays out `item_sizes` (pixel sizes of the media, only their aspect ratios
/// matter) inside `max_size` with `spacing` between cells.
///
/// `fill_width` makes the three-item "tall first" layout span the whole
/// width, as the iOS media picker does.
pub(crate) fn mosaic_layout(
    max_size: (f64, f64),
    item_sizes: &[(f64, f64)],
    spacing: f64,
    fill_width: bool,
) -> MosaicLayout {
    use MosaicPosition as P;

    let (max_w, max_h) = max_size;
    let mut proportions = String::new();
    // iOS seeds the sum with 1.0; kept, since the thresholds were tuned with it.
    let mut average_ratio = 1.0;
    let mut force_calc = false;

    let ratios: Vec<f64> = item_sizes
        .iter()
        .map(|&(w, h)| {
            let ratio = if h == 0.0 { 1.0 } else { w / h };
            proportions.push(if ratio > 1.2 {
                'w'
            } else if ratio < 0.8 {
                'n'
            } else {
                'q'
            });
            if ratio > 2.0 {
                force_calc = true;
            }
            average_ratio += ratio;
            ratio
        })
        .collect();

    let count = ratios.len();
    let mut frames = vec![MosaicFrame::default(); count];
    let max_ratio = max_w / max_h;
    if count > 0 {
        average_ratio /= count as f64;
    }

    if count == 1 {
        let ratio = ratios[0];
        let height = if ratio > 0.0 && ratio.is_finite() {
            (max_w / ratio).min(max_h).floor()
        } else {
            max_h
        };
        frames[0] = MosaicFrame::new(
            0.0,
            0.0,
            max_w,
            height,
            P::TOP.with(P::LEFT).with(P::RIGHT).with(P::BOTTOM),
        );
    } else if !force_calc {
        if count == 2 {
            if proportions == "ww" && average_ratio > 1.4 * max_ratio && ratios[1] - ratios[0] < 0.2
            {
                let width = max_w;
                let height = (width / ratios[0])
                    .min((width / ratios[1]).min((max_h - spacing) / 2.0))
                    .floor();
                frames[0] =
                    MosaicFrame::new(0.0, 0.0, width, height, P::TOP.with(P::LEFT).with(P::RIGHT));
                frames[1] = MosaicFrame::new(
                    0.0,
                    height + spacing,
                    width,
                    height,
                    P::BOTTOM.with(P::LEFT).with(P::RIGHT),
                );
            } else if proportions == "ww" || proportions == "qq" {
                let width = (max_w - spacing) / 2.0;
                let height = (width / ratios[0])
                    .min((width / ratios[1]).min(max_h))
                    .floor();
                frames[0] = MosaicFrame::new(
                    0.0,
                    0.0,
                    width,
                    height,
                    P::TOP.with(P::LEFT).with(P::BOTTOM),
                );
                frames[1] = MosaicFrame::new(
                    width + spacing,
                    0.0,
                    width,
                    height,
                    P::TOP.with(P::RIGHT).with(P::BOTTOM),
                );
            } else {
                let second_width = (0.5 * (max_w - spacing))
                    .min(
                        ((max_w - spacing) / ratios[0] / (1.0 / ratios[0] + 1.0 / ratios[1]))
                            .round(),
                    )
                    .floor();
                let first_width = max_w - second_width - spacing;
                let height = max_h
                    .min(
                        (first_width / ratios[0])
                            .min(second_width / ratios[1])
                            .round(),
                    )
                    .floor();
                frames[0] = MosaicFrame::new(
                    0.0,
                    0.0,
                    first_width,
                    height,
                    P::TOP.with(P::LEFT).with(P::BOTTOM),
                );
                frames[1] = MosaicFrame::new(
                    first_width + spacing,
                    0.0,
                    second_width,
                    height,
                    P::TOP.with(P::RIGHT).with(P::BOTTOM),
                );
            }
        } else if count == 3 {
            if proportions.starts_with('n') {
                let first_height = max_h;
                let third_height = ((max_h - spacing) * 0.5)
                    .min((ratios[1] * (max_w - spacing) / (ratios[2] + ratios[1])).round());
                let second_height = max_h - third_height - spacing;
                let mut right_width = MIN_WIDTH.max(
                    ((max_w - spacing) * 0.5).min(
                        (third_height * ratios[2])
                            .min(second_height * ratios[1])
                            .round(),
                    ),
                );
                if fill_width {
                    right_width = (max_w / 2.0).floor();
                }
                let mut left_width = (first_height * ratios[0])
                    .min(max_w - spacing - right_width)
                    .round();
                if fill_width {
                    left_width = max_w - spacing - right_width;
                }
                frames[0] = MosaicFrame::new(
                    0.0,
                    0.0,
                    left_width,
                    first_height,
                    P::TOP.with(P::LEFT).with(P::BOTTOM),
                );
                frames[1] = MosaicFrame::new(
                    left_width + spacing,
                    0.0,
                    right_width,
                    second_height,
                    P::RIGHT.with(P::TOP),
                );
                frames[2] = MosaicFrame::new(
                    left_width + spacing,
                    second_height + spacing,
                    right_width,
                    third_height,
                    P::RIGHT.with(P::BOTTOM),
                );
            } else {
                let width = max_w;
                let first_height = (width / ratios[0]).min((max_h - spacing) * 0.66).floor();
                frames[0] = MosaicFrame::new(
                    0.0,
                    0.0,
                    width,
                    first_height,
                    P::TOP.with(P::LEFT).with(P::RIGHT),
                );
                let width = (max_w - spacing) / 2.0;
                let second_height = (max_h - first_height - spacing)
                    .min((width / ratios[1]).min(width / ratios[2]).round());
                frames[1] = MosaicFrame::new(
                    0.0,
                    first_height + spacing,
                    width,
                    second_height,
                    P::LEFT.with(P::BOTTOM),
                );
                frames[2] = MosaicFrame::new(
                    width + spacing,
                    first_height + spacing,
                    width,
                    second_height,
                    P::RIGHT.with(P::BOTTOM),
                );
            }
        } else if count == 4 {
            if proportions.starts_with('w') {
                let w = max_w;
                let h0 = (w / ratios[0]).min((max_h - spacing) * 0.66).round();
                frames[0] = MosaicFrame::new(0.0, 0.0, w, h0, P::TOP.with(P::LEFT).with(P::RIGHT));

                let mut h = ((max_w - 2.0 * spacing) / (ratios[1] + ratios[2] + ratios[3])).round();
                let w0 = MIN_WIDTH.max(((max_w - 2.0 * spacing) * 0.4).min(h * ratios[1]));
                let w2 = MIN_WIDTH
                    .max((max_w - 2.0 * spacing) * 0.33)
                    .max(h * ratios[3]);
                let w1 = w - w0 - w2 - 2.0 * spacing;
                h = MIN_HEIGHT.max((max_h - h0 - spacing).min(h));
                frames[1] = MosaicFrame::new(0.0, h0 + spacing, w0, h, P::LEFT.with(P::BOTTOM));
                frames[2] = MosaicFrame::new(w0 + spacing, h0 + spacing, w1, h, P::BOTTOM);
                frames[3] = MosaicFrame::new(
                    w0 + w1 + 2.0 * spacing,
                    h0 + spacing,
                    w2,
                    h,
                    P::RIGHT.with(P::BOTTOM),
                );
            } else {
                let h = max_h;
                let w0 = (h * ratios[0]).min((max_w - spacing) * 0.6).round();
                frames[0] = MosaicFrame::new(0.0, 0.0, w0, h, P::TOP.with(P::LEFT).with(P::BOTTOM));

                let mut w = ((max_h - 2.0 * spacing)
                    / (1.0 / ratios[1] + 1.0 / ratios[2] + 1.0 / ratios[3]))
                    .round();
                let h0 = (w / ratios[1]).floor();
                let h1 = (w / ratios[2]).floor();
                let h2 = h - h0 - h1 - 2.0 * spacing;
                w = MIN_WIDTH.max((max_w - w0 - spacing).min(w));
                frames[1] = MosaicFrame::new(w0 + spacing, 0.0, w, h0, P::RIGHT.with(P::TOP));
                frames[2] = MosaicFrame::new(w0 + spacing, h0 + spacing, w, h1, P::RIGHT);
                frames[3] = MosaicFrame::new(
                    w0 + spacing,
                    h0 + h1 + 2.0 * spacing,
                    w,
                    h2,
                    P::RIGHT.with(P::BOTTOM),
                );
            }
        }
    }

    if count >= 2 && (force_calc || count >= 5) {
        let cropped: Vec<f64> = ratios
            .iter()
            .map(|&ratio| {
                let cropped = if average_ratio > 1.1 {
                    ratio.max(1.0)
                } else {
                    ratio.min(1.0)
                };
                cropped.clamp(0.66667, 1.7)
            })
            .collect();

        let multi_height = |ratios: &[f64]| -> f64 {
            let sum: f64 = ratios.iter().sum();
            (max_w - (ratios.len() as f64 - 1.0) * spacing) / sum
        };

        let mut attempts: Vec<Attempt> = Vec::new();

        for first in 1..count {
            let second = count - first;
            if first > 3 || second > 3 {
                continue;
            }
            attempts.push(Attempt {
                line_counts: vec![first, second],
                heights: vec![
                    multi_height(&cropped[..first]),
                    multi_height(&cropped[first..]),
                ],
            });
        }

        for first in 1..count.saturating_sub(1) {
            for second in 1..count - first {
                let third = count - first - second;
                let second_limit = if average_ratio < 0.85 { 4 } else { 3 };
                if first > 3 || second > second_limit || third > 3 {
                    continue;
                }
                attempts.push(Attempt {
                    line_counts: vec![first, second, third],
                    heights: vec![
                        multi_height(&cropped[..first]),
                        multi_height(&cropped[first..count - third]),
                        multi_height(&cropped[first + second..]),
                    ],
                });
            }
        }

        for first in 1..count.saturating_sub(2) {
            for second in 1..count - first {
                for third in 1..count - first - second {
                    let fourth = count - first - second - third;
                    if first > 3 || second > 3 || third > 3 || fourth > 3 {
                        continue;
                    }
                    attempts.push(Attempt {
                        line_counts: vec![first, second, third, fourth],
                        heights: vec![
                            multi_height(&cropped[..first]),
                            multi_height(&cropped[first..count - third - fourth]),
                            multi_height(&cropped[first + second..count - fourth]),
                            multi_height(&cropped[first + second + third..]),
                        ],
                    });
                }
            }
        }

        let max_height = (max_w / 3.0 * 4.0).floor();
        let mut optimal: Option<&Attempt> = None;
        let mut optimal_diff = 0.0;
        for attempt in &attempts {
            let mut total_height = spacing * (attempt.heights.len() as f64 - 1.0);
            // iOS tracks the running total here rather than the line height;
            // reproduced as is.
            let mut min_line_height = f64::MAX;
            for h in &attempt.heights {
                total_height += h.floor();
                if total_height < min_line_height {
                    min_line_height = total_height;
                }
            }

            let mut diff = (total_height - max_height).abs();
            let counts = &attempt.line_counts;
            if counts.len() > 1
                && (counts[0] > counts[1]
                    || (counts.len() > 2 && counts[1] > counts[2])
                    || (counts.len() > 3 && counts[2] > counts[3]))
            {
                diff *= 1.5;
            }
            if min_line_height < MIN_WIDTH {
                diff *= 1.5;
            }
            if optimal.is_none() || diff < optimal_diff {
                optimal = Some(attempt);
                optimal_diff = diff;
            }
        }

        if let Some(optimal) = optimal {
            let lines = optimal.line_counts.len();
            let mut index = 0;
            let mut y = 0.0;
            // Index of the last cell of every line, to stretch it afterwards.
            let mut line_ends = Vec::with_capacity(lines);
            for (i, &line_count) in optimal.line_counts.iter().enumerate() {
                let line_height = optimal.heights[i].ceil();
                let mut x = 0.0;

                let mut line_flags = P::default();
                if i == 0 {
                    line_flags = line_flags.with(P::TOP);
                }
                if i == lines - 1 {
                    line_flags = line_flags.with(P::BOTTOM);
                }

                for k in 0..line_count {
                    let mut flags = line_flags;
                    if k == 0 {
                        flags = flags.with(P::LEFT);
                    }
                    if k == line_count - 1 {
                        flags = flags.with(P::RIGHT);
                    }
                    if line_flags == P::default() {
                        flags = P::INSIDE;
                    }

                    let width = (cropped[index] * line_height).ceil();
                    frames[index] = MosaicFrame::new(x, y, width, line_height, flags);
                    x += width + spacing;
                    index += 1;
                }
                line_ends.push(index - 1);
                y += line_height + spacing;
            }

            let max_width = line_ends
                .iter()
                .map(|&end| frames[end].max_x())
                .fold(0.0, f64::max);
            for &end in &line_ends {
                let frame = &mut frames[end];
                frame.width = frame.width.max(max_width - frame.x);
            }
        }
    }

    let mut width: f64 = 0.0;
    let mut height: f64 = 0.0;
    for frame in &frames {
        width = width.max(frame.max_x().round());
        height = height.max(frame.max_y().round());
    }

    MosaicLayout {
        frames,
        width,
        height,
    }
}

/// Scales a layout frame into integer widget coordinates for a container
/// `target_width` wide, snapping both edges so neighbours keep an exact gap.
pub(crate) fn scaled_frame(
    frame: &MosaicFrame,
    layout_width: f64,
    target_width: f64,
) -> (i32, i32, i32, i32) {
    let scale = if layout_width > 0.0 {
        target_width / layout_width
    } else {
        1.0
    };
    let x0 = (frame.x * scale).round();
    let y0 = (frame.y * scale).round();
    let x1 = (frame.max_x() * scale).round();
    let y1 = (frame.max_y() * scale).round();
    (
        x0 as i32,
        y0 as i32,
        (x1 - x0).max(1.0) as i32,
        (y1 - y0).max(1.0) as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values come from running the iOS function itself
    /// (`maxSize` 320×320, `spacing` 2) on the same inputs.
    fn check(sizes: &[(f64, f64)], dims: (f64, f64), expected: &[(f64, f64, f64, f64, u8)]) {
        let layout = mosaic_layout((320.0, 320.0), sizes, 2.0, false);
        assert_eq!((layout.width, layout.height), dims, "size for {sizes:?}");
        assert_eq!(layout.frames.len(), expected.len());
        for (frame, &(x, y, w, h, flags)) in layout.frames.iter().zip(expected) {
            let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
            assert!(
                close(frame.x, x)
                    && close(frame.y, y)
                    && close(frame.width, w)
                    && close(frame.height, h),
                "frame {frame:?} != {:?} for {sizes:?}",
                (x, y, w, h)
            );
            assert_eq!(frame.position.0, flags, "flags for {sizes:?}");
        }
    }

    #[test]
    fn matches_ios_reference() {
        check(
            &[(1280.0, 720.0)],
            (320.0, 180.0),
            &[(0.0, 0.0, 320.0, 180.0, 15)],
        );
        check(
            &[(1280.0, 720.0), (1280.0, 720.0)],
            (320.0, 320.0),
            &[(0.0, 0.0, 320.0, 159.0, 13), (0.0, 161.0, 320.0, 159.0, 14)],
        );
        check(
            &[(1600.0, 600.0), (1500.0, 600.0)],
            (322.0, 380.0),
            &[(0.0, 0.0, 322.0, 189.0, 13), (0.0, 191.0, 322.0, 189.0, 14)],
        );
        check(
            &[(720.0, 1280.0), (1280.0, 720.0)],
            (320.0, 89.0),
            &[(0.0, 0.0, 159.0, 89.0, 7), (161.0, 0.0, 159.0, 89.0, 11)],
        );
        check(
            &[(1000.0, 1000.0), (1000.0, 1000.0)],
            (320.0, 159.0),
            &[(0.0, 0.0, 159.0, 159.0, 7), (161.0, 0.0, 159.0, 159.0, 11)],
        );
        check(
            &[(720.0, 1280.0), (1280.0, 720.0), (1000.0, 1000.0)],
            (320.0, 320.0),
            &[
                (0.0, 0.0, 159.0, 320.0, 7),
                (161.0, 0.0, 159.0, 159.0, 9),
                (161.0, 161.0, 159.0, 159.0, 10),
            ],
        );
        check(
            &[(1280.0, 720.0), (720.0, 1280.0), (1000.0, 1000.0)],
            (320.0, 320.0),
            &[
                (0.0, 0.0, 320.0, 180.0, 13),
                (0.0, 182.0, 159.0, 138.0, 6),
                (161.0, 182.0, 159.0, 138.0, 10),
            ],
        );
        check(
            &[
                (1280.0, 720.0),
                (1280.0, 720.0),
                (1280.0, 720.0),
                (1280.0, 720.0),
            ],
            (320.0, 263.0),
            &[
                (0.0, 0.0, 320.0, 180.0, 13),
                (0.0, 182.0, 104.88888888888889, 81.0, 6),
                (106.88888888888889, 182.0, 106.22222222222223, 81.0, 2),
                (215.11111111111111, 182.0, 104.88888888888889, 81.0, 10),
            ],
        );
        check(
            &[
                (720.0, 1280.0),
                (1280.0, 720.0),
                (1000.0, 1000.0),
                (720.0, 1280.0),
            ],
            (277.0, 320.0),
            &[
                (0.0, 0.0, 180.0, 320.0, 7),
                (182.0, 0.0, 95.0, 53.0, 9),
                (182.0, 55.0, 95.0, 95.0, 8),
                (182.0, 152.0, 95.0, 168.0, 10),
            ],
        );
        check(
            &[
                (1280.0, 720.0),
                (720.0, 1280.0),
                (1000.0, 1000.0),
                (1280.0, 720.0),
                (800.0, 600.0),
            ],
            (322.0, 457.0),
            &[
                (0.0, 0.0, 322.0, 189.0, 13),
                (0.0, 191.0, 159.0, 159.0, 16),
                (161.0, 191.0, 161.0, 159.0, 16),
                (0.0, 352.0, 179.0, 105.0, 6),
                (181.0, 352.0, 141.0, 105.0, 10),
            ],
        );
        check(
            &[
                (720.0, 1280.0),
                (720.0, 1280.0),
                (720.0, 1280.0),
                (720.0, 1280.0),
                (720.0, 1280.0),
                (720.0, 1280.0),
            ],
            (322.0, 318.0),
            &[
                (0.0, 0.0, 106.0, 158.0, 5),
                (108.0, 0.0, 106.0, 158.0, 1),
                (216.0, 0.0, 106.0, 158.0, 9),
                (0.0, 160.0, 106.0, 158.0, 6),
                (108.0, 160.0, 106.0, 158.0, 2),
                (216.0, 160.0, 106.0, 158.0, 10),
            ],
        );
        check(
            &[
                (1280.0, 720.0),
                (720.0, 1280.0),
                (1000.0, 1000.0),
                (1280.0, 720.0),
                (800.0, 600.0),
                (600.0, 800.0),
                (1920.0, 1080.0),
            ],
            (324.0, 358.0),
            &[
                (0.0, 0.0, 324.0, 189.0, 13),
                (0.0, 191.0, 86.0, 86.0, 16),
                (88.0, 191.0, 86.0, 86.0, 16),
                (176.0, 191.0, 148.0, 86.0, 16),
                (0.0, 279.0, 106.0, 79.0, 6),
                (108.0, 279.0, 79.0, 79.0, 2),
                (189.0, 279.0, 135.0, 79.0, 10),
            ],
        );
        check(
            &[
                (1000.0, 1000.0),
                (1000.0, 1000.0),
                (1000.0, 1000.0),
                (1000.0, 1000.0),
                (1000.0, 1000.0),
                (1000.0, 1000.0),
                (1000.0, 1000.0),
                (1000.0, 1000.0),
            ],
            (322.0, 375.0),
            &[
                (0.0, 0.0, 159.0, 159.0, 5),
                (161.0, 0.0, 161.0, 159.0, 9),
                (0.0, 161.0, 106.0, 106.0, 16),
                (108.0, 161.0, 106.0, 106.0, 16),
                (216.0, 161.0, 106.0, 106.0, 16),
                (0.0, 269.0, 106.0, 106.0, 6),
                (108.0, 269.0, 106.0, 106.0, 2),
                (216.0, 269.0, 106.0, 106.0, 10),
            ],
        );
        check(
            &[
                (1280.0, 720.0),
                (720.0, 1280.0),
                (1000.0, 1000.0),
                (1280.0, 720.0),
                (800.0, 600.0),
                (600.0, 800.0),
                (1920.0, 1080.0),
                (1080.0, 1920.0),
                (900.0, 900.0),
            ],
            (323.0, 465.0),
            &[
                (0.0, 0.0, 201.0, 118.0, 5),
                (203.0, 0.0, 120.0, 118.0, 9),
                (0.0, 120.0, 118.0, 118.0, 16),
                (120.0, 120.0, 203.0, 118.0, 16),
                (0.0, 240.0, 183.0, 137.0, 16),
                (185.0, 240.0, 138.0, 137.0, 16),
                (0.0, 379.0, 147.0, 86.0, 6),
                (149.0, 379.0, 86.0, 86.0, 2),
                (237.0, 379.0, 86.0, 86.0, 10),
            ],
        );
        check(
            &[
                (1280.0, 720.0),
                (720.0, 1280.0),
                (1000.0, 1000.0),
                (1280.0, 720.0),
                (800.0, 600.0),
                (600.0, 800.0),
                (1920.0, 1080.0),
                (1080.0, 1920.0),
                (900.0, 900.0),
                (1600.0, 1200.0),
            ],
            (324.0, 426.0),
            &[
                (0.0, 0.0, 201.0, 118.0, 5),
                (203.0, 0.0, 121.0, 118.0, 9),
                (0.0, 120.0, 79.0, 79.0, 16),
                (81.0, 120.0, 135.0, 79.0, 16),
                (218.0, 120.0, 106.0, 79.0, 16),
                (0.0, 201.0, 86.0, 86.0, 16),
                (88.0, 201.0, 147.0, 86.0, 16),
                (237.0, 201.0, 87.0, 86.0, 16),
                (0.0, 289.0, 137.0, 137.0, 6),
                (139.0, 289.0, 185.0, 137.0, 10),
            ],
        );
        check(
            &[(3000.0, 1000.0), (1000.0, 1000.0)],
            (322.0, 511.0),
            &[(0.0, 0.0, 322.0, 189.0, 13), (0.0, 191.0, 322.0, 320.0, 14)],
        );
        check(
            &[(3000.0, 1000.0), (1000.0, 1000.0), (720.0, 1280.0)],
            (321.0, 440.0),
            &[
                (0.0, 0.0, 201.0, 118.0, 5),
                (203.0, 0.0, 118.0, 118.0, 9),
                (0.0, 120.0, 321.0, 320.0, 14),
            ],
        );
    }

    #[test]
    fn empty_album_is_empty() {
        let layout = mosaic_layout((320.0, 320.0), &[], 2.0, false);
        assert!(layout.frames.is_empty());
        assert_eq!((layout.width, layout.height), (0.0, 0.0));
    }

    #[test]
    fn frames_never_overlap() {
        let pool = [
            (1280.0, 720.0),
            (720.0, 1280.0),
            (1000.0, 1000.0),
            (2400.0, 800.0),
            (600.0, 800.0),
        ];
        for n in 1..=10usize {
            for shift in 0..pool.len() {
                let sizes: Vec<_> = (0..n).map(|i| pool[(i + shift) % pool.len()]).collect();
                let layout = mosaic_layout((320.0, 320.0), &sizes, 2.0, false);
                for (i, a) in layout.frames.iter().enumerate() {
                    assert!(a.width > 0.0 && a.height > 0.0, "{n}/{shift}: empty cell");
                    for b in &layout.frames[i + 1..] {
                        let apart = a.max_x() <= b.x + 1e-9
                            || b.max_x() <= a.x + 1e-9
                            || a.max_y() <= b.y + 1e-9
                            || b.max_y() <= a.y + 1e-9;
                        assert!(apart, "{n}/{shift}: {a:?} overlaps {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn fill_width_spans_three_items() {
        let sizes = [(720.0, 1280.0), (1280.0, 720.0), (1000.0, 1000.0)];
        let layout = mosaic_layout((320.0, 320.0), &sizes, 2.0, true);
        assert_eq!(layout.frames[1].max_x(), 320.0);
        assert_eq!(layout.frames[0].width, 158.0);
    }

    #[test]
    fn scaled_frames_keep_the_gap() {
        let sizes = [(1000.0, 1000.0), (1000.0, 1000.0)];
        let layout = mosaic_layout((320.0, 320.0), &sizes, 2.0, false);
        let a = scaled_frame(&layout.frames[0], layout.width, 320.0);
        let b = scaled_frame(&layout.frames[1], layout.width, 320.0);
        assert_eq!(a, (0, 0, 159, 159));
        assert_eq!(b, (161, 0, 159, 159));
        let half = scaled_frame(&layout.frames[1], layout.width, 160.0);
        assert_eq!(half.0 + half.2, 160);
    }
}
