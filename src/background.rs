//! Background sounds: a recorded rain and procedural stereo noise (`Generator`), fades and volume (`Mixer`), and the
//! WASAPI thread that plays them on the default output (`Player`).

use std::f32::consts::{FRAC_PI_2, PI, TAU};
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

    /// Between two frequencies, every octave as likely as the next.
    fn pitch(&mut self, low: f32, high: f32) -> f32 {
        low * (high / low).powf(self.unit())
    }

    /// Loudness of one drop out of many that fall all over the ground: it goes with 1/distance,
    /// and there is more ground far away. Mostly near 1, now and then up to `cap`.
    fn distance(&mut self, cap: f32) -> f32 {
        self.unit().max(1.0 / (cap * cap)).sqrt().recip()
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

/// Wanders smoothly between random points in 0..1, `slow` times 0.8 to 3.5 seconds apart.
struct Drift {
    slow: f32,
    from: f32,
    to: f32,
    t: f32,
    step: f32,
}

impl Drift {
    fn next(&mut self, rng: &mut Rng, rate: f32) -> f32 {
        self.t += self.step;
        if self.t >= 1.0 {
            (self.from, self.to, self.t) = (self.to, rng.unit(), 0.0);
            self.step = 1.0 / (rate * self.slow * rng.range(0.8, 3.5));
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

/// The splash of a drop or a bubble bursting: a short puff of noise through a wide band-pass
/// (state variable filter). It has a color but no pitch; a decaying sine would chirp.
struct Grain {
    /// The envelope is the slow decay minus the fast one, so it starts at zero.
    slow: f32,
    fast: f32,
    decay: [f32; 2],
    filter: [f32; 3],
    state: [f32; 2],
    /// Gain and delay in samples of each ear.
    ears: [(f32, usize); 2],
}

const RING: usize = 128;

struct Grains {
    live: Vec<Grain>,
    /// Upcoming output, long enough for the delay between the ears.
    ring: [[f32; 2]; RING],
    at: usize,
}

impl Grains {
    /// Loudness does not depend on `hz` or `q`.
    fn add(&mut self, rng: &mut Rng, rate: f32, hz: f32, q: f32, decay_ms: f32, level: f32) {
        if self.live.len() == self.live.capacity() {
            return;
        }
        let g = (PI * (hz / rate).min(0.4)).tan();
        let a = 1.0 / (1.0 + g * (g + 1.0 / q));
        let side = rng.range(-1.0, 1.0);
        // sound reaches the far ear up to 0.6 ms later
        let delay = |side: f32| ((side.max(0.0) * 0.0006 * rate) as usize).min(RING - 1);
        // evens out the power that the filter lets through; 1000 Hz with q = 1 is the reference
        let level = level * (1000.0 / (hz * q)).sqrt();
        self.live.push(Grain {
            slow: 1.0,
            fast: 1.0,
            decay: [decay_ms, decay_ms.min(2.0) * 0.25].map(|ms| (-1000.0 / (ms * rate)).exp()),
            filter: [a, g * a, g * g * a],
            state: [0.0; 2],
            ears: [(level * (0.5 - 0.35 * side).sqrt(), delay(side)), (level * (0.5 + 0.35 * side).sqrt(), delay(-side))],
        });
    }

    /// `density`: see `Generator`.
    fn next(&mut self, rng: &mut Rng, density: f32) -> [f32; 2] {
        let Grains { live, ring, at } = self;
        live.retain_mut(|grain| {
            let x = rng.range(-density, density) * (grain.slow - grain.fast);
            let ([a1, a2, a3], [s1, s2]) = (grain.filter, grain.state);
            let v = x - s2;
            let band = a1 * s1 + a2 * v;
            let low = s2 + a2 * s1 + a3 * v;
            grain.state = [2.0 * band - s1, 2.0 * low - s2];
            for (c, (gain, delay)) in grain.ears.into_iter().enumerate() {
                ring[(*at + delay) % RING][c] += band * gain;
            }
            grain.slow *= grain.decay[0];
            // down to a true zero: denormal numbers are very slow
            grain.fast = (grain.fast * grain.decay[1] - 1e-9).max(0.0);
            grain.slow > 0.003
        });
        let out = std::mem::take(&mut ring[*at]);
        *at = (*at + 1) % RING;
        out
    }
}

/// A real rain (CC0, see the README): 51 s whose end runs into its start, 32 kHz stereo IMA ADPCM.
static RECORDING: &[u8] = include_bytes!("../assets/rain.wav");
const HEADER: usize = 60;
const BLOCK: usize = 2048;
const BLOCK_FRAMES: usize = 2041;
const FRAMES: usize = 1_632_000;
const RECORDING_RATE: f32 = 32000.0;

const IMA_STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
    143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282,
    1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// Plays [`RECORDING`] in a circle at any sample rate, decoding one block at a time.
struct Recording {
    /// The next frame to decode, 0..FRAMES.
    frame: usize,
    block: Vec<[f32; 2]>,
    /// Four frames around the current position, and how far it is between the middle two.
    around: [[f32; 2]; 4],
    t: f32,
}

impl Recording {
    /// `start`: 0..1 of the way in, so that it does not always begin the same.
    fn new(start: f32) -> Recording {
        let frame = (start * (FRAMES / BLOCK_FRAMES) as f32) as usize * BLOCK_FRAMES;
        let mut r = Recording { frame, block: Vec::with_capacity(BLOCK_FRAMES), around: [[0.0; 2]; 4], t: 0.0 };
        r.around = std::array::from_fn(|_| r.frame());
        r
    }

    fn frame(&mut self) -> [f32; 2] {
        let at = self.frame % BLOCK_FRAMES;
        if at == 0 {
            self.decode(self.frame / BLOCK_FRAMES);
        }
        self.frame = (self.frame + 1) % FRAMES;
        self.block[at]
    }

    fn decode(&mut self, block: usize) {
        let data = &RECORDING[HEADER + block * BLOCK..][..BLOCK];
        self.block.clear();
        self.block.resize(BLOCK_FRAMES, [0.0; 2]);
        for c in 0..2 {
            let head = &data[c * 4..];
            let (mut x, mut index) = (i16::from_le_bytes([head[0], head[1]]) as i32, head[2] as i32);
            self.block[0][c] = x as f32 / 32768.0;
            // each channel has every other group of 4 bytes: 8 samples, the low nibble first
            let nibbles = data[8..].chunks_exact(8).flat_map(|g| &g[c * 4..c * 4 + 4]).flat_map(|b| [b & 15, b >> 4]);
            for (out, n) in self.block[1..].iter_mut().zip(nibbles) {
                let (step, n) = (IMA_STEPS[index as usize], n as i32);
                let change = (step >> 3) + (n & 1) * (step >> 2) + (n >> 1 & 1) * (step >> 1) + (n >> 2 & 1) * step;
                x = (x + if n & 8 != 0 { -change } else { change }).clamp(-32768, 32767);
                index = (index + [-1, -1, -1, -1, 2, 4, 6, 8][(n & 7) as usize]).clamp(0, 88);
                out[c] = x as f32 / 32768.0;
            }
        }
    }

    fn next(&mut self, rate: f32) -> [f32; 2] {
        self.t += RECORDING_RATE / rate;
        while self.t >= 1.0 {
            self.t -= 1.0;
            let next = self.frame();
            self.around = [self.around[1], self.around[2], self.around[3], next];
        }
        // Catmull-Rom
        let ([a, b, c, d], t) = (self.around, self.t);
        std::array::from_fn(|i| {
            let (a, b, c, d) = (a[i], b[i], c[i], d[i]);
            b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
        })
    }
}

/// Endless stereo samples of one sound: the rain is a recording, the others are made as they play.
pub struct Generator {
    sound: Sound,
    rate: f32,
    rng: Rng,
    /// Keeps the density per Hz of the white noise the same at any sample rate.
    density: f32,
    pink: [Pink; 2],
    /// Five filters per channel, with a meaning of their own in each sound.
    filters: [[OnePole; 5]; 2],
    /// One for each layer of a sound.
    drifts: [Drift; 3],
    waves: [Wave; 2],
    grains: Grains,
    recording: Option<Recording>,
}

impl Generator {
    pub fn new(sound: Sound, rate: u32, seed: u64) -> Generator {
        let rate = rate as f32;
        let hz = match sound {
            Sound::Ocean => [450.0, 600.0, 4000.0, 7000.0, 50.0],
            Sound::Stream => [300.0, 2200.0, 5000.0, 150.0, 20.0],
            Sound::Rain | Sound::BalancedNoise => [20.0, 16000.0, 20.0, 20.0, 20.0],
            Sound::BrightNoise => [2500.0, 12000.0, 20.0, 20.0, 20.0],
            Sound::DarkNoise => [90.0, 25.0, 20.0, 20.0, 20.0],
        };
        let wave = |t, seconds: f32| Wave { t, step: 1.0 / (rate * seconds), height: 0.9 };
        let drift = |slow| Drift { slow, from: 0.5, to: 0.5, t: 0.0, step: 1.0 / rate };
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        Generator {
            sound,
            rate,
            recording: (sound == Sound::Rain).then(|| Recording::new(rng.unit())),
            rng,
            density: (rate / 48000.0).sqrt(),
            pink: [Pink::new(rate), Pink::new(rate)],
            filters: [hz.map(|hz| OnePole::new(hz, rate)); 2],
            drifts: [1.0, 0.3, 0.5].map(drift),
            waves: [wave(0.1, 9.0), wave(0.65, 11.0)],
            grains: Grains { live: Vec::with_capacity(256), ring: [[0.0; 2]; RING], at: 0 },
        }
    }

    pub fn next(&mut self) -> [f32; 2] {
        let Generator { rate, density, ref mut rng, ref mut pink, ref mut filters, ref mut grains, ref mut recording, .. } = *self;
        let white = [rng.range(-1.0, 1.0) * density, rng.range(-1.0, 1.0) * density];
        let mut pink = |white: [f32; 2]| [pink[0].next(white[0]), pink[1].next(white[1])];
        // outdoors both ears hear partly the same
        let near = [white[0] + 0.3 * white[1], white[1] + 0.3 * white[0]];
        match self.sound {
            Sound::Rain => recording.as_mut().map_or([0.0; 2], |r| r.next(rate).map(|x| x * RAIN)),
            Sound::Ocean => {
                let [a, b] = self.waves.each_mut().map(|w| w.next(rng, rate));
                let noise = pink(near);
                // one wave comes from each side; the foam (treble) grows faster than the level
                let wave = [a + 0.5 * b, b + 0.5 * a];
                // the foam crackles as its bubbles burst
                if rng.unit() < 1500.0 * (a * a + b * b) / rate {
                    let (hz, q, ms) = (rng.pitch(700.0, 4000.0), rng.range(0.6, 1.2), rng.range(1.0, 5.0));
                    let level = 0.04 * rng.distance(8.0);
                    grains.add(rng, rate, hz, q, ms, level);
                }
                let fizz = grains.next(rng, density);
                [0, 1].map(|c| {
                    let [deep, foam, top, air, bottom] = &mut filters[c];
                    let crest = air.low(top.low(foam.high(noise[c]) * (0.1 + wave[c] * wave[c]) + fizz[c]));
                    (bottom.high(deep.low(noise[c])) * (0.4 + wave[c]) + crest) * OCEAN
                })
            }
            Sound::Stream => {
                let [flow, gurgle, splash] = self.drifts.each_mut().map(|d| d.next(rng, rate));
                let noise = pink(near);
                // bubbles: the smaller, the higher and the shorter
                if rng.unit() < (150.0 + 300.0 * gurgle) / rate {
                    let hz = rng.pitch(300.0, 1500.0);
                    let (q, ms) = (rng.range(1.5, 3.0), rng.range(6.0, 14.0) * (1000.0 / hz).sqrt());
                    let level = 0.1 * rng.distance(6.0);
                    grains.add(rng, rate, hz, q, ms, level);
                }
                if rng.unit() < (400.0 + 600.0 * splash) / rate {
                    let (hz, q, ms) = (rng.pitch(1000.0, 4000.0), rng.range(0.6, 1.2), rng.range(1.5, 6.0));
                    let level = 0.03 * rng.distance(8.0);
                    grains.add(rng, rate, hz, q, ms, level);
                }
                let bubbles = grains.next(rng, density);
                [0, 1].map(|c| {
                    let [body, top, air, rumble, _] = &mut filters[c];
                    let water = top.low(body.high(noise[c])) + 0.6 * rumble.low(noise[c]);
                    air.low(water * (0.5 + 0.3 * flow) + bubbles[c]) * STREAM
                })
            }
            Sound::BalancedNoise => {
                let noise = pink(white);
                [0, 1].map(|c| {
                    let [bottom, top, ..] = &mut filters[c];
                    top.low(bottom.high(noise[c])) * BALANCED
                })
            }
            Sound::BrightNoise => [0, 1].map(|c| {
                let [treble, top, ..] = &mut filters[c];
                top.low(0.15 * white[c] + treble.high(white[c])) * BRIGHT
            }),
            Sound::DarkNoise => [0, 1].map(|c| {
                let [brown, bottom, ..] = &mut filters[c];
                bottom.high(brown.low(white[c])) * DARK
            }),
        }
    }
}

// Final gains that even out the loudness, measured by examples/background.rs.
const RAIN: f32 = 0.38;
const OCEAN: f32 = 2.0;
const STREAM: f32 = 1.75;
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
