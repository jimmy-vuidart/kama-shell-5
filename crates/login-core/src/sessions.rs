//! The sessions installed: the entries of `/usr/share/wayland-sessions`
//! and `/usr/share/xsessions` that display managers read. coquille comes
//! first, then the others by name.

use std::path::{Path, PathBuf};

/// Where the sessions are described.
pub const WAYLAND_DIR: &str = "/usr/share/wayland-sessions";
pub const X11_DIR: &str = "/usr/share/xsessions";

/// The session shown first, and the one to fall back on.
pub const COQUILLE: &str = "coquille";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The name of the file without `.desktop`: what is remembered.
    pub id: String,
    /// What the list shows.
    pub name: String,
    /// The command, split into words.
    pub exec: Vec<String>,
    pub kind: Kind,
    /// `DesktopNames`, for `XDG_CURRENT_DESKTOP`.
    pub desktops: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Wayland,
    X11,
}

impl Session {
    /// The command greetd runs, and the variables it sets.
    pub fn start(&self) -> (Vec<String>, Vec<String>) {
        let (cmd, kind) = match self.kind {
            Kind::Wayland => (self.exec.clone(), "wayland"),
            // An X session needs its server: startx starts it, then the
            // session as its client.
            Kind::X11 => {
                let mut cmd = vec![
                    "startx".to_owned(),
                    "/usr/bin/env".to_owned(),
                    "--".to_owned(),
                ];
                cmd.extend(self.exec.iter().cloned());
                (cmd, "x11")
            }
        };
        let mut env = vec![
            format!("XDG_SESSION_TYPE={kind}"),
            format!("XDG_SESSION_DESKTOP={}", self.id),
            format!("DESKTOP_SESSION={}", self.id),
        ];
        if let Some(desktops) = &self.desktops {
            env.push(format!("XDG_CURRENT_DESKTOP={desktops}"));
        }
        (cmd, env)
    }

    /// The name that tells a session from its twin of the other kind
    /// (Plasma comes as both).
    pub fn label(&self, all: &[Session]) -> String {
        let twins = all.iter().filter(|other| other.name == self.name).count();
        match (twins > 1, self.kind) {
            (true, Kind::Wayland) => format!("{} (Wayland)", self.name),
            (true, Kind::X11) => format!("{} (X11)", self.name),
            (false, _) => self.name.clone(),
        }
    }
}

/// Reads one entry; `None` when it is hidden or cannot be started.
pub fn parse(id: &str, text: &str, kind: Kind, language: &str) -> Option<Session> {
    let mut in_entry = false;
    let mut name = None;
    let mut localized = None;
    let mut exec = None;
    let mut desktops = None;
    let localized_key = format!("Name[{language}]");
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "Name" => name = Some(value.to_owned()),
            "Exec" => exec = Some(value.to_owned()),
            "DesktopNames" => desktops = Some(value.trim_end_matches(';').replace(';', ":")),
            "Hidden" | "NoDisplay" if value == "true" => return None,
            _ if key == localized_key => localized = Some(value.to_owned()),
            _ => {}
        }
    }
    let exec = split(&exec?);
    if exec.is_empty() {
        return None;
    }
    Some(Session {
        id: id.to_owned(),
        name: localized.or(name).unwrap_or_else(|| id.to_owned()),
        exec,
        kind,
        desktops: desktops.filter(|names| !names.is_empty()),
    })
}

/// Splits an `Exec` line into words, as the specification of desktop
/// entries says: double quotes group, a backslash escapes, field codes
/// (`%U`…) go.
pub fn split(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    word.push(next);
                    started = true;
                }
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words.retain(|word| !(word.len() == 2 && word.starts_with('%')));
    words
}

/// coquille first, then the others by name, Wayland before X11.
pub fn sort(sessions: &mut [Session]) {
    sessions.sort_by_key(|session| {
        (
            session.id != COQUILLE,
            session.name.to_lowercase(),
            session.kind == Kind::X11,
        )
    });
}

/// The sessions of the system, coquille first.
pub fn installed(language: &str) -> Vec<Session> {
    let mut sessions = Vec::new();
    for (directory, kind) in [(WAYLAND_DIR, Kind::Wayland), (X11_DIR, Kind::X11)] {
        sessions.extend(read_dir(Path::new(directory), kind, language));
    }
    sort(&mut sessions);
    sessions
}

fn read_dir(directory: &Path, kind: Kind, language: &str) -> Vec<Session> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "desktop"))
        .filter_map(|path| {
            let id = path.file_stem()?.to_str()?;
            let text = std::fs::read_to_string(path).ok()?;
            parse(id, &text, kind, language)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, name: &str, kind: Kind) -> Session {
        Session {
            id: id.into(),
            name: name.into(),
            exec: vec![id.into()],
            kind,
            desktops: None,
        }
    }

    #[test]
    fn an_entry_is_read_in_french() {
        let text = "[Desktop Entry]\nName=GNOME\nName[fr]=GNOME (français)\n\
                    Exec=/usr/bin/gnome-session\nDesktopNames=GNOME;\n";
        let read = parse("gnome", text, Kind::Wayland, "fr").unwrap();
        assert_eq!(read.name, "GNOME (français)");
        assert_eq!(read.exec, ["/usr/bin/gnome-session"]);
        assert_eq!(read.desktops.as_deref(), Some("GNOME"));
    }

    #[test]
    fn hidden_or_empty_entries_are_left_out() {
        let hidden = "[Desktop Entry]\nName=X\nExec=x\nNoDisplay=true\n";
        assert_eq!(parse("x", hidden, Kind::Wayland, "fr"), None);
        assert_eq!(
            parse("y", "[Desktop Entry]\nName=Y\n", Kind::Wayland, "fr"),
            None
        );
    }

    #[test]
    fn exec_lines_are_split_like_a_desktop_entry() {
        assert_eq!(split("startplasma-wayland"), ["startplasma-wayland"]);
        assert_eq!(
            split(r#""/opt/my app/run" --flag %U"#),
            ["/opt/my app/run", "--flag"]
        );
        assert_eq!(split(r"a\ b c"), ["a b", "c"]);
        assert_eq!(split(r#"x """#), ["x", ""]);
    }

    #[test]
    fn coquille_comes_first_then_by_name() {
        let mut all = vec![
            session("plasmax11", "Plasma", Kind::X11),
            session("gnome", "GNOME", Kind::Wayland),
            session("coquille", "coquille", Kind::Wayland),
            session("plasma", "Plasma", Kind::Wayland),
        ];
        sort(&mut all);
        let ids: Vec<_> = all.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["coquille", "gnome", "plasma", "plasmax11"]);
        assert_eq!(all[2].label(&all), "Plasma (Wayland)");
        assert_eq!(all[3].label(&all), "Plasma (X11)");
        assert_eq!(all[1].label(&all), "GNOME");
    }

    #[test]
    fn an_x_session_goes_through_startx() {
        let mut gnome = session("gnome-xorg", "GNOME", Kind::X11);
        gnome.desktops = Some("GNOME".into());
        let (cmd, env) = gnome.start();
        assert_eq!(cmd, ["startx", "/usr/bin/env", "--", "gnome-xorg"]);
        assert!(env.contains(&"XDG_SESSION_TYPE=x11".to_owned()));
        assert!(env.contains(&"XDG_CURRENT_DESKTOP=GNOME".to_owned()));
        let (cmd, env) = session("coquille", "coquille", Kind::Wayland).start();
        assert_eq!(cmd, ["coquille"]);
        assert!(env.contains(&"XDG_SESSION_TYPE=wayland".to_owned()));
    }
}
