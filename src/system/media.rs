//! Pauses what is playing when an earbud leaves the ear and resumes it when one is back.
use std::sync::Mutex;

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

use crate::device::debug;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Pause,
    Play,
}

/// Which way the number of earbuds in the ears went; what is really playing is up to [`apply`].
#[derive(Default)]
pub struct AutoPause {
    worn: Option<usize>,
    paused: bool,
}

impl AutoPause {
    pub fn new() -> AutoPause {
        AutoPause::default()
    }

    pub fn decide(&mut self, in_ear: [bool; 2]) -> Option<Action> {
        let worn = in_ear.into_iter().filter(|e| *e).count();
        let before = self.worn.replace(worn)?;
        if worn < before {
            self.paused = true;
            Some(Action::Pause)
        } else if worn > before && std::mem::take(&mut self.paused) {
            Some(Action::Play)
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

/// Never resume what was paused until now.
pub fn forget() {
    *PAUSED.lock().unwrap() = None;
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
