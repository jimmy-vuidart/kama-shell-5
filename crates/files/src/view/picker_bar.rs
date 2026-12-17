//! Trash contextual banner and XDG `FileChooser` dialog header/footer bars.

use coquille_ui::shine;
use coquille_ui::style::{self, Palette};
use iced::widget::{button, container, pick_list, row, space, text, text_input};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{App, Message, PickerState};
use crate::model::tab::Location;

/// Optional top context banner (shown for Trash actions or FileChooser context).
pub fn context_banner<'a>(app: &'a App, palette: Palette) -> Option<Element<'a, Message>> {
    if let Some(picker) = &app.picker {
        let requester = if picker.request.app_id.is_empty() {
            "Sélecteur de fichiers système".to_owned()
        } else {
            format!("Demandé par {}", picker.request.app_id)
        };
        let line = row![
            text(&picker.request.title)
                .size(12.5)
                .font(style::semibold())
                .color(palette.text),
            text("·").size(12.5).color(palette.muted),
            text(requester).size(12).color(palette.muted),
            space().width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        return Some(
            container(line)
                .width(Length::Fill)
                .padding(Padding::from([8.0, 14.0]))
                .style(move |_| style::fill(palette.card, 0.0))
                .into(),
        );
    }

    if app.tabs.active().location == Location::Trash {
        let empty_btn = button(
            text("Vider la corbeille")
                .size(12)
                .font(style::semibold())
                .color(style::DANGER),
        )
        .padding(Padding::from([5.0, 11.0]))
        .on_press(Message::AskEmptyTrash)
        .style(style::tinted(
            style::alpha(style::DANGER, 0.14),
            style::alpha(style::DANGER, 0.24),
            7.0,
        ));

        let line = row![
            text("Clic droit sur un élément pour le restaurer à son emplacement d'origine.")
                .size(12)
                .color(palette.muted),
            space().width(Length::Fill),
            empty_btn,
        ]
        .align_y(Alignment::Center);

        return Some(
            container(line)
                .width(Length::Fill)
                .padding(Padding::from([7.0, 14.0]))
                .style(move |_| style::fill(palette.card, 0.0))
                .into(),
        );
    }

    None
}

/// Bottom action bar rendered when `coquille-files` runs in XDG `FileChooser` mode.
pub fn footer<'a>(picker: &'a PickerState, palette: Palette) -> Element<'a, Message> {
    let mut bar = row![].spacing(10).align_y(Alignment::Center);

    if picker.request.mode.is_save() {
        bar = bar.push(text("Nom :").size(12.5).color(palette.muted));
        bar = bar.push(
            text_input("Nom du fichier", &picker.filename)
                .on_input(Message::PickerNameChanged)
                .on_submit(Message::PickerAccept)
                .size(12.5)
                .padding(Padding::from([6.0, 10.0]))
                .width(Length::Fill),
        );
    } else {
        bar = bar.push(space().width(Length::Fill));
    }

    if !picker.request.filters.is_empty() {
        let options: Vec<String> = picker
            .request
            .filters
            .iter()
            .map(|f| f.label.clone())
            .collect();
        let selected = picker
            .active_filter
            .and_then(|idx| options.get(idx).cloned());
        let filter_names = options.clone();
        let list = pick_list(options, selected, move |chosen| {
            let idx = filter_names.iter().position(|n| n == &chosen).unwrap_or(0);
            Message::PickerFilterSelected(idx)
        })
        .text_size(12)
        .padding(Padding::from([6.0, 10.0]));
        bar = bar.push(list);
    }

    let cancel = button(
        text("Annuler")
            .size(12.5)
            .font(style::medium())
            .color(palette.text),
    )
    .padding(Padding::from([7.0, 14.0]))
    .on_press(Message::PickerCancel)
    .style(style::tinted(palette.card, palette.hover, 8.0));

    let accept = button(
        text(&picker.request.accept_label)
            .size(12.5)
            .font(style::semibold())
            .color(palette.active_text()),
    )
    .padding(Padding::from([7.0, 16.0]))
    .on_press(Message::PickerAccept)
    .style(style::active_button(palette, 8.0));
    let accept = shine::button(accept, palette, 8.0, true);

    bar = bar.push(cancel).push(accept);

    container(bar)
        .width(Length::Fill)
        .padding(Padding::from([10.0, 14.0]))
        .style(move |_| style::fill(palette.glass, 0.0))
        .into()
}
