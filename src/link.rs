//! Owns the one true [`DeviceState`]: folds every event into it, hands it to the UI and carries out
//! the UI's commands.
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::aap;
use crate::alerts::{CaseWatch, Connection, Invited, Levels, LowBattery};
use crate::background::Player;
use crate::device::{
    AapEvent, BRIDGE_PIPE, Background, Broadcast, Cell, Channel, Command, Control, DeviceState, Event, News, Reason, Toggle, debug,
};
use crate::system::call_mode::{self, Error};
use crate::system::media::{self, Action, AutoPause};
use crate::system::prefs::{self, Prefs};
use crate::system::{self, audio, ble, paired};

pub struct Link(UnboundedSender<Command>);

impl Link {
    pub fn send(&self, c: Command) {
        let _ = self.0.send(c);
    }
}

/// Runs on its own thread.
pub fn start(emit: impl Fn(News) + Send + Sync + 'static) -> Link {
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

async fn run(mut commands: UnboundedReceiver<Command>, emit: &(dyn Fn(News) + Send + Sync)) {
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
        connection: Connection::default(),
        invited: Invited::default(),
        leaving: None,
        case_watch: CaseWatch::default(),
        levels: Levels::default(),
        low_battery: LowBattery::default(),
    };
    hub.handle(Event::Options(prefs.options));
    hub.handle(Event::Background(Background { on: false, sound: prefs.sound, volume: prefs.volume }));
    emit(News::State(hub.state.clone()));
    thread::spawn(move || search(events));

    loop {
        let event = tokio::select! {
            c = commands.recv() => match c {
                None => return,
                Some(c) => hub.command(c),
            },
            e = incoming.recv() => e,
        };
        let Some(event) = event else { continue };
        let heard = if let Event::Broadcast(b) = &event { *b } else { None };
        if hub.handle(event) {
            emit(News::State(hub.state.clone()));
        }
        // after the state: what is shown for them must already be in it
        hub.alerts(heard, emit);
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

/// One at a time and in order, off the runtime (players can be slow).
fn media_worker() -> Sender<Action> {
    let (tx, rx) = channel();
    thread::spawn(move || rx.into_iter().for_each(media::apply));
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
    media: Sender<Action>,
    was_active: bool,
    connection: Connection,
    invited: Invited,
    /// When they were told to disconnect; until they do, no new session may hold them.
    leaving: Option<Instant>,
    case_watch: CaseWatch,
    levels: Levels,
    low_battery: LowBattery,
}

impl Hub {
    /// `heard` = the broadcast just handled, if it was one.
    fn alerts(&mut self, heard: Option<Broadcast>, emit: &dyn Fn(News)) {
        let options = self.state.options;
        if let Some(b) = heard
            && self.case_watch.see(&b, Instant::now())
        {
            debug("link", format!("case opened: {b:?}"));
            if options.is(Toggle::CaseCard) {
                emit(News::CaseOpened);
            }
        }
        if let Some(low) = self.state.battery.and_then(|b| self.low_battery.see(b)) {
            debug("link", format!("low battery: {low:?}"));
            if options.is(Toggle::LowBattery) {
                emit(News::LowBattery(low));
            }
        }
    }

    /// The case's last level: back from the last run, or kept for the next one.
    fn recall_case(&mut self) -> bool {
        let Some(address) = self.state.address else { return false };
        if let Some(c) = self.state.last_case {
            self.save(Prefs { case: Some((address, c.level)), ..self.prefs });
            return false;
        }
        self.state.last_case = self.prefs.case.filter(|c| c.0 == address).map(|(_, level)| Cell { level, charging: false });
        self.state.last_case.is_some()
    }

    /// `true` when the state changed.
    fn handle(&mut self, mut e: Event) -> bool {
        // leftovers of a session that was just cut
        if !self.state.connected && matches!(e, Event::Channel(_) | Event::Aap(_)) {
            return false;
        }
        if let Event::Broadcast(Some(b)) = &mut e {
            b.battery = self.levels.steady(b.battery, Instant::now());
        }
        let address = self.state.address;
        let was_connected = self.state.connected;
        let connection = self.connection.see(&e);
        let just_logged_on = || system::logged_on_for().is_some_and(|s| s < 180);
        let intruded = self.invited.intruded(&e, just_logged_on, Instant::now());
        if let Event::Connected(false) = e {
            self.leaving = None;
        }
        let mut changed = self.state.apply(e);
        changed |= self.recall_case();

        // else the rain would go on, out loud, on the PC's speakers
        if was_connected && !self.state.connected && self.state.background.on {
            self.state.background.on = false;
            self.player.set(self.state.background);
            changed = true;
        }

        if intruded && !self.state.options.is(Toggle::ConnectAlone) {
            debug("link", "connected by itself: sent back");
            self.disconnect();
        }
        if (!self.state.connected || self.state.address != address)
            && let Some((_, task)) = self.session.take()
        {
            task.abort();
        }
        let leaving = self.leaving.is_some_and(|t| t.elapsed() < Duration::from_secs(10));
        if let (true, false, None, Some(address)) = (self.state.connected, leaving, &self.session, self.state.address) {
            let (tx, rx) = unbounded_channel();
            self.session = Some((tx, tokio::spawn(sessions(address, rx, self.events.clone()))));
        }

        let options = self.state.options;
        if connection == Some(false) && options.is(Toggle::PauseOnDisconnect) {
            debug("link", "disconnected: pause");
            let _ = self.media.send(Action::Pause);
            let _ = self.media.send(Action::Forget);
        }
        if let (Some(true), true, Some(address)) = (connection, options.is(Toggle::ConnectVolume), self.state.address) {
            thread::spawn(move || debug("link", format!("volume: {:?}", audio::set_volume(address, options.connect_volume))));
        }

        // what plays elsewhere is none of the app's business
        let active = self.state.connected && options.is(Toggle::AutoPause);
        if active {
            if let Some(a) = self.state.in_ear.and_then(|e| self.auto_pause.decide(e, Instant::now())) {
                debug("link", format!("{a:?}"));
                let _ = self.media.send(a);
            }
        } else if self.was_active {
            self.auto_pause = AutoPause::new();
            let _ = self.media.send(Action::Forget);
        }
        self.was_active = active;
        changed
    }

    fn disconnect(&mut self) {
        let Some(address) = self.state.address else { return };
        if let Some((_, task)) = self.session.take() {
            task.abort();
        }
        self.leaving = Some(Instant::now());
        thread::spawn(move || {
            debug("link", format!("audio off: {:?}", audio::set_connected(address, false)));
            thread::sleep(Duration::from_millis(700));
            debug("link", format!("link off: {:?}", audio::cut_link(address)));
        });
    }

    /// Carries out a command; the event it returns is its effect on the state.
    fn command(&mut self, c: Command) -> Option<Event> {
        debug("link", format!("{c:?}"));
        match c {
            Command::Disconnect => {
                self.invited.click(false, Instant::now());
                self.disconnect();
                None
            }
            Command::Connect => {
                let address = self.state.address?;
                self.invited.click(true, Instant::now());
                self.leaving = None;
                thread::spawn(move || {
                    if let Err(e) = audio::set_connected(address, true) {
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
            Command::Options(options) => {
                self.save(Prefs { options, ..self.prefs });
                Some(Event::Options(options))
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
