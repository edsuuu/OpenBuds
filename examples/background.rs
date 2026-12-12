//! Writes 20 s of each background sound as WAV and prints the levels and the CPU time (use --release). Never plays anything.
#![allow(dead_code)]
#[path = "../src/background.rs"]
mod background;
#[path = "../src/device.rs"]
mod device;

use background::Mixer;
use device::{Background, Sound};

const RATE: u32 = 48000;

/// One sound at full volume, after the fade in.
fn render(sound: Sound, rate: u32, seconds: u32) -> Vec<[f32; 2]> {
    let mut mixer = Mixer::new(rate, 7);
    mixer.set(Background { on: true, sound, volume: 100 });
    for _ in 0..rate {
        mixer.next();
    }
    (0..rate * seconds).map(|_| mixer.next()).collect()
}

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-20).log10()
}

fn rms(x: &[[f32; 2]]) -> f64 {
    db(x.iter().flatten().map(|v| (*v as f64).powi(2)).sum::<f64>() / (2 * x.len()) as f64)
}

fn peak(x: &[[f32; 2]]) -> f32 {
    x.iter().flatten().fold(0.0, |m, v| m.max(v.abs()))
}

/// Loudness as in ITU-R BS.1770 (K weighting, ungated); the filters are the 48 kHz ones.
fn lufs(x: &[[f32; 2]]) -> f64 {
    const STAGES: [[f64; 5]; 2] = [
        [1.53512485958697, -2.69169618940638, 1.19839281085285, -1.69065929318241, 0.73248077421585],
        [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621],
    ];
    let power = |c: usize| {
        let mut state = [[0.0f64; 2]; 2];
        let mut sum = 0.0;
        for frame in x {
            let y = STAGES.iter().zip(&mut state).fold(frame[c] as f64, |x, ([b0, b1, b2, a1, a2], z)| {
                let y = b0 * x + z[0];
                *z = [b1 * x - a1 * y + z[1], b2 * x - a2 * y];
                y
            });
            sum += y * y;
        }
        sum / x.len() as f64
    };
    db(power(0) + power(1)) - 0.691
}

fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    if n == 1 {
        return;
    }
    let split = |v: &[f64]| -> [Vec<f64>; 2] { [0, 1].map(|o| v.iter().skip(o).step_by(2).copied().collect()) };
    let ([mut er, mut or], [mut ei, mut oi]) = (split(re), split(im));
    fft(&mut er, &mut ei);
    fft(&mut or, &mut oi);
    for k in 0..n / 2 {
        let (s, c) = (-std::f64::consts::TAU * k as f64 / n as f64).sin_cos();
        let (tr, ti) = (c * or[k] - s * oi[k], c * oi[k] + s * or[k]);
        (re[k], im[k], re[k + n / 2], im[k + n / 2]) = (er[k] + tr, ei[k] + ti, er[k] - tr, ei[k] - ti);
    }
}

/// Share of each octave band in dB, split at 125, 250 ... 8000 Hz.
fn bands(x: &[[f32; 2]]) -> [f64; 8] {
    const N: usize = 4096;
    let mut power = [0.0; 8];
    for chunk in x.chunks_exact(N) {
        let hann = |i: usize| (std::f64::consts::PI * i as f64 / N as f64).sin().powi(2);
        let mut re: Vec<f64> = chunk.iter().enumerate().map(|(i, v)| v[0] as f64 * hann(i)).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im);
        for k in 1..N / 2 {
            let hz = k as f64 * RATE as f64 / N as f64;
            power[((hz / 62.5).log2().floor().max(0.0) as usize).min(7)] += re[k].powi(2) + im[k].powi(2);
        }
    }
    let total: f64 = power.iter().sum();
    power.map(|p| db(p / total))
}

fn wav(x: &[[f32; 2]]) -> Vec<u8> {
    let size = x.len() as u32 * 4;
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(2u16.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 4).to_le_bytes());
    out.extend(4u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    x.iter().flatten().for_each(|v| out.extend(((v * 32767.0) as i16).to_le_bytes()));
    out
}

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target-d").join("sounds");
    std::fs::create_dir_all(&dir).unwrap();
    let head = ["RMS", "peak", "LUFS", "CPU %"].map(|h| format!("{h:>7}")).join("");
    println!("60 s, vol. 100 {head}   octave bands from <125 Hz to >8 kHz, dB");
    for sound in Sound::ALL {
        let begin = std::time::Instant::now();
        let x = render(sound, RATE, 60);
        // of one core; render() also makes one second that it throws away
        let cpu = begin.elapsed().as_secs_f64() / 61.0 * 100.0;
        let shape = bands(&x).map(|b| format!("{b:6.1}")).join("");
        println!("{:15} {:6.1} {:6.1} {:6.1} {cpu:6.2}  {shape}", sound.key(), rms(&x), 2.0 * db(peak(&x) as f64), lufs(&x));
        std::fs::write(dir.join(format!("{}.wav", sound.key())), wav(&x[..20 * RATE as usize])).unwrap();
    }
    println!("{}", dir.display());
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::background::{FADE, OPENED, Player};

    fn on(sound: Sound, volume: u8) -> Background {
        Background { on: true, sound, volume }
    }

    fn spread(values: &[f64]) -> f64 {
        values.iter().copied().fold(f64::MIN, f64::max) - values.iter().copied().fold(f64::MAX, f64::min)
    }

    /// Biggest jump between neighboring samples.
    fn jump(x: &[[f32; 2]]) -> f32 {
        x.windows(2).flat_map(|w| [(w[1][0] - w[0][0]).abs(), (w[1][1] - w[0][1]).abs()]).fold(0.0, f32::max)
    }

    #[test]
    fn levels_match_without_clipping() {
        for rate in [44100, 48000, 96000] {
            let sounds = Sound::ALL.map(|s| render(s, rate, 60));
            for (x, sound) in sounds.iter().zip(Sound::ALL) {
                assert!(x.iter().flatten().all(|v| v.is_finite()), "{sound:?}");
                assert!(peak(x) < 0.9, "{sound:?} at {rate}: {}", peak(x));
                let mean = x.iter().map(|v| v[0] as f64).sum::<f64>() / x.len() as f64;
                assert!(mean.abs() < 0.002, "{sound:?} DC {mean}");
            }
            let levels = sounds.each_ref().map(|x| rms(x));
            assert!(spread(&levels) < 6.0, "{rate}: {levels:?}");
            if rate == 48000 {
                let loudness = sounds.each_ref().map(|x| lufs(x));
                assert!(spread(&loudness) < 1.5, "{loudness:?}");
            }
        }
    }

    #[test]
    fn spectra_differ() {
        let shapes = Sound::ALL.map(|s| bands(&render(s, RATE, 30)));
        for i in 0..6 {
            for j in 0..i {
                let distance = (0..8).map(|b| (shapes[i][b] - shapes[j][b]).powi(2)).sum::<f64>() / 8.0;
                assert!(distance.sqrt() > 2.0, "{:?} and {:?}: {distance}", Sound::ALL[i], Sound::ALL[j]);
            }
        }
        // dB per octave from 125 Hz to 8 kHz, without the +3 that each wider band gets
        let slope = |s: usize| (shapes[s][6] - shapes[s][1]) / 5.0 - 3.0;
        assert!((slope(3) + 3.0).abs() < 0.7, "balanced is pink: {}", slope(3));
        assert!(slope(4) > 1.0, "bright: {}", slope(4));
        assert!((slope(5) + 6.0).abs() < 1.0, "dark is brown: {}", slope(5));
    }

    /// Power spectra of the left channel, `n` samples at a time, and their mean.
    fn spectra(x: &[[f32; 2]], n: usize) -> (Vec<Vec<f64>>, Vec<f64>) {
        let hann = |i: usize| (std::f64::consts::PI * i as f64 / n as f64).sin().powi(2);
        let spectrum = |chunk: &[[f32; 2]]| {
            let mut re: Vec<f64> = chunk.iter().enumerate().map(|(i, v)| v[0] as f64 * hann(i)).collect();
            let mut im = vec![0.0; n];
            fft(&mut re, &mut im);
            (0..n / 2).map(|k| re[k].powi(2) + im[k].powi(2)).collect()
        };
        let frames: Vec<Vec<f64>> = x.chunks_exact(n).map(spectrum).collect();
        let mean = (0..n / 2).map(|k| frames.iter().map(|f| f[k]).sum::<f64>() / frames.len() as f64).collect();
        (frames, mean)
    }

    /// The percentage of 11 ms frames where a frequency from 375 Hz to 9 kHz stands 14 dB over
    /// those around it. Plain noise has a few by chance.
    fn chirps(x: &[[f32; 2]]) -> f64 {
        let (frames, mean) = spectra(x, 512);
        let chirp = |frame: &&Vec<f64>| {
            let power: Vec<f64> = frame.iter().zip(&mean).map(|(p, m)| p / m).collect();
            (4..96usize).any(|k| {
                let mut near = power[k.saturating_sub(8).max(1)..=k + 8].to_vec();
                near.sort_by(f64::total_cmp);
                db(power[k] / near[near.len() / 2]) > 14.0
            })
        };
        100.0 * frames.iter().filter(chirp).count() as f64 / frames.len() as f64
    }

    /// The highest peak of the long-term spectrum from 250 Hz to 9 kHz, in dB over what is 70 Hz
    /// away on both sides. Lower down, the low cut of the recorded rain would look like a tone.
    fn steady_tone(x: &[[f32; 2]]) -> f64 {
        let (_, mean) = spectra(x, 4096);
        (22..768).map(|k| db(mean[k] / (mean[k - 6] * mean[k + 6]).sqrt())).fold(f64::MIN, f64::max)
    }

    /// Drops made of decaying sines sound like chirps: they scored 3 % in the rain and 17 % in
    /// the stream, where noise scores 0.3 %.
    #[test]
    fn water_has_no_tonal_peaks() {
        for sound in [Sound::Rain, Sound::Stream, Sound::Ocean] {
            let x = render(sound, RATE, 60);
            let (chirps, tone) = (chirps(&x), steady_tone(&x));
            println!("{sound:?}: {chirps:.2} %, {tone:.2} dB");
            assert!(chirps < 1.0, "{sound:?}: {chirps} % of the frames have a tonal peak");
            assert!(tone < 2.0, "{sound:?}: a steady tone, {tone} dB over its neighbors");
        }
    }

    #[test]
    fn rain_is_soft_and_loops_without_a_seam() {
        // more than two rounds of the recording, so the seam is in there wherever it starts
        let rain = render(Sound::Rain, RATE, 110);
        let shape = bands(&rain);
        assert!(shape[7] < -14.0, "no hiss: {shape:?}");
        let seconds: Vec<f64> = rain.chunks(RATE as usize / 2).map(rms).collect();
        assert!(spread(&seconds) < 4.0, "steady, no thunder and no gap: {}", spread(&seconds));
        let round = 51 * RATE as usize;
        let off = rain[..RATE as usize].iter().zip(&rain[round..]).map(|(a, b)| (a[0] - b[0]).abs()).fold(0.0, f32::max);
        assert!(off < 0.02, "the same again after one round: {off}");
    }

    #[test]
    fn ocean_swells_and_the_noises_stay_level() {
        let swing = |s| {
            let seconds: Vec<f64> = render(s, RATE, 60).chunks(RATE as usize).map(rms).collect();
            spread(&seconds)
        };
        assert!(swing(Sound::Ocean) > 6.0);
        assert!(swing(Sound::BalancedNoise) < 2.0);
    }

    #[test]
    fn fades_have_no_steps() {
        let fade = (FADE * RATE as f32) as usize + 2;
        // dark noise moves slowest, so a click would stand out the most
        let steady = jump(&render(Sound::DarkNoise, RATE, 20)) * 1.1;
        let mut mixer = Mixer::new(RATE, 3);
        let mut last = [0.0; 2];
        let mut run = |mixer: &mut Mixer, b, limit: f32| {
            mixer.set(b);
            let mut x = vec![last];
            x.extend((0..fade).map(|_| mixer.next()));
            last = x[fade];
            assert!(jump(&x) <= limit, "{b:?}: {} > {limit}", jump(&x));
            x
        };
        assert!(mixer.silent());
        let start = run(&mut mixer, on(Sound::DarkNoise, 100), steady);
        assert!(rms(&start[..480]) < rms(&start[fade - 4800..]) - 15.0, "starts quiet");
        run(&mut mixer, on(Sound::DarkNoise, 20), steady);
        run(&mut mixer, on(Sound::DarkNoise, 100), steady);
        let switch = steady + jump(&render(Sound::Ocean, RATE, 20));
        run(&mut mixer, on(Sound::Ocean, 100), switch);
        run(&mut mixer, on(Sound::DarkNoise, 100), switch);
        // volume 0 is off; on again; off for good
        run(&mut mixer, on(Sound::DarkNoise, 0), steady);
        assert!(mixer.silent() && mixer.next() == [0.0; 2]);
        run(&mut mixer, on(Sound::DarkNoise, 100), steady);
        run(&mut mixer, Background { on: false, ..on(Sound::DarkNoise, 100) }, steady);
        assert!(mixer.silent() && mixer.next() == [0.0; 2]);
    }

    #[test]
    fn interrupted_fades_have_no_steps() {
        let limit = jump(&render(Sound::DarkNoise, RATE, 20)) * 1.1;
        let mut mixer = Mixer::new(RATE, 5);
        let mut x = vec![[0.0; 2]];
        for i in 0..60 {
            // toggles and drags the volume faster than a fade lasts
            mixer.set(Background { on: i % 3 != 2, ..on(Sound::DarkNoise, 40 + i) });
            x.extend((0..2400).map(|_| mixer.next()));
        }
        assert!(jump(&x) <= limit, "{} > {limit}", jump(&x));
    }

    #[test]
    fn any_channel_count() {
        let new = || {
            let mut m = Mixer::new(RATE, 1);
            m.set(on(Sound::Rain, 100));
            m
        };
        let mut stereo = [0.0; 200];
        new().fill(&mut stereo, 2);
        for channels in [1, 2, 6, 8] {
            let mut out = vec![9.0; 100 * channels];
            new().fill(&mut out, channels);
            for (frame, lr) in out.chunks(channels).zip(stereo.chunks(2)) {
                match channels {
                    1 => assert_eq!(frame[0], (lr[0] + lr[1]) * 0.5),
                    _ => assert!(frame[..2] == *lr && frame[2..].iter().all(|v| *v == 0.0)),
                }
            }
        }
    }

    /// Only with `on: false`: tests must never make a sound.
    #[test]
    fn player_off_opens_nothing_and_ends() {
        let player = Player::start();
        player.set(Background { on: false, sound: Sound::Ocean, volume: 80 });
        std::thread::sleep(Duration::from_millis(300));
        let begin = Instant::now();
        drop(player);
        assert!(begin.elapsed() < Duration::from_millis(500));
        assert_eq!(OPENED.load(Ordering::Relaxed), 0);
    }
}
