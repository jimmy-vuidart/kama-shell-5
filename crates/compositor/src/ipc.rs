//! The socket the programs of the shell (the dock) talk to: the state goes
//! out each time it changes, commands come in. See the `coquille-ipc` crate
//! for what is said.

use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use coquille_ipc::{
    Command, Event, GlassShape, LineBuffer, Screen, Snapshot, ThemeName, Window, decode, encode,
    socket_path,
};
use coquille_model::{AppKey, OutputRole, WindowId};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction};
use tracing::{debug, info, warn};

use crate::backend::Backend;
use crate::state::State;
use crate::theme::{Rgba, Theme, ThemeKind};

pub struct Ipc {
    pub path: PathBuf,
    clients: Vec<Client>,
    next_client: u64,
    /// The state as it was sent last.
    sent: Option<Snapshot>,
    /// Something the shell shows may have changed since.
    stale: bool,
}

struct Client {
    id: u64,
    stream: UnixStream,
    /// What the program has not taken yet.
    outbox: Outbox,
    /// The event loop watches the socket until the outbox is empty.
    watching_write: bool,
}

/// Past this much unsent, a program is considered stuck and hung up on: it
/// comes back and gets the whole state again.
const OUTBOX_CAP: usize = 8 * 1024 * 1024;
/// Maximum simultaneous shell IPC clients.
const MAX_IPC_CLIENTS: usize = 64;
/// Maximum incoming connections accepted per event-loop turn.
const MAX_ACCEPT_PER_TURN: usize = 16;
/// Maximum 4 KiB read chunks consumed per client per event-loop turn.
const MAX_READ_CHUNKS_PER_TURN: usize = 64;
/// Bounds on `Command::SetGlass` payload stored in `State::liquid`.
const MAX_GLASS_NAMESPACES: usize = 32;
const MAX_GLASS_NS_LEN: usize = 128;
const MAX_GLASS_SHAPES: usize = 64;
const MAX_GLASS_DIM: i32 = 16_384;
/// Maximum bytes of an invalid IPC line logged in a warning.
const MAX_LOG_LINE_BYTES: usize = 256;

/// What happened when the outbox tried to empty itself.
#[derive(Debug, PartialEq, Eq)]
enum Flushed {
    /// Everything went out.
    All,
    /// The socket is full: the rest waits until it can be written.
    Pending,
}

/// The bytes waiting to go to one program, in order. A slow program does
/// not block the compositor: what the socket cannot take now stays here.
#[derive(Default)]
struct Outbox {
    pending: VecDeque<u8>,
}

impl Outbox {
    /// Queues a line. Fails when the program is too far behind.
    fn push(&mut self, line: &[u8]) -> io::Result<()> {
        if self.pending.len() + line.len() > OUTBOX_CAP {
            return Err(io::Error::other("too much left unsent"));
        }
        self.pending.extend(line);
        Ok(())
    }

    /// Writes as much as the writer takes without blocking.
    fn flush(&mut self, writer: &mut impl Write) -> io::Result<Flushed> {
        while !self.pending.is_empty() {
            let (front, _) = self.pending.as_slices();
            match writer.write(front) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(count) => {
                    self.pending.drain(..count);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    return Ok(Flushed::Pending);
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Flushed::All)
    }
}

impl Client {
    /// Queues a line, if any, and sends what the socket takes now.
    fn send(&mut self, line: Option<&[u8]>) -> io::Result<Flushed> {
        if let Some(line) = line {
            self.outbox.push(line)?;
        }
        let mut stream: &UnixStream = &self.stream;
        self.outbox.flush(&mut stream)
    }

    fn hang_up(&self, error: &io::Error) {
        if error.kind() == ErrorKind::Other {
            warn!(client = self.id, %error, "a program of the shell is too slow, hanging up");
        } else {
            debug!(client = self.id, %error, "a program of the shell stopped listening");
        }
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

impl Ipc {
    /// Says something to every program listening. What a slow program
    /// cannot take yet waits for it; one that is gone or far too slow is
    /// hung up on, and will come back to get the whole state again. Returns
    /// the programs whose socket must be watched until it can be written.
    fn broadcast(&mut self, event: &Event) -> Vec<(u64, UnixStream)> {
        let line = encode(event);
        let mut to_watch = Vec::new();
        self.clients
            .retain_mut(|client| match client.send(Some(line.as_bytes())) {
                Ok(Flushed::All) => true,
                Ok(Flushed::Pending) => {
                    if !client.watching_write
                        && let Ok(stream) = client.stream.try_clone()
                    {
                        client.watching_write = true;
                        to_watch.push((client.id, stream));
                    }
                    true
                }
                Err(error) => {
                    client.hang_up(&error);
                    false
                }
            });
        to_watch
    }
}

impl Drop for Ipc {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl From<ThemeKind> for ThemeName {
    fn from(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Light => Self::Light,
            ThemeKind::Dark => Self::Dark,
            ThemeKind::Gold => Self::Gold,
        }
    }
}

impl From<ThemeName> for ThemeKind {
    fn from(name: ThemeName) -> Self {
        match name {
            ThemeName::Light => Self::Light,
            ThemeName::Dark => Self::Dark,
            ThemeName::Gold => Self::Gold,
        }
    }
}

impl State {
    /// Opens the socket of the shell, next to the Wayland one. Without it
    /// the compositor works all the same; the dock just knows nothing.
    pub fn start_ipc(&mut self) {
        let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
            warn!("no XDG_RUNTIME_DIR: the shell cannot talk to the compositor");
            return;
        };
        let display = self.socket_name.to_string_lossy().into_owned();
        let path = socket_path(Path::new(&runtime), &display);
        // Left behind by a compositor that did not stop cleanly.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).and_then(|listener| {
            listener.set_nonblocking(true)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            Ok(listener)
        });
        let listener = match listener {
            Ok(listener) => listener,
            Err(error) => {
                warn!(%error, path = %path.display(), "cannot open the socket of the shell");
                return;
            }
        };

        let source = Generic::new(listener, Interest::READ, Mode::Level);
        let watched = self
            .loop_handle
            .insert_source(source, |_, listener, state| {
                for _ in 0..MAX_ACCEPT_PER_TURN {
                    match listener.accept() {
                        Ok((stream, _)) => state.ipc_accept(stream),
                        Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                        Err(error) => {
                            warn!(%error, "cannot accept a program of the shell");
                            break;
                        }
                    }
                }
                Ok(PostAction::Continue)
            });
        if let Err(error) = watched {
            warn!(%error, "cannot watch the socket of the shell");
            return;
        }
        info!(path = %path.display(), "listening to the shell");
        self.ipc = Some(Ipc {
            path,
            clients: Vec::new(),
            next_client: 0,
            sent: None,
            stale: true,
        });
    }

    fn ipc_accept(&mut self, stream: UnixStream) {
        let Some(ipc) = self.ipc.as_mut() else {
            return;
        };
        if ipc.clients.len() >= MAX_IPC_CLIENTS {
            warn!(
                limit = MAX_IPC_CLIENTS,
                "rejecting shell IPC client: too many connected clients"
            );
            return;
        }
        let id = ipc.next_client;
        ipc.next_client += 1;
        let reader = stream
            .set_nonblocking(true)
            .and_then(|()| stream.try_clone());
        let Ok(reader) = reader else {
            return;
        };

        let mut lines = LineBuffer::default();
        let source = Generic::new(reader, Interest::READ, Mode::Level);
        let watched = self
            .loop_handle
            .insert_source(source, move |_, reader, state| {
                let mut reader: &UnixStream = reader;
                let mut chunk = [0_u8; 4096];
                let mut reads = 0;
                while reads < MAX_READ_CHUNKS_PER_TURN {
                    match reader.read(&mut chunk) {
                        Ok(0) => {
                            state.ipc_gone(id);
                            return Ok(PostAction::Remove);
                        }
                        Ok(count) => {
                            reads += 1;
                            for line in lines.push(&chunk[..count]) {
                                state.ipc_command(&line);
                            }
                        }
                        Err(error) if error.kind() == ErrorKind::WouldBlock => {
                            return Ok(PostAction::Continue);
                        }
                        Err(error) if error.kind() == ErrorKind::Interrupted => {}
                        Err(_) => {
                            state.ipc_gone(id);
                            return Ok(PostAction::Remove);
                        }
                    }
                }
                Ok(PostAction::Continue)
            });
        if watched.is_err() {
            return;
        }
        debug!(client = id, "a program of the shell is listening");
        ipc.clients.push(Client {
            id,
            stream,
            outbox: Outbox::default(),
            watching_write: false,
        });
        // The newcomer needs the whole state; the others get it again.
        ipc.sent = None;
        ipc.stale = true;
    }

    /// Says something to every program listening.
    fn ipc_broadcast(&mut self, event: &Event) {
        if let Some(ipc) = self.ipc.as_mut() {
            let to_watch = ipc.broadcast(event);
            self.ipc_watch_write(to_watch);
        }
    }

    /// Watches the sockets of slow programs until what waits for them has
    /// gone out.
    fn ipc_watch_write(&mut self, to_watch: Vec<(u64, UnixStream)>) {
        for (id, stream) in to_watch {
            let source = Generic::new(stream, Interest::WRITE, Mode::Level);
            let watched = self
                .loop_handle
                .insert_source(source, move |_, _, state| Ok(state.ipc_writable(id)));
            if let Err(error) = watched {
                warn!(%error, client = id, "cannot watch a slow program of the shell");
                self.ipc_gone(id);
            }
        }
    }

    /// The socket of a slow program can take more.
    fn ipc_writable(&mut self, id: u64) -> PostAction {
        let Some(ipc) = self.ipc.as_mut() else {
            return PostAction::Remove;
        };
        let Some(index) = ipc.clients.iter().position(|client| client.id == id) else {
            return PostAction::Remove;
        };
        let client = &mut ipc.clients[index];
        match client.send(None) {
            Ok(Flushed::Pending) => PostAction::Continue,
            Ok(Flushed::All) => {
                client.watching_write = false;
                PostAction::Remove
            }
            Err(error) => {
                client.hang_up(&error);
                ipc.clients.remove(index);
                PostAction::Remove
            }
        }
    }

    fn ipc_gone(&mut self, id: u64) {
        if let Some(ipc) = self.ipc.as_mut() {
            ipc.clients.retain(|client| client.id != id);
            debug!(client = id, "a program of the shell left");
        }
    }

    /// Something the shell shows may have changed: it will be told at the
    /// end of this turn of the event loop.
    pub fn shell_changed(&mut self) {
        if let Some(ipc) = self.ipc.as_mut() {
            ipc.stale = true;
        }
    }

    /// Tells the shell the state, when it changed since it was last told.
    pub fn flush_ipc(&mut self) {
        let due = |ipc: &Ipc| ipc.stale && !ipc.clients.is_empty();
        if !self.ipc.as_ref().is_some_and(due) {
            return;
        }
        let snapshot = self.snapshot();
        let Some(ipc) = self.ipc.as_mut() else {
            return;
        };
        ipc.stale = false;
        if ipc.sent.as_ref() != Some(&snapshot) {
            let to_watch = ipc.broadcast(&Event::State(snapshot.clone()));
            ipc.sent = Some(snapshot);
            self.ipc_watch_write(to_watch);
        }
    }

    /// What the shell shows of the compositor, as of now.
    fn snapshot(&self) -> Snapshot {
        let desk = &self.shell.desk;
        let screens = self.outputs.iter().filter_map(|screen| {
            let info = self.shell.screen(screen.id)?;
            let model = desk.screen(screen.id)?;
            Some(Screen {
                name: screen.output.name(),
                role: info.role,
                x: info.rect.x,
                y: info.rect.y,
                width: info.rect.w,
                height: info.rect.h,
                anchored: model.anchored().is_some(),
                scale: info.scale,
                pixel_width: screen.output.current_mode().map_or(0, |mode| mode.size.w),
                pixel_height: screen.output.current_mode().map_or(0, |mode| mode.size.h),
            })
        });
        let windows = desk.recent_windows().filter_map(|id| {
            let managed = self.shell.by_id(id)?;
            let geometry = managed.geometry;
            Some(Window {
                id: id.0,
                app: managed.app_id.clone(),
                title: managed.title.clone(),
                screen: self.shell.screen(geometry.output)?.role,
                active: geometry.focused,
                minimized: geometry.minimized,
            })
        });
        Snapshot {
            theme: self.theme.kind.into(),
            accent: self.theme.accent.hex(),
            simulated: matches!(self.backend, Backend::Winit(_)),
            screens: screens.collect(),
            windows: windows.collect(),
            x11_scale: self.x11_scale,
            touchpad: match &self.backend {
                Backend::Udev(udev) => udev.has_touchpad(),
                Backend::Winit(_) => false,
            },
            keyboard_layout: self.keyboard_base.layout.clone(),
            qwerty: self.qwerty,
        }
    }

    /// A program of the shell asks for something. Whatever it sent, the
    /// compositor goes on.
    fn ipc_command(&mut self, line: &str) {
        let command = match decode::<Command>(line) {
            Ok(command) => command,
            Err(error) => {
                let preview = preview_line(line);
                warn!(%error, line = preview, "the shell sent something that is not a command");
                return;
            }
        };
        debug!(?command, "asked by the shell");
        if self.is_locked() {
            match command {
                Command::Lock => self.trigger_lock(),
                Command::SetTheme { theme } => self.set_theme(theme.into()),
                _ => {
                    debug!(?command, "ignoring shell command while session is locked");
                }
            }
            return;
        }
        match command {
            Command::Activate { window } => {
                // Focusing a hidden window brings it back; one a game hides
                // comes over the game.
                match self.shell.desk.bring(WindowId(window)) {
                    Ok(()) => self.apply_arrangement(),
                    Err(error) => warn!(%error, "cannot show the window the shell asked for"),
                }
            }
            Command::Close { window } => self.close_window(WindowId(window)),
            Command::OpenOn { apps, screen } => {
                let wanted = self.shell.screens.iter().find(|known| known.role == screen);
                let names: Vec<AppKey> = apps.into_iter().map(AppKey::new).collect();
                let asked = wanted
                    .map(|known| known.id)
                    .map(|output| self.shell.desk.open_next_on(names, output));
                if !matches!(asked, Some(Ok(()))) {
                    warn!(?screen, "the shell asked for a screen that is not there");
                }
            }
            Command::ToggleLauncher => self.toggle_launcher(),
            Command::SetTheme { theme } => self.set_theme(theme.into()),
            Command::ReloadConfig => self.reload_config(),
            Command::Screenshot { target } => match target {
                coquille_ipc::ScreenshotTarget::Screen => {
                    if let Err(error) = crate::screenshot::capture_screen(self, None) {
                        warn!(%error, "cannot capture screen screenshot");
                    }
                }
                coquille_ipc::ScreenshotTarget::Region => {
                    self.start_region_screenshot();
                }
            },
            Command::Quit => {
                info!("quitting: asked by the shell");
                self.loop_signal.stop();
            }
            Command::Lock => self.trigger_lock(),
            Command::SetGlass {
                namespace,
                screen,
                shapes,
            } => self.set_glass(namespace, screen, shapes),
            Command::MoveToScreen { window, screen } => {
                let wanted = self
                    .shell
                    .screens
                    .iter()
                    .find(|known| known.role == screen)
                    .map(|known| known.id);
                match wanted {
                    Some(output) => {
                        if let Err(error) = self.shell.desk.move_to_screen(WindowId(window), output)
                        {
                            warn!(%error, "cannot move the window to that screen");
                        } else {
                            self.apply_arrangement();
                        }
                    }
                    None => warn!(?screen, "the shell asked for a screen that is not there"),
                }
            }
            Command::Minimize { window } => {
                if let Err(error) = self.shell.desk.minimize(WindowId(window)) {
                    warn!(%error, "cannot minimize the window the shell asked for");
                } else {
                    self.apply_arrangement();
                }
            }
            Command::StartFileDrag {
                paths,
                copy,
                is_dir,
            } => self.start_file_drag(paths, copy, is_dir),
            Command::SetQwerty { on } => self.set_qwerty(on),
        }
    }

    /// Stores bounded liquid-glass shapes for `(namespace, screen)`, or clears
    /// the entry when `shapes` is empty.
    fn set_glass(&mut self, namespace: String, screen: OutputRole, shapes: Vec<GlassShape>) {
        if namespace.is_empty() || namespace.len() > MAX_GLASS_NS_LEN {
            warn!(
                len = namespace.len(),
                "ignoring SetGlass with invalid namespace length"
            );
            return;
        }
        let key = (namespace, screen);
        if shapes.is_empty() {
            self.liquid.remove(&key);
            return;
        }
        if !self.liquid.contains_key(&key) && self.liquid.len() >= MAX_GLASS_NAMESPACES {
            warn!(
                limit = MAX_GLASS_NAMESPACES,
                "ignoring SetGlass: too many glass entries"
            );
            return;
        }
        let bounded = sanitize_glass_shapes(shapes);
        if bounded.is_empty() {
            self.liquid.remove(&key);
        } else {
            self.liquid.insert(key, bounded);
        }
    }

    /// The shortcut of the launcher: the dock opens or closes it. A game
    /// that holds the pointer lets go of it, or the launcher could not be
    /// clicked.
    pub fn toggle_launcher(&mut self) {
        self.free_pointer();
        // The launcher opens where the pointer is. On a screen without
        // window, the one always there takes the keyboard instead.
        let pointer_screen = self.pointer_screen();
        let screen = pointer_screen.map(|screen| screen.role);
        let target = pointer_screen.or_else(|| self.shell.screens.first().copied());
        if let Some(target) = target {
            let has_visible = self
                .shell
                .windows
                .iter()
                .any(|w| w.geometry.output == target.id && w.geometry.visible);
            if !has_visible && let Some(home) = self.home_panel_on(target.role) {
                self.panel_focus = Some(home);
                self.sync_keyboard_focus();
            }
        }
        self.ipc_broadcast(&Event::ToggleLauncher { screen });
    }

    /// A brightness key was pressed: the dock, which holds the brightness of
    /// the screens and shows it, changes it.
    pub fn brightness_key(&mut self, up: bool) {
        self.ipc_broadcast(&Event::Brightness { up });
    }

    /// A multimedia key was pressed: the dock, which holds the sound and
    /// talks to the players, acts on it.
    pub fn media_key(&mut self, key: coquille_ipc::MediaKey) {
        self.ipc_broadcast(&Event::Media { key });
    }

    /// Tells the programs of the shell that read the configuration file to
    /// read it again.
    pub fn config_changed(&mut self) {
        self.ipc_broadcast(&Event::ConfigChanged);
    }

    /// Switches between the light and the dark theme, keeping the accent
    /// the user chose.
    pub fn set_theme(&mut self, kind: ThemeKind) {
        self.restyle(kind, self.accent);
        self.share_appearance();
    }

    /// Gives the chrome a theme and an accent; `None` is the accent of the
    /// theme.
    pub fn restyle(&mut self, kind: ThemeKind, accent: Option<Rgba>) {
        if self.theme.kind == kind && self.accent == accent {
            return;
        }
        info!(?kind, accent = ?accent.map(Rgba::hex), "theme changed");
        if let Some(app_theme) = &self.app_theme {
            app_theme.tell(crate::app_theme::AppAppearance {
                kind,
                accent,
                glass_blur: self.glass.blur,
            });
        }
        self.accent = accent;
        let theme = Theme::new(kind);
        self.theme = match accent {
            Some(accent) => theme.with_accent(accent),
            None => theme,
        };
        if self.theme.metal.is_none() {
            for motion in self.panel_motions.values_mut() {
                motion.clear_lights();
            }
        }
        // The default wallpaper has a night and a gold version.
        self.refresh_wallpapers_async();
        self.redraw_whole();
        self.shell_changed();
        self.queue_redraw();
    }
}

fn preview_line(line: &str) -> &str {
    if line.len() <= MAX_LOG_LINE_BYTES {
        return line;
    }
    let mut end = MAX_LOG_LINE_BYTES;
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

fn sanitize_glass_shapes(shapes: Vec<GlassShape>) -> Vec<GlassShape> {
    shapes
        .into_iter()
        .filter(|shape| shape.width > 0 && shape.height > 0)
        .take(MAX_GLASS_SHAPES)
        .map(|shape| GlassShape {
            x: shape.x.clamp(-MAX_GLASS_DIM, MAX_GLASS_DIM),
            y: shape.y.clamp(-MAX_GLASS_DIM, MAX_GLASS_DIM),
            width: shape.width.min(MAX_GLASS_DIM),
            height: shape.height.min(MAX_GLASS_DIM),
            radius: shape.radius.clamp(0, MAX_GLASS_DIM),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A socket that takes at most `room` bytes per call and refuses
    /// (`WouldBlock`) once `budget` is spent, or fails with `error`.
    struct Socket {
        written: Vec<u8>,
        room: usize,
        budget: usize,
        error: Option<ErrorKind>,
    }

    impl Socket {
        fn new(room: usize, budget: usize) -> Self {
            Self {
                written: Vec::new(),
                room,
                budget,
                error: None,
            }
        }
    }

    impl Write for Socket {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if let Some(kind) = self.error {
                return Err(kind.into());
            }
            let count = buf.len().min(self.room).min(self.budget);
            if count == 0 {
                return Err(ErrorKind::WouldBlock.into());
            }
            self.budget -= count;
            self.written.extend_from_slice(&buf[..count]);
            Ok(count)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn partial_writes_all_go_out() {
        let mut outbox = Outbox::default();
        let mut socket = Socket::new(3, usize::MAX);
        outbox.push(b"hello\n").unwrap();
        assert_eq!(outbox.flush(&mut socket).unwrap(), Flushed::All);
        assert_eq!(socket.written, b"hello\n");
    }

    #[test]
    fn a_full_socket_keeps_the_rest_in_order() {
        let mut outbox = Outbox::default();
        let mut socket = Socket::new(4, 5);
        outbox.push(b"one\n").unwrap();
        outbox.push(b"two\n").unwrap();
        assert_eq!(outbox.flush(&mut socket).unwrap(), Flushed::Pending);
        outbox.push(b"three\n").unwrap();
        socket.budget = usize::MAX;
        assert_eq!(outbox.flush(&mut socket).unwrap(), Flushed::All);
        assert_eq!(socket.written, b"one\ntwo\nthree\n");
    }

    #[test]
    fn a_stuck_program_is_refused_past_the_cap() {
        let mut outbox = Outbox::default();
        let mut socket = Socket::new(usize::MAX, 0);
        let line = vec![b'x'; OUTBOX_CAP / 2];
        outbox.push(&line).unwrap();
        outbox.push(&line).unwrap();
        assert_eq!(outbox.flush(&mut socket).unwrap(), Flushed::Pending);
        assert!(outbox.push(b"more").is_err());
    }

    #[test]
    fn a_broken_pipe_is_an_error() {
        let mut outbox = Outbox::default();
        let mut socket = Socket::new(usize::MAX, usize::MAX);
        socket.error = Some(ErrorKind::BrokenPipe);
        outbox.push(b"line\n").unwrap();
        assert!(outbox.flush(&mut socket).is_err());
    }

    #[test]
    fn preview_line_truncates_on_utf8_boundary() {
        let long = "é".repeat(200);
        let preview = preview_line(&long);
        assert!(preview.len() <= MAX_LOG_LINE_BYTES);
        assert!(preview.chars().all(|c| c == 'é'));
    }

    #[test]
    fn sanitize_glass_shapes_caps_count_and_dimensions() {
        let mut shapes: Vec<GlassShape> = (0..100)
            .map(|_| GlassShape {
                x: 99_999,
                y: -99_999,
                width: 50_000,
                height: 100,
                radius: -5,
            })
            .collect();
        shapes.insert(
            0,
            GlassShape {
                x: 0,
                y: 0,
                width: 0,
                height: 10,
                radius: 0,
            },
        );
        let cleaned = sanitize_glass_shapes(shapes);
        assert_eq!(cleaned.len(), MAX_GLASS_SHAPES);
        assert_eq!(cleaned[0].x, MAX_GLASS_DIM);
        assert_eq!(cleaned[0].y, -MAX_GLASS_DIM);
        assert_eq!(cleaned[0].width, MAX_GLASS_DIM);
        assert_eq!(cleaned[0].radius, 0);
    }
}
