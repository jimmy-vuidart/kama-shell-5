//! What the settings screen draws: the pages on the left, the settings of
//! the chosen one on the right, each in a card. Each page has its module;
//! `controls` holds the rows and controls they share.

mod appearance;
mod audio;
mod controls;
mod input;
mod screens;
mod startup;
mod system;

use appearance::{appearance, external_services, wallpaper};
use audio::audio;
use controls::{card, picker, section, segmented, setting, switch, words};
use input::{game, mouse, shortcuts};
use screens::screens;
use startup::startup;
use system::{default_apps, system};

use coquille_config::UiFont;
use coquille_config::{
    Change, DockPlace, MouseAccelProfile, PerScreen, TouchpadClick, WallpaperDefinition,
    WallpaperMode,
};
use coquille_ipc::ThemeKind;
use coquille_model::OutputRole;
use coquille_ui::glyph::{Glyph, glyph};
use coquille_ui::shine;
use coquille_ui::style::{self, Palette, parse_color};
use iced::widget::{
    Column, Row, button, column, container, pick_list, row, scrollable, slider, space, stack, text,
    text_input, toggler,
};
use iced::{Alignment, Border, Color, Element, Length, Padding};

use crate::app::{App, Message};
use crate::defaults::{self, DefaultCategory};
use crate::model::{self, Choice, Page, ScreenCard};

/// The width of the list of pages.
const SIDEBAR: f32 = 232.0;

/// The widest the settings of a page get.
const PAGE: f32 = 720.0;

/// The width of the drawing of the three screens, without its gaps.
const DRAWING: f32 = 420.0;

/// What is behind everything: translucent glass inside coquille, opaque when standalone.
pub fn backdrop(palette: Palette, connected: bool) -> Color {
    if connected {
        palette.glass
    } else {
        style::alpha(palette.glass_strong, 1.0)
    }
}

pub fn window(app: &App) -> Element<'_, Message> {
    let palette = app.palette();
    let vrule = container(space().width(1).height(Length::Fill))
        .style(move |_| style::fill(palette.separator, 0.0));
    row![sidebar(app, palette), vrule, page(app, palette)].into()
}

fn sidebar<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let title = text("Paramètres")
        .size(20)
        .font(style::semibold())
        .color(palette.text);
    let mut pages: Column<'_, Message> = column![].spacing(4);
    for page in Page::ALL.into_iter().filter(|page| page.available()) {
        pages = pages.push(page_button(page, page == app.page, palette));
    }
    let note = if app.connected() {
        "Chaque changement est enregistré et appliqué aussitôt."
    } else {
        "Hors de coquille : les changements sont enregistrés, et appliqués à son prochain \
         démarrage."
    };
    let note = text(note).size(12).color(palette.muted);
    let content = column![
        container(title).padding(Padding::from([6.0, 10.0])),
        pages,
        space().height(Length::Fill),
        container(note).padding(Padding::from([4.0, 10.0])),
    ]
    .spacing(14);
    container(content)
        .width(SIDEBAR)
        .height(Length::Fill)
        .padding(14)
        .style(move |_| style::fill(palette.glass, 0.0))
        .into()
}

fn page_button<'a>(page: Page, current: bool, palette: Palette) -> Element<'a, Message> {
    let icon = match page {
        Page::Appearance => Glyph::Brush,
        Page::Wallpaper => Glyph::Picture,
        Page::Screens => Glyph::Screens,
        Page::Audio => Glyph::Volume,
        Page::Game => Glyph::Gamepad,
        Page::Mouse => Glyph::Mouse,
        Page::Shortcuts => Glyph::Keyboard,
        Page::DefaultApps => Glyph::Launcher,
        Page::Startup => Glyph::Power,
        Page::ExternalServices => Glyph::Network,
        Page::System => Glyph::Sliders,
    };
    let (color, font) = if current {
        (palette.text, style::semibold())
    } else {
        (palette.muted, style::medium())
    };
    // On metal, the page shown is in brushed gold: no mark beside it.
    let gold = current && palette.metal.is_some();
    let (color, font) = if gold {
        (palette.active_text(), font)
    } else {
        (color, font)
    };
    let mark_color = if current && !gold {
        palette.accent
    } else {
        Color::TRANSPARENT
    };
    let mark = container(space().width(3).height(16)).style(move |_| style::fill(mark_color, 2.0));
    let line = row![
        mark,
        glyph(icon, 18.0, color),
        text(page.name()).size(14).font(font).color(color)
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    let (idle, hover) = if current {
        (palette.card, palette.card)
    } else {
        (Color::TRANSPARENT, palette.hover)
    };
    let entry = button(line)
        .width(Length::Fill)
        .padding(Padding::from([9.0, 8.0]))
        .on_press(Message::Page(page));
    if gold {
        shine::button(
            entry.style(style::active_button(palette, 8.0)),
            palette,
            8.0,
            true,
        )
        .into()
    } else {
        entry.style(style::tinted(idle, hover, 8.0)).into()
    }
}

fn page<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let heading = column![
        text(app.page.name())
            .size(24)
            .font(style::semibold())
            .color(palette.text),
        text(app.page.summary()).size(13).color(palette.muted)
    ]
    .spacing(4);
    let mut content: Column<'_, Message> = column![heading].spacing(18).max_width(PAGE);
    if let Some(error) = &app.error {
        content = content.push(banner(error, palette));
    }
    let settings = match app.page {
        Page::Appearance => appearance(app, palette),
        Page::Wallpaper => wallpaper(app, palette),
        Page::Screens => screens(app, palette),
        Page::Audio => audio(app, palette),
        Page::Game => game(app, palette),
        Page::Mouse => mouse(app, palette),
        Page::Shortcuts => shortcuts(palette),
        Page::DefaultApps => default_apps(app, palette),
        Page::Startup => startup(app, palette),
        Page::ExternalServices => external_services(app, palette),
        Page::System => system(app, palette),
    };
    let content = content.push(settings);
    scrollable(
        container(content)
            .width(Length::Fill)
            .padding(Padding::from([24.0, 28.0])),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Why the last change was not written.
fn banner<'a>(error: &'a str, palette: Palette) -> Element<'a, Message> {
    container(text(error).size(13).color(palette.text))
        .width(Length::Fill)
        .padding(Padding::from([10.0, 14.0]))
        .style(move |_| {
            style::outlined(
                style::alpha(style::DANGER, 0.14),
                style::alpha(style::DANGER, 0.5),
                10.0,
            )
        })
        .into()
}

// ---- The pages ----

// ---- The shapes every page shares ----
