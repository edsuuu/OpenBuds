//! Background sounds: procedural stereo noise (`Generator`), fades and volume (`Mixer`), and the
//! WASAPI thread that plays them on the default output (`Player`).

use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, Owned, Result};

use crate::device::{Background, Sound};

/// Length of every fade, in seconds.
pub const FADE: f32 = 0.3;

// ---------------------------------------------------------------- synthesis

struct Rng(u64);

impl Rng {
    /// 0.0..1.0 (xorshift64*).
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }
}

#[derive(Clone, Copy)]
struct OnePole {
    k: f32,
    y: f32,
}

impl OnePole {
    fn new(hz: f32, rate: f32) -> OnePole {
        OnePole { k: 1.0 - (-TAU * hz / rate).exp(), y: 0.0 }
    }

    fn low(&mut self, x: f32) -> f32 {
        self.y += self.k * (x - self.y);
        self.y
    }

    fn high(&mut self, x: f32) -> f32 {
        x - self.low(x)
    }
}

/// -3 dB/octave: each section falls 6 dB over one octave and is flat over the next.
struct Pink([OnePole; 5]);

impl Pink {
    fn new(rate: f32) -> Pink {
        Pink([20.0, 80.0, 320.0, 1280.0, 5120.0].map(|hz| OnePole::new(hz, rate)))
    }

    fn next(&mut self, white: f32) -> f32 {
        self.0.iter_mut().fold(white, |x, section| 0.5 * (x + section.low(x)))
    }
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Wanders smoothly between random points in 0..1, a few seconds apart.
struct Drift {
    from: f32,
    to: f32,
    t: f32,
    step: f32,
}

impl Drift {
    fn next(&mut self, rng: &mut Rng, rate: f32) -> f32 {
        self.t += self.step;
        if self.t >= 1.0 {
            *self = Drift { from: self.to, to: rng.unit(), t: 0.0, step: 1.0 / (rate * rng.range(0.8, 3.5)) };
        }
        self.from + (self.to - self.from) * smooth(self.t)
    }
}

/// One ocean wave after another: rises, breaks and recedes to zero, each with its own length.
struct Wave {
    t: f32,
    step: f32,
    height: f32,
}

impl Wave {
    fn next(&mut self, rng: &mut Rng, rate: f32) -> f32 {
        self.t += self.step;
        if self.t >= 1.0 {
            *self = Wave { t: 0.0, step: 1.0 / (rate * rng.range(7.0, 13.0)), height: rng.range(0.55, 1.0) };
        }
        self.height * if self.t < 0.38 { smooth(self.t / 0.38) } else { 1.0 - smooth((self.t - 0.38) / 0.62) }
    }
}

/// A raindrop or a bubble: a decaying sine with a short attack; its pitch may rise.
struct Ping {
    phase: f32,
    step: f32,
    rise: f32,
    level: f32,
    decay: f32,
    attack: f32,
    attack_step: f32,
    pan: f32,
}

/// Endless stereo samples of one sound. Nothing is stored and replayed, so there is no loop.
pub struct Generator {
    sound: Sound,
    rate: f32,
    rng: Rng,
    /// Keeps the density per Hz of the white noise the same at any sample rate.
    density: f32,
    pink: [Pink; 2],
    /// Three filters per channel, with a meaning of their own in each sound.
    filters: [[OnePole; 3]; 2],
    drift: Drift,
    waves: [Wave; 2],
    pings: Vec<Ping>,
}

impl Generator {
    pub fn new(sound: Sound, rate: u32, seed: u64) -> Generator {
        let rate = rate as f32;
        let hz = match sound {
            Sound::Rain => [350.0, 9000.0, 120.0],
            Sound::Ocean => [450.0, 700.0, 5000.0],
            Sound::Stream => [300.0, 3500.0, 150.0],
            Sound::BalancedNoise => [20.0, 16000.0, 20.0],
            Sound::BrightNoise => [2500.0, 12000.0, 20.0],
            Sound::DarkNoise => [90.0, 25.0, 20.0],
        };
        let wave = |t, seconds: f32| Wave { t, step: 1.0 / (rate * seconds), height: 0.9 };
        Generator {
            sound,
            rate,
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            density: (rate / 48000.0).sqrt(),
            pink: [Pink::new(rate), Pink::new(rate)],
            filters: [hz.map(|hz| OnePole::new(hz, rate)); 2],
            drift: Drift { from: 0.5, to: 0.5, t: 0.0, step: 1.0 / rate },
            waves: [wave(0.1, 9.0), wave(0.65, 11.0)],
            pings: Vec::with_capacity(64),
        }
    }

    pub fn next(&mut self) -> [f32; 2] {
        let white = [self.rng.range(-1.0, 1.0) * self.density, self.rng.range(-1.0, 1.0) * self.density];
        let pink = |pink: &mut [Pink; 2]| [pink[0].next(white[0]), pink[1].next(white[1])];
        let filters = &mut self.filters;
        match self.sound {
            Sound::Rain => {
                let gust = 0.8 + 0.4 * self.drift.next(&mut self.rng, self.rate);
                let noise = pink(&mut self.pink);
                // many tiny drops, and now and then a fat one
                if self.chance(140.0) {
                    let (hz, ms) = (self.rng.range(2000.0, 6500.0), self.rng.range(1.0, 4.0));
                    self.ping(hz, ms, 0.0, 0.16);
                }
                if self.chance(9.0) {
                    let (hz, ms) = (self.rng.range(600.0, 1800.0), self.rng.range(4.0, 12.0));
                    self.ping(hz, ms, 4.0, 0.2);
                }
                let drops = self.pings();
                [0, 1].map(|c| {
                    let [body, top, rumble] = &mut self.filters[c];
                    let hiss = top.low(body.high(noise[c]) + 0.05 * white[c]);
                    (gust * (hiss + 0.5 * rumble.low(noise[c])) + drops[c]) * RAIN
                })
            }
            Sound::Ocean => {
                let [a, b] = &mut self.waves;
                let (a, b) = (a.next(&mut self.rng, self.rate), b.next(&mut self.rng, self.rate));
                let noise = pink(&mut self.pink);
                // one wave comes from each side; the foam (treble) grows faster than the level
                let wave = [a + 0.5 * b, b + 0.5 * a];
                [0, 1].map(|c| {
                    let [deep, foam, top] = &mut filters[c];
                    let crest = top.low(foam.high(noise[c])) * (0.04 + wave[c] * wave[c]);
                    (deep.low(noise[c]) * (0.25 + wave[c]) + crest) * OCEAN
                })
            }
            Sound::Stream => {
                let flow = self.drift.next(&mut self.rng, self.rate);
                let noise = pink(&mut self.pink);
                if self.chance(90.0 + 110.0 * flow) {
                    // physics of a bubble: the smaller, the higher and the shorter
                    let hz = 350.0 * 10f32.powf(self.rng.unit());
                    let damping = 0.043 * hz + 0.0014 * hz.powf(1.5);
                    let rise = self.rng.unit().powi(2) * damping * 0.3;
                    self.ping(hz, 1000.0 / damping, rise, 0.25 * (350.0 / hz).sqrt());
                }
                let bubbles = self.pings();
                [0, 1].map(|c| {
                    let [body, top, rumble] = &mut self.filters[c];
                    let water = top.low(body.high(noise[c])) + 0.6 * rumble.low(noise[c]);
                    (water * (0.5 + 0.3 * flow) + bubbles[c]) * STREAM
                })
            }
            Sound::BalancedNoise => {
                let noise = pink(&mut self.pink);
                [0, 1].map(|c| {
                    let [bottom, top, _] = &mut filters[c];
                    top.low(bottom.high(noise[c])) * BALANCED
                })
            }
            Sound::BrightNoise => [0, 1].map(|c| {
                let [treble, top, _] = &mut filters[c];
                top.low(0.15 * white[c] + treble.high(white[c])) * BRIGHT
            }),
            Sound::DarkNoise => [0, 1].map(|c| {
                let [brown, bottom, _] = &mut filters[c];
                bottom.high(brown.low(white[c])) * DARK
            }),
        }
    }

    /// True `per_second` times a second on average, at random moments.
    fn chance(&mut self, per_second: f32) -> bool {
        self.rng.unit() < per_second / self.rate
    }

    /// `rise`: pitch growth per second, as a factor.
    fn ping(&mut self, hz: f32, decay_ms: f32, rise: f32, level: f32) {
        if self.pings.len() == self.pings.capacity() {
            return;
        }
        let strength = self.rng.unit().powi(3);
        self.pings.push(Ping {
            phase: 0.0,
            step: TAU * hz / self.rate,
            rise: 1.0 + rise / self.rate,
            level: level * (0.08 + 0.92 * strength),
            decay: (-1000.0 / (decay_ms * self.rate)).exp(),
            attack: 0.0,
            attack_step: 1000.0 / self.rate,
            pan: self.rng.range(0.1, 0.9),
        });
    }

    fn pings(&mut self) -> [f32; 2] {
        let mut out = [0.0; 2];
        self.pings.retain_mut(|p| {
            let x = p.phase.sin() * p.level * smooth(p.attack);
            out[0] += x * (1.0 - p.pan).sqrt();
            out[1] += x * p.pan.sqrt();
            p.phase = (p.phase + p.step) % TAU;
            p.step *= p.rise;
            p.attack = (p.attack + p.attack_step).min(1.0);
            p.level *= p.decay;
            p.level > 1e-5
        });
        out
    }
}

// Final gains that even out the loudness, measured by examples/background.rs.
const RAIN: f32 = 0.88;
const OCEAN: f32 = 2.4;
const STREAM: f32 = 1.4;
const BALANCED: f32 = 1.2;
const BRIGHT: f32 = 0.093;
const DARK: f32 = 1.75;

// ------------------------------------------------------------------- mixing

struct Layer {
    sound: Sound,
    generator: Generator,
    fade: f32,
    up: bool,
}

/// Turns the settings into samples; every change is a fade. Silent = no layers.
pub struct Mixer {
    rate: u32,
    seed: u64,
    /// The current sound and the ones still fading out.
    layers: Vec<Layer>,
    volume: f32,
    target: f32,
    volume_step: f32,
}

/// Volume 0 counts as off, so it releases the audio device too.
fn audible(b: Background) -> bool {
    b.on && b.volume > 0
}

impl Mixer {
    pub fn new(rate: u32, seed: u64) -> Mixer {
        Mixer { rate, seed, layers: Vec::new(), volume: 0.0, target: 0.0, volume_step: 0.0 }
    }

    pub fn set(&mut self, b: Background) {
        let on = audible(b);
        for layer in &mut self.layers {
            layer.up = on && layer.sound == b.sound;
        }
        if !on {
            return;
        }
        // squared: close to how loudness is perceived
        self.target = (b.volume.min(100) as f32 / 100.0).powi(2);
        if self.layers.is_empty() {
            self.volume = self.target;
        }
        self.volume_step = (self.target - self.volume).abs() / (FADE * self.rate as f32);
        if !self.layers.iter().any(|l| l.up) {
            self.seed = self.seed.wrapping_add(1);
            let generator = Generator::new(b.sound, self.rate, self.seed);
            self.layers.push(Layer { sound: b.sound, generator, fade: 0.0, up: true });
        }
    }

    pub fn silent(&self) -> bool {
        self.layers.is_empty()
    }

    pub fn next(&mut self) -> [f32; 2] {
        let step = 1.0 / (FADE * self.rate as f32);
        self.volume += (self.target - self.volume).clamp(-self.volume_step, self.volume_step);
        let mut out = [0.0; 2];
        self.layers.retain_mut(|layer| {
            layer.fade = (layer.fade + if layer.up { step } else { -step }).clamp(0.0, 1.0);
            // equal power, so a switch between sounds does not dip
            let gain = self.volume * (layer.fade * FRAC_PI_2).sin();
            let x = layer.generator.next();
            out[0] += x[0] * gain;
            out[1] += x[1] * gain;
            layer.up || layer.fade > 0.0
        });
        out.map(|x| x.clamp(-1.0, 1.0))
    }

    /// Fills an interleaved buffer: front left and right, the other channels silent.
    pub fn fill(&mut self, out: &mut [f32], channels: usize) {
        for frame in out.chunks_exact_mut(channels) {
            let [left, right] = self.next();
            frame.fill(0.0);
            if channels == 1 {
                frame[0] = (left + right) * 0.5;
            } else {
                frame[0] = left;
                frame[1] = right;
            }
        }
    }
}

// ----------------------------------------------------------------- playback

/// How many times a stream was about to be opened, so a test can prove that "off" opens none.
pub static OPENED: AtomicUsize = AtomicUsize::new(0);

/// Handle of the playback thread. Off = the thread sleeps and no audio stream exists.
pub struct Player {
    sender: Option<Sender<Background>>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    pub fn start() -> Player {
        let (sender, receiver) = channel();
        let inbox = Inbox { receiver, want: Background::default(), closed: false };
        Player { sender: Some(sender), thread: Some(std::thread::spawn(move || run(inbox))) }
    }

    pub fn set(&self, b: Background) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(b);
        }
    }
}

impl Drop for Player {
    /// Waits for the final fade (about half a second) when something is playing.
    fn drop(&mut self) {
        self.sender = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Inbox {
    receiver: Receiver<Background>,
    want: Background,
    /// The `Player` was dropped.
    closed: bool,
}

impl Inbox {
    fn take(&mut self, received: Option<Background>) {
        match received {
            Some(b) => self.want = b,
            None => {
                self.closed = true;
                self.want.on = false;
            }
        }
    }

    /// Takes everything that is waiting; true if there was something.
    fn poll(&mut self) -> bool {
        let mut changed = false;
        while !self.closed {
            match self.receiver.try_recv() {
                Ok(b) => self.take(Some(b)),
                Err(TryRecvError::Disconnected) => self.take(None),
                Err(TryRecvError::Empty) => break,
            }
            changed = true;
        }
        changed
    }
}

fn run(mut inbox: Inbox) {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        while !inbox.closed {
            if !audible(inbox.want) {
                let received = inbox.receiver.recv().ok();
                inbox.take(received);
            } else if play(&mut inbox).is_err() {
                // no device, or it went away (AirPods do it often): try again shortly
                match inbox.receiver.recv_timeout(Duration::from_secs(1)) {
                    Ok(b) => inbox.take(Some(b)),
                    Err(RecvTimeoutError::Disconnected) => inbox.take(None),
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
        }
        if com {
            CoUninitialize();
        }
    }
}

struct Stream {
    client: IAudioClient,
    render: IAudioRenderClient,
    frames: u32,
    channels: usize,
    rate: u32,
    /// Signaled when the device wants more. Last field: it must outlive the client.
    ready: Owned<HANDLE>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

unsafe fn device_id(device: &IMMDevice) -> Result<Vec<u16>> {
    unsafe {
        let id = device.GetId()?;
        let copy = id.as_wide().to_vec();
        CoTaskMemFree(Some(id.0 as _));
        Ok(copy)
    }
}

unsafe fn open(device: &IMMDevice) -> Result<Stream> {
    /// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
    const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    OPENED.fetch_add(1, Ordering::Relaxed);
    unsafe {
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let WAVEFORMATEX { wFormatTag, nChannels, nSamplesPerSec, wBitsPerSample, .. } = format.read_unaligned();
        let float = match wFormatTag {
            3 => true,
            // WAVE_FORMAT_EXTENSIBLE
            0xFFFE => (&raw const (*format.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat).read_unaligned() == FLOAT,
            _ => false,
        };
        // the shared engine always mixes in float32; anything else is refused, never misread
        let initialized = if float && wBitsPerSample == 32 && nChannels > 0 {
            // 100 ms of buffer: rides out a busy CPU, and changes are still quick
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 1_000_000, 0, format, None)
        } else {
            Err(AUDCLNT_E_UNSUPPORTED_FORMAT.into())
        };
        CoTaskMemFree(Some(format as _));
        initialized?;
        let ready = Owned::new(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(*ready)?;
        Ok(Stream {
            render: client.GetService()?,
            frames: client.GetBufferSize()?,
            channels: nChannels as usize,
            rate: nSamplesPerSec,
            client,
            ready,
        })
    }
}

/// Plays until it is turned off (and faded out) or the default device changes; errors when the
/// device fails. Either way the stream is closed on return.
unsafe fn play(inbox: &mut Inbox) -> Result<()> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let id = device_id(&device)?;
        let stream = open(&device)?;
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |t| t.as_nanos() as u64);
        let mut mixer = Mixer::new(stream.rate, seed);
        mixer.set(inbox.want);

        let mut started = false;
        // the default device is another one now: fade out here, then reopen there
        let mut moving = false;
        let mut checked = Instant::now();
        loop {
            if inbox.poll() && !moving {
                mixer.set(inbox.want);
            }
            // polling is enough: the loop is awake anyway while it plays
            if !moving && checked.elapsed() >= Duration::from_secs(1) {
                checked = Instant::now();
                moving = device_id(&devices.GetDefaultAudioEndpoint(eRender, eConsole)?)? != id;
                if moving {
                    mixer.set(Background { on: false, ..inbox.want });
                }
            }

            let queued = stream.client.GetCurrentPadding()?;
            if mixer.silent() {
                // let the end of the fade play out
                if queued == 0 {
                    return Ok(());
                }
            } else if queued < stream.frames {
                let free = stream.frames - queued;
                let data = stream.render.GetBuffer(free)?;
                let samples = std::slice::from_raw_parts_mut(data.cast::<f32>(), free as usize * stream.channels);
                mixer.fill(samples, stream.channels);
                stream.render.ReleaseBuffer(free, 0)?;
            }
            if !started {
                stream.client.Start()?;
                started = true;
            }
            if WaitForSingleObject(*stream.ready, 2000) != WAIT_OBJECT_0 {
                return Err(AUDCLNT_E_DEVICE_INVALIDATED.into());
            }
        }
    }
}
