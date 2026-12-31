//! The banners under the cities on the map.

use glyphon::cosmic_text::Align;

use crate::colors::Srgb;
use crate::instances::UIRectInstance;
use crate::text::Label;

/// Pre-computed city banner data for rendering the Civ3-style city label box.
pub struct CityBannerInfo {
    pub screen_x: f32,
    pub screen_y: f32,
    pub pop: i32,
    pub color: Srgb,
    pub line1: String,
    pub line2: String,
    pub text_w: f32,
}

const BANNER_BORDER: f32 = 2.0;
const BANNER_POP_W: f32 = 22.0;
const BANNER_RIGHT_W: f32 = 22.0;
const BANNER_INNER_H: f32 = 30.0;
const BANNER_Y_OFFSET: f32 = 10.0;
pub const BANNER_CHAR_W: f32 = 6.5;
pub const BANNER_TEXT_PAD: f32 = 8.0;
const BANNER_FONT_SIZE: f32 = 11.0;
const BANNER_LINE_H: f32 = 13.0;
const BANNER_POP_FONT: f32 = 14.0;

impl CityBannerInfo {
    fn total_w(&self) -> f32 {
        BANNER_POP_W + self.text_w + BANNER_RIGHT_W + BANNER_BORDER * 2.0
    }

    /// Top-left corner on screen.
    fn origin(&self) -> (f32, f32) {
        (
            self.screen_x - self.total_w() / 2.0,
            self.screen_y + BANNER_Y_OFFSET,
        )
    }

    /// The banner's background rects.
    pub fn push_rects(&self, viewport: [f32; 2], rects: &mut Vec<UIRectInstance>) {
        let (x, y) = self.origin();
        let inner_x = x + BANNER_BORDER;
        let inner_y = y + BANNER_BORDER;
        let total_w = self.total_w();
        let total_h = BANNER_INNER_H + BANNER_BORDER * 2.0;
        let opaque = |color: Srgb| {
            let [r, g, b] = color.to_linear();
            [r, g, b, 1.0]
        };
        let darker = opaque(self.color.darken(0.6));
        for (rect, color) in [
            // Outer border (player color)
            ([x, y, total_w, total_h], opaque(self.color)),
            // Left pop square
            ([inner_x, inner_y, BANNER_POP_W, BANNER_INNER_H], darker),
            // Middle text background (semi-transparent black)
            (
                [inner_x + BANNER_POP_W, inner_y, self.text_w, BANNER_INNER_H],
                [0.0, 0.0, 0.0, 0.7],
            ),
            // Right square
            (
                [
                    inner_x + BANNER_POP_W + self.text_w,
                    inner_y,
                    BANNER_RIGHT_W,
                    BANNER_INNER_H,
                ],
                darker,
            ),
        ] {
            rects.push(UIRectInstance {
                rect,
                color,
                viewport,
            });
        }
    }

    /// The banner's text: population, name and growth, production.
    pub fn push_labels(&self, labels: &mut Vec<Label>) {
        let white = [255, 255, 255];
        let (x, y) = self.origin();
        labels.push(
            Label::new(
                self.pop.to_string(),
                (BANNER_POP_FONT, BANNER_INNER_H),
                [BANNER_POP_W, BANNER_INNER_H],
                [x + BANNER_BORDER, y + BANNER_BORDER],
                white,
            )
            .align(Align::Center),
        );

        let text_x = x + BANNER_BORDER + BANNER_POP_W + 4.0;
        let line1_y = y + BANNER_BORDER + 1.0;
        let line_label = |line: &String, top: f32| {
            Label::new(
                line,
                (BANNER_FONT_SIZE, BANNER_LINE_H),
                [self.text_w - 8.0, BANNER_LINE_H + 2.0],
                [text_x, top],
                white,
            )
        };
        labels.push(line_label(&self.line1, line1_y));
        if !self.line2.is_empty() {
            labels.push(line_label(&self.line2, line1_y + BANNER_LINE_H));
        }
    }
}
