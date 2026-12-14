//! System audio spectrum: WASAPI loopback capture of the default output device on a
//! background thread, FFT, 64 log-spaced bands. The thread runs only while at least one
//! wallpaper holds the analyzer, and follows default-device changes.
//!
//! `WPME_AUDIO_TEST=1` feeds a synthetic signal (kick, chord, hi-hat) instead of capture.

use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use windows::core::Result;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};

pub const BANDS: usize = 64;
const FFT_SIZE: usize = 2048;
const MIN_HZ: f32 = 30.0;
const MAX_HZ: f32 = 16000.0;

pub struct Analyzer {
    bands: Mutex<[f32; BANDS]>,
}

impl Analyzer {
    /// Current band levels, 0..1, low to high frequency.
    pub fn bands(&self) -> [f32; BANDS] {
        *self.bands.lock().unwrap()
    }
}

static SHARED: Mutex<Weak<Analyzer>> = Mutex::new(Weak::new());

/// Shared analyzer; starts the capture thread on first use.
pub fn get() -> Arc<Analyzer> {
    let mut g = SHARED.lock().unwrap();
    if let Some(a) = g.upgrade() {
        return a;
    }
    let a = Arc::new(Analyzer { bands: Mutex::new([0.0; BANDS]) });
    *g = Arc::downgrade(&a);
    let weak = Arc::downgrade(&a);
    let _ = std::thread::Builder::new().name("wpme-audio".into()).spawn(move || run(weak));
    a
}

fn run(weak: Weak<Analyzer>) {
    let test = std::env::var_os("WPME_AUDIO_TEST").is_some();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut proc = Processor::new(48000);
    if test {
        println!("audio: synthetic test signal");
        let start = Instant::now();
        let mut t_samples = 0u64;
        while let Some(a) = weak.upgrade() {
            let target = (start.elapsed().as_secs_f64() * 48000.0) as u64;
            while t_samples < target {
                proc.push(synth(t_samples as f32 / 48000.0));
                t_samples += 1;
            }
            proc.analyze(&a);
            drop(a);
            std::thread::sleep(Duration::from_millis(15));
        }
        return;
    }
    while weak.strong_count() > 0 {
        match capture(&weak, &mut proc) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("audio: {e}; retrying");
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

/// Synthetic test music: 120 bpm kick, A-minor chord, off-beat hi-hat.
fn synth(t: f32) -> f32 {
    use std::f32::consts::TAU;
    let beat = t % 0.5;
    let kick = (TAU * (50.0 + 60.0 * (-beat * 30.0).exp()) * beat).sin() * (-beat * 9.0).exp();
    let chord = [220.0, 261.6, 329.6].iter().map(|f| (TAU * f * t).sin()).sum::<f32>() * 0.08 * (0.6 + 0.4 * (t * 0.5).sin());
    let hb = (t + 0.25) % 0.5;
    let noise = ((t * 48000.0) as u32).wrapping_mul(2654435761) as f32 / u32::MAX as f32 * 2.0 - 1.0;
    let hat = noise * (-hb * 40.0).exp() * 0.25;
    kick * 0.7 + chord + hat
}

/// One capture session. Returns Ok when the analyzer is dropped, Err to restart
/// (device error or default device changed).
fn capture(weak: &Weak<Analyzer>, proc: &mut Processor) -> Result<()> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let device_id = device.GetId()?.to_string().unwrap_or_default();
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let fmt = client.GetMixFormat()?;
        let (rate, channels, bits) = ((*fmt).nSamplesPerSec, (*fmt).nChannels as usize, (*fmt).wBitsPerSample);
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, fmt, None);
        CoTaskMemFree(Some(fmt as *const _));
        init?;
        let cap: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        println!("audio: loopback {rate} Hz, {channels} ch, {bits}-bit");
        proc.set_rate(rate);

        let mut last_check = Instant::now();
        loop {
            let Some(a) = weak.upgrade() else {
                let _ = client.Stop();
                return Ok(());
            };
            let mut got = 0usize;
            loop {
                let n = cap.GetNextPacketSize()?;
                if n == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let frames_n = frames as usize;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    for _ in 0..frames_n {
                        proc.push(0.0);
                    }
                } else if bits == 32 {
                    let s = std::slice::from_raw_parts(data as *const f32, frames_n * channels);
                    for f in s.chunks_exact(channels) {
                        proc.push(f.iter().sum::<f32>() / channels as f32);
                    }
                } else if bits == 16 {
                    let s = std::slice::from_raw_parts(data as *const i16, frames_n * channels);
                    for f in s.chunks_exact(channels) {
                        proc.push(f.iter().map(|&v| v as f32 / 32768.0).sum::<f32>() / channels as f32);
                    }
                }
                cap.ReleaseBuffer(frames)?;
                got += frames_n;
            }
            // Loopback delivers no packets while nothing plays: feed silence so bands fall.
            if got == 0 {
                for _ in 0..(rate as usize * 15 / 1000) {
                    proc.push(0.0);
                }
            }
            proc.analyze(&a);
            drop(a);

            if last_check.elapsed() > Duration::from_secs(3) {
                last_check = Instant::now();
                let now = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
                if now.GetId()?.to_string().unwrap_or_default() != device_id {
                    let _ = client.Stop();
                    println!("audio: default output changed");
                    return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0)));
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

struct Processor {
    ring: Vec<f32>,
    pos: usize,
    window: Vec<f32>,
    /// Inclusive FFT bin range per band.
    ranges: Vec<(usize, usize)>,
    /// Per-band gain (tilt) in dB.
    tilt: Vec<f32>,
    smooth: [f32; BANDS],
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Processor {
    fn new(rate: u32) -> Self {
        let window = (0..FFT_SIZE)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (FFT_SIZE - 1) as f32).cos())
            .collect();
        let mut p = Processor {
            ring: vec![0.0; FFT_SIZE],
            pos: 0,
            window,
            ranges: Vec::new(),
            tilt: Vec::new(),
            smooth: [0.0; BANDS],
            re: vec![0.0; FFT_SIZE],
            im: vec![0.0; FFT_SIZE],
        };
        p.set_rate(rate);
        p
    }

    fn set_rate(&mut self, rate: u32) {
        let bin_hz = rate as f32 / FFT_SIZE as f32;
        let max_bin = FFT_SIZE / 2 - 1;
        self.ranges.clear();
        self.tilt.clear();
        for b in 0..BANDS {
            let f0 = MIN_HZ * (MAX_HZ / MIN_HZ).powf(b as f32 / BANDS as f32);
            let f1 = MIN_HZ * (MAX_HZ / MIN_HZ).powf((b + 1) as f32 / BANDS as f32);
            let lo = ((f0 / bin_hz) as usize).clamp(1, max_bin);
            let hi = ((f1 / bin_hz) as usize).clamp(lo, max_bin);
            self.ranges.push((lo, hi));
            // +3 dB per octave above 1 kHz to offset music's falling spectrum.
            self.tilt.push(3.0 * ((f0 * f1).sqrt() / 1000.0).log2());
        }
    }

    fn push(&mut self, s: f32) {
        self.ring[self.pos] = s;
        self.pos = (self.pos + 1) % FFT_SIZE;
    }

    fn analyze(&mut self, out: &Analyzer) {
        for i in 0..FFT_SIZE {
            self.re[i] = self.ring[(self.pos + i) % FFT_SIZE] * self.window[i];
            self.im[i] = 0.0;
        }
        fft(&mut self.re, &mut self.im);
        let norm = 4.0 / FFT_SIZE as f32;
        for b in 0..BANDS {
            let (lo, hi) = self.ranges[b];
            let mut power = 0.0;
            for k in lo..=hi {
                power += self.re[k] * self.re[k] + self.im[k] * self.im[k];
            }
            let mag = (power / (hi - lo + 1) as f32).sqrt() * norm;
            let db = 20.0 * (mag + 1e-9).log10() + self.tilt[b];
            let v = ((db + 62.0) / 52.0).clamp(0.0, 1.0);
            let s = &mut self.smooth[b];
            *s += (v - *s) * if v > *s { 0.6 } else { 0.12 };
        }
        *out.bands.lock().unwrap() = self.smooth;
    }
}

/// In-place iterative radix-2 FFT.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}
