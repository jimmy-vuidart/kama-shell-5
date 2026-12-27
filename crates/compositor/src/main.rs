//! coquille: a Wayland compositor where each window covers its screen and
//! the side bar of that screen chooses which one shows.

mod animate;
mod animation;
mod app_theme;
mod backend;
mod config;
mod cursor;
mod debug;
mod decoration;
mod dnd;
mod focus;
mod game;
mod handlers;
mod idle;
mod input;
mod ipc;
mod keyboard_layout;
mod lock;
mod output_lifecycle;
mod outputs;
mod panels;
mod power;
mod redraw;
mod reload;
mod render;
mod resize;
mod scale;
mod screencast;
mod screenshot;
mod session;
mod shell;
mod shortcuts;
mod splash;
mod startup;
mod state;
mod switcher;
mod theme;
mod wallpaper;
mod xwayland;

use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, ValueEnum};
use coquille_model::{OutputRole, Scale};
use smithay::backend::winit::WinitEvent;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay::reexports::wayland_server::Display;
use smithay::wayland::socket::ListeningSocketSource;
use tracing::{error, info, warn};

use crate::animation::Pace;
use crate::backend::Backend;
use crate::backend::winit::{REFRESH, Simulated};
use crate::config::Config;
use crate::shortcuts::ModKey;
use crate::state::{ClientState, Options, State};
use crate::theme::ThemeKind;

/// Where the compositor runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum BackendChoice {
    /// Nested inside a graphical session if there is one, else on the
    /// hardware.
    Auto,
    /// In a window of the current session.
    Nested,
    /// On the real screens, from a virtual terminal or a login manager.
    Hardware,
}

impl BackendChoice {
    fn is_nested(self) -> bool {
        match self {
            Self::Nested => true,
            Self::Hardware => false,
            Self::Auto => ["WAYLAND_DISPLAY", "DISPLAY"]
                .iter()
                .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Role {
    Left,
    Center,
    Right,
}

impl From<Role> for OutputRole {
    fn from(role: Role) -> Self {
        match role {
            Role::Left => Self::Left,
            Role::Center => Self::Center,
            Role::Right => Self::Right,
        }
    }
}

/// Compositeur Wayland de coquille.
///
/// Lancé depuis une session graphique, il s'ouvre dans une fenêtre (mode
/// imbriqué). La touche des raccourcis, notée Mod, est Super sur le matériel
/// et Alt en mode imbriqué.
///
/// Fenêtres : chacune occupe tout son écran, et la barre latérale de l'écran
/// choisit celle qui s'affiche. Glisser une barre de titre vers un autre
/// écran y emmène la fenêtre. Une boîte de dialogue flotte au-dessus de sa
/// fenêtre : glisser sa barre de titre la déplace, tirer un bord ou un coin
/// la redimensionne.
///
/// Clavier : Mod+Entrée terminal ; Alt+Tab passe d'une fenêtre à l'autre ;
/// Mod+R restaure la dernière fenêtre réduite ; Mod+Maj+E quitter.
/// Ctrl+Alt+Retour arrière quitte aussi, quoi qu'il arrive.
///
/// Mode jeu : une fenêtre en plein écran ancre son écran (ni décoration ni
/// geste du shell). Mod seul libère le pointeur retenu par le jeu ;
/// Mod+Échap remet le jeu en fenêtre.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// Où tourner : dans une fenêtre de la session actuelle (nested) ou sur
    /// les vrais écrans (hardware). Par défaut, selon l'environnement.
    #[arg(long, value_enum, default_value = "auto")]
    backend: BackendChoice,

    /// Mode imbriqué : rôle de l'écran simulé.
    #[arg(long, value_enum, default_value = "right")]
    role: Role,

    /// Mode imbriqué : simule les trois écrans côte à côte dans la fenêtre.
    #[arg(long, conflicts_with = "role")]
    three_screens: bool,

    /// Mode imbriqué : occupe tout l'écran où la fenêtre s'ouvre.
    #[arg(long)]
    fullscreen: bool,

    /// Thème des décorations (sinon celui du fichier de configuration).
    #[arg(long, value_parser = theme_parser())]
    theme: Option<ThemeKind>,

    /// Disposition du clavier (par exemple « fr »). Par défaut, celle de la
    /// configuration, sinon celle du système.
    #[arg(long)]
    keyboard_layout: Option<String>,

    /// Variante de la disposition du clavier.
    #[arg(long, requires = "keyboard_layout")]
    keyboard_variant: Option<String>,

    /// Mise à l'échelle de tous les écrans (de 1 à 3, par pas de 0.25 ; par
    /// exemple 2 pour un écran 4K de portable). Par défaut, celle de chaque
    /// écran dans la configuration.
    #[arg(long, value_name = "ÉCHELLE")]
    scale: Option<f64>,

    /// Fichier de configuration (défaut : ~/.config/coquille/config.toml).
    #[arg(long, value_name = "FICHIER")]
    config: Option<PathBuf>,

    /// Écrit le journal dans ce fichier plutôt que dans le terminal.
    #[arg(long, value_name = "FICHIER")]
    log_file: Option<PathBuf>,

    /// Commande à lancer dans le compositeur ; l'option peut être répétée.
    #[arg(long, value_name = "COMMANDE")]
    spawn: Vec<String>,

    /// Ne démarre pas XWayland : les applications X11 (dont beaucoup de
    /// jeux) ne pourront pas s'ouvrir.
    #[arg(long)]
    no_xwayland: bool,

    /// Débogage : pas d'écran de démarrage, le bureau tout de suite.
    #[arg(long)]
    no_splash: bool,

    /// Session de connexion : indique l'affichage aux services de la session
    /// (activation D-Bus, portails) et pilote la cible systemd
    /// `coquille-session.target` (démarrage automatique). À ne pas utiliser à
    /// côté d'une autre session graphique du même utilisateur, qui partage ces
    /// services.
    #[arg(long)]
    export_environment: bool,

    /// Active le portail ScreenCast, pour un essai imbriqué sur un bus privé.
    #[arg(long, conflicts_with = "greeter")]
    screencast: bool,

    /// Écran de connexion (lancé par greetd) : ni XWayland, ni écran de
    /// démarrage, ni canal du shell, aucun raccourci qui lance un programme ;
    /// seules les commandes `--spawn` démarrent, et le compositeur s'arrête
    /// quand la première se termine.
    #[arg(long, conflicts_with = "export_environment")]
    greeter: bool,

    /// Mode imbriqué : donne aussi le thème clair ou sombre aux applications
    /// (réglages GNOME et fichiers de GTK de l'utilisateur, que la session
    /// hôte partage). Sur les vrais écrans, c'est toujours le cas.
    #[arg(long)]
    app_theme: bool,

    /// Quitte tout seul après ce délai : filet de sécurité pour un premier
    /// essai sur le matériel.
    #[arg(long, value_name = "SECONDES")]
    exit_after: Option<u64>,

    /// Laisse l'apparence de la session (thème, écrans, clavier) à l'écran
    /// de connexion de coquille, dans /var/lib/coquille-login, puis quitte.
    /// La session le fait d'elle-même à chaque changement.
    #[arg(long)]
    share_appearance: bool,

    /// Débogage : examine la carte graphique et les écrans sans rien
    /// afficher, puis quitte. Fonctionne depuis une session graphique.
    #[arg(long)]
    probe: bool,

    /// Affiche la commande de verrouillage choisie, si elle est disponible.
    #[arg(long)]
    check_locker: bool,

    /// Installe/met à jour le thème GTK4 de coquille dans
    /// `~/.local/share/coquille/gtk-4.0/coquille.css` (et l'active dans
    /// `~/.config/gtk-4.0/gtk.css` uniquement si la session courante est
    /// coquille), ainsi que le thème GTK 3 `Coquille-Gold`, et ouvre
    /// le premier aux applis Flatpak, puis quitte.
    #[arg(long)]
    install_gtk_theme: bool,

    /// Retire l'import du thème GTK4 de coquille dans
    /// `~/.config/gtk-4.0/gtk.css` et remplace le thème GTK 3 `Coquille-Gold`
    /// par un thème sombre (isolation avec GNOME / Plasma), puis quitte.
    #[arg(long)]
    cleanup_gtk_theme: bool,

    /// Débogage : enregistre une image de la sortie puis quitte.
    #[arg(long, value_name = "FICHIER")]
    screenshot: Option<PathBuf>,

    /// Débogage : délai avant la capture, en millisecondes.
    #[arg(long, default_value_t = 2000, value_name = "MS")]
    screenshot_delay: u64,

    /// Débogage : ralentit toutes les animations de ce facteur (10 : dix
    /// fois plus lentes), pour les regarder de près.
    #[arg(long, default_value_t = 1.0, value_name = "FACTEUR")]
    animation_slowdown: f64,

    /// Débogage : rejoue des entrées, voir `debug.rs` pour la syntaxe.
    // Spelled with its full path so that clap reads one value holding a
    // whole script, not an option that may be repeated.
    #[arg(long, hide = true, value_name = "SCRIPT", value_parser = debug::parse)]
    debug_input: Option<std::vec::Vec<debug::TimedStep>>,
}

/// Parses `--theme` from the names of `config.toml` (`light`, `dark`, `gold`).
fn theme_parser() -> impl clap::builder::TypedValueParser<Value = ThemeKind> {
    use clap::builder::TypedValueParser;
    clap::builder::PossibleValuesParser::new(ThemeKind::ALL.map(ThemeKind::as_str))
        .map(|name| ThemeKind::from_name(&name).unwrap_or_default())
}

fn main() -> anyhow::Result<()> {
    startup::begin();
    let cli = Cli::parse();
    if cli.check_locker {
        let config = config::load(cli.config.as_deref());
        match lock::detected_locker(config.lock_command.as_deref()) {
            Some(command) => println!("{command}"),
            None => anyhow::bail!(
                "Aucun verrouilleur disponible. Installez swaylock ou vérifiez lock_command."
            ),
        }
        return Ok(());
    }
    init_logging(cli.log_file.as_deref())?;
    let mut config = config::load(cli.config.as_deref());
    if let Some(scale) = cli.scale {
        config.scale = config::ScaleConfig::everywhere(Scale::new(scale));
    }
    if cli.cleanup_gtk_theme {
        coquille_apps::deactivate_gtk4_theme().context("cannot clean up GTK4 theme")?;
        coquille_apps::forget_gold_gtk_theme();
        return Ok(());
    }
    if cli.install_gtk_theme {
        let activate = coquille_apps::running_in_coquille();
        let kind = config.theme.unwrap_or(ThemeKind::Light);
        coquille_apps::sync_gtk4_theme(kind, config.accent(), config.glass.blur, activate)
            .context("cannot install GTK4 theme")?;
        coquille_apps::install_gold_gtk3_theme().context("cannot install the gold GTK 3 theme")?;
        coquille_apps::open_gtk4_theme_to_flatpak();
        return Ok(());
    }
    if cli.share_appearance {
        let path = cli
            .config
            .clone()
            .or_else(config::default_path)
            .context("cannot locate configuration file")?;
        let text =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let user = std::env::var("USER").context("USER is not set")?;
        if !coquille_config::login::is_valid_user(&user) {
            anyhow::bail!("USER is not a valid account name");
        }
        let root = Path::new(coquille_config::login::LOGIN_DIR);
        let written = coquille_config::login::write_appearance(root, &user, &text)
            .context("cannot leave the appearance to the login screen")?;
        if !written && !coquille_config::login::appearance_dir(root).is_dir() {
            anyhow::bail!("the login screen of coquille is not installed");
        }
        return Ok(());
    }
    if cli.probe {
        return backend::udev::probe(&config.outputs, &config.scale);
    }

    let mut event_loop: EventLoop<'static, State> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    let _signals = install_shutdown_signals(&handle)?;
    if let Some(seconds) = cli.exit_after {
        arm_exit_timer(&handle, Duration::from_secs(seconds))?;
    }
    let mut display: Display<State> = Display::new()?;

    let socket = ListeningSocketSource::new_auto().context("cannot create the Wayland socket")?;
    let socket_name = socket.socket_name().to_os_string();
    handle
        .insert_source(socket, |stream, _, state| {
            let client = Arc::new(ClientState::default());
            if let Err(error) = state.display_handle.insert_client(stream, client) {
                warn!(%error, "cannot accept a client");
            }
        })
        .map_err(|error| anyhow::anyhow!("cannot listen on the socket: {error}"))?;

    // The display dispatches to the state, so it cannot live inside it: the
    // source that wakes up on client requests owns it instead.
    let display_handle = display.handle();
    let poll_fd = display.backend().poll_fd().try_clone_to_owned()?;
    handle
        .insert_source(
            Generic::new(poll_fd, Interest::READ, Mode::Level),
            move |_, _, state| {
                if let Err(error) = display.dispatch_clients(state) {
                    error!(%error, "cannot dispatch client requests");
                }
                state.maintain_lock();
                Ok(PostAction::Continue)
            },
        )
        .map_err(|error| anyhow::anyhow!("cannot watch the display: {error}"))?;

    let nested = cli.backend.is_nested();
    let (backend, screens) = if nested {
        let simulated = if cli.three_screens {
            Simulated::Three
        } else {
            Simulated::One(cli.role.into())
        };
        // A script must not be disturbed by the real mouse passing over the
        // window.
        let scripted = cli.debug_input.is_some();
        let scale = simulated.scale(&config.scale);
        init_nested(&handle, simulated, cli.fullscreen, scripted, scale)?
    } else {
        let (udev, screens) = backend::udev::init(
            &handle,
            &config.outputs,
            &config.scale,
            &config.game,
            &config.mouse,
            &config.touchpad,
        )?;
        (Backend::Udev(Box::new(udev)), screens)
    };

    // Nested, the host session keeps Super for itself.
    let mod_key = if nested { ModKey::Alt } else { ModKey::Super };
    let options = options(&cli, &config, mod_key);
    let mut state = startup::timed("compositor state built", || {
        State::new(
            display_handle,
            event_loop.get_signal(),
            handle.clone(),
            socket_name,
            backend,
            screens,
            options,
        )
    })?;
    state
        .shell
        .desk
        .set_extra_games(config.game.extra_games.clone());
    if !cli.no_splash && !cli.greeter {
        state.start_splash();
    }
    if !cli.greeter {
        state.start_ipc();
        state.detect_locker();
        if !nested {
            state.start_logind();
        }
    }
    if !cli.greeter && (!nested || cli.app_theme) {
        state.app_theme = app_theme::AppTheme::start(app_theme::AppAppearance {
            kind: state.theme.kind,
            accent: state.accent,
            glass_blur: state.glass.blur,
        });
    }
    if !cli.no_xwayland && !cli.greeter && config.xwayland.unwrap_or(true) {
        // What the X server says goes next to the compositor's own log.
        let log = cli.log_file.as_deref().and_then(Path::parent);
        let log = log.map(|directory| directory.join("xwayland.log"));
        state.start_xwayland(log.as_deref());
    } else {
        info!("XWayland is turned off: X11 applications will not run");
    }
    if !cli.greeter
        && ((!nested && cli.export_environment) || cli.screencast)
        && let Err(error) = state.start_screencast_portal()
    {
        warn!(%error, "cannot start ScreenCast portal");
    }
    let _session = if let Backend::Udev(udev) = &mut state.backend {
        udev.init_explicit_sync(&state.display_handle);
        let session = cli
            .export_environment
            .then(|| session::Session::start(&state));
        if cli.export_environment {
            state.share_appearance();
        }
        state.center_pointer();
        // The first frame must not wait for the first input event.
        handle.insert_idle(|state| state.redraw_screens());
        session
    } else {
        None
    };
    info!(socket = ?state.socket_name, "listening");

    if let Some(path) = cli.screenshot {
        let timer = Timer::from_duration(Duration::from_millis(cli.screenshot_delay));
        handle
            .insert_source(timer, move |_, _, state| {
                if let Backend::Winit(winit) = &mut state.backend {
                    winit.screenshot = Some(path.clone());
                    state.queue_redraw();
                }
                TimeoutAction::Drop
            })
            .map_err(|error| anyhow::anyhow!("cannot arm the screenshot timer: {error}"))?;
    }

    let mut elapsed = Duration::ZERO;
    for timed in cli.debug_input.unwrap_or_default() {
        elapsed += Duration::from_millis(timed.after_ms);
        handle
            .insert_source(Timer::from_duration(elapsed), move |_, _, state| {
                state.debug_input(timed.step);
                TimeoutAction::Drop
            })
            .map_err(|error| anyhow::anyhow!("cannot arm a debug input timer: {error}"))?;
    }

    const REAP_INTERVAL: Duration = Duration::from_millis(500);
    handle
        .insert_source(Timer::from_duration(REAP_INTERVAL), |_, _, state| {
            state.reap_children();
            TimeoutAction::ToDuration(REAP_INTERVAL)
        })
        .map_err(|error| anyhow::anyhow!("cannot arm the child reaping timer: {error}"))?;

    if cli.greeter {
        // greetd starts the session once the login screen is gone: the
        // compositor goes with its first program.
        let mut commands = cli.spawn.iter();
        let Some(login) = commands.find_map(|command| state.spawn_child(command)) else {
            anyhow::bail!("--greeter requires a login program that starts successfully");
        };
        watch_login(&handle, login)?;
        for command in commands {
            state.spawn(command);
        }
        state.spawn_closed = true;
    } else {
        for command in &cli.spawn {
            state.spawn(command);
        }
    }

    event_loop.run(None, &mut state, |state| {
        // On real screens, frames start as soon as something changed; the
        // nested window draws in response to host redraw events.
        state.check_screencast();
        state.redraw_screens();
        state.finish_lock_attempt();
        state.advance_sleep();
        state.flush_ipc();
        if let Err(error) = state.display_handle.flush_clients() {
            warn!(%error, "cannot flush clients");
        }
    })?;
    state.stop_sharing("compositor exiting");
    if let Backend::Udev(udev) = &mut state.backend {
        udev.leave_screens();
    }
    info!("stopped");
    Ok(())
}

/// Stops the compositor when the login screen ends, whatever its outcome:
/// greetd then starts the session, or the login screen again.
fn watch_login(
    handle: &LoopHandle<'static, State>,
    mut login: std::process::Child,
) -> anyhow::Result<()> {
    const PACE: Duration = Duration::from_millis(100);
    handle
        .insert_source(Timer::from_duration(PACE), move |_, _, state| {
            match login.try_wait() {
                Ok(None) => TimeoutAction::ToDuration(PACE),
                Ok(Some(status)) => {
                    info!(%status, "the login screen ended: quitting");
                    state.loop_signal.stop();
                    TimeoutAction::Drop
                }
                Err(error) => {
                    error!(%error, "cannot watch the login screen: quitting");
                    state.loop_signal.stop();
                    TimeoutAction::Drop
                }
            }
        })
        .map_err(|error| anyhow::anyhow!("cannot watch the login screen: {error}"))?;
    Ok(())
}

/// Opens the host window and the timer that paces its frames.
fn init_nested(
    handle: &LoopHandle<'static, State>,
    simulated: Simulated,
    fullscreen: bool,
    ignore_input: bool,
    scale: Scale,
) -> anyhow::Result<(Backend, Vec<(shell::ScreenInfo, smithay::output::Output)>)> {
    let (winit, events) = backend::winit::init(simulated, fullscreen, scale)?;
    let screens = winit.screens();

    handle
        .insert_source(events, move |event, _, state| match event {
            WinitEvent::Resized { size, .. } => state.resize_window(size),
            WinitEvent::Input(_) if ignore_input => {}
            WinitEvent::Input(event) => state.process_input_event(event),
            WinitEvent::Redraw => state.host_redraw(),
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            WinitEvent::Focus(_) => {}
        })
        .map_err(|error| anyhow::anyhow!("cannot watch the host window: {error}"))?;

    let frame = Duration::from_secs(1000) / REFRESH.unsigned_abs();
    handle
        .insert_source(Timer::from_duration(frame), move |_, _, state| {
            state.frame_tick();
            TimeoutAction::ToDuration(frame)
        })
        .map_err(|error| anyhow::anyhow!("cannot arm the frame timer: {error}"))?;

    Ok((Backend::Winit(Box::new(winit)), screens))
}

/// Gives normal shutdown five seconds before forcing a stuck process to exit.
#[allow(unsafe_code)]
fn arm_exit_timer(handle: &LoopHandle<'static, State>, delay: Duration) -> anyhow::Result<()> {
    std::thread::Builder::new()
        .name("exit-watchdog".into())
        .spawn(move || {
            std::thread::sleep(delay.saturating_add(Duration::from_secs(5)));
            // SAFETY: _exit terminates the whole process from this thread
            // without logging or running exit handlers. An EGL handler can
            // otherwise wait for a lock held by the stuck rendering thread.
            unsafe { libc::_exit(3) }
        })
        .context("cannot start the exit watchdog")?;
    handle
        .insert_source(Timer::from_duration(delay), |_, _, state| {
            info!("quitting: the --exit-after delay is over");
            state.loop_signal.stop();
            TimeoutAction::Drop
        })
        .map_err(|error| anyhow::anyhow!("cannot arm the exit timer: {error}"))?;
    Ok(())
}

/// Settings from the command line first, then the configuration file, then
/// the system.
fn options(cli: &Cli, config: &Config, mod_key: ModKey) -> Options {
    let layout = cli
        .keyboard_layout
        .as_deref()
        .or(config.keyboard.layout.as_deref());
    let variant = cli
        .keyboard_variant
        .as_deref()
        .or(config.keyboard.variant.as_deref());
    Options {
        theme: cli.theme.or(config.theme).unwrap_or(ThemeKind::Light),
        accent: config.accent(),
        font: config.font(),
        keyboard: keyboard_layout::detect(layout, variant),
        keyboard_pinned: cli.keyboard_layout.is_some(),
        numlock: config.keyboard.numlock(),
        scale_pinned: cli.scale.is_some(),
        config_path: cli.config.clone(),
        mod_key,
        terminal: config.terminal.clone().unwrap_or_else(default_terminal),
        lock_command: config.lock_command.clone(),
        idle: config.idle,
        glass: config.glass.clone(),
        wallpaper: config.wallpaper.clone(),
        pace: Pace::new(config.animations.enabled(), cli.animation_slowdown),
        greeter: cli.greeter,
        shares_appearance: cli.export_environment,
    }
}

/// Whether a program is found on the `PATH`.
fn installed(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| directory.join(name).is_file())
    })
}

/// The first terminal found among the usual ones.
fn default_terminal() -> String {
    let candidates = ["kitty", "alacritty", "foot"];
    let found = candidates.into_iter().find(|name| installed(name));
    found.unwrap_or(candidates[0]).to_owned()
}

/// Unregisters shutdown signal handlers before closing the write end of the
/// self-pipe (fields are dropped in declaration order).
struct SignalGuard {
    ids: Vec<signal_hook_registry::SigId>,
    _tx: UnixStream,
}

impl Drop for SignalGuard {
    fn drop(&mut self) {
        for id in self.ids.drain(..) {
            signal_hook_registry::unregister(id);
        }
    }
}

/// Registers `SIGTERM` and `SIGINT` handlers that wake the calloop event loop
/// via a non-blocking self-pipe so DRM outputs are paused cleanly on exit.
#[allow(unsafe_code)]
fn install_shutdown_signals(handle: &LoopHandle<'static, State>) -> anyhow::Result<SignalGuard> {
    let (rx, tx) = UnixStream::pair().context("cannot create signal self-pipe")?;
    rx.set_nonblocking(true)?;
    tx.set_nonblocking(true)?;
    let tx_fd = tx.as_raw_fd();
    let mut ids = Vec::with_capacity(2);
    for sig in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: The closure only calls `libc::write` with a 1-byte stack
        // buffer on a valid non-blocking descriptor (`write` is POSIX
        // async-signal-safe). `SignalGuard::drop` unregisters the handler
        // before `_tx` is closed.
        let id = unsafe {
            signal_hook_registry::register(sig, move || {
                let byte = [1u8];
                let _ = libc::write(tx_fd, byte.as_ptr().cast(), byte.len());
            })
        }
        .with_context(|| format!("cannot register handler for signal {sig}"))?;
        ids.push(id);
    }
    handle
        .insert_source(
            Generic::new(rx, Interest::READ, Mode::Level),
            |_, stream, state| {
                let mut buf = [0u8; 16];
                while (&**stream).read(&mut buf).is_ok_and(|n| n > 0) {}
                info!("termination signal received: stopping");
                state.loop_signal.stop();
                Ok(PostAction::Remove)
            },
        )
        .map_err(|error| anyhow::anyhow!("cannot watch termination signals: {error}"))?;
    Ok(SignalGuard { ids, _tx: tx })
}

/// Logs to the terminal, or to a file when the compositor is started from a
/// menu. Panics are logged too, so that a crash leaves a trace either way.
fn init_logging(file: Option<&Path>) -> anyhow::Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "info,usvg=error,svgtree=error,wgpu_hal=error,layershellev=error",
        )
    });
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match file {
        Some(path) => {
            if let Some(directory) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
                fs::create_dir_all(directory)
                    .with_context(|| format!("cannot create {}", directory.display()))?;
            }
            let file = File::create(path)
                .with_context(|| format!("cannot write the log to {}", path.display()))?;
            builder
                .with_ansi(false)
                .with_writer(Mutex::new(file))
                .init();
        }
        None => builder.init(),
    }

    std::panic::set_hook(Box::new(|panic| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        error!("{panic}\n{backtrace}");
    }));
    Ok(())
}
