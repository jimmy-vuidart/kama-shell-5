//! Coordinates session protection with logind sleep on a separate D-Bus thread.

use std::time::Duration;

use futures_util::StreamExt;
use smithay::reexports::calloop::channel::{self, Sender};
use tokio::sync::mpsc;
use tracing::{info, warn};
use zbus::connection::Builder;
use zbus::zvariant::OwnedFd;
use zbus::{Proxy, proxy};

use crate::state::State;

const LOGIND: &str = "org.freedesktop.login1";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const RETRY: Duration = Duration::from_secs(3);

enum Logind {
    Available(Option<mpsc::Sender<u64>>),
    Prepare(Option<OwnedFd>),
    Resume,
    Awake,
    SuspendRefused(u64),
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Suspend {
    #[default]
    Idle,
    WaitingForLock,
    Requested(u64),
}

#[derive(Default)]
pub struct Power {
    logind: Option<mpsc::Sender<u64>>,
    next_request: u64,
    suspend: Suspend,
    preparing: bool,
    delay: Option<OwnedFd>,
}

impl Power {
    pub fn hold_protection(&self) -> bool {
        self.preparing || matches!(self.suspend, Suspend::Requested(_))
    }

    pub fn waiting_for_lock(&self) -> bool {
        self.suspend == Suspend::WaitingForLock
    }

    pub fn cancel_waiting(&mut self) -> bool {
        if self.waiting_for_lock() {
            self.suspend = Suspend::Idle;
            true
        } else {
            false
        }
    }

    fn advance(&mut self, confirmed: bool) -> Result<(), ()> {
        if !confirmed {
            return Ok(());
        }
        // Closing the descriptor tells logind it can stop waiting. logind also
        // enforces its own InhibitDelayMaxSec for externally requested sleep.
        self.delay = None;
        if self.waiting_for_lock() {
            self.suspend = Suspend::Idle;
            let sender = self.logind.as_ref().ok_or(())?;
            self.next_request = self.next_request.wrapping_add(1);
            sender.try_send(self.next_request).map_err(|_| ())?;
            self.suspend = Suspend::Requested(self.next_request);
        }
        Ok(())
    }
}

impl State {
    pub fn start_logind(&mut self) {
        let (send, receive) = channel::channel();
        if let Err(error) = self
            .loop_handle
            .insert_source(receive, |event, _, state| match event {
                channel::Event::Msg(event) => state.logind_event(event),
                channel::Event::Closed => state.logind_event(Logind::Available(None)),
            })
        {
            warn!(%error, "cannot watch logind worker");
            return;
        }
        if let Err(error) = std::thread::Builder::new()
            .name("logind".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        warn!(%error, "cannot start logind worker");
                        return;
                    }
                };
                runtime.block_on(async move {
                    loop {
                        match monitor(Builder::system(), &send).await {
                            Ok(()) => break,
                            Err(error) => warn!(%error, "logind connection lost or unavailable"),
                        }
                        if send.send(Logind::Available(None)).is_err() {
                            break;
                        }
                        tokio::time::sleep(RETRY).await;
                    }
                });
            })
        {
            warn!(%error, "cannot launch logind worker");
        }
    }

    pub fn request_suspend(&mut self) {
        if self.power.suspend != Suspend::Idle || self.power.preparing {
            return;
        }
        if self.power.logind.is_none() {
            self.session_problem(
                "Mise en veille refusée. La liaison avec logind est indisponible.".into(),
            );
            return;
        }
        self.power.suspend = Suspend::WaitingForLock;
        self.trigger_lock();
    }

    pub fn advance_sleep(&mut self) {
        if self.power.advance(self.lock.confirmed()).is_err() {
            self.session_problem(
                "Mise en veille refusée. La liaison avec logind est indisponible.".into(),
            );
        }
    }

    fn logind_event(&mut self, event: Logind) {
        match event {
            Logind::Available(sender) => {
                self.power.logind = sender;
                if self.power.logind.is_none() && self.power.suspend != Suspend::Idle {
                    self.power.suspend = Suspend::Idle;
                    self.session_problem(
                        "Mise en veille refusée. La liaison avec logind est indisponible.".into(),
                    );
                }
            }
            Logind::Prepare(delay) => {
                info!("logind is preparing system sleep");
                self.power.preparing = true;
                self.power.cancel_waiting();
                if delay.is_some() {
                    self.power.delay = delay;
                }
                self.protect_for_sleep();
                self.trigger_lock();
            }
            Logind::Resume => self.resume_protected(),
            Logind::Awake => {
                if self.power.preparing {
                    self.resume_protected();
                }
            }
            Logind::SuspendRefused(request) => {
                if self.power.suspend == Suspend::Requested(request) {
                    self.power.suspend = Suspend::Idle;
                    self.session_problem("Mise en veille refusée par logind.".into());
                }
            }
        }
    }

    fn resume_protected(&mut self) {
        info!("logind finished system sleep");
        // A wake notification alone is sufficient to cover the desktop
        // if the initial signal arrived too late or was missed.
        self.protect_for_sleep();
        self.power.preparing = false;
        self.power.suspend = Suspend::Idle;
        self.power.delay = None;
        self.wake_idle();
        self.redraw_whole();
        self.queue_redraw();
        self.trigger_lock();
    }
}

async fn inhibit(manager: &Proxy<'_>) -> Option<OwnedFd> {
    match manager
        .call(
            "Inhibit",
            &(
                "sleep",
                "Coquille",
                "Protéger la session avant la veille",
                "delay",
            ),
        )
        .await
    {
        Ok(fd) => Some(fd),
        Err(error) => {
            warn!(%error, "cannot acquire logind sleep delay inhibitor");
            None
        }
    }
}

async fn monitor(builder: zbus::Result<Builder<'_>>, events: &Sender<Logind>) -> zbus::Result<()> {
    let connection = builder?
        .method_timeout(Duration::from_secs(2))
        .build()
        .await?;
    let manager: Proxy<'_> = proxy::Builder::new(&connection)
        .destination(LOGIND)?
        .path(MANAGER_PATH)?
        .interface(MANAGER)?
        .cache_properties(proxy::CacheProperties::No)
        .build()
        .await?;
    let mut owners = manager.receive_owner_changed().await?;
    let mut signals = manager.receive_signal("PrepareForSleep").await?;
    let (send, mut requests) = mpsc::channel(1);
    let mut delay = inhibit(&manager).await;
    let mut preparing: bool = manager.get_property("PreparingForSleep").await?;
    let started = if preparing {
        Logind::Prepare(delay.take())
    } else {
        Logind::Awake
    };
    if events.send(started).is_err() {
        return Ok(());
    }
    let mut retry = tokio::time::interval(RETRY);
    retry.tick().await;
    let monitor_sleep = async {
        if events
            .send(Logind::Available(delay.as_ref().map(|_| send.clone())))
            .is_err()
        {
            return Ok(());
        }
        loop {
            tokio::select! {
                _ = owners.next() => return Err(zbus::Error::Failure("logind owner changed".into())),
                message = signals.next() => {
                    let message = message.ok_or_else(|| zbus::Error::Failure("logind signal stream ended".into()))?;
                    preparing = message.body().deserialize()?;
                    let event = if preparing {
                        Logind::Prepare(delay.take())
                    } else {
                        Logind::Resume
                    };
                    if events.send(event).is_err() {
                        return Ok(());
                    }
                    if !preparing {
                        delay = inhibit(&manager).await;
                        if events.send(Logind::Available(delay.as_ref().map(|_| send.clone()))).is_err() {
                            return Ok(());
                        }
                    }
                }
                _ = retry.tick(), if delay.is_none() && !preparing => {
                    delay = inhibit(&manager).await;
                    if events.send(Logind::Available(delay.as_ref().map(|_| send.clone()))).is_err() {
                        return Ok(());
                    }
                }
            }
        }
    };
    let suspend = async {
        while let Some(request) = requests.recv().await {
            if let Err(error) = manager.call::<_, _, ()>("Suspend", &(false,)).await {
                warn!(%error, "logind rejected suspend");
                if events.send(Logind::SuspendRefused(request)).is_err() {
                    break;
                }
            }
        }
    };
    tokio::select! {
        result = monitor_sleep => result,
        () = suspend => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::os::fd::OwnedFd as StdFd;
    use std::os::unix::net::UnixStream;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};

    use zbus::object_server::SignalEmitter;

    use super::*;

    #[test]
    fn dock_waits_for_confirmation_and_only_asks_once() {
        let (sender, mut requests) = mpsc::channel(1);
        let mut power = Power {
            logind: Some(sender),
            suspend: Suspend::WaitingForLock,
            ..Power::default()
        };
        assert_eq!(power.advance(false), Ok(()));
        assert!(power.waiting_for_lock());
        assert!(requests.try_recv().is_err());
        assert_eq!(power.advance(true), Ok(()));
        assert_eq!(requests.try_recv(), Ok(1));
        assert!(power.hold_protection());
        assert_eq!(power.advance(true), Ok(()));
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn late_confirmation_after_failure_cannot_request_sleep() {
        let (sender, mut requests) = mpsc::channel(1);
        let mut power = Power {
            logind: Some(sender),
            suspend: Suspend::WaitingForLock,
            ..Power::default()
        };
        assert!(power.cancel_waiting());
        assert_eq!(power.advance(true), Ok(()));
        assert!(requests.try_recv().is_err());
        assert!(!power.hold_protection());
    }

    struct PrivateBus(Child);

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    struct FakeLogind {
        readers: Arc<Mutex<Vec<UnixStream>>>,
    }

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl FakeLogind {
        #[zbus(property)]
        fn preparing_for_sleep(&self) -> bool {
            false
        }

        fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> OwnedFd {
            assert_eq!((what, mode), ("sleep", "delay"));
            let (read, write) = UnixStream::pair().unwrap();
            read.set_nonblocking(true).unwrap();
            self.readers.lock().unwrap().push(read);
            StdFd::from(write).into()
        }

        fn suspend(&self, interactive: bool) -> zbus::fdo::Result<()> {
            assert!(!interactive);
            Err(zbus::fdo::Error::Failed("test refusal".into()))
        }

        #[zbus(signal)]
        async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, active: bool) -> zbus::Result<()>;
    }

    async fn next_event(events: &channel::Channel<Logind>) -> Logind {
        // The channel is an event-loop source in production. Poll its queue
        // here while the private service and client share the test runtime.
        loop {
            match events.try_recv() {
                Ok(event) => return event,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Err(error) => panic!("{error}"),
            }
        }
    }

    #[tokio::test]
    async fn logind_delay_fd_and_resume_use_only_a_private_bus() {
        let child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon is needed for the isolated logind test");
        let mut bus = PrivateBus(child);
        let mut address = String::new();
        BufReader::new(bus.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim();
        assert!(!address.is_empty());

        let readers = Arc::new(Mutex::new(Vec::new()));
        let service = Builder::address(address)
            .unwrap()
            .name(LOGIND)
            .unwrap()
            .serve_at(
                MANAGER_PATH,
                FakeLogind {
                    readers: readers.clone(),
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap();
        let interface = service
            .object_server()
            .interface::<_, FakeLogind>(MANAGER_PATH)
            .await
            .unwrap();
        let (send, events) = channel::channel();
        let exercise = async {
            assert!(matches!(next_event(&events).await, Logind::Awake));
            let Logind::Available(Some(request)) = next_event(&events).await else {
                panic!("worker did not acquire the initial inhibitor");
            };
            request.try_send(42).unwrap();
            assert!(matches!(
                next_event(&events).await,
                Logind::SuspendRefused(42)
            ));

            FakeLogind::prepare_for_sleep(interface.signal_emitter(), true)
                .await
                .unwrap();
            let Logind::Prepare(Some(fd)) = next_event(&events).await else {
                panic!("worker did not pass the sleep inhibitor to the compositor");
            };
            let mut reader = readers.lock().unwrap().remove(0);
            let mut power = Power {
                delay: Some(fd),
                preparing: true,
                ..Power::default()
            };
            assert_eq!(power.advance(false), Ok(()));
            // External sleep may proceed at logind's own deadline. Until then,
            // the app holds its inhibitor while the locker is unconfirmed.
            use std::io::Read;
            let mut byte = [0];
            assert_eq!(
                reader.read(&mut byte).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            assert_eq!(power.advance(true), Ok(()));
            assert_eq!(reader.read(&mut byte).unwrap(), 0);

            FakeLogind::prepare_for_sleep(interface.signal_emitter(), false)
                .await
                .unwrap();
            assert!(matches!(next_event(&events).await, Logind::Resume));
            assert!(matches!(
                next_event(&events).await,
                Logind::Available(Some(_))
            ));
            assert_eq!(readers.lock().unwrap().len(), 1);
        };
        tokio::time::timeout(Duration::from_secs(8), async {
            tokio::select! {
                result = monitor(Builder::address(address), &send) => panic!("worker ended: {result:?}"),
                () = exercise => {}
            }
        }).await.unwrap();
    }
}
