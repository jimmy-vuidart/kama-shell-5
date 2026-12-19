//! Root `iced` view of `coquille-files`: glass sidebar, Nautilus-inspired
//! toolbar with breadcrumb & grouping menu, auto-hidden tab bar, grouped List
//! and Grid views, context menus, dialogs, and the XDG FileChooser bar.

mod content;
pub mod drop_zone;
mod overlays;
mod picker_bar;
mod sidebar;
mod toolbar;

use coquille_ui::style::{self, Palette};
use iced::widget::{column, container, progress_bar, row, space, stack, text};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::{App, Message};
use crate::backend::ops;
use crate::model::entry::format_bytes;

/// Widget id of the search field, focused when the search bar opens.
pub const SEARCH_INPUT: &str = "search";
/// Widget id of the path field, focused when the path is edited.
pub const PATH_INPUT: &str = "path";
/// Widget id of the text field of the New Folder and Rename dialogs.
pub const DIALOG_INPUT: &str = "dialog-input";
/// Widget id of the main scrollable file list/grid (for virtualized scroll resets).
pub const CONTENT_SCROLL: &str = "content-scroll";

/// Width of the left places/volumes sidebar (matches `coquille-settings`).
pub const SIDEBAR_WIDTH: f32 = 232.0;

pub const fn pad(top: f32, right: f32, bottom: f32, left: f32) -> Padding {
    Padding {
        top,
        right,
        bottom,
        left,
    }
}

/// Window backdrop: translucent glass inside coquille, opaque when standalone.
pub fn backdrop(palette: Palette, connected: bool) -> Color {
    if connected {
        palette.glass
    } else {
        style::alpha(palette.glass_strong, 1.0)
    }
}

pub fn window(app: &App) -> Element<'_, Message> {
    // The drop targets of this view register again as they are drawn.
    app.drop_zones.borrow_mut().clear();
    let palette = app.palette();
    let vrule = container(space().width(1).height(Length::Fill))
        .style(move |_| style::fill(palette.separator, 0.0));

    let main_pane = main_column(app, palette);
    let base = row![sidebar::view(app, palette), vrule, main_pane];

    let mut layers: Vec<Element<'_, Message>> = vec![base.into()];

    if app.view_menu_open {
        layers.push(overlays::view_menu(app, palette));
    }
    if let Some(menu) = &app.context_menu
        && let Some(layer) = overlays::context_menu(app, menu, palette)
    {
        layers.push(layer);
    }
    if let Some(dialog) = &app.dialog {
        layers.push(overlays::dialog_modal(dialog, palette));
    }
    if let Some(drag) = app.active_drag() {
        layers.push(overlays::drag_badge(app, drag, palette));
    }
    if app.external_drop_hover {
        layers.push(overlays::external_drop_banner(app, palette));
    }
    if let Some((toast, _)) = &app.toast {
        layers.push(overlays::toast_banner(toast, palette));
    }

    stack(layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn main_column<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let hrule = || {
        container(space().width(Length::Fill).height(1))
            .style(move |_| style::fill(palette.separator, 0.0))
    };

    let mut col = column![toolbar::view(app, palette), hrule()];

    if app.tabs.tabs.len() > 1 {
        col = col.push(toolbar::tabs_bar(app, palette)).push(hrule());
    }
    if app.search_open {
        col = col.push(toolbar::search_bar(app, palette)).push(hrule());
    }
    if let Some(banner) = picker_bar::context_banner(app, palette) {
        col = col.push(banner).push(hrule());
    }

    col = col.push(content::view(app, palette));
    col = col.push(hrule());

    if let Some(picker) = &app.picker {
        col = col.push(picker_bar::footer(picker, palette));
    } else {
        col = col.push(status_bar(app, palette));
    }

    let bg = if app.connected || coquille_ipc::socket_from_env().is_some() {
        palette.glass_strong
    } else {
        style::alpha(palette.glass_strong, 1.0)
    };

    container(col)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| style::fill(bg, 0.0))
        .into()
}

/// Running copy or move: action, file in progress, bar and percentage.
fn transfer_progress<'a>(
    busy: &str,
    p: &ops::TransferProgress,
    palette: Palette,
) -> Element<'a, Message> {
    // « Copie » or « Déplacement », from the busy label.
    let action = busy.split_whitespace().next().unwrap_or(busy);
    let mut label = action.to_owned();
    if p.total_files > 1 {
        let n = (p.done_files + 1).min(p.total_files);
        label.push_str(&format!(" {n}/{}", p.total_files));
    }
    if p.current.is_empty() {
        label.push('…');
    } else {
        label.push_str(&format!(" · {}", p.current));
    }
    let fraction = p.fraction();
    let bar = progress_bar(0.0..=1.0, fraction)
        .length(140)
        .girth(6)
        .style(move |_| progress_bar::Style {
            background: palette.rim.into(),
            bar: palette.accent.into(),
            border: iced::Border::default().rounded(3),
        });
    let content = row![
        text(label)
            .size(11.5)
            .color(palette.text)
            .wrapping(text::Wrapping::None)
            .width(Length::Fixed(260.0)),
        bar,
        text(format!("{:.0} %", fraction * 100.0))
            .size(11.5)
            .color(palette.muted)
            .width(Length::Fixed(34.0)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    container(content)
        .padding(Padding::from([2.0, 10.0]))
        .style(move |_| style::outlined(palette.card, palette.rim, 99.0))
        .into()
}

fn status_bar<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let total = app.visible_entries_count();
    let sel = app.tabs.active().selected.len();
    let mut left = format!("{total} élément{}", if total > 1 { "s" } else { "" });
    if sel > 0 {
        left.push_str(&format!(
            " · {sel} sélectionné{}",
            if sel > 1 { "s" } else { "" }
        ));
    }

    let mut right = row![].spacing(12).align_y(Alignment::Center);
    let progress = app
        .transfer
        .as_ref()
        .and_then(|t| t.lock().ok().map(|p| p.clone()));
    if let (Some(busy), Some(p)) = (&app.busy_task, progress) {
        right = right.push(transfer_progress(busy, &p, palette));
    } else if let Some(busy) = &app.busy_task {
        let pill = container(text(busy).size(11.5).color(palette.text))
            .padding(Padding::from([2.0, 10.0]))
            .style(move |_| style::outlined(palette.card, palette.rim, 99.0));
        right = right.push(pill);
    }
    let usage_label = |value: Element<'static, Message>| {
        row![
            text("Espace utilisé par ce dossier :")
                .size(11.5)
                .color(palette.muted),
            value,
        ]
        .spacing(4)
        .align_y(Alignment::Center)
    };
    if let Some(bytes) = app.disk_usage {
        right = right.push(usage_label(
            text(format_bytes(bytes))
                .size(11.5)
                .color(palette.muted)
                .into(),
        ));
    } else if app.disk_usage_pending {
        right = right.push(usage_label(loader(palette.muted)));
    }
    if let Some(bytes) = app.free_space {
        right = right.push(
            text(format!("Libre : {}", format_bytes(bytes)))
                .size(11.5)
                .color(palette.muted),
        );
    }

    let line = row![
        text(left).size(11.5).color(palette.muted),
        space().width(Length::Fill),
        right,
    ]
    .align_y(Alignment::Center);

    container(line)
        .width(Length::Fill)
        .height(32)
        .padding(Padding::from([0.0, 14.0]))
        .align_y(Alignment::Center)
        .into()
}

/// Fixed-size loader: three dots whose opacity pulses in turn.
fn loader(color: Color) -> Element<'static, Message> {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let active = (ms / 300 % 3) as usize;
    let dots = (0..3).map(|i| {
        let alpha = if i == active { 1.0 } else { 0.35 };
        let c = Color {
            a: color.a * alpha,
            ..color
        };
        container(space())
            .width(5)
            .height(5)
            .style(move |_| container::Style {
                background: Some(c.into()),
                border: iced::Border::default().rounded(99.0),
                ..container::Style::default()
            })
            .into()
    });
    row(dots).spacing(4).align_y(Alignment::Center).into()
}
