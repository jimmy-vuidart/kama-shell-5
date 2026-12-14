//! Micro-PoC: transparent iced 0.14 window with DWM Acrylic backdrop on Windows 11.
//!
//! Validates the #1 UI risk of the Windows 11 port:
//! - wgpu DirectComposition (`DxgiFromVisual`) per-pixel alpha on Windows 11;
//! - retrieving the Win32 `HWND` via `iced::window::run` + `raw-window-handle`;
//! - applying DWM `DWMWA_SYSTEMBACKDROP_TYPE` (Acrylic / Mica / None) and
//!   `DwmExtendFrameIntoClientArea`;
//! - rendering coquille's `light`, `dark`, and `gold` glass surfaces over it.

#[cfg(not(windows))]
fn main() {
    eprintln!("coquille-win-glass only runs on Windows.");
}

#[cfg(windows)]
fn main() -> iced::Result {
    win_app::run()
}

#[cfg(windows)]
mod win_app {
    use coquille_theme::{ThemeKind, Tokens};
    use iced::widget::{button, column, container, row, text};
    use iced::{Border, Color, Element, Length, Shadow, Subscription, Task, Vector, window};
    use raw_window_handle::RawWindowHandle;
    use std::ffi::c_void;
    use tracing::info;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWM_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
    };
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SetWindowLongW, SetWindowPos, WS_SYSMENU,
    };

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Backdrop {
        Acrylic,
        Mica,
        MicaAlt,
        None,
    }

    impl Backdrop {
        fn label(self) -> &'static str {
            match self {
                Self::Acrylic => "Acrylic",
                Self::Mica => "Mica",
                Self::MicaAlt => "Mica Alt",
                Self::None => "Transparent pur",
            }
        }

        fn dwm_value(self) -> DWM_SYSTEMBACKDROP_TYPE {
            match self {
                Self::Acrylic => DWMSBT_TRANSIENTWINDOW,
                Self::Mica => DWMSBT_MAINWINDOW,
                Self::MicaAlt => DWMSBT_TABBEDWINDOW,
                Self::None => DWMSBT_NONE,
            }
        }
    }

    #[derive(Debug, Clone)]
    enum Message {
        WindowOpened(window::Id),
        BackdropApplied(Result<String, String>),
        SetBackdrop(Backdrop),
        SetTheme(ThemeKind),
        DragWindow,
        Close,
    }

    struct State {
        window_id: Option<window::Id>,
        theme_kind: ThemeKind,
        backdrop: Backdrop,
        status: String,
    }

    impl State {
        fn new() -> (Self, Task<Message>) {
            let state = Self {
                window_id: None,
                theme_kind: ThemeKind::Dark,
                backdrop: Backdrop::Acrylic,
                status: "Initialisation de la fenêtre…".to_owned(),
            };
            (
                state,
                window::oldest().and_then(|id| Task::done(Message::WindowOpened(id))),
            )
        }

        fn apply_current_backdrop(&self) -> Task<Message> {
            let Some(id) = self.window_id else {
                return Task::none();
            };
            let backdrop = self.backdrop;
            let dark = self.theme_kind.is_dark();
            window::run(id, move |w| apply_dwm_backdrop(w, backdrop, dark))
                .map(Message::BackdropApplied)
        }

        fn update(&mut self, message: Message) -> Task<Message> {
            match message {
                Message::WindowOpened(id) => {
                    self.window_id = Some(id);
                    self.apply_current_backdrop()
                }
                Message::BackdropApplied(Ok(msg)) => {
                    info!("{msg}");
                    self.status = msg;
                    Task::none()
                }
                Message::BackdropApplied(Err(err)) => {
                    tracing::error!("{err}");
                    self.status = err;
                    Task::none()
                }
                Message::SetBackdrop(backdrop) => {
                    self.backdrop = backdrop;
                    self.apply_current_backdrop()
                }
                Message::SetTheme(kind) => {
                    self.theme_kind = kind;
                    self.apply_current_backdrop()
                }
                Message::DragWindow => match self.window_id {
                    Some(id) => window::drag(id),
                    None => Task::none(),
                },
                Message::Close => match self.window_id {
                    Some(id) => window::close(id),
                    None => Task::none(),
                },
            }
        }

        fn view(&self) -> Element<'_, Message> {
            let tokens = Tokens::new(self.theme_kind);
            let fg = to_color(tokens.text);
            let muted = to_color(tokens.muted);
            let accent = to_color(tokens.accent);
            let on_accent = to_color(tokens.on_accent);
            let glass_bg = to_color(tokens.glass);
            let rim_color = to_color(tokens.rim);

            let theme_row = row![
                theme_btn(
                    "Clair",
                    ThemeKind::Light,
                    self.theme_kind,
                    fg,
                    accent,
                    on_accent
                ),
                theme_btn(
                    "Sombre",
                    ThemeKind::Dark,
                    self.theme_kind,
                    fg,
                    accent,
                    on_accent
                ),
                theme_btn(
                    "Or",
                    ThemeKind::Gold,
                    self.theme_kind,
                    fg,
                    accent,
                    on_accent
                ),
            ]
            .spacing(8);

            let backdrop_row = row![
                backdrop_btn(Backdrop::Acrylic, self.backdrop, fg, accent, on_accent),
                backdrop_btn(Backdrop::Mica, self.backdrop, fg, accent, on_accent),
                backdrop_btn(Backdrop::MicaAlt, self.backdrop, fg, accent, on_accent),
                backdrop_btn(Backdrop::None, self.backdrop, fg, accent, on_accent),
            ]
            .spacing(8);

            let header = row![
                text("coquille — Micro-preuve verre iced 0.14 / Win11")
                    .size(16)
                    .color(fg),
                iced::widget::Space::new().width(Length::Fill),
                button(text("Déplacer").size(12).color(fg)).on_press(Message::DragWindow),
                button(text("Fermer").size(12).color(fg)).on_press(Message::Close),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center);

            let card = container(
                column![
                    header,
                    text("Thème coquille :").size(13).color(muted),
                    theme_row,
                    text("Fond DWM :").size(13).color(muted),
                    backdrop_row,
                    text(&self.status).size(12).color(muted),
                ]
                .spacing(12)
                .padding(16),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                // Light tint so DWM Acrylic blur behind the window is unmistakably visible.
                background: Some(
                    Color {
                        a: 0.25,
                        ..glass_bg
                    }
                    .into(),
                ),
                border: Border {
                    color: rim_color,
                    width: 1.0,
                    radius: 12.0.into(),
                },
                shadow: Shadow {
                    color: Color::TRANSPARENT,
                    offset: Vector::ZERO,
                    blur_radius: 0.0,
                },
                text_color: Some(fg),
                snap: true,
            });

            container(card)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(8)
                .into()
        }

        fn subscription(&self) -> Subscription<Message> {
            window::open_events().map(Message::WindowOpened)
        }

        fn style(&self, _theme: &iced::Theme) -> iced::theme::Style {
            iced::theme::Style {
                background_color: Color::TRANSPARENT,
                text_color: to_color(Tokens::new(self.theme_kind).text),
            }
        }
    }

    fn theme_btn<'a>(
        label: &'a str,
        kind: ThemeKind,
        current: ThemeKind,
        fg: Color,
        accent: Color,
        on_accent: Color,
    ) -> Element<'a, Message> {
        let active = kind == current;
        button(
            text(label)
                .size(13)
                .color(if active { on_accent } else { fg }),
        )
        .style(move |_, _| button::Style {
            background: Some(
                if active {
                    accent
                } else {
                    Color { a: 0.14, ..fg }
                }
                .into(),
            ),
            border: Border {
                radius: 8.0.into(),
                width: 1.0,
                color: Color { a: 0.25, ..fg },
            },
            ..Default::default()
        })
        .on_press(Message::SetTheme(kind))
        .into()
    }

    fn backdrop_btn<'a>(
        backdrop: Backdrop,
        current: Backdrop,
        fg: Color,
        accent: Color,
        on_accent: Color,
    ) -> Element<'a, Message> {
        let active = backdrop == current;
        button(
            text(backdrop.label())
                .size(13)
                .color(if active { on_accent } else { fg }),
        )
        .style(move |_, _| button::Style {
            background: Some(
                if active {
                    accent
                } else {
                    Color { a: 0.14, ..fg }
                }
                .into(),
            ),
            border: Border {
                radius: 8.0.into(),
                width: 1.0,
                color: Color { a: 0.25, ..fg },
            },
            ..Default::default()
        })
        .on_press(Message::SetBackdrop(backdrop))
        .into()
    }

    fn to_color(c: coquille_theme::Color) -> Color {
        Color::from_rgba8(c.r, c.g, c.b, f32::from(c.a) / 255.0)
    }

    fn apply_dwm_backdrop(
        win: &dyn window::Window,
        backdrop: Backdrop,
        dark: bool,
    ) -> Result<String, String> {
        let handle = win
            .window_handle()
            .map_err(|e| format!("window_handle: {e}"))?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return Err("Handle non Win32".to_owned());
        };
        let hwnd = HWND(win32.hwnd.get() as *mut c_void);

        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let dark_val: i32 = i32::from(dark);
        let backdrop_val = backdrop.dwm_value();

        // SAFETY: `hwnd` is a valid live Win32 window handle obtained from iced's
        // `Window` callback on the UI thread, and all attribute pointers match the
        // documented sizes for `DwmExtendFrameIntoClientArea` and `DwmSetWindowAttribute`.
        #[allow(unsafe_code)]
        unsafe {
            // Strip WS_SYSMENU so DWM does not draw native caption buttons over our custom header.
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            if (style as u32) & WS_SYSMENU.0 != 0 {
                let _ = SetWindowLongW(hwnd, GWL_STYLE, ((style as u32) & !WS_SYSMENU.0) as i32);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            DwmExtendFrameIntoClientArea(hwnd, &margins)
                .map_err(|e| format!("DwmExtendFrameIntoClientArea: {e}"))?;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark_val).cast(),
                std::mem::size_of::<i32>() as u32,
            )
            .map_err(|e| format!("DWMWA_USE_IMMERSIVE_DARK_MODE: {e}"))?;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&raw const backdrop_val).cast(),
                std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            )
            .map_err(|e| format!("DWMWA_SYSTEMBACKDROP_TYPE: {e}"))?;
        }

        Ok(format!(
            "HWND={:?} — {} appliqué (dark={})",
            hwnd.0,
            backdrop.label(),
            dark
        ))
    }

    pub fn run() -> iced::Result {
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info,wgpu=info,iced_wgpu=info".into()),
            )
            .init();

        let window_settings = window::Settings {
            size: iced::Size::new(560.0, 260.0),
            decorations: false,
            transparent: true,
            resizable: true,
            level: window::Level::AlwaysOnTop,
            platform_specific: window::settings::PlatformSpecific {
                skip_taskbar: false,
                undecorated_shadow: false,
                corner_preference: window::settings::platform::CornerPreference::Round,
                ..Default::default()
            },
            ..Default::default()
        };

        iced::application(State::new, State::update, State::view)
            .title("coquille — Micro-preuve verre")
            .subscription(State::subscription)
            .style(State::style)
            .window(window_settings)
            .run()
    }
}
