//! Locking, leaving and the confirmation it asks, screenshots and the
//! settings.

use super::*;

impl Dock {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn handle_session(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::LockSession => {
                if let Some(popover) = &mut self.popover {
                    popover.confirm = None;
                    popover.screenshot_prompt = false;
                }
                if !self.options.is_real(Backend::Session) {
                    info!("session lock simulated: nothing was done");
                    if let Some(popover) = &mut self.popover {
                        popover.note =
                            Some("« Verrouiller » : simulé, rien n'a été fait.".to_owned());
                    }
                    return Task::none();
                }
                #[cfg(windows)]
                {
                    info!("locking Windows workstation");
                    if let Err(err) = backend::lock_workstation() {
                        return self
                            .update(Message::SessionRefused(format!("Verrouiller : {err}")));
                    }
                    let close_pop = self.close_popover();
                    close_pop.chain(self.update(Message::CloseLauncher))
                }
                #[cfg(not(windows))]
                {
                    if self.link.is_none() {
                        return self.update(Message::SessionRefused(
                            "Verrouiller : le compositeur ne répond pas.".to_owned(),
                        ));
                    }
                    info!("locking session");
                    self.send(Command::Lock);
                    let close_pop = self.close_popover();
                    close_pop.chain(self.update(Message::CloseLauncher))
                }
            }
            Message::Session(action) => {
                if let Some(popover) = &mut self.popover {
                    popover.confirm = Some(action);
                    popover.note = None;
                }
                Task::none()
            }
            Message::Confirm(confirmed) => {
                let action = self
                    .popover
                    .as_mut()
                    .and_then(|popover| popover.confirm.take());
                let Some(action) = action.filter(|_| confirmed) else {
                    return Task::none();
                };
                if !self.options.is_real(Backend::Session) {
                    info!(?action, "session action simulated: nothing was done");
                    if let Some(popover) = &mut self.popover {
                        popover.note = Some(format!(
                            "« {} » : simulé, rien n'a été fait.",
                            action.verb()
                        ));
                    }
                    return Task::none();
                }
                info!(?action, "session action");
                #[cfg(windows)]
                {
                    if action == SessionAction::Logout {
                        if self.link.is_none() {
                            let reason = "le gestionnaire de fenêtres ne répond pas.";
                            return self.update(Message::SessionRefused(action.failure(reason)));
                        }
                        self.send(Command::Quit);
                        return Task::none();
                    }
                    Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || action.execute_windows())
                                .await
                                .map_err(|e| e.to_string())
                                .and_then(|res| res)
                                .err()
                                .map(|err| action.failure(&err))
                        },
                        |refusal| refusal,
                    )
                    .and_then(|refusal| Task::done(Message::SessionRefused(refusal)))
                }
                #[cfg(not(windows))]
                {
                    let lock_before_suspend =
                        action == SessionAction::Suspend && self.link.is_some();
                    if lock_before_suspend {
                        // Best-effort non-blocking lock before suspending; if no
                        // locker binary is installed, the compositor logs a
                        // warning and suspend proceeds normally.
                        self.send(Command::Lock);
                    }
                    let Some(command) = action.command() else {
                        // Logging out: the compositor quits, and the session
                        // with it.
                        if self.link.is_none() {
                            let reason = "le compositeur ne répond pas.";
                            return self.update(Message::SessionRefused(action.failure(reason)));
                        }
                        self.send(Command::Quit);
                        return Task::none();
                    };
                    Task::perform(
                        async move {
                            if lock_before_suspend {
                                // Give the locker a brief moment to bind
                                // ext-session-lock-v1 before S3 freezes the GPU.
                                tokio::time::sleep(Duration::from_millis(200)).await;
                            }
                            let run = tokio::process::Command::new(command[0])
                                .args(&command[1..])
                                .output()
                                .await;
                            match run {
                                Ok(output) if output.status.success() => None,
                                Ok(output) => {
                                    let said = String::from_utf8_lossy(&output.stderr);
                                    Some(action.failure(&said))
                                }
                                Err(error) => Some(action.failure(&error.to_string())),
                            }
                        },
                        |refusal| refusal,
                    )
                    .and_then(|refusal| Task::done(Message::SessionRefused(refusal)))
                }
            }
            Message::SessionRefused(why) => {
                warn!(why, "session action refused");
                if let Some(popover) = &mut self.popover {
                    popover.note = Some(why);
                }
                Task::none()
            }
            Message::ScreenshotMenu => {
                if let Some(popover) = &mut self.popover {
                    popover.screenshot_prompt = !popover.screenshot_prompt;
                    popover.confirm = None;
                }
                Task::none()
            }
            Message::CancelScreenshot => {
                if let Some(popover) = &mut self.popover {
                    popover.screenshot_prompt = false;
                }
                Task::none()
            }
            Message::Screenshot(target) => {
                if let Some(popover) = &mut self.popover {
                    popover.screenshot_prompt = false;
                }
                self.send(Command::Screenshot { target });
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::Settings => {
                spawn(&settings_command(&self.options.config));
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            _ => Task::none(),
        }
    }
}
