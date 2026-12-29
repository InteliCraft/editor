//! The five stars of a plugin's rating, IntelliJ's `RatesPanel`.

use gpui_kit::prelude::*;
use gpui_kit::{App, IntoElement, RenderOnce, Window, div, relative};
use ij_assets::{IconSize, IjIcon, icons};

/// The stars of the scale (`RatesPanel.MAX_RATE`).
pub(crate) const MAX_RATING: usize = 5;

/// How much of the star after the full ones is filled, by the first decimal
/// of the average. `RatesPanel` picks `AllIcons.Ide.Rating1`–`Rating4` this
/// way: no fill for `.0`, the left 4, 5, 6 and 7 elevenths of the star for
/// `.1`–`.2`, `.3`–`.4`, `.5`–`.6` and `.7`–`.8`, and a whole star for `.9`.
const PARTIAL_FILLS: [f32; 10] = [
    0.,
    4. / 11.,
    4. / 11.,
    5. / 11.,
    5. / 11.,
    6. / 11.,
    6. / 11.,
    7. / 11.,
    7. / 11.,
    1.,
];

/// The star's shape inside its icon: it starts this far in and is this
/// wide, as fractions of the icon (`nodes/star.svg`: 1.8 to 14.2 of 16).
const STAR_LEFT: f32 = 1.8 / 16.;
const STAR_WIDTH: f32 = 12.4 / 16.;

/// How much of each star an `average` of 0–5 fills, 0.0–1.0 of the star's
/// shape, as `RatesPanel.setRate` draws it.
pub(crate) fn star_fills(average: f64) -> [f32; MAX_RATING] {
    let average = if average.is_finite() {
        average.clamp(0., MAX_RATING as f64)
    } else {
        0.
    };
    let full = average as usize;
    // Tenths, rounded so that 4.3 (4.2999…) reads as `.3`.
    let tenths = ((average * 10.).round() as usize) % 10;
    std::array::from_fn(|star| match star {
        star if star < full => 1.,
        star if star == full => PARTIAL_FILLS[tenths],
        _ => 0.,
    })
}

/// A rating as five stars: full, partly filled and empty.
#[derive(IntoElement)]
pub(crate) struct RatingStars {
    average: f64,
}

impl RatingStars {
    /// The stars of an average of 1.0–5.0.
    pub(crate) fn new(average: f64) -> Self {
        Self { average }
    }
}

impl RenderOnce for RatingStars {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let size = IconSize::XSmall.pixels(window.rem_size());
        let icon = |key| IjIcon::new(key).size(IconSize::XSmall);
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .children(star_fills(self.average).map(|fill| {
                div()
                    .relative()
                    .flex_none()
                    .size(size)
                    .child(icon(if fill >= 1. {
                        icons::nodes::STAR
                    } else {
                        icons::nodes::STAR_EMPTY
                    }))
                    .when(fill > 0. && fill < 1., |this| {
                        // The filled star over the empty one, cut off where
                        // the fill ends.
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .h_full()
                                .w(relative(STAR_LEFT + fill * STAR_WIDTH))
                                .overflow_hidden()
                                .child(icon(icons::nodes::STAR)),
                        )
                    })
            }))
    }
}

/// A rating as text: `4.5`, and `4` for a whole number, as IntelliJ writes
/// it (`presentableRating`).
pub(crate) fn rating_text(average: f64) -> String {
    format!("{average:.1}").trim_end_matches(".0").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_fill_as_rates_panel_draws_them() {
        assert_eq!(star_fills(5.), [1.; 5]);
        assert_eq!(star_fills(0.), [0.; 5]);
        assert_eq!(star_fills(3.), [1., 1., 1., 0., 0.]);
        assert_eq!(star_fills(4.5), [1., 1., 1., 1., 6. / 11.]);
        assert_eq!(star_fills(4.3), [1., 1., 1., 1., 5. / 11.]);
        assert_eq!(star_fills(2.1), [1., 1., 4. / 11., 0., 0.]);
        assert_eq!(star_fills(1.8), [1., 7. / 11., 0., 0., 0.]);
        // `.9` is a whole star, as upstream.
        assert_eq!(star_fills(3.9), [1., 1., 1., 1., 0.]);
        // Out of range and not a number.
        assert_eq!(star_fills(9.), [1.; 5]);
        assert_eq!(star_fills(-1.), [0.; 5]);
        assert_eq!(star_fills(f64::NAN), [0.; 5]);
    }

    #[test]
    fn ratings_read_as_intellij_writes_them() {
        assert_eq!(rating_text(4.5), "4.5");
        assert_eq!(rating_text(4.0), "4");
        assert_eq!(rating_text(3.96), "4");
        assert_eq!(rating_text(4.25), "4.2");
    }
}
