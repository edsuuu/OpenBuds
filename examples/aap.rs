//! Builds the control-channel module on its own and tests it against a fake pipe server.
#![allow(dead_code)]
#[path = "../src/aap/mod.rs"]
mod aap;
#[path = "../src/device.rs"]
mod device;

fn main() {
    println!("run: cargo test --example aap");
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};
    use tokio::sync::mpsc::unbounded_channel;
    use tokio::time::timeout;

    use crate::aap::packet::{self, FEATURES, HANDSHAKE, NOTIFICATIONS};
    use crate::aap::session;
    use crate::device::*;

    const FIXTURE: [u8; 22] = [4, 0, 4, 0, 4, 0, 3, 2, 1, 0x64, 2, 1, 4, 1, 0x63, 1, 1, 8, 1, 0x11, 2, 1];
    const ADDRESS: u64 = 0x0011_2233_4455;

    fn cell(level: u8, charging: bool) -> Option<Cell> {
        Some(Cell { level, charging })
    }

    #[test]
    fn battery_fixture() {
        assert_eq!(
            packet::parse(&FIXTURE),
            vec![AapEvent::Battery(Battery { right: cell(100, false), left: cell(99, true), case: cell(17, false) })]
        );
        // state 4 = absent
        let p = [4, 0, 4, 0, 4, 0, 1, 8, 1, 0x11, 4, 1];
        assert!(packet::parse(&p).is_empty());
    }

    #[test]
    fn control_round_trip_and_fixed_packets() {
        for c in Control::ALL {
            let p = packet::control(c, 42);
            assert_eq!(p.len(), 11);
            assert_eq!(packet::parse(&p), vec![AapEvent::Control(c, 42)]);
        }
        assert_eq!(packet::control(Control::Mode, 2), [4, 0, 4, 0, 9, 0, 0x0D, 2, 0, 0, 0]);
        assert_eq!(packet::control(Control::ToneVolume, 70)[8], 0x50);
        assert_eq!(HANDSHAKE.len(), 16);
        assert_eq!(FEATURES, [4, 0, 4, 0, 0x4D, 0, 0xFF, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(NOTIFICATIONS, [4, 0, 4, 0, 0x0F, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn ears_and_info() {
        assert_eq!(packet::parse(&[4, 0, 4, 0, 6, 0, 0, 1]), vec![AapEvent::InEar([true, false])]);
        assert!(packet::parse(&[4, 0, 4, 0, 6, 0, 4, 0]).is_empty(), "moving is ignored");
        let mut p = vec![4, 0, 4, 0, 0x1D, 0, 1, 2, 3, 4, 5];
        p.extend_from_slice(b"Buds\0A3\0Apple\0SN1\0v9\0");
        let info = Info { name: "Buds".into(), model: "A3".into(), maker: "Apple".into(), serial: "SN1".into(), firmware: "v9".into() };
        assert_eq!(packet::parse(&p), vec![AapEvent::Info(info)]);
    }

    #[test]
    fn malformed_never_panics() {
        for len in 0..=FIXTURE.len() {
            packet::parse(&FIXTURE[..len]);
        }
        for op in 0..=255u8 {
            for tail in 0..14usize {
                let mut p = vec![4, 0, 4, 0, op, 0];
                p.extend(std::iter::repeat(0xFF).take(tail));
                packet::parse(&p);
                p[5] = 7;
                packet::parse(&p);
            }
        }
        // claims 255 entries but carries none
        assert!(packet::parse(&[4, 0, 4, 0, 4, 0, 255]).is_empty());
        assert!(packet::parse(&[]).is_empty());
        assert!(packet::parse(&[9; 3]).is_empty());
    }

    // ---- fake bridge ----

    fn pipe_name(tag: &str) -> String {
        format!(r"\\.\pipe\openbuds-test-{}-{tag}", std::process::id())
    }

    fn server(name: &str) -> NamedPipeServer {
        ServerOptions::new().first_pipe_instance(true).pipe_mode(PipeMode::Message).create(name).unwrap()
    }

    async fn read(s: &mut NamedPipeServer) -> Vec<u8> {
        let mut buf = vec![0u8; 4096];
        let n = timeout(Duration::from_secs(5), s.read(&mut buf)).await.expect("server read timed out").unwrap();
        buf.truncate(n);
        buf
    }

    /// Accepts, checks the "AP" hello and answers with the open reply.
    async fn accept(s: &mut NamedPipeServer, code: u32) {
        s.connect().await.unwrap();
        let mut hello = b"AP".to_vec();
        hello.extend_from_slice(&ADDRESS.to_le_bytes());
        assert_eq!(read(s).await, hello);
        let mut reply = vec![2];
        reply.extend_from_slice(&code.to_le_bytes());
        s.write_all(&reply).await.unwrap();
    }

    type Events = Arc<Mutex<Vec<Event>>>;

    fn collector() -> (Events, impl Fn(Event) + Send + Sync) {
        let ev: Events = Default::default();
        let sink = ev.clone();
        (ev, move |e| sink.lock().unwrap().push(e))
    }

    async fn run(name: &str, cmds: &mut tokio::sync::mpsc::UnboundedReceiver<(Control, u8)>, emit: &(dyn Fn(Event) + Send + Sync)) -> Reason {
        timeout(Duration::from_secs(10), session(name, ADDRESS, cmds, emit)).await.expect("session timed out")
    }

    #[tokio::test]
    async fn opens_sends_three_packets_relays_and_ends() {
        let name = pipe_name("open");
        let mut srv = server(&name);
        let (events, emit) = collector();
        let (tx, mut rx) = unbounded_channel();
        tx.send((Control::AdaptiveStrength, 30)).unwrap();

        let fake = async {
            accept(&mut srv, 0).await;
            assert_eq!(read(&mut srv).await, HANDSHAKE);
            let t = Instant::now();
            srv.write_all(&[0, 1, 0, 4, 0]).await.unwrap();
            assert_eq!(read(&mut srv).await, FEATURES);
            assert_eq!(read(&mut srv).await, NOTIFICATIONS);
            assert!((100..2500).contains(&t.elapsed().as_millis()), "soon after the first answer");
            assert_eq!(read(&mut srv).await, packet::control(Control::AdaptiveStrength, 30));
            let mut msg = vec![0];
            msg.extend_from_slice(&FIXTURE);
            srv.write_all(&msg).await.unwrap();
            srv.write_all(&[0, 4, 0, 4, 0, 9, 0, 0x0D, 3, 0, 0, 0]).await.unwrap();
            srv.write_all(&[1, 0x8F, 0x04, 0, 0]).await.unwrap(); // end, code 1167
        };
        let (reason, ()) = tokio::join!(run(&name, &mut rx, &emit), fake);

        assert_eq!(reason, Reason::NotConnected);
        let ev = events.lock().unwrap().clone();
        assert_eq!(ev[0], Event::Channel(Channel::Connecting));
        assert_eq!(ev[1], Event::Channel(Channel::Open));
        assert!(matches!(ev[2], Event::Aap(AapEvent::Battery(_))));
        assert_eq!(ev[3], Event::Aap(AapEvent::Control(Control::Mode, 3)));
        assert_eq!(ev.len(), 4);
    }

    #[tokio::test]
    async fn asks_again_until_the_settings_come() {
        let name = pipe_name("again");
        let mut srv = server(&name);
        let (_events, emit) = collector();
        let (_tx, mut rx) = unbounded_channel();
        let fake = async {
            accept(&mut srv, 0).await;
            read(&mut srv).await;
            let mut battery = vec![0];
            battery.extend_from_slice(&FIXTURE);
            srv.write_all(&battery).await.unwrap();
            for _ in 0..2 {
                assert_eq!(read(&mut srv).await, FEATURES);
                assert_eq!(read(&mut srv).await, NOTIFICATIONS);
            }
            srv.write_all(&[0, 4, 0, 4, 0, 9, 0, 0x0D, 3, 0, 0, 0]).await.unwrap();
            let mut buf = [0; 64];
            assert!(timeout(Duration::from_secs(4), srv.read(&mut buf)).await.is_err(), "answered: no more asking");
            srv.write_all(&[1, 0, 0, 0, 0]).await.unwrap();
        };
        tokio::join!(run(&name, &mut rx, &emit), fake);
    }

    #[tokio::test]
    async fn mode_off_sends_allow_off_first() {
        let name = pipe_name("off");
        let mut srv = server(&name);
        let (_events, emit) = collector();
        let (tx, mut rx) = unbounded_channel();
        tx.send((Control::Mode, NoiseMode::Off.value())).unwrap();

        let fake = async {
            accept(&mut srv, 0).await;
            for _ in 0..3 {
                read(&mut srv).await;
            }
            assert_eq!(read(&mut srv).await, packet::control(Control::AllowOff, ON));
            assert_eq!(read(&mut srv).await, packet::control(Control::Mode, NoiseMode::Off.value()));
            srv.write_all(&[1, 1, 0, 0, 0]).await.unwrap();
        };
        let (reason, ()) = tokio::join!(run(&name, &mut rx, &emit), fake);
        assert_eq!(reason, Reason::Failed(1));
    }

    async fn open_error(tag: &str, code: u32) -> (Reason, Vec<Event>) {
        let name = pipe_name(tag);
        let mut srv = server(&name);
        let (events, emit) = collector();
        let (_tx, mut rx) = unbounded_channel();
        let (reason, ()) = tokio::join!(run(&name, &mut rx, &emit), accept(&mut srv, code));
        let ev = events.lock().unwrap().clone();
        (reason, ev)
    }

    #[tokio::test]
    async fn open_errors_map_to_reasons() {
        let (reason, ev) = open_error("busy", 170).await;
        assert_eq!(reason, Reason::Busy);
        assert_eq!(ev, vec![Event::Channel(Channel::Connecting)]);
        assert_eq!(open_error("nc", 1167).await.0, Reason::NotConnected);
        assert_eq!(open_error("other", 5).await.0, Reason::Failed(5));
    }

    #[tokio::test]
    async fn missing_pipe_is_no_bridge() {
        let (_tx, mut rx) = unbounded_channel();
        let (events, emit) = collector();
        let reason = run(&pipe_name("absent"), &mut rx, &emit).await;
        assert_eq!(reason, Reason::NoBridge);
        assert!(events.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn broken_pipe_is_failed_zero() {
        let name = pipe_name("broken");
        let mut srv = server(&name);
        let (_events, emit) = collector();
        let (_tx, mut rx) = unbounded_channel();
        let fake = async {
            accept(&mut srv, 0).await;
            read(&mut srv).await;
            drop(srv);
        };
        let (reason, ()) = tokio::join!(run(&name, &mut rx, &emit), fake);
        assert_eq!(reason, Reason::Failed(0));
    }
}
