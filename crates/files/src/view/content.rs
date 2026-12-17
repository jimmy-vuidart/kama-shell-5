//! Main file area: column sort headers, collapsible Windows/Dolphin group
//! headers (shared across List and Grid modes), file rows, responsive grid
//! tiles, and system theme MIME icons.

use std::ops::Range;

use chrono::Local;
use coquille_ui::glyph::{Glyph, glyph};
use coquille_ui::style::{self, Palette};
use iced::widget::{
    Column, Row, button, column, container, image, mouse_area, row, scrollable, space, svg, text,
};
use iced::{Alignment, Color, ContentFit, Element, Length, Padding};

use super::drop_zone::drop_zone;
use crate::app::{App, DropTarget, Message};
use crate::model::entry::{
    FileCategory, FileEntry, SortBy, ViewMode, format_date, format_entry_size, tilde_path,
};
use crate::model::grouping::FileGroup;
use crate::view::{CONTENT_SCROLL, SIDEBAR_WIDTH, pad};

const COL_SIZE_W: f32 = 96.0;
const COL_DATE_W: f32 = 156.0;
const COL_STAR_W: f32 = 34.0;

const GROUP_HEADER_H: f32 = 30.0;
const GROUP_HEADER_GAP: f32 = 4.0;
const GROUP_GAP: f32 = 10.0;
const LIST_ROW_H: f32 = 38.0;
const LIST_ROW_GAP: f32 = 2.0;
const GRID_TILE_H: f32 = 112.0;
const GRID_ROW_GAP: f32 = 8.0;
const OVERSCAN_PX: f32 = 400.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Header {
        group: usize,
    },
    ListRow {
        group: usize,
        entry: usize,
    },
    GridRow {
        group: usize,
        start: usize,
        end: usize,
    },
}

#[derive(Debug, Clone, Copy)]
struct SliceLayout {
    y: f32,
    height: f32,
    kind: RowKind,
}

fn build_layout(
    groups: &[FileGroup],
    app: &App,
    mode: ViewMode,
    cols: usize,
) -> (Vec<SliceLayout>, f32) {
    let mut slices = Vec::new();
    let mut y = 0.0f32;
    let collapsed_set = &app.tabs.active().collapsed_groups;
    for (gi, group) in groups.iter().enumerate() {
        if gi > 0 {
            y += GROUP_GAP;
        }
        let collapsed = group.label.is_some() && collapsed_set.contains(&group.key);
        if group.label.is_some() {
            slices.push(SliceLayout {
                y,
                height: GROUP_HEADER_H,
                kind: RowKind::Header { group: gi },
            });
            y += GROUP_HEADER_H;
            if !collapsed && !group.entries.is_empty() {
                y += GROUP_HEADER_GAP;
            }
        }
        if collapsed {
            continue;
        }
        match mode {
            ViewMode::List => {
                for ei in 0..group.entries.len() {
                    if ei > 0 {
                        y += LIST_ROW_GAP;
                    }
                    slices.push(SliceLayout {
                        y,
                        height: LIST_ROW_H,
                        kind: RowKind::ListRow {
                            group: gi,
                            entry: ei,
                        },
                    });
                    y += LIST_ROW_H;
                }
            }
            ViewMode::Grid => {
                let mut start = 0;
                while start < group.entries.len() {
                    if start > 0 {
                        y += GRID_ROW_GAP;
                    }
                    let end = (start + cols).min(group.entries.len());
                    slices.push(SliceLayout {
                        y,
                        height: GRID_TILE_H,
                        kind: RowKind::GridRow {
                            group: gi,
                            start,
                            end,
                        },
                    });
                    y += GRID_TILE_H;
                    start = end;
                }
            }
        }
    }
    (slices, y)
}

/// Returns `(visible_range, top_spacer, bottom_spacer)` preserving exact total height.
fn visible_window(
    slices: &[SliceLayout],
    total_h: f32,
    scroll_y: f32,
    viewport_h: f32,
) -> (Range<usize>, f32, f32) {
    if slices.is_empty() {
        return (0..0, 0.0, 0.0);
    }
    let min_y = (scroll_y - OVERSCAN_PX).max(0.0);
    let max_y = scroll_y + viewport_h.max(200.0) + OVERSCAN_PX;
    let first = slices.partition_point(|s| s.y + s.height < min_y);
    let last = slices.partition_point(|s| s.y <= max_y).min(slices.len());
    if first >= last {
        return (0..0, total_h, 0.0);
    }
    let top = slices[first].y;
    let tail = &slices[last - 1];
    let bottom = (total_h - (tail.y + tail.height)).max(0.0);
    (first..last, top, bottom)
}

pub fn view<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let fv = app.current_folder_view();
    let groups = app.groups();
    let today = Local::now().date_naive();

    let mut outer: Column<'_, Message> = column![];

    if fv.view == ViewMode::List {
        outer = outer.push(column_header(fv.sort_by, fv.sort_ascending, palette));
        outer = outer.push(
            container(space().width(Length::Fill).height(1))
                .style(move |_| style::fill(palette.separator, 0.0)),
        );
    }

    let body: Element<'_, Message> = if let Some(err) = &app.load_error {
        centered_notice(Glyph::Warning, err, palette)
    } else if app.loading && app.entries.is_empty() {
        centered_notice(Glyph::Refresh, "Chargement…", palette)
    } else if groups.iter().all(|g| g.entries.is_empty()) {
        centered_notice(Glyph::Folder, "Aucun élément à afficher", palette)
    } else {
        let avail_w = (app.window_size.width - SIDEBAR_WIDTH - 48.0).max(260.0);
        let cols = ((avail_w / 122.0).floor() as usize).clamp(2, 10);
        let (slices, total_h) = build_layout(&groups, app, fv.view, cols);
        let viewport_h = if app.viewport_h > 0.0 {
            app.viewport_h
        } else {
            (app.window_size.height - 120.0).max(300.0)
        };
        let (range, top_spacer, bottom_spacer) =
            visible_window(&slices, total_h, app.scroll_y, viewport_h);

        let mut stack_rows: Column<'_, Message> = column![];
        if top_spacer > 0.0 {
            stack_rows = stack_rows.push(space().height(top_spacer));
        }
        let mut cursor_y = top_spacer;
        for slice in &slices[range] {
            let gap = (slice.y - cursor_y).max(0.0);
            if gap > 0.0 {
                stack_rows = stack_rows.push(space().height(gap));
            }
            let el = match slice.kind {
                RowKind::Header { group } => group_header(app, &groups[group], palette),
                RowKind::ListRow { group, entry } => {
                    list_row(app, groups[group].entries[entry].clone(), today, palette)
                }
                RowKind::GridRow { group, start, end } => {
                    let mut r: Row<'_, Message> = row![].spacing(8);
                    for entry in &groups[group].entries[start..end] {
                        r = r.push(grid_tile(app, entry.clone(), palette));
                    }
                    for _ in (end - start)..cols {
                        r = r.push(space().width(Length::Fill));
                    }
                    r.into()
                }
            };
            stack_rows = stack_rows.push(el);
            cursor_y = slice.y + slice.height;
        }
        if bottom_spacer > 0.0 {
            stack_rows = stack_rows.push(space().height(bottom_spacer));
        }
        let inner = container(stack_rows)
            .width(Length::Fill)
            .padding(pad(8.0, 12.0, 18.0, 12.0));
        scrollable(inner)
            .id(CONTENT_SCROLL)
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(|vp| Message::ContentScrolled(vp.absolute_offset().y, vp.bounds().height))
            .into()
    };

    let clickable_area = mouse_area(container(body).width(Length::Fill).height(Length::Fill))
        .on_right_press(Message::RightClickBackground);

    outer = outer.push(clickable_area);
    outer.width(Length::Fill).height(Length::Fill).into()
}

fn centered_notice<'a>(icon: Glyph, label: &'a str, palette: Palette) -> Element<'a, Message> {
    container(
        column![
            glyph(icon, 34.0, style::alpha(palette.muted, 0.55)),
            text(label).size(13.5).color(palette.muted),
        ]
        .spacing(10)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}

fn column_header<'a>(sort_by: SortBy, ascending: bool, palette: Palette) -> Element<'a, Message> {
    let sort_btn = |col: SortBy, align_right: bool| {
        let active = sort_by == col;
        let arrow = if active {
            if ascending { " ▲" } else { " ▼" }
        } else {
            ""
        };
        let color = if active { palette.text } else { palette.muted };
        let txt = text(format!("{}{arrow}", col.label()))
            .size(11.5)
            .font(style::semibold())
            .color(color);
        let btn = button(txt)
            .padding(Padding::from([2.0, 6.0]))
            .on_press(Message::SetSortBy(col))
            .style(style::flat(palette.hover, 5.0));
        if align_right {
            container(btn).align_x(Alignment::End)
        } else {
            container(btn).align_x(Alignment::Start)
        }
    };

    let header = row![
        sort_btn(SortBy::Name, false).width(Length::Fill),
        sort_btn(SortBy::Size, true).width(COL_SIZE_W),
        sort_btn(SortBy::Modified, true).width(COL_DATE_W),
        space().width(COL_STAR_W),
    ]
    .align_y(Alignment::Center);

    container(header)
        .width(Length::Fill)
        .padding(Padding::from([6.0, 18.0]))
        .into()
}

fn group_header<'a>(app: &'a App, group: &FileGroup, palette: Palette) -> Element<'a, Message> {
    let label = group.label.as_deref().unwrap_or_default().to_owned();
    let collapsed = app.tabs.active().collapsed_groups.contains(&group.key);
    let chevron = if collapsed {
        Glyph::ChevronRight
    } else {
        Glyph::ChevronDown
    };
    let count = group.entries.len();
    let count_btn = button(
        text(count.to_string())
            .size(11)
            .font(style::semibold())
            .color(palette.muted),
    )
    .padding(Padding::from([1.0, 7.0]))
    .on_press(Message::SelectGroup(group.key.clone()))
    .style(style::tinted(
        palette.hover,
        style::alpha(palette.accent, 0.22),
        99.0,
    ));

    let rule = container(space().width(Length::Fill).height(1))
        .style(move |_| style::fill(palette.separator, 0.0));

    let header_line = row![
        glyph(chevron, 13.0, palette.muted),
        text(label)
            .size(12.5)
            .font(style::bold())
            .color(palette.text),
        count_btn,
        rule,
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    button(header_line)
        .width(Length::Fill)
        .height(GROUP_HEADER_H)
        .padding(Padding::from([5.0, 8.0]))
        .on_press(Message::ToggleGroupCollapse(group.key.clone()))
        .style(style::flat(palette.hover, 8.0))
        .into()
}

/// Alpha of an entry waiting to be moved by a paste (Ctrl+X).
const CUT_OPACITY: f32 = 0.45;

fn list_row<'a>(
    app: &'a App,
    entry: FileEntry,
    today: chrono::NaiveDate,
    palette: Palette,
) -> Element<'a, Message> {
    let selected = app.tabs.active().selected.contains(&entry.path);
    let is_dragging_self = app
        .active_drag()
        .is_some_and(|d| d.paths.iter().any(|p| p == &entry.path));
    let is_cut = app.cut_paths.contains(&entry.path) || is_dragging_self;
    let starred = app.prefs.is_starred(&entry.path);
    let drop_target = entry
        .is_dir
        .then(|| DropTarget::Directory(entry.path.clone()));
    let drop_lit = drop_target
        .as_ref()
        .is_some_and(|dt| app.is_drop_hovered(dt));

    let icon = file_icon(&entry, 22.0, is_cut, &app.icon_theme, palette);
    let name_color = if is_cut {
        style::alpha(palette.text, CUT_OPACITY)
    } else {
        palette.text
    };

    let mut name_col: Row<'_, Message> = row![
        icon,
        text(entry.name.clone())
            .size(13)
            .font(style::medium())
            .color(name_color),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if let Some(origin) = &entry.trash_origin {
        name_col = name_col.push(
            text(tilde_path(origin, app.home.as_deref()))
                .size(11)
                .color(palette.muted),
        );
    }

    let size_text = text(format_entry_size(&entry))
        .size(12)
        .color(palette.muted);
    let date_text = text(format_date(entry.modified, today))
        .size(12)
        .color(palette.muted);

    let star_color = if starred {
        Color::from_rgb8(0xf6, 0xc4, 0x53)
    } else {
        style::alpha(palette.muted, 0.35)
    };
    let star_glyph = if starred {
        Glyph::StarFilled
    } else {
        Glyph::Star
    };
    let star_btn = button(
        container(glyph(star_glyph, 13.5, star_color))
            .width(26)
            .height(26)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .padding(0)
    .on_press(Message::ToggleStar(entry.path.clone()))
    .style(style::flat(palette.hover, 6.0));

    let content = row![
        container(name_col).width(Length::Fill).clip(true),
        container(size_text)
            .width(COL_SIZE_W)
            .padding(pad(0.0, 10.0, 0.0, 0.0))
            .align_x(Alignment::End),
        container(date_text)
            .width(COL_DATE_W)
            .padding(pad(0.0, 6.0, 0.0, 0.0))
            .align_x(Alignment::End),
        container(star_btn)
            .width(COL_STAR_W)
            .align_x(Alignment::End),
    ]
    .align_y(Alignment::Center);

    let bg = if drop_lit {
        style::alpha(palette.accent, 0.28)
    } else if selected {
        style::alpha(palette.accent, 0.20)
    } else {
        Color::TRANSPARENT
    };
    let border = if drop_lit {
        palette.accent
    } else if selected {
        style::alpha(palette.accent, 0.48)
    } else {
        Color::TRANSPARENT
    };

    let row_box = container(content)
        .width(Length::Fill)
        .height(LIST_ROW_H)
        .align_y(Alignment::Center)
        .padding(Padding::from([5.0, 8.0]))
        .style(move |_| style::outlined(bg, border, 8.0));

    let area = mouse_area(row_box)
        .on_press(Message::ClickEntry(entry.path.clone()))
        .on_double_click(Message::DoubleClickEntry(entry.clone()))
        .on_middle_press(Message::MiddleClickEntry(entry.clone()))
        .on_right_press(Message::RightClickEntry(entry));
    match drop_target {
        Some(dt) => drop_zone(app, dt, area),
        None => area.into(),
    }
}

fn grid_tile<'a>(app: &'a App, entry: FileEntry, palette: Palette) -> Element<'a, Message> {
    let selected = app.tabs.active().selected.contains(&entry.path);
    let is_dragging_self = app
        .active_drag()
        .is_some_and(|d| d.paths.iter().any(|p| p == &entry.path));
    let is_cut = app.cut_paths.contains(&entry.path) || is_dragging_self;
    let drop_target = entry
        .is_dir
        .then(|| DropTarget::Directory(entry.path.clone()));
    let drop_lit = drop_target
        .as_ref()
        .is_some_and(|dt| app.is_drop_hovered(dt));

    let icon = file_icon(&entry, 44.0, is_cut, &app.icon_theme, palette);
    let name_color = if is_cut {
        style::alpha(palette.text, CUT_OPACITY)
    } else {
        palette.text
    };

    let short_name = truncate_chars(&entry.name, 26);

    let inner = column![
        icon,
        text(short_name)
            .size(12)
            .font(style::medium())
            .color(name_color)
            .align_x(Alignment::Center),
        text(format_entry_size(&entry))
            .size(10.5)
            .color(palette.muted),
    ]
    .spacing(6)
    .align_x(Alignment::Center);

    let bg = if drop_lit {
        style::alpha(palette.accent, 0.28)
    } else if selected {
        style::alpha(palette.accent, 0.20)
    } else {
        Color::TRANSPARENT
    };
    let border = if drop_lit {
        palette.accent
    } else if selected {
        style::alpha(palette.accent, 0.48)
    } else {
        Color::TRANSPARENT
    };

    let tile = container(inner)
        .width(Length::Fill)
        .height(GRID_TILE_H)
        .clip(true)
        .padding(Padding::from([10.0, 6.0]))
        .align_x(Alignment::Center)
        .style(move |_| style::outlined(bg, border, 10.0));

    let area = mouse_area(tile)
        .on_press(Message::ClickEntry(entry.path.clone()))
        .on_double_click(Message::DoubleClickEntry(entry.clone()))
        .on_middle_press(Message::MiddleClickEntry(entry.clone()))
        .on_right_press(Message::RightClickEntry(entry));
    match drop_target {
        Some(dt) => drop_zone(app, dt, area),
        None => area.into(),
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Resolves an icon from the system icon theme (`Reversal` -> `Adwaita` ->
/// `hicolor`) with a crisp `coquille-ui` glyph fallback.
fn file_icon<'a>(
    entry: &FileEntry,
    size: f32,
    faded: bool,
    theme: &str,
    palette: Palette,
) -> Element<'a, Message> {
    // Cut (or dragged) entries are drawn at the same alpha as their name.
    let opacity = if faded { CUT_OPACITY } else { 1.0 };
    let primary = entry.icon_name();
    let fallback = entry.category.fallback_icon();
    let found = coquille_apps::find_icon(&primary, theme)
        .or_else(|| coquille_apps::find_icon(fallback, theme));

    if let Some(path) = found {
        let is_svg = path.extension().is_some_and(|e| e == "svg");
        if is_svg {
            return svg(svg::Handle::from_path(path))
                .width(size)
                .height(size)
                .opacity(opacity)
                .into();
        }
        return image(image::Handle::from_path(path))
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .opacity(opacity)
            .into();
    }

    let (g, color) = match entry.category {
        FileCategory::Folder => (Glyph::Folder, palette.accent),
        FileCategory::Image => (Glyph::Picture, Color::from_rgb8(0x10, 0xb9, 0x81)),
        FileCategory::Video => (Glyph::Video, Color::from_rgb8(0xec, 0x48, 0x99)),
        FileCategory::Audio => (Glyph::Music, Color::from_rgb8(0x06, 0xb6, 0xd4)),
        FileCategory::Archive => (Glyph::Archive, Color::from_rgb8(0xf5, 0x9e, 0x0b)),
        _ => (Glyph::FileText, palette.muted),
    };
    let color = if faded {
        style::alpha(color, color.a * CUT_OPACITY)
    } else {
        color
    };
    glyph(g, size * 0.82, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_window_bounds_large_lists_and_keeps_total_height() {
        let mut slices = Vec::new();
        let mut y = 0.0;
        for i in 0..10_000 {
            slices.push(SliceLayout {
                y,
                height: LIST_ROW_H,
                kind: RowKind::ListRow { group: 0, entry: i },
            });
            y += LIST_ROW_H + LIST_ROW_GAP;
        }
        let total = y - LIST_ROW_GAP;
        let (range, top, bottom) = visible_window(&slices, total, 200_000.0, 600.0);
        assert!(range.len() < 45, "got {} rows", range.len());
        let first = &slices[range.start];
        let last = &slices[range.end - 1];
        let rendered_span = (last.y + last.height) - first.y;
        assert!((top + rendered_span + bottom - total).abs() < 1e-2);
    }
}
