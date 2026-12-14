//! The indicator of the hardware keys: a small pill of glass with a symbol,
//! the words and, for a level, a gauge in the accent color.

use coquille_ui::shine;
use iced::widget::{Space, container, row, stack, text};
use iced::{Alignment, Element, Length};

use super::icons::{self, Glyph};
use super::style::{self, Palette};
use crate::app::Message;
use crate::model::osd::{HEIGHT, Reading, WIDTH};

/// The width of the gauge, and its thickness.
const GAUGE: f32 = 72.0;
const GAUGE_THICKNESS: f32 = 4.0;

pub fn view<'a>(reading: Reading, palette: Palette) -> Element<'a, Message> {
    let symbol = match reading {
        Reading::Volume { muted: true, .. } => Glyph::Muted,
        Reading::Volume { .. } => Glyph::Volume,
        Reading::Microphone { muted: true } => Glyph::MicrophoneOff,
        Reading::Microphone { muted: false } => Glyph::Microphone,
        Reading::Brightness { .. } => Glyph::Sun,
    };
    let mut content = row![
        icons::glyph(symbol, 18.0, palette.text),
        text(reading.label())
            .size(13)
            .font(style::medium())
            .color(palette.text)
            .width(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if let Some(level) = reading.level() {
        let track = container(Space::new().width(GAUGE).height(GAUGE_THICKNESS))
            .style(move |_| style::fill(palette.separator, GAUGE_THICKNESS / 2.0));
        let filled = container(
            Space::new()
                .width((GAUGE * level).max(GAUGE_THICKNESS))
                .height(GAUGE_THICKNESS),
        )
        .style(move |_| style::fill(palette.accent, GAUGE_THICKNESS / 2.0));
        content = content.push(stack![track, filled]);
    }
    let radius = HEIGHT as f32 / 2.0;
    shine::panel(
        container(content)
            .width(WIDTH as f32)
            .height(HEIGHT as f32)
            .padding([0.0, 18.0])
            .center_y(HEIGHT as f32)
            .style(move |_| style::outlined(palette.glass_strong, palette.rim, radius)),
        palette,
        radius,
    )
    .into()
}
