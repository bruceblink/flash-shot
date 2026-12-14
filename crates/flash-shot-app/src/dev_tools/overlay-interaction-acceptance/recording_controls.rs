//! Locate the Record page's actual painted buttons, not stale row coordinates.
//! The caller must capture the current foreground controller and hit-test
//! the resulting desktop coordinate before injecting input.

use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ButtonKind {
    Primary,
    PauseOrResume,
}

pub(super) struct ButtonImage<'a> {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) stride: usize,
    pub(super) bgra: &'a [u8],
}

pub(super) struct ButtonPalette {
    pub(super) primary: [[u8; 3]; 2],
    pub(super) secondary: [[u8; 3]; 2],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PaintedButton {
    pub(super) left: usize,
    pub(super) top: usize,
    pub(super) right: usize,
    pub(super) bottom: usize,
}

impl PaintedButton {
    pub(super) fn center(self) -> (usize, usize) {
        (
            self.left + (self.right - self.left) / 2,
            self.top + (self.bottom - self.top) / 2,
        )
    }
}

impl ButtonImage<'_> {
    fn valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.width.checked_mul(4).is_some_and(|n| self.stride >= n)
            && self.stride.checked_mul(self.height) == Some(self.bgra.len())
            && self
                .width
                .checked_mul(self.height)
                .is_some_and(|n| n <= 16 * 1024 * 1024)
    }

    fn matches(&self, x: usize, y: usize, colors: &[[u8; 3]]) -> bool {
        let i = y * self.stride + x * 4;
        let rgb = [self.bgra[i + 2], self.bgra[i + 1], self.bgra[i]];
        colors
            .iter()
            .any(|color| rgb.iter().zip(color).all(|(a, b)| a.abs_diff(*b) <= 3))
    }

    /// A solid button fill is connected around its text/rounded corners.
    /// Require its measured shape and substantial fill density; isolated
    /// accent-colored glyphs, borders and status text do not qualify.
    fn buttons(&self, colors: &[[u8; 3]], scale: f32, region: PaintedButton) -> Vec<PaintedButton> {
        let w = region.right - region.left;
        let h = region.bottom - region.top;
        let mut seen = vec![false; w * h];
        let mut buttons = Vec::new();
        let mut stack = Vec::new();
        let scaled = |n: f32| (n * scale).round() as usize;
        for y in 0..h {
            for x in 0..w {
                let index = y * w + x;
                if seen[index] || !self.matches(region.left + x, region.top + y, colors) {
                    continue;
                }
                seen[index] = true;
                stack.push(index);
                let (mut left, mut right, mut top, mut bottom) = (x, x + 1, y, y + 1);
                let mut count = 0;
                while let Some(index) = stack.pop() {
                    let x = index % w;
                    let y = index / w;
                    count += 1;
                    left = left.min(x);
                    right = right.max(x + 1);
                    top = top.min(y);
                    bottom = bottom.max(y + 1);
                    let neighbors = [
                        x.checked_sub(1).map(|x| y * w + x),
                        (x + 1 < w).then_some(index + 1),
                        y.checked_sub(1).map(|y| y * w + x),
                        (y + 1 < h).then_some(index + w),
                    ];
                    for next in neighbors.into_iter().flatten() {
                        if !seen[next]
                            && self.matches(region.left + next % w, region.top + next / w, colors)
                        {
                            seen[next] = true;
                            stack.push(next);
                        }
                    }
                }
                let width = right - left;
                let height = bottom - top;
                if (scaled(40.0)..=scaled(320.0)).contains(&width)
                    && (scaled(28.0)..=scaled(42.0)).contains(&height)
                    && count * 2 >= width * height
                {
                    buttons.push(PaintedButton {
                        left: region.left + left,
                        right: region.left + right,
                        top: region.top + top,
                        bottom: region.top + bottom,
                    });
                }
            }
        }
        buttons
    }
}

fn unique(mut found: Vec<PaintedButton>, name: &str) -> io::Result<PaintedButton> {
    if found.len() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "expected exactly one painted Record-page {name}, found {}",
                found.len()
            ),
        ));
    }
    Ok(found.remove(0))
}

/// The wide Record page has one filled primary action below the header,
/// to the right of the navigation rail. When active, the secondary
/// Pause/Resume control is immediately to its right on the same row.
/// Search actual pixels for both, and reject ambiguity. No absolute
/// vertical row, text-width guess, or previous click position is reused.
pub(super) fn locate(
    image: &ButtonImage<'_>,
    palette: &ButtonPalette,
    scale: f32,
    kind: ButtonKind,
) -> io::Result<PaintedButton> {
    if !image.valid()
        || !scale.is_finite()
        || !(1.0..=4.0).contains(&scale)
        || image.width as f32 / scale < 640.0
        || image.height as f32 / scale < 500.0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid wide Record-page image or scale",
        ));
    }
    let scaled = |n: f32| (n * scale).round() as usize;
    // Exclude the global Capture header action and the navigation rail.
    let region = PaintedButton {
        left: scaled(150.0),
        top: scaled(105.0),
        right: image.width,
        bottom: image.height,
    };
    let primary = unique(
        image.buttons(&palette.primary, scale, region),
        "primary button",
    )?;
    if kind == ButtonKind::Primary {
        return Ok(primary);
    }
    let region = PaintedButton {
        left: primary.right,
        right: image.width.min(primary.right.saturating_add(scaled(350.0))),
        top: primary.top.saturating_sub(scaled(6.0)),
        bottom: image.height.min(primary.bottom.saturating_add(scaled(6.0))),
    };
    if region.left >= region.right {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no visible space for Pause/Resume",
        ));
    }
    let candidates = image
        .buttons(&palette.secondary, scale, region)
        .into_iter()
        .filter(|button| {
            button.left.saturating_sub(primary.right) <= scaled(24.0)
                && button.top.abs_diff(primary.top) <= scaled(5.0)
                && button.bottom.abs_diff(primary.bottom) <= scaled(5.0)
        })
        .collect();
    unique(candidates, "Pause/Resume button")
}

#[cfg(test)]
mod tests {
    use super::*;
    const ACCENT: [u8; 3] = [84, 214, 255];
    const HOVER: [u8; 3] = [130, 226, 255];
    const SECONDARY: [u8; 3] = [26, 38, 49];
    const SECONDARY_HOVER: [u8; 3] = [32, 50, 63];

    struct Fixture {
        pixels: Vec<u8>,
        width: usize,
        height: usize,
        stride: usize,
    }
    impl Fixture {
        fn new(scale: usize) -> Self {
            let (width, height) = (980 * scale, 700 * scale);
            let stride = width * 4 + 8;
            let mut fixture = Self {
                pixels: vec![0; stride * height],
                width,
                height,
                stride,
            };
            // Global Capture header and nav text must not become candidates.
            fixture.paint([850 * scale, 20 * scale, 950 * scale, 56 * scale], ACCENT);
            fixture.paint([35 * scale, 240 * scale, 120 * scale, 276 * scale], ACCENT);
            fixture
        }
        fn paint(&mut self, rect: [usize; 4], rgb: [u8; 3]) {
            for y in rect[1]..rect[3] {
                for x in rect[0]..rect[2] {
                    let i = y * self.stride + x * 4;
                    self.pixels[i..i + 4].copy_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
                }
            }
        }
        fn image(&self) -> ButtonImage<'_> {
            ButtonImage {
                width: self.width,
                height: self.height,
                stride: self.stride,
                bgra: &self.pixels,
            }
        }
    }
    fn palette() -> ButtonPalette {
        ButtonPalette {
            primary: [ACCENT, HOVER],
            secondary: [SECONDARY, SECONDARY_HOVER],
        }
    }
    #[test]
    fn b6b2_live_record_control_tracks_shifted_row_and_changed_label_width() {
        for scale in [1, 2] {
            let mut f = Fixture::new(scale);
            let x = 340 * scale;
            let y = 255 * scale;
            f.paint([x, y, x + 120 * scale, y + 36 * scale], ACCENT);
            f.paint(
                [
                    x + 12 * scale,
                    y + 12 * scale,
                    x + 108 * scale,
                    y + 24 * scale,
                ],
                [11, 16, 21],
            );
            f.paint(
                [x + 130 * scale, y + scale, x + 200 * scale, y + 35 * scale],
                SECONDARY,
            );
            let primary =
                locate(&f.image(), &palette(), scale as f32, ButtonKind::Primary).unwrap();
            let pause = locate(
                &f.image(),
                &palette(),
                scale as f32,
                ButtonKind::PauseOrResume,
            )
            .unwrap();
            assert_eq!(primary.center(), (400 * scale, 273 * scale));
            assert_eq!(pause.center(), (505 * scale, 273 * scale));

            let mut f = Fixture::new(scale);
            // After Record -> Stop changes label width; Resume also grows.
            let x = 340 * scale;
            let y = 280 * scale;
            f.paint([x, y, x + 70 * scale, y + 36 * scale], HOVER);
            f.paint(
                [x + 80 * scale, y + scale, x + 180 * scale, y + 35 * scale],
                SECONDARY_HOVER,
            );
            assert_eq!(
                locate(&f.image(), &palette(), scale as f32, ButtonKind::Primary)
                    .unwrap()
                    .center(),
                (375 * scale, 298 * scale)
            );
            assert_eq!(
                locate(
                    &f.image(),
                    &palette(),
                    scale as f32,
                    ButtonKind::PauseOrResume
                )
                .unwrap()
                .center(),
                (470 * scale, 298 * scale)
            );
        }
    }
    #[test]
    fn b6b2_live_record_control_rejects_absent_ambiguous_and_malformed_targets() {
        let mut f = Fixture::new(1);
        assert!(locate(&f.image(), &palette(), 1.0, ButtonKind::Primary).is_err());
        f.paint([340, 255, 460, 291], ACCENT);
        assert!(locate(&f.image(), &palette(), 1.0, ButtonKind::PauseOrResume).is_err());
        f.paint([340, 350, 460, 386], ACCENT);
        assert!(locate(&f.image(), &palette(), 1.0, ButtonKind::Primary).is_err());
        assert!(locate(&f.image(), &palette(), f32::NAN, ButtonKind::Primary).is_err());
        let mut image = f.image();
        image.stride = 1;
        assert!(locate(&image, &palette(), 1.0, ButtonKind::Primary).is_err());
    }
}
