//! The account the login screen offers, and what it remembers of it.
//!
//! One account, never a list: the one whose session left its appearance to
//! the login screen (`coquille_config::login`), else the first person of
//! `/etc/passwd`. The last session chosen is kept per account, in the
//! directory of the login screen, and written only after a login.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub user: String,
    /// What the card shows: the full name, else the login capitalized.
    pub name: String,
}

impl Account {
    /// The letter of the round badge.
    pub fn initial(&self) -> String {
        self.name
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default()
    }
}

/// The people of `/etc/passwd`: ordinary ids, a shell that lets them in.
pub fn people(passwd: &str) -> Vec<Account> {
    passwd
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            let [user, _, uid, _, gecos, _, shell] = fields.as_slice() else {
                return None;
            };
            let uid: u32 = uid.parse().ok()?;
            let closed = ["nologin", "false"].iter().any(|end| shell.ends_with(end));
            if !(1000..60000).contains(&uid) || closed {
                return None;
            }
            let full = gecos.split(',').next().unwrap_or_default().trim();
            let name = if full.is_empty() {
                capitalized(user)
            } else {
                full.to_owned()
            };
            Some(Account {
                user: (*user).to_owned(),
                name,
            })
        })
        .collect()
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The account to offer: among `people`, the first one that left its
/// appearance (`shared`), else the first.
pub fn choose(people: Vec<Account>, shared: &[String]) -> Option<Account> {
    let index = people
        .iter()
        .position(|account| shared.contains(&account.user))
        .unwrap_or(0);
    people.into_iter().nth(index)
}

/// The accounts whose session left its appearance, by name of file.
pub fn shared(root: &Path) -> Vec<String> {
    let directory = coquille_config::login::appearance_dir(root);
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut users: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension()? == "toml").then_some(())?;
            Some(path.file_stem()?.to_str()?.to_owned())
        })
        .collect();
    users.sort();
    users
}

/// Where the last session of `user` is remembered.
fn last_session_file(root: &Path, user: &str) -> PathBuf {
    root.join("last-session").join(user)
}

/// The last session `user` chose here, if any.
pub fn last_session(root: &Path, user: &str) -> Option<String> {
    if !coquille_config::login::is_valid_user(user) {
        return None;
    }
    let text = std::fs::read_to_string(last_session_file(root, user)).ok()?;
    let id = text.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

/// Remembers the session `user` just logged into.
pub fn remember_session(root: &Path, user: &str, id: &str) -> std::io::Result<()> {
    if !coquille_config::login::is_valid_user(user) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid user name",
        ));
    }
    let path = last_session_file(root, user);
    coquille_config::write_atomic(&path, format!("{id}\n").as_bytes(), 0o644, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &str = "root:x:0:0::/root:/usr/bin/bash\n\
        greeter:x:964:964::/var/lib/greeter:/usr/bin/nologin\n\
        jimmy:x:1000:1000:Jimmy VUIDART,,,:/home/jimmy:/usr/bin/fish\n\
        anne:x:1001:1001::/home/anne:/bin/bash\n\
        service:x:1002:1002::/:/bin/false\n\
        nobody:x:65534:65534:Nobody:/:/usr/bin/nologin\n";

    #[test]
    fn only_people_are_offered() {
        let people = people(PASSWD);
        let users: Vec<_> = people.iter().map(|a| a.user.as_str()).collect();
        assert_eq!(users, ["jimmy", "anne"]);
        assert_eq!(people[0].name, "Jimmy VUIDART");
        assert_eq!(people[1].name, "Anne");
        assert_eq!(people[1].initial(), "A");
    }

    #[test]
    fn the_account_of_the_shared_appearance_comes_first() {
        let chosen = choose(people(PASSWD), &["anne".to_owned()]).unwrap();
        assert_eq!(chosen.user, "anne");
        let chosen = choose(people(PASSWD), &[]).unwrap();
        assert_eq!(chosen.user, "jimmy");
        assert_eq!(choose(Vec::new(), &[]), None);
    }

    #[test]
    fn the_last_session_is_remembered_per_account() {
        let root =
            std::env::temp_dir().join(format!("coquille-login-account-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(last_session(&root, "jimmy"), None);
        remember_session(&root, "jimmy", "gnome").unwrap();
        assert_eq!(last_session(&root, "jimmy").as_deref(), Some("gnome"));
        assert_eq!(last_session(&root, "anne"), None);

        std::fs::create_dir_all(coquille_config::login::appearance_dir(&root)).unwrap();
        std::fs::write(coquille_config::login::appearance_file(&root, "jimmy"), "").unwrap();
        assert_eq!(shared(&root), ["jimmy"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
