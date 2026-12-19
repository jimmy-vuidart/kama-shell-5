//! What starts by itself with the session: the parts of the shell, the XDG
//! autostart entries and the systemd units, read only. The rules are those
//! of `systemd-xdg-autostart-generator`, which launches the entries, applied
//! to a coquille session whatever the desktop this runs in.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use coquille_apps::desktop::{DesktopFile, Group, list};
use coquille_apps::{command_of, languages};

/// The name of the session in `OnlyShowIn` and `NotShowIn`.
const DESKTOP: &str = "coquille";

/// The targets a coquille session reaches in `systemd --user`.
const SESSION_TARGETS: [&str; 9] = [
    "default.target",
    "basic.target",
    "sockets.target",
    "timers.target",
    "paths.target",
    "coquille-session.target",
    "graphical-session.target",
    "graphical-session-pre.target",
    "xdg-desktop-autostart.target",
];

/// The programs `coquille-session` starts, by the name of their binary.
const SHELL: [(&str, &str, &str); 4] = [
    (
        "coquille-dock",
        "Barre latérale et lanceur",
        "La barre de chaque écran, le lanceur et les notifications.",
    ),
    (
        "coquille-keyring",
        "Trousseau",
        "Garde les mots de passe et les clés des applications.",
    ),
    (
        "coquille-polkit",
        "Agent d'authentification",
        "Demande le mot de passe d'un administrateur quand il en faut un.",
    ),
    (
        "coquille-files",
        "Sélecteur de fichiers",
        "La fenêtre « Ouvrir » ou « Enregistrer » des applications.",
    ),
];

/// An application of the autostart directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name of its file, the same in every directory.
    pub id: String,
    pub name: String,
    pub comment: Option<String>,
    pub command: String,
    /// Switched off by `Hidden=true`: listed, but not started.
    pub disabled: bool,
}

/// What a unit is doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    /// A socket or a path, waiting to be needed.
    Waiting,
    Scheduled,
    Inactive,
    Failed,
}

impl State {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "Actif",
            Self::Waiting => "À la demande",
            Self::Scheduled => "Programmé",
            Self::Inactive => "Inactif",
            Self::Failed => "En échec",
        }
    }
}

/// An enabled systemd unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub id: String,
    pub description: String,
    pub state: State,
    /// The units that start it.
    wanted_by: Vec<String>,
}

/// Which instance of systemd is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Manager {
    User,
    System,
}

/// Everything the page shows.
#[derive(Debug, Clone)]
pub struct Startup {
    /// Name and role of the parts of the shell.
    pub shell: Vec<(&'static str, &'static str)>,
    pub apps: Vec<Entry>,
    /// The units of the session, or why they cannot be read.
    pub user_units: Result<Vec<Unit>, String>,
    /// The units of the machine, or why they cannot be read.
    pub system_units: Result<Vec<Unit>, String>,
}

impl Startup {
    /// Nothing could be read, because of `error`.
    pub fn unreadable(error: &str) -> Self {
        Self {
            shell: Vec::new(),
            apps: Vec::new(),
            user_units: Err(error.to_owned()),
            system_units: Err(error.to_owned()),
        }
    }

    /// Reads the autostart directories and asks systemd. Blocks.
    pub fn load() -> Self {
        let here = std::env::current_exe().ok();
        let here = here.as_deref().and_then(Path::parent);
        let shell = SHELL
            .into_iter()
            .filter(|(binary, ..)| here.is_some_and(|here| here.join(binary).is_file()))
            .map(|(_, name, role)| (name, role))
            .collect();
        let lang = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
            .unwrap_or_default();
        Self {
            shell,
            apps: read_entries(&autostart_directories(), &languages(&lang), &installed),
            user_units: read_units(Manager::User),
            system_units: read_units(Manager::System),
        }
    }
}

/// The autostart directories, the one of the user first.
fn autostart_directories() -> Vec<PathBuf> {
    let system = std::env::var("XDG_CONFIG_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/etc/xdg".to_owned());
    let system = system.split(':').filter(|path| !path.is_empty());
    coquille_config::paths::xdg_config_home()
        .into_iter()
        .chain(system.map(PathBuf::from))
        .map(|directory| directory.join("autostart"))
        .collect()
}

/// Whether a `TryExec` program can be run.
fn installed(program: &str) -> bool {
    // Joining an absolute path gives that path, whatever the directory.
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|directory| executable(&directory.join(program)))
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(path: &Path) -> bool {
    path.is_file()
}

/// The entries of `directories` that concern coquille, by name. A file hides
/// those of the same name in the directories after its own.
fn read_entries(
    directories: &[PathBuf],
    languages: &[String],
    installed: &dyn Fn(&str) -> bool,
) -> Vec<Entry> {
    let mut files: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for directory in directories {
        for item in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let Ok(id) = item.file_name().into_string() else {
                continue;
            };
            if id.ends_with(".desktop")
                && let Ok(text) = std::fs::read_to_string(item.path())
            {
                files.entry(id).or_default().push(text);
            }
        }
    }
    let mut entries: Vec<Entry> = files
        .iter()
        .filter_map(|(id, texts)| entry(id, texts, languages, installed))
        .collect();
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    entries
}

/// One entry, from its files in order of precedence. `None` when coquille
/// would never start it, switched on or not.
fn entry(
    id: &str,
    texts: &[String],
    languages: &[String],
    installed: &dyn Fn(&str) -> bool,
) -> Option<Entry> {
    let files: Vec<DesktopFile> = texts.iter().map(|text| DesktopFile::parse(text)).collect();
    let first = files.first()?.entry()?;
    let disabled = is_true(first, "Hidden");
    // The file that switches an entry off often holds nothing else: the one
    // it hides says what it is.
    let described = if disabled {
        files
            .iter()
            .filter_map(DesktopFile::entry)
            .find(|group| group.get("Exec").is_some())?
    } else {
        first
    };
    if !starts_in_coquille(described, installed) {
        return None;
    }
    Some(Entry {
        id: id.to_owned(),
        name: described
            .translated("Name", languages)
            .unwrap_or_else(|| id.trim_end_matches(".desktop").to_owned()),
        comment: described.translated("Comment", languages),
        command: command_of(described.get("Exec")?),
        disabled,
    })
}

/// systemd also takes the other spellings of a boolean.
fn is_true(group: &Group, key: &str) -> bool {
    group.get(key).is_some_and(|value| {
        ["true", "1", "yes", "y", "t", "on"]
            .iter()
            .any(|yes| value.eq_ignore_ascii_case(yes))
    })
}

/// What the generator checks, `Hidden` aside. `X-GNOME-Autostart-enabled`
/// and `X-GNOME-Autostart-Phase` are left out on purpose: it starts the entry
/// whatever they say (tried with systemd 262, against its manual page).
fn starts_in_coquille(group: &Group, installed: &dyn Fn(&str) -> bool) -> bool {
    let names_coquille = |key| {
        group
            .get(key)
            .map(|value| list(value).iter().any(|name| name == DESKTOP))
    };
    group.get("Type") == Some("Application")
        && group.get("Exec").is_some()
        && !is_true(group, "X-systemd-skip")
        && names_coquille("OnlyShowIn").unwrap_or(true)
        && !names_coquille("NotShowIn").unwrap_or(false)
        && group.get("TryExec").is_none_or(installed)
}

/// Runs `systemctl` and gives what it prints.
fn systemctl(manager: Manager, arguments: &[&str]) -> Result<String, String> {
    let mut command = Command::new("systemctl");
    if manager == Manager::User {
        command.arg("--user");
    }
    let output = command
        .args(["--no-pager", "--no-legend", "--plain"])
        .args(arguments)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// The enabled units `manager` starts by itself, by description.
fn read_units(manager: Manager) -> Result<Vec<Unit>, String> {
    let enabled = systemctl(
        manager,
        &[
            "list-unit-files",
            "--state=enabled",
            "--type=service,socket,timer,path",
        ],
    )?;
    // A template (`getty@.service`) is not a unit: it cannot be shown.
    let names: Vec<&str> = first_words(&enabled)
        .filter(|name| !name.contains("@."))
        .collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut arguments = vec![
        "show",
        "--property=Id,Description,ActiveState,WantedBy,RequiredBy",
        "--",
    ];
    arguments.extend(names);
    let units = parse_units(&systemctl(manager, &arguments)?);

    let targets: HashSet<String> = match manager {
        Manager::User => SESSION_TARGETS.into_iter().map(str::to_owned).collect(),
        // The machine has started: what it reached is what it reaches.
        Manager::System => {
            let active = systemctl(manager, &["list-units", "--type=target", "--state=active"])?;
            first_words(&active).map(str::to_owned).collect()
        }
    };
    let mut units = started(units, targets);
    units.sort_by_key(|unit| unit.description.to_lowercase());
    Ok(units)
}

fn first_words(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter_map(|line| line.split_whitespace().next())
}

/// Reads `systemctl show`: `Key=value` lines, a blank one between units.
fn parse_units(text: &str) -> Vec<Unit> {
    text.split("\n\n")
        .filter_map(|block| {
            let fields: HashMap<&str, &str> = block
                .lines()
                .filter_map(|line| line.split_once('='))
                .collect();
            let field = |key| fields.get(key).copied().unwrap_or_default();
            let id = Some(field("Id")).filter(|id| !id.is_empty())?;
            let kind = id.rsplit('.').next().unwrap_or_default();
            let state = match (field("ActiveState"), kind) {
                ("failed", _) => State::Failed,
                ("active" | "activating" | "reloading", "timer") => State::Scheduled,
                ("active" | "activating" | "reloading", "socket" | "path") => State::Waiting,
                ("active" | "activating" | "reloading", _) => State::Running,
                _ => State::Inactive,
            };
            let wanted_by = field("WantedBy")
                .split_whitespace()
                .chain(field("RequiredBy").split_whitespace())
                .map(str::to_owned)
                .collect();
            Some(Unit {
                id: id.to_owned(),
                description: Some(field("Description"))
                    .filter(|text| !text.is_empty())
                    .unwrap_or(id)
                    .to_owned(),
                state,
                wanted_by,
            })
        })
        .collect()
}

/// Those of `units` that are started once `reached` is: by it, or by another
/// of them. A unit enabled for another desktop is left out
/// (`gnome-session.target`).
fn started(units: Vec<Unit>, mut reached: HashSet<String>) -> Vec<Unit> {
    let (mut kept, mut left) = (Vec::new(), units);
    loop {
        let (now, later): (Vec<Unit>, Vec<Unit>) = left
            .into_iter()
            .partition(|unit| unit.wanted_by.iter().any(|by| reached.contains(by)));
        if now.is_empty() {
            return kept;
        }
        for unit in &now {
            // A socket, a timer or a path starts the service of its name.
            if let Some((name, _)) = unit.id.rsplit_once('.') {
                reached.insert(format!("{name}.service"));
            }
            reached.insert(unit.id.clone());
        }
        kept.extend(now);
        left = later;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(texts: &[&str]) -> Option<Entry> {
        let texts: Vec<String> = texts
            .iter()
            .map(|text| format!("[Desktop Entry]\n{text}"))
            .collect();
        entry("app.desktop", &texts, &["fr".to_owned()], &|program| {
            program == "here"
        })
    }

    const APP: &str = "Type=Application\nName=App\nName[fr]=Appli\nExec=app --tray %U\n";

    #[test]
    fn an_entry_is_read_with_its_translated_name() {
        let entry = read(&[APP]).unwrap();
        assert_eq!(entry.name, "Appli");
        assert_eq!(entry.command, "app --tray");
        assert!(!entry.disabled);
    }

    #[test]
    fn entries_follow_the_rules_of_the_systemd_generator() {
        for (line, starts) in [
            ("OnlyShowIn=GNOME;KDE;", false),
            ("OnlyShowIn=GNOME;coquille;", true),
            ("NotShowIn=coquille;", false),
            ("NotShowIn=GNOME;", true),
            ("TryExec=missing", false),
            ("TryExec=here", true),
            ("X-systemd-skip=true", false),
            ("NoDisplay=true", true),
            ("X-GNOME-Autostart-enabled=false", true),
            ("X-GNOME-Autostart-Phase=Applications", true),
        ] {
            assert_eq!(
                read(&[&format!("{APP}{line}\n")]).is_some(),
                starts,
                "{line}"
            );
        }
        assert!(read(&["Name=No type\nExec=app"]).is_none());
    }

    #[test]
    fn a_hidden_entry_is_listed_as_disabled_under_its_real_name() {
        let entry = read(&["Hidden=true", APP]).unwrap();
        assert_eq!((entry.name.as_str(), entry.disabled), ("Appli", true));
        // The one of the user wins, also to switch it on.
        assert!(!read(&[APP, "Hidden=true"]).unwrap().disabled);
        assert!(read(&["Hidden=true"]).is_none());
    }

    #[test]
    fn units_are_read_with_their_state() {
        let units = parse_units(
            "Id=a.service\nDescription=A = b\nActiveState=active\nWantedBy=default.target\n\n\
             Id=b.timer\nDescription=\nActiveState=active\nRequiredBy=x.target y.target\n\n\
             Id=c.service\nActiveState=failed\n",
        );
        assert_eq!(units.len(), 3);
        assert_eq!(units[0].description, "A = b");
        assert_eq!(units[0].state, State::Running);
        assert_eq!(units[1].description, "b.timer");
        assert_eq!(units[1].state, State::Scheduled);
        assert_eq!(units[1].wanted_by, ["x.target", "y.target"]);
        assert_eq!(units[2].state, State::Failed);
    }

    #[test]
    fn only_units_the_session_reaches_are_kept() {
        let unit = |id: &str, by: &str| Unit {
            id: id.into(),
            description: id.into(),
            state: State::Running,
            wanted_by: vec![by.into()],
        };
        let units = vec![
            unit("wireplumber.service", "pipewire.service"),
            unit("pipewire.socket", "sockets.target"),
            unit("remote.service", "gnome-session.target"),
        ];
        let kept = started(units, HashSet::from(["sockets.target".to_owned()]));
        let ids: Vec<&str> = kept.iter().map(|unit| unit.id.as_str()).collect();
        assert_eq!(ids, ["pipewire.socket", "wireplumber.service"]);
    }
}
