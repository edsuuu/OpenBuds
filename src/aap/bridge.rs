//! One session over the bridge's pipe (message mode: one read = one packet).
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, PipeMode};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;

use super::packet::{self, FEATURES, HANDSHAKE, NOTIFICATIONS};
use crate::device::{debug, hex, AapEvent, Channel, Control, Event, NoiseMode, Reason, ON};

/// Opens the pipe, runs the handshake and relays packets and commands until the session ends.
/// Returns why it ended; the caller emits `Channel::Unavailable`.
pub async fn session(
    pipe: &str,
    address: u64,
    commands: &mut UnboundedReceiver<(Control, u8)>,
    emit: &(dyn Fn(Event) + Send + Sync),
) -> Reason {
    let mut client = match ClientOptions::new().pipe_mode(PipeMode::Message).open(pipe) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Reason::NoBridge,
        Err(e) => return Reason::Failed(e.raw_os_error().unwrap_or(0) as u32),
    };
    emit(Event::Channel(Channel::Connecting));
    let mut buf = vec![0u8; 4096];

    let mut hello = b"AP".to_vec();
    hello.extend_from_slice(&address.to_le_bytes());
    if send(&mut client, &hello).await.is_err() {
        return Reason::Failed(0);
    }
    match client.read(&mut buf).await {
        Ok(5) if buf[0] == 0x02 => {
            if let Some(r) = Reason::from_bridge(u32::from_le_bytes(buf[1..5].try_into().unwrap())) {
                return r;
            }
        }
        _ => return Reason::Failed(0),
    }
    emit(Event::Channel(Channel::Open));

    if send(&mut client, HANDSHAKE).await.is_err() {
        return Reason::Failed(0);
    }
    // just after connecting the earbuds take a while to answer, and ignore what is asked before
    let mut ask = Instant::now() + Duration::from_secs(3);
    let mut asked = 0;
    let mut told = false;

    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(ask), if asked == 0 || (asked < 5 && !told) => {
                for p in [FEATURES, NOTIFICATIONS] {
                    if send(&mut client, p).await.is_err() {
                        return Reason::Failed(0);
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                asked += 1;
                ask = Instant::now() + Duration::from_secs(3);
            }
            r = client.read(&mut buf) => match r {
                Ok(n) if n > 0 => match buf[0] {
                    0x00 => {
                        debug("aap", format!("<- {}", hex(&buf[1..n])));
                        if asked == 0 {
                            ask = ask.min(Instant::now() + Duration::from_millis(100));
                        }
                        for ev in packet::parse(&buf[1..n]) {
                            told |= matches!(ev, AapEvent::Control(..));
                            emit(Event::Aap(ev));
                        }
                    }
                    0x01 if n >= 5 => {
                        let code = u32::from_le_bytes(buf[1..5].try_into().unwrap());
                        return Reason::from_bridge(code).unwrap_or(Reason::Failed(0));
                    }
                    _ => {}
                },
                _ => return Reason::Failed(0),
            },
            c = commands.recv(), if asked > 0 => {
                let Some((control, value)) = c else { return Reason::Failed(0) };
                // the earbuds only accept Off once it is allowed
                if control == Control::Mode && value == NoiseMode::Off.value()
                    && send(&mut client, &packet::control(Control::AllowOff, ON)).await.is_err()
                {
                    return Reason::Failed(0);
                }
                if send(&mut client, &packet::control(control, value)).await.is_err() {
                    return Reason::Failed(0);
                }
            }
        }
    }
}

async fn send(client: &mut NamedPipeClient, p: &[u8]) -> std::io::Result<()> {
    debug("aap", format!("-> {}", hex(p)));
    client.write_all(p).await
}

