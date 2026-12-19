//! Operations panel at the bottom of the sidebar, after Nautilus' operations
//! popover: one card per running job (title, « x sur y — n minutes restantes »,
//! bar, cancel button), then finished jobs with their outcome.

use coquille_ui::glyph::{Glyph, glyph};
use coquille_ui::style::{self, Palette};
use iced::widget::{Column, button, column, container, progress_bar, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::jobs::{self, Job, JobKind, JobState};
use crate::app::{App, Message};
use crate::model::entry::format_bytes;

/// Height beyond which the list scrolls, so places stay reachable.
const MAX_HEIGHT: f32 = 260.0;

pub fn panel<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let running = app.jobs.running_count();
    let title = if running > 0 {
        format!(
            "{running} opération{} en cours",
            if running > 1 { "s" } else { "" }
        )
    } else {
        "Opérations terminées".to_owned()
    };
    let mut header = row![
        text(title)
            .size(11.5)
            .font(style::medium())
            .color(palette.muted)
            .width(Length::Fill)
    ]
    .align_y(Alignment::Center);
    if app.jobs.finished_count() > 0 {
        header = header.push(
            button(text("Effacer").size(11.5).color(palette.accent))
                .padding(Padding::from([2.0, 6.0]))
                .on_press(Message::ClearFinishedJobs)
                .style(style::tinted(Color::TRANSPARENT, palette.hover, 6.0)),
        );
    }

    let mut list: Column<'_, Message> = column![].spacing(6);
    for job in app.jobs.iter() {
        list = list.push(job_card(job, palette));
    }

    let body = column![
        container(space().width(Length::Fill).height(1))
            .style(move |_| style::fill(palette.separator, 0.0)),
        container(header).padding(Padding::from([6.0, 14.0])),
        container(
            scrollable(container(list).padding(Padding::from([0.0, 10.0]))).height(Length::Shrink)
        )
        .max_height(MAX_HEIGHT)
        .padding(Padding {
            bottom: 10.0,
            ..Padding::ZERO
        }),
    ];
    body.into()
}

fn kind_glyph(kind: JobKind) -> Glyph {
    match kind {
        JobKind::Copy => Glyph::FileText,
        JobKind::Move => Glyph::Folder,
        JobKind::Trash | JobKind::Delete => Glyph::Trash,
        JobKind::Restore => Glyph::History,
        JobKind::Archive => Glyph::HardDrive,
    }
}

fn small_icon_button<'a>(icon: Glyph, palette: Palette, msg: Message) -> Element<'a, Message> {
    button(
        container(glyph(icon, 11.0, palette.muted))
            .width(22)
            .height(22)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .padding(0)
    .on_press(msg)
    .style(style::tinted(Color::TRANSPARENT, palette.hover, 11.0))
    .into()
}

fn job_card<'a>(job: &'a Job, palette: Palette) -> Element<'a, Message> {
    let (icon, icon_color, title, detail, action) = match &job.state {
        JobState::Running => {
            let detail = match job.snapshot() {
                Some(p) if p.total_bytes > 0 => {
                    let mut d = format!(
                        "{} sur {}",
                        format_bytes(p.done_bytes),
                        format_bytes(p.total_bytes)
                    );
                    if let Some(left) = jobs::remaining(&p, job.started.elapsed()) {
                        d.push_str(" — ");
                        d.push_str(&jobs::format_remaining(left));
                    }
                    d
                }
                Some(_) => "Préparation…".to_owned(),
                None => "En cours…".to_owned(),
            };
            let action = job
                .progress
                .as_ref()
                .map(|_| small_icon_button(Glyph::Close, palette, Message::CancelJob(job.id)));
            (
                kind_glyph(job.kind),
                palette.accent,
                job.title.clone(),
                detail,
                action,
            )
        }
        JobState::Done(msg) => (
            Glyph::Check,
            palette.accent,
            msg.clone(),
            "Terminé".to_owned(),
            Some(small_icon_button(
                Glyph::Close,
                palette,
                Message::DismissJob(job.id),
            )),
        ),
        JobState::Failed(err) => (
            Glyph::Warning,
            style::DANGER,
            job.title.clone(),
            err.clone(),
            Some(small_icon_button(
                Glyph::Close,
                palette,
                Message::DismissJob(job.id),
            )),
        ),
        JobState::Cancelled => (
            Glyph::Close,
            palette.muted,
            job.title.clone(),
            "Annulé".to_owned(),
            Some(small_icon_button(
                Glyph::Close,
                palette,
                Message::DismissJob(job.id),
            )),
        ),
    };

    let mut texts = column![
        text(title)
            .size(12)
            .font(style::medium())
            .color(palette.text)
            .wrapping(text::Wrapping::WordOrGlyph),
        text(detail).size(11).color(palette.muted),
    ]
    .spacing(2)
    .width(Length::Fill);
    if job.is_running() {
        let bar: Element<'a, Message> = match job.snapshot() {
            Some(p) => progress_bar(0.0..=1.0, p.fraction())
                .girth(4)
                .style(move |_| progress_bar::Style {
                    background: palette.rim.into(),
                    bar: palette.accent.into(),
                    border: iced::Border::default().rounded(2),
                })
                .into(),
            // No measure: a thin full track says « busy ».
            None => container(space().width(Length::Fill).height(4))
                .style(move |_| style::fill(style::alpha(palette.accent, 0.35), 2.0))
                .into(),
        };
        texts = texts.push(container(bar).padding(Padding {
            top: 4.0,
            ..Padding::ZERO
        }));
    }

    let mut content = row![glyph(icon, 14.0, icon_color), texts]
        .spacing(8)
        .align_y(Alignment::Start);
    if let Some(action) = action {
        content = content.push(action);
    }
    container(content)
        .width(Length::Fill)
        .padding(Padding::from([7.0, 8.0]))
        .style(move |_| style::outlined(palette.card, palette.rim, 8.0))
        .into()
}
