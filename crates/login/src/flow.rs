//! The conversation with greetd, without any input or output: what to
//! ask next given what greetd answered, and what the card says.
//!
//! The PAM conversation starts only once the password is submitted:
//! `pam_faillock` counts a conversation cut short as a failure (the same
//! trap as the polkit agent, see `crates/polkit`).

use crate::greetd::{AuthMessageType, ErrorType, Request, Response};

/// Where the login stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for the password.
    Idle,
    /// greetd and PAM are checking.
    Checking,
    /// Authenticated: the session is asked to start.
    Starting,
    /// greetd will start the session once the login screen is gone.
    Done,
}

/// A line under the password field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Error(String),
    Info(String),
}

/// What the flow wants done.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Send(Request),
    /// The session started: remember it, then leave.
    Finish,
}

/// What was asked last, so as to read the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Nothing,
    Create,
    Answer,
    Start,
    Cancel,
}

pub struct Flow {
    user: String,
    phase: Phase,
    asked: Asked,
    /// The password, until PAM asks for it.
    password: Option<zeroize::Zeroizing<String>>,
    /// The command and variables of the session chosen.
    session: (Vec<String>, Vec<String>),
    note: Option<Note>,
    /// What PAM said on the way: a locked account says why.
    said: Vec<String>,
}

impl Flow {
    pub fn new(user: String) -> Self {
        Self {
            user,
            phase: Phase::Idle,
            asked: Asked::Nothing,
            password: None,
            session: (Vec::new(), Vec::new()),
            note: None,
            said: Vec::new(),
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn note(&self) -> Option<&Note> {
        self.note.as_ref()
    }

    /// The password is submitted, with the session to start.
    pub fn submit(
        &mut self,
        password: zeroize::Zeroizing<String>,
        session: (Vec<String>, Vec<String>),
    ) -> Vec<Effect> {
        if self.phase != Phase::Idle || self.asked != Asked::Nothing {
            return Vec::new();
        }
        if password.bytes().any(|b| matches!(b, b'\n' | b'\r' | b'\0')) {
            self.note = Some(Note::Error("Mot de passe invalide".to_owned()));
            return Vec::new();
        }
        self.phase = Phase::Checking;
        self.password = Some(password);
        self.session = session;
        self.note = None;
        self.said.clear();
        self.asked = Asked::Create;
        vec![Effect::Send(Request::CreateSession {
            username: self.user.clone(),
        })]
    }

    /// greetd answered the last request.
    pub fn answered(&mut self, response: Response) -> Vec<Effect> {
        let asked = std::mem::replace(&mut self.asked, Asked::Nothing);
        match (asked, response) {
            (Asked::Cancel, _) => {
                self.phase = Phase::Idle;
                Vec::new()
            }
            (
                Asked::Create | Asked::Answer,
                Response::AuthMessage {
                    auth_message_type,
                    auth_message,
                },
            ) => self.question(auth_message_type, auth_message),
            (Asked::Create | Asked::Answer, Response::Success) => {
                self.password = None;
                self.phase = Phase::Starting;
                self.asked = Asked::Start;
                let (cmd, env) = self.session.clone();
                vec![Effect::Send(Request::StartSession { cmd, env })]
            }
            (Asked::Start, Response::Success) => {
                self.phase = Phase::Done;
                vec![Effect::Finish]
            }
            (
                _,
                Response::Error {
                    error_type,
                    description,
                },
            ) => {
                let note = match error_type {
                    ErrorType::AuthError => refusal(&self.said),
                    ErrorType::Error => {
                        format!("La connexion a échoué : {}", description.trim())
                    }
                };
                self.fail(note)
            }
            (asked, response) => {
                tracing::warn!(?asked, ?response, "unexpected answer of greetd");
                self.fail("La connexion a échoué".to_owned())
            }
        }
    }

    /// greetd is gone, or cannot be reached.
    pub fn lost(&mut self) {
        self.password = None;
        self.asked = Asked::Nothing;
        self.phase = Phase::Idle;
        self.note = Some(Note::Error(
            "Le service de connexion ne répond pas".to_owned(),
        ));
    }

    fn question(&mut self, kind: AuthMessageType, message: String) -> Vec<Effect> {
        let response = match kind {
            AuthMessageType::Secret => match self.password.take() {
                Some(password) => Some(password.into()),
                // A second question (a code, a token): not handled here.
                None => {
                    return self.fail(format!("Question non prise en charge : {}", message.trim()));
                }
            },
            AuthMessageType::Visible => {
                return self.fail(format!("Question non prise en charge : {}", message.trim()));
            }
            AuthMessageType::Info | AuthMessageType::Error => {
                self.said.push(message);
                None
            }
        };
        self.asked = Asked::Answer;
        vec![Effect::Send(Request::PostAuthMessageResponse { response })]
    }

    /// The conversation ends without a session: it is cancelled, so that
    /// the next try starts a fresh one.
    fn fail(&mut self, note: String) -> Vec<Effect> {
        self.password = None;
        self.note = Some(Note::Error(note));
        self.asked = Asked::Cancel;
        vec![Effect::Send(Request::CancelSession)]
    }
}

/// Why the authentication was refused, in French: a locked account says
/// so, with the time left when PAM tells it; else, the wrong password.
pub fn refusal(said: &[String]) -> String {
    let locked = said
        .iter()
        .any(|line| line.contains("account is locked") || line.contains("compte est verrouillé"));
    if !locked {
        return "Mot de passe incorrect".to_owned();
    }
    let minutes = said.iter().find_map(|line| minutes_left(line));
    match minutes {
        Some(1) => "Trop d'essais : réessayez dans 1 min".to_owned(),
        Some(minutes) => format!("Trop d'essais : réessayez dans {minutes} min"),
        None => "Trop d'essais : compte bloqué pour quelques minutes".to_owned(),
    }
}

/// `(9 minutes left to unlock)`, as `pam_faillock` says it.
fn minutes_left(line: &str) -> Option<u64> {
    let (before, _) = line.split_once("minute")?;
    before
        .split(|c: char| !c.is_ascii_digit())
        .rfind(|word| !word.is_empty())?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password(text: &str) -> zeroize::Zeroizing<String> {
        zeroize::Zeroizing::new(text.to_owned())
    }

    fn session() -> (Vec<String>, Vec<String>) {
        (
            vec!["coquille-session".into()],
            vec!["XDG_SESSION_TYPE=wayland".into()],
        )
    }

    fn secret() -> Response {
        Response::AuthMessage {
            auth_message_type: AuthMessageType::Secret,
            auth_message: "Password: ".into(),
        }
    }

    #[test]
    fn nothing_is_asked_before_the_password_is_submitted() {
        let flow = Flow::new("jimmy".into());
        assert_eq!(flow.phase(), Phase::Idle);
    }

    #[test]
    fn a_good_password_starts_the_session() {
        let mut flow = Flow::new("jimmy".into());
        let effects = flow.submit(password("pw"), session());
        assert_eq!(
            effects,
            [Effect::Send(Request::CreateSession {
                username: "jimmy".into()
            })]
        );
        assert_eq!(flow.phase(), Phase::Checking);
        // Submitting again while checking does nothing.
        assert!(flow.submit(password("pw"), session()).is_empty());

        let effects = flow.answered(secret());
        assert_eq!(
            effects,
            [Effect::Send(Request::PostAuthMessageResponse {
                response: Some("pw".into())
            })]
        );
        let effects = flow.answered(Response::Success);
        assert_eq!(
            effects,
            [Effect::Send(Request::StartSession {
                cmd: vec!["coquille-session".into()],
                env: vec!["XDG_SESSION_TYPE=wayland".into()],
            })]
        );
        assert_eq!(flow.phase(), Phase::Starting);
        assert_eq!(flow.answered(Response::Success), [Effect::Finish]);
        assert_eq!(flow.phase(), Phase::Done);
    }

    #[test]
    fn a_wrong_password_cancels_and_lets_try_again() {
        let mut flow = Flow::new("jimmy".into());
        flow.submit(password("bad"), session());
        flow.answered(secret());
        let effects = flow.answered(Response::Error {
            error_type: ErrorType::AuthError,
            description: "pam_authenticate: AUTH_ERR".into(),
        });
        assert_eq!(effects, [Effect::Send(Request::CancelSession)]);
        assert_eq!(
            flow.note(),
            Some(&Note::Error("Mot de passe incorrect".into()))
        );
        assert!(flow.answered(Response::Success).is_empty());
        assert_eq!(flow.phase(), Phase::Idle);
        assert_eq!(flow.submit(password("good"), session()).len(), 1);
        assert_eq!(flow.note(), None);
    }

    #[test]
    fn a_locked_account_says_how_long() {
        let mut flow = Flow::new("jimmy".into());
        flow.submit(password("pw"), session());
        let info = |text: &str| Response::AuthMessage {
            auth_message_type: AuthMessageType::Error,
            auth_message: text.into(),
        };
        let effects = flow.answered(info("The account is locked due to 3 failed logins."));
        assert_eq!(
            effects,
            [Effect::Send(Request::PostAuthMessageResponse {
                response: None
            })]
        );
        flow.answered(info("(9 minutes left to unlock)"));
        flow.answered(secret());
        flow.answered(Response::Error {
            error_type: ErrorType::AuthError,
            description: "AUTH_ERR".into(),
        });
        assert_eq!(
            flow.note(),
            Some(&Note::Error("Trop d'essais : réessayez dans 9 min".into()))
        );
    }

    #[test]
    fn a_second_question_is_refused_rather_than_answered_twice() {
        let mut flow = Flow::new("jimmy".into());
        flow.submit(password("pw"), session());
        flow.answered(secret());
        let effects = flow.answered(Response::AuthMessage {
            auth_message_type: AuthMessageType::Secret,
            auth_message: "Code : ".into(),
        });
        assert_eq!(effects, [Effect::Send(Request::CancelSession)]);
    }

    #[test]
    fn faillock_messages_are_read() {
        assert_eq!(minutes_left("(10 minutes left to unlock)"), Some(10));
        assert_eq!(minutes_left("(1 minute left to unlock)"), Some(1));
        assert_eq!(minutes_left("nothing"), None);
        assert_eq!(refusal(&[]), "Mot de passe incorrect");
    }
}
