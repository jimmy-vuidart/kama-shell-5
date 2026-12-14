//! Overlays: View/Grouping popover, right-click context menu, lightweight
//! modals (New Folder, Rename, Confirm Delete, Properties), and feedback toast.

use coquille_ui::glyph::{Glyph, glyph};
use coquille_ui::shine;
use coquille_ui::style::{self, Palette};
use iced::widget::{
    Column, button, column, container, mouse_area, row, space, text, text_input, toggler,
};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::{App, ContextMenu, ContextTarget, Dialog, DragState, DropTarget, Message};
use crate::backend::ops::ArchiveFormat;
use crate::model::entry::format_bytes;
use crate::model::grouping::GroupBy;
use crate::model::tab::Location;
use crate::view::pad;

fn popup_bg(palette: Palette) -> Color {
    if palette.dark {
        Color::from_rgba8(24, 21, 38, 0.98)
    } else {
        Color::from_rgba8(250, 249, 255, 0.98)
    }
}

pub fn view_menu<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let fv = app.current_folder_view();
    let mut items: Column<'_, Message> = column![].spacing(2);

    items = items.push(section_title("GROUPER PAR", palette));
    for g in GroupBy::ALL {
        items = items.push(menu_check_item(
            g.label(),
            fv.group_by == g,
            palette,
            Message::SetGroupBy(g),
        ));
    }

    items = items.push(menu_sep(palette));
    items = items.push(section_title("OPTIONS", palette));
    items = items.push(menu_check_item(
        "Dossiers en premier",
        app.prefs.dirs_first,
        palette,
        Message::ToggleDirsFirst,
    ));
    items = items.push(menu_check_item(
        "Afficher les fichiers cachés",
        app.prefs.show_hidden,
        palette,
        Message::ToggleShowHidden,
    ));
    items = items.push(menu_item(
        "Tout déplier",
        "",
        palette,
        Message::ExpandAllGroups,
    ));
    items = items.push(menu_item(
        "Définir comme vue par défaut",
        "",
        palette,
        Message::SaveViewAsDefault,
    ));

    let card = container(items)
        .width(250)
        .padding(8)
        .style(move |_| style::outlined(popup_bg(palette), palette.rim, 12.0));

    // Anchor near top-right under the toolbar.
    let positioned = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(pad(52.0, 14.0, 0.0, 0.0))
        .align_x(Alignment::End)
        .align_y(Alignment::Start);

    mouse_area(positioned)
        .on_press(Message::CloseOverlays)
        .into()
}

pub fn context_menu<'a>(
    app: &'a App,
    menu: &'a ContextMenu,
    palette: Palette,
) -> Element<'a, Message> {
    let mut items: Column<'_, Message> = column![].spacing(1);
    let in_trash = app.tabs.active().location == Location::Trash;

    match &menu.target {
        ContextTarget::Entry(entry) => {
            if in_trash {
                items = items.push(menu_item(
                    "Restaurer",
                    "",
                    palette,
                    Message::RestoreSelected,
                ));
                items = items.push(menu_sep(palette));
                items = items.push(menu_danger_item(
                    "Supprimer définitivement",
                    "Suppr",
                    palette,
                    Message::AskDeletePermanent,
                ));
            } else {
                items = items.push(menu_item(
                    "Ouvrir",
                    "Entrée",
                    palette,
                    Message::OpenEntry(entry.clone()),
                ));
                if entry.is_dir {
                    items = items.push(menu_item(
                        "Ouvrir dans un nouvel onglet",
                        "",
                        palette,
                        Message::OpenTab(Location::Directory(entry.path.clone())),
                    ));
                    items = items.push(menu_item(
                        "Ajouter aux signets",
                        "",
                        palette,
                        Message::AddBookmark(entry.path.clone()),
                    ));
                }
                items = items.push(menu_sep(palette));
                items = items.push(menu_item("Couper", "Ctrl+X", palette, Message::CutSelected));
                items = items.push(menu_item(
                    "Copier",
                    "Ctrl+C",
                    palette,
                    Message::CopySelected,
                ));
                items = items.push(menu_item(
                    "Renommer…",
                    "F2",
                    palette,
                    Message::OpenRenameDialog(entry.clone()),
                ));
                items = items.push(menu_sep(palette));
                if entry.is_archive() {
                    items = items.push(menu_item(
                        "Extraire ici",
                        "",
                        palette,
                        Message::ExtractArchive(entry.path.clone(), false),
                    ));
                    items = items.push(menu_item(
                        "Extraire dans un sous-dossier",
                        "",
                        palette,
                        Message::ExtractArchive(entry.path.clone(), true),
                    ));
                } else {
                    items = items.push(menu_item(
                        "Compresser en .tar.zst",
                        "",
                        palette,
                        Message::CompressSelected(ArchiveFormat::TarZst),
                    ));
                    items = items.push(menu_item(
                        "Compresser en .tar.gz",
                        "",
                        palette,
                        Message::CompressSelected(ArchiveFormat::TarGz),
                    ));
                    items = items.push(menu_item(
                        "Compresser en .zip",
                        "",
                        palette,
                        Message::CompressSelected(ArchiveFormat::Zip),
                    ));
                }
                let term_dir = if entry.is_dir {
                    entry.path.clone()
                } else {
                    entry
                        .path
                        .parent()
                        .map(std::path::Path::to_path_buf)
                        .unwrap_or_else(|| entry.path.clone())
                };
                items = items.push(menu_item(
                    "Ouvrir dans le terminal",
                    "",
                    palette,
                    Message::OpenTerminal(term_dir),
                ));
                items = items.push(menu_item(
                    "Copier le chemin",
                    "",
                    palette,
                    Message::CopyPath(entry.path.clone()),
                ));
                items = items.push(menu_sep(palette));
                items = items.push(menu_item(
                    "Propriétés",
                    "",
                    palette,
                    Message::OpenProperties(entry.clone()),
                ));
                items = items.push(menu_danger_item(
                    "Mettre à la corbeille",
                    "Suppr",
                    palette,
                    Message::TrashSelected,
                ));
            }
        }
        ContextTarget::Background => {
            if let Some(dir) = app.tabs.active().location.as_dir() {
                items = items.push(menu_item(
                    "Nouveau dossier…",
                    "Ctrl+Maj+N",
                    palette,
                    Message::OpenNewFolderDialog,
                ));
                items = items.push(menu_item("Coller", "Ctrl+V", palette, Message::Paste));
                items = items.push(menu_sep(palette));
                items = items.push(menu_item(
                    "Ouvrir dans le terminal",
                    "",
                    palette,
                    Message::OpenTerminal(dir.to_path_buf()),
                ));
                items = items.push(menu_item("Actualiser", "F5", palette, Message::Refresh));
            }
        }
        ContextTarget::Bookmark(path) => {
            items = items.push(menu_item(
                "Ouvrir dans un nouvel onglet",
                "",
                palette,
                Message::OpenTab(Location::Directory(path.clone())),
            ));
            items = items.push(menu_danger_item(
                "Retirer des signets",
                "",
                palette,
                Message::RemoveBookmark(path.clone()),
            ));
        }
    }

    let card = container(items)
        .width(236)
        .padding(6)
        .style(move |_| style::outlined(popup_bg(palette), palette.rim, 11.0));

    let max_x = (app.window_size.width - 252.0).max(8.0);
    let max_y = (app.window_size.height - 340.0).max(8.0);
    let left = menu.position.x.clamp(8.0, max_x);
    let top = menu.position.y.clamp(8.0, max_y);

    let positioned = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top,
            right: 0.0,
            bottom: 0.0,
            left,
        });

    mouse_area(positioned)
        .on_press(Message::CloseOverlays)
        .into()
}

pub fn dialog_modal<'a>(dialog: &'a Dialog, palette: Palette) -> Element<'a, Message> {
    let body: Element<'_, Message> = match dialog {
        Dialog::NewFolder { input } => column![
            text("Nouveau dossier")
                .size(16)
                .font(style::bold())
                .color(palette.text),
            text_input("Nom du dossier", input)
                .on_input(Message::DialogInputChanged)
                .on_submit(Message::DialogSubmit)
                .padding(8),
            row![
                space().width(Length::Fill),
                subtle_btn("Annuler", palette, Message::CloseDialog),
                primary_btn("Créer", palette, Message::DialogSubmit),
            ]
            .spacing(8),
        ]
        .spacing(14)
        .into(),

        Dialog::Rename { input, .. } => column![
            text("Renommer")
                .size(16)
                .font(style::bold())
                .color(palette.text),
            text_input("Nouveau nom", input)
                .on_input(Message::DialogInputChanged)
                .on_submit(Message::DialogSubmit)
                .padding(8),
            row![
                space().width(Length::Fill),
                subtle_btn("Annuler", palette, Message::CloseDialog),
                primary_btn("Renommer", palette, Message::DialogSubmit),
            ]
            .spacing(8),
        ]
        .spacing(14)
        .into(),

        Dialog::ConfirmDelete { paths } => column![
            text("Supprimer définitivement ?")
                .size(16)
                .font(style::bold())
                .color(palette.text),
            text(format!(
                "{} élément(s) seront supprimés sans possibilité de restauration.",
                paths.len()
            ))
            .size(13)
            .color(palette.muted),
            row![
                space().width(Length::Fill),
                subtle_btn("Annuler", palette, Message::CloseDialog),
                danger_btn("Supprimer", palette, Message::ConfirmDeletePermanent),
            ]
            .spacing(8),
        ]
        .spacing(14)
        .into(),

        Dialog::Properties { entry, info } => {
            let mut details = column![
                text(&entry.name)
                    .size(16)
                    .font(style::bold())
                    .color(palette.text),
                prop_line("Type", &entry.mime, palette),
                prop_line("Emplacement", &entry.path.display().to_string(), palette),
            ]
            .spacing(8);

            if let Some(info) = info {
                let size_desc = if entry.is_dir {
                    format!(
                        "{} ({} fichier(s), {} dossier(s))",
                        format_bytes(info.total_bytes),
                        info.files,
                        info.dirs
                    )
                } else {
                    format_bytes(info.total_bytes)
                };
                details = details.push(prop_line("Taille", &size_desc, palette));
                details = details.push(prop_line("Permissions", &info.permissions, palette));
                if !entry.is_dir {
                    let path = entry.path.clone();
                    details = details.push(
                        row![
                            text("Exécutable")
                                .size(13)
                                .color(palette.text)
                                .width(Length::Fill),
                            toggler(info.executable)
                                .on_toggle(move |v| Message::ToggleExecutable(path.clone(), v)),
                        ]
                        .align_y(Alignment::Center),
                    );
                }
            } else {
                details =
                    details.push(text("Calcul de la taille…").size(12.5).color(palette.muted));
            }

            details = details.push(
                row![
                    space().width(Length::Fill),
                    primary_btn("Fermer", palette, Message::CloseDialog),
                ]
                .padding(pad(6.0, 0.0, 0.0, 0.0)),
            );
            details.into()
        }
    };

    let card = container(body).width(420).padding(20).style(move |_| {
        style::outlined(style::alpha(palette.glass_strong, 0.98), palette.rim, 14.0)
    });

    let backdrop = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| style::fill(palette.scrim, 0.0));

    mouse_area(backdrop).on_press(Message::CloseDialog).into()
}

/// Floating ghost badge following the pointer during an internal drag-and-drop.
/// Offset by (+16, +16) so the cursor itself remains unobstructed on drop targets.
pub fn drag_badge<'a>(app: &'a App, drag: &'a DragState, palette: Palette) -> Element<'a, Message> {
    let count = drag.paths.len();
    let title = if count == 1 {
        drag.paths[0]
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("1 élément")
            .to_owned()
    } else {
        format!("{count} éléments")
    };

    let is_copy = app.modifiers.control();
    let (action_icon, action_text) = match &drag.hovered_target {
        Some(DropTarget::Trash) => (Glyph::Trash, "Mettre à la corbeille".to_owned()),
        Some(DropTarget::Bookmark) => (Glyph::Bookmark, "Ajouter aux signets".to_owned()),
        Some(target @ DropTarget::Directory(_)) => {
            if is_copy {
                (Glyph::Copy, format!("Copier dans {}", target.label()))
            } else {
                (Glyph::Folder, format!("Déplacer dans {}", target.label()))
            }
        }
        None => (
            if is_copy { Glyph::Copy } else { Glyph::Folder },
            if is_copy {
                "Copier… (déposer sur un dossier)".to_owned()
            } else {
                "Déplacer… (Ctrl pour copier)".to_owned()
            },
        ),
    };

    let has_target = drag.hovered_target.is_some();
    let badge_border = if has_target {
        palette.accent
    } else {
        palette.rim_bright
    };

    let badge = container(
        row![
            glyph(
                action_icon,
                15.0,
                if has_target {
                    palette.accent
                } else {
                    palette.muted
                }
            ),
            column![
                text(title)
                    .size(12.5)
                    .font(style::semibold())
                    .color(palette.text),
                text(action_text).size(11).color(if has_target {
                    palette.accent
                } else {
                    palette.muted
                }),
            ]
            .spacing(1),
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([7.0, 12.0]))
    .style(move |_| style::outlined(style::alpha(palette.glass_strong, 0.96), badge_border, 10.0));

    let left = (app.cursor.x + 16.0).clamp(8.0, (app.window_size.width - 240.0).max(8.0));
    let top = (app.cursor.y + 16.0).clamp(8.0, (app.window_size.height - 64.0).max(8.0));

    container(badge)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(pad(top, 0.0, 0.0, left))
        .into()
}

/// Visual indicator shown when dragging files from another application over the window.
pub fn external_drop_banner<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let dest = app.tabs.active().location.title(app.home.as_deref());
    let pill = container(
        row![
            glyph(Glyph::Download, 16.0, palette.accent),
            text(format!("Déposer ici pour copier dans « {dest} »"))
                .size(13)
                .font(style::semibold())
                .color(palette.text),
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([10.0, 18.0]))
    .style(move |_| {
        style::outlined(
            style::alpha(palette.glass_strong, 0.96),
            palette.accent,
            12.0,
        )
    });

    container(pill)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| style::outlined(style::alpha(palette.accent, 0.08), palette.accent, 0.0))
        .into()
}

pub fn toast_banner<'a>(msg: &'a str, palette: Palette) -> Element<'a, Message> {
    let pill = button(text(msg).size(12).font(style::medium()).color(palette.text))
        .padding(Padding::from([7.0, 14.0]))
        .on_press(Message::ClearToast)
        .style(move |_, _| iced::widget::button::Style {
            background: Some(iced::Background::Color(popup_bg(palette))),
            border: iced::Border {
                color: palette.rim_bright,
                width: 1.0,
                radius: 99.0.into(),
            },
            ..iced::widget::button::Style::default()
        });

    container(pill)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(pad(0.0, 0.0, 44.0, 0.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .into()
}

fn prop_line<'a>(label: &'a str, val: &str, palette: Palette) -> Element<'a, Message> {
    row![
        text(label).size(12.5).color(palette.muted).width(105),
        text(val.to_owned())
            .size(12.5)
            .color(palette.text)
            .width(Length::Fill),
    ]
    .spacing(8)
    .into()
}

fn section_title<'a>(label: &'a str, palette: Palette) -> Element<'a, Message> {
    container(
        text(label)
            .size(10.5)
            .font(style::bold())
            .color(palette.muted),
    )
    .padding(pad(5.0, 8.0, 2.0, 8.0))
    .into()
}

fn menu_sep<'a>(palette: Palette) -> Element<'a, Message> {
    container(
        container(space().width(Length::Fill).height(1))
            .style(move |_| style::fill(palette.separator, 0.0)),
    )
    .padding(Padding::from([4.0, 4.0]))
    .into()
}

fn menu_check_item<'a>(
    label: &'a str,
    checked: bool,
    palette: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let color = if checked {
        palette.accent
    } else {
        palette.text
    };
    let font = if checked {
        style::semibold()
    } else {
        style::regular()
    };
    button(
        row![
            text(label)
                .size(12.5)
                .font(font)
                .color(color)
                .width(Length::Fill),
            text(if checked { "✓" } else { "" })
                .size(12.5)
                .font(style::bold())
                .color(palette.accent),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, 8.0]))
    .on_press(msg)
    .style(style::flat(palette.hover, 7.0))
    .into()
}

fn menu_item<'a>(
    label: &'a str,
    shortcut: &'a str,
    palette: Palette,
    msg: Message,
) -> Element<'a, Message> {
    button(
        row![
            text(label)
                .size(12.5)
                .color(palette.text)
                .width(Length::Fill),
            text(shortcut)
                .size(11)
                .color(style::alpha(palette.muted, 0.7)),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, 8.0]))
    .on_press(msg)
    .style(style::flat(palette.hover, 7.0))
    .into()
}

fn menu_danger_item<'a>(
    label: &'a str,
    shortcut: &'a str,
    _palette: Palette,
    msg: Message,
) -> Element<'a, Message> {
    button(
        row![
            text(label)
                .size(12.5)
                .color(style::DANGER)
                .width(Length::Fill),
            text(shortcut)
                .size(11)
                .color(style::alpha(style::DANGER, 0.7)),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, 8.0]))
    .on_press(msg)
    .style(style::flat(style::alpha(style::DANGER, 0.14), 7.0))
    .into()
}

fn subtle_btn<'a>(label: &'a str, palette: Palette, msg: Message) -> Element<'a, Message> {
    button(
        text(label)
            .size(12.5)
            .font(style::medium())
            .color(palette.text),
    )
    .padding(Padding::from([7.0, 14.0]))
    .on_press(msg)
    .style(style::tinted(palette.card, palette.hover, 8.0))
    .into()
}

fn primary_btn<'a>(label: &'a str, palette: Palette, msg: Message) -> Element<'a, Message> {
    let primary = button(
        text(label)
            .size(12.5)
            .font(style::semibold())
            .color(palette.active_text()),
    )
    .padding(Padding::from([7.0, 16.0]))
    .on_press(msg)
    .style(style::active_button(palette, 8.0));
    shine::button(primary, palette, 8.0, true).into()
}

fn danger_btn<'a>(label: &'a str, _palette: Palette, msg: Message) -> Element<'a, Message> {
    button(
        text(label)
            .size(12.5)
            .font(style::semibold())
            .color(Color::WHITE),
    )
    .padding(Padding::from([7.0, 16.0]))
    .on_press(msg)
    .style(style::tinted(
        style::DANGER,
        style::mix(style::DANGER, Color::WHITE, 0.12),
        8.0,
    ))
    .into()
}
