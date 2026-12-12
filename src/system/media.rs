//! Pauses what is playing when an earbud leaves the ear and resumes it when one is back.
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

use crate::device::debug;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Pause,
    Play,
    /// Never resume what was paused until now.
    Forget,
}

/// Both out for longer than this: the wearer is done, so nothing resumes.
const GONE: Duration = Duration::from_secs(60);

/// Which way the number of earbuds in the ears went; what is really playing is up to [`apply`].
#[derive(Default)]
pub struct AutoPause {
    worn: Option<usize>,
    paused: bool,
    /// Since when none is worn.
    out: Option<Instant>,
}

impl AutoPause {
    pub fn new() -> AutoPause {
        AutoPause::default()
    }

    pub fn decide(&mut self, in_ear: [bool; 2], now: Instant) -> Option<Action> {
        let worn = in_ear.into_iter().filter(|e| *e).count();
        let before = self.worn.replace(worn)?;
        let gone = worn > 0 && self.out.is_some_and(|t| now - t > GONE);
        self.out = if worn > 0 { None } else { self.out.or(Some(now)) };
        if worn < before {
            self.paused = true;
            Some(Action::Pause)
        } else if worn > before && std::mem::take(&mut self.paused) {
            Some(if gone { Action::Forget } else { Action::Play })
        } else {
            None
        }
    }
}

/// The session paused by the app: the only one it ever resumes.
static PAUSED: Mutex<Option<Session>> = Mutex::new(None);

/// Blocks until the player answers.
pub fn apply(a: Action) {
    if let Err(e) = run(a) {
        debug("media", e);
    }
}

fn run(a: Action) -> windows::core::Result<()> {
    let is = |s: &Session, status| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|s| s == status);
    let mut paused = PAUSED.lock().unwrap();
    match a {
        Action::Pause => {
            let manager = Manager::RequestAsync()?.join()?;
            let playing = manager.GetCurrentSession().ok().into_iter().chain(manager.GetSessions()?).find(|s| is(s, Status::Playing));
            if let Some(s) = playing
                && s.TryPauseAsync()?.join()?
            {
                *paused = Some(s);
            }
        }
        Action::Forget => *paused = None,
        Action::Play => {
            if let Some(s) = paused.take()
                && is(&s, Status::Paused)
            {
                s.TryPlayAsync()?.join()?;
            }
        }
    }
    Ok(())
}
