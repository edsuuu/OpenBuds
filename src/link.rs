//! Owns the one true [`DeviceState`]: folds every event into it, hands it to the UI and carries out
//! the UI's commands.
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::aap;
use crate::background::Player;
use crate::device::{AapEvent, BRIDGE_PIPE, Background, Channel, Command, Control, DeviceState, Event, Reason, debug};
use crate::system::call_mode::{self, Error};
use crate::system::media::{self, Action, AutoPause};
use crate::system::prefs::{self, Prefs};
use crate::system::{audio, ble, paired};

pub struct Link(UnboundedSender<Command>);

impl Link {
    pub fn send(&self, c: Command) {
        let _ = self.0.send(c);
    }
}

/// Runs on its own thread; `emit` gets the whole state at start and on every change.
pub fn start(emit: impl Fn(DeviceState) + Send + Sync + 'static) -> Link {
    let (tx, rx) = unbounded_channel();
    thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
        runtime.block_on(run(rx, &emit));
    });
    Link(tx)
}

/// `--call-mode on|off`: applies it to the paired earbuds; returns the exit code (0 = done).
/// This is the elevated process, so it never elevates again.
pub fn call_mode_cli(arg: Option<&str>) -> i32 {
    let on = match arg {
        Some("on") => true,
        Some("off") => false,
        _ => return 2,
    };
    match paired::find().map(|p| call_mode::set(p.address, on)) {
        Some(Ok(())) => 0,
        _ => 1,
    }
}

async fn run(mut commands: UnboundedReceiver<Command>, emit: &(dyn Fn(DeviceState) + Send + Sync)) {
    let (events, mut incoming) = unbounded_channel();
    let prefs = prefs::load();
    let mut hub = Hub {
        state: DeviceState::default(),
        prefs,
        player: Player::start(),
        events: events.clone(),
        session: None,
        auto_pause: AutoPause::new(),
        media: media_worker(),
        was_active: false,
    };
    hub.handle(Event::AutoPause(prefs.auto_pause));
    hub.handle(Event::Background(Background { on: false, sound: prefs.sound, volume: prefs.volume }));
    emit(hub.state.clone());
    thread::spawn(move || search(events));

    loop {
        let event = tokio::select! {
            c = commands.recv() => match c {
                None => return,
                Some(c) => hub.command(c),
            },
            e = incoming.recv() => e,
        };
        if let Some(e) = event
            && hub.handle(e)
        {
            emit(hub.state.clone());
        }
    }
}

/// Looks for the paired earbuds and keeps the watchers on them; also notices when they are unpaired.
fn search(events: UnboundedSender<Event>) {
    let mut watching: Option<(u64, paired::Watch, Option<ble::Watch>)> = None;
    while !events.is_closed() {
        let found = paired::find();
        if found.as_ref().map(|p| p.address) != watching.as_ref().map(|w| w.0) {
            watching = None;
            debug("link", format!("paired: {found:?}"));
            let _ = events.send(Event::Paired(found.clone()));
            if let Some(p) = found {
                let _ = events.send(Event::CallMode(call_mode::get(p.address)));
                let (connected, broadcast) = (events.clone(), events.clone());
                watching = paired::watch(p.address, move |on| _ = connected.send(Event::Connected(on)))
                    .map(|w| (p.address, w, ble::watch(move |b| _ = broadcast.send(Event::Broadcast(b)))));
            }
        }
        thread::sleep(Duration::from_secs(if watching.is_some() { 10 } else { 3 }));
    }
}

/// One at a time and in order, off the runtime (players can be slow); `None` = forget the session.
fn media_worker() -> Sender<Option<Action>> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        for a in rx {
            match a {
                Some(a) => media::apply(a),
                None => media::forget(),
            }
        }
    });
    tx
}

struct Hub {
    state: DeviceState,
    prefs: Prefs,
    player: Player,
    events: UnboundedSender<Event>,
    /// Lives while the earbuds are connected; the sender carries the controls to write.
    session: Option<(UnboundedSender<(Control, u8)>, JoinHandle<()>)>,
    auto_pause: AutoPause,
    media: Sender<Option<Action>>,
    was_active: bool,
}

impl Hub {
    /// `true` when the state changed.
    fn handle(&mut self, e: Event) -> bool {
        // leftovers of a session that was just cut
        if !self.state.connected && matches!(e, Event::Channel(_) | Event::Aap(_)) {
            return false;
        }
        let address = self.state.address;
        let was_connected = self.state.connected;
        let mut changed = self.state.apply(e);

        // else the rain would go on, out loud, on the PC's speakers
        if was_connected && !self.state.connected && self.state.background.on {
            self.state.background.on = false;
            self.player.set(self.state.background);
            changed = true;
        }

        if (!self.state.connected || self.state.address != address)
            && let Some((_, task)) = self.session.take()
        {
            task.abort();
        }
        if let (true, None, Some(address)) = (self.state.connected, &self.session, self.state.address) {
            let (tx, rx) = unbounded_channel();
            self.session = Some((tx, tokio::spawn(sessions(address, rx, self.events.clone()))));
        }

        // what plays elsewhere is none of the app's business
        let active = self.state.connected && self.state.auto_pause;
        if active {
            if let Some(a) = self.state.in_ear.and_then(|e| self.auto_pause.decide(e)) {
                debug("link", format!("{a:?}"));
                let _ = self.media.send(Some(a));
            }
        } else if self.was_active {
            self.auto_pause = AutoPause::new();
            let _ = self.media.send(None);
        }
        self.was_active = active;
        changed
    }

    /// Carries out a command; the event it returns is its effect on the state.
    fn command(&mut self, c: Command) -> Option<Event> {
        debug("link", format!("{c:?}"));
        match c {
            Command::Connect | Command::Disconnect => {
                let address = self.state.address?;
                thread::spawn(move || {
                    if let Err(e) = audio::set_connected(address, c == Command::Connect) {
                        debug("link", format!("{c:?}: {e}"));
                    }
                });
                None
            }
            Command::CallMode(on) => {
                let address = self.state.address?;
                let events = self.events.clone();
                thread::spawn(move || {
                    if call_mode::set(address, on) == Err(Error::AccessDenied) {
                        call_mode::set_elevated(on);
                    }
                    let _ = events.send(Event::CallMode(call_mode::get(address)));
                });
                None
            }
            Command::Set(control, value) => {
                if !self.state.controllable() {
                    return None;
                }
                let _ = self.session.as_ref()?.0.send((control, value));
                Some(Event::Aap(AapEvent::Control(control, value)))
            }
            Command::AutoPause(on) => {
                self.save(Prefs { auto_pause: on, ..self.prefs });
                Some(Event::AutoPause(on))
            }
            Command::Background(b) => {
                self.player.set(b);
                self.save(Prefs { sound: b.sound, volume: b.volume, ..self.prefs });
                Some(Event::Background(b))
            }
        }
    }

    fn save(&mut self, prefs: Prefs) {
        if prefs != self.prefs {
            self.prefs = prefs;
            prefs::save(&prefs);
        }
    }
}

/// One session after another for as long as the earbuds stay connected.
async fn sessions(address: u64, mut controls: UnboundedReceiver<(Control, u8)>, events: UnboundedSender<Event>) {
    let emit = |e| drop(events.send(e));
    loop {
        let reason = aap::session(BRIDGE_PIPE, address, &mut controls, &emit).await;
        debug("link", format!("channel: {reason:?}"));
        emit(Event::Channel(Channel::Unavailable(reason)));
        tokio::time::sleep(Duration::from_secs(if reason == Reason::NoBridge { 15 } else { 5 })).await;
        while controls.try_recv().is_ok() {}
    }
}
