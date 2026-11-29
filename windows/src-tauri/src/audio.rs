//! Live system-audio level capture for the Glass Bar waveform.
//!
//! Captures the default render (output) device via WASAPI loopback (cpal builds
//! an input stream on an output device as a loopback stream), mixes to mono,
//! runs a 1024-point FFT and reduces it to 10 log-spaced bands — a port of the
//! macOS `FFTBandProcessor`. While active, a smoothed frame is emitted as the
//! `"audio-levels"` event (`Vec<f32>`, 10 values in 0..=1) at ~30 Hz.
//! While inactive, the device is released and the thread just sleeps.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use tauri::{AppHandle, Emitter};

pub const BAND_COUNT: usize = 10;
const FFT_SIZE: usize = 1024;
const EVENT_NAME: &str = "audio-levels";
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const STALE_AFTER: Duration = Duration::from_millis(150);
const RETRY_INTERVAL: Duration = Duration::from_secs(2);
const DEVICE_CHECK_INTERVAL: Duration = Duration::from_secs(3);

static STARTED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Paired with `ACTIVE`; the bool mirrors it so the thread can sleep on the
/// condvar instead of polling.
static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
/// The last frame emitted, for read-only consumers such as the debug server.
static LATEST: Mutex<[f32; BAND_COUNT]> = Mutex::new([0.0; BAND_COUNT]);

/// Spawn the capture thread. Call once at app setup; later calls are no-ops.
pub fn start(app: AppHandle) {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("audio-levels".into())
        .spawn(move || capture_thread(app));
    if let Err(e) = spawned {
        eprintln!("[audio] failed to spawn capture thread: {e}");
        STARTED.store(false, Ordering::SeqCst);
    }
}

/// Turn capture on or off. Callable from any thread.
/// Who wants audio levels right now: bit 0 = the glass bar, bit 1 = the
/// taskbar island. Capture runs while anyone does.
static CONSUMERS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The mini player's glass bar.
pub fn set_active(active: bool) {
    set_consumer(1, active);
}

/// The taskbar's Dynamic Island.
pub fn set_taskbar_active(active: bool) {
    set_consumer(2, active);
}

fn set_consumer(bit: u8, on: bool) {
    let mask = if on {
        CONSUMERS.fetch_or(bit, Ordering::SeqCst) | bit
    } else {
        CONSUMERS.fetch_and(!bit, Ordering::SeqCst) & !bit
    };
    apply_active(mask != 0);
}

fn apply_active(active: bool) {
    ACTIVE.store(active, Ordering::SeqCst);
    let (lock, cvar) = &WAKE;
    if let Ok(mut flag) = lock.lock() {
        *flag = active;
    }
    cvar.notify_all();
}

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

/// The most recently emitted (smoothed) band levels, 10 values in 0..=1.
pub fn latest_bands() -> Vec<f32> {
    LATEST.lock().map(|b| b.to_vec()).unwrap_or_else(|_| vec![0.0; BAND_COUNT])
}

/// Sleep up to `timeout`, returning early if the active flag changes.
fn wait_for_change(timeout: Duration, current: bool) {
    let (lock, cvar) = &WAKE;
    if let Ok(guard) = lock.lock() {
        drop(cvar.wait_timeout_while(guard, timeout, |flag| *flag == current));
    }
}

/// Block until `set_active(true)`.
fn wait_until_active() {
    let (lock, cvar) = &WAKE;
    if let Ok(guard) = lock.lock() {
        drop(cvar.wait_while(guard, |flag| !*flag));
    }
}

fn emit(app: &AppHandle, bands: &[f32; BAND_COUNT]) {
    if let Ok(mut latest) = LATEST.lock() {
        *latest = *bands;
    }
    let _ = app.emit(EVENT_NAME, bands.to_vec());
}

// ---------------------------------------------------------------------------
// Capture thread
// ---------------------------------------------------------------------------

/// What the audio callback writes and the publish loop reads.
struct Shared {
    processor: BandProcessor,
    raw: [f32; BAND_COUNT],
    last_fresh: Option<Instant>,
}

enum SessionEnd {
    /// `set_active(false)` was called.
    Deactivated,
    /// Stream error or default device changed; rebuild immediately.
    Rebuild,
}

fn capture_thread(app: AppHandle) {
    let mut last_error: Option<String> = None;
    loop {
        wait_until_active();

        match run_session(&app) {
            Ok(SessionEnd::Deactivated) => {
                last_error = None;
                emit(&app, &[0.0; BAND_COUNT]);
            }
            Ok(SessionEnd::Rebuild) => {
                last_error = None;
                // Brief pause so a device switch has time to settle.
                wait_for_change(Duration::from_millis(250), true);
            }
            Err(msg) => {
                if last_error.as_deref() != Some(msg.as_str()) {
                    eprintln!("[audio] {msg} (retrying every {}s)", RETRY_INTERVAL.as_secs());
                    last_error = Some(msg);
                }
                // Keep the bars at zero while we can't capture.
                emit(&app, &[0.0; BAND_COUNT]);
                wait_for_change(RETRY_INTERVAL, true);
                if !is_active() {
                    emit(&app, &[0.0; BAND_COUNT]);
                }
            }
        }
    }
}

/// Open the default output device in loopback mode and publish frames until
/// deactivated or the stream needs rebuilding. The stream (and the device) is
/// dropped on return.
fn run_session(app: &AppHandle) -> Result<SessionEnd, String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no default output device".to_string())?;
    let device_name = device.name().unwrap_or_default();
    let config = device
        .default_output_config()
        .map_err(|e| format!("default output config failed for '{device_name}': {e}"))?;

    let sample_rate = config.sample_rate().0 as f32;
    let channels = config.channels().max(1) as usize;
    let sample_format = config.sample_format();
    let stream_config: cpal::StreamConfig = config.into();

    let shared = Arc::new(Mutex::new(Shared {
        processor: BandProcessor::new(sample_rate),
        raw: [0.0; BAND_COUNT],
        last_fresh: None,
    }));
    let failed = Arc::new(AtomicBool::new(false));

    let stream = match sample_format {
        SampleFormat::F32 => build::<f32>(&device, &stream_config, channels, &shared, &failed),
        SampleFormat::I16 => build::<i16>(&device, &stream_config, channels, &shared, &failed),
        SampleFormat::I32 => build::<i32>(&device, &stream_config, channels, &shared, &failed),
        SampleFormat::U16 => build::<u16>(&device, &stream_config, channels, &shared, &failed),
        SampleFormat::F64 => build::<f64>(&device, &stream_config, channels, &shared, &failed),
        other => return Err(format!("unsupported sample format {other:?} on '{device_name}'")),
    }
    .map_err(|e| format!("loopback stream on '{device_name}' failed: {e}"))?;
    stream
        .play()
        .map_err(|e| format!("starting loopback on '{device_name}' failed: {e}"))?;

    let mut smoothed = [0.0f32; BAND_COUNT];
    let mut next_frame = Instant::now();
    let mut last_device_check = Instant::now();

    loop {
        if !is_active() {
            return Ok(SessionEnd::Deactivated);
        }
        if failed.load(Ordering::SeqCst) {
            return Ok(SessionEnd::Rebuild);
        }
        if last_device_check.elapsed() >= DEVICE_CHECK_INTERVAL {
            last_device_check = Instant::now();
            let current = host.default_output_device().and_then(|d| d.name().ok());
            if current.as_deref() != Some(device_name.as_str()) {
                return Ok(SessionEnd::Rebuild);
            }
        }

        let raw = match shared.lock() {
            Ok(s) => match s.last_fresh {
                Some(t) if t.elapsed() <= STALE_AFTER => s.raw,
                _ => [0.0; BAND_COUNT],
            },
            Err(_) => [0.0; BAND_COUNT],
        };
        smooth(&mut smoothed, &raw);
        emit(app, &smoothed);

        next_frame += FRAME_INTERVAL;
        let now = Instant::now();
        if next_frame <= now {
            next_frame = now + FRAME_INTERVAL;
        }
        wait_for_change(next_frame - now, true);
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    shared: &Arc<Mutex<Shared>>,
    failed: &Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let shared = Arc::clone(shared);
    let failed = Arc::clone(failed);
    let mut mono: Vec<f32> = Vec::new();
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            mono.clear();
            mono.extend(data.chunks(channels).map(|frame| {
                frame.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() / frame.len() as f32
            }));
            if let Ok(mut s) = shared.lock() {
                let s = &mut *s;
                if s.processor.push(&mono, &mut s.raw) {
                    s.last_fresh = Some(Instant::now());
                }
            }
        },
        move |err| {
            eprintln!("[audio] stream error: {err}");
            failed.store(true, Ordering::SeqCst);
        },
        None,
    )
}

/// Asymmetric attack/release smoothing applied at each publish step.
fn smooth(smoothed: &mut [f32; BAND_COUNT], raw: &[f32; BAND_COUNT]) {
    for (s, &r) in smoothed.iter_mut().zip(raw) {
        *s = if r > *s { *s * 0.2 + r * 0.8 } else { *s * 0.7 + r * 0.3 };
    }
}

// ---------------------------------------------------------------------------
// Band analysis (port of the macOS FFTBandProcessor)
// ---------------------------------------------------------------------------

struct BandProcessor {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    ring: Vec<f32>,
    write_pos: usize,
    new_samples: usize,
    input: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    magnitudes: Vec<f32>,
    /// Half-open bin ranges per band.
    band_bins: [(usize, usize); BAND_COUNT],
}

impl BandProcessor {
    fn new(sample_rate: f32) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        let window = (0..FFT_SIZE)
            .map(|i| {
                let x = 2.0 * std::f32::consts::PI * i as f32 / FFT_SIZE as f32;
                0.5 * (1.0 - x.cos())
            })
            .collect();
        let input = fft.make_input_vec();
        let spectrum = fft.make_output_vec();
        let scratch = fft.make_scratch_vec();
        Self {
            fft,
            window,
            ring: vec![0.0; FFT_SIZE],
            write_pos: 0,
            new_samples: 0,
            input,
            spectrum,
            scratch,
            magnitudes: vec![0.0; FFT_SIZE / 2],
            band_bins: band_bins(sample_rate),
        }
    }

    /// Feed mono samples. Each time `FFT_SIZE` new samples have accumulated the
    /// bands are recomputed into `out`; returns true if that happened.
    fn push(&mut self, samples: &[f32], out: &mut [f32; BAND_COUNT]) -> bool {
        let mut updated = false;
        for &s in samples {
            self.ring[self.write_pos] = if s.is_finite() { s } else { 0.0 };
            self.write_pos = (self.write_pos + 1) % FFT_SIZE;
            self.new_samples += 1;
            if self.new_samples >= FFT_SIZE {
                self.new_samples = 0;
                self.process(out);
                updated = true;
            }
        }
        updated
    }

    fn process(&mut self, out: &mut [f32; BAND_COUNT]) {
        // Unroll the ring oldest-first and apply the Hann window.
        for i in 0..FFT_SIZE {
            let s = self.ring[(self.write_pos + i) % FFT_SIZE];
            self.input[i] = s * self.window[i];
        }
        if self
            .fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .is_err()
        {
            *out = [0.0; BAND_COUNT];
            return;
        }
        for (m, c) in self.magnitudes.iter_mut().zip(&self.spectrum) {
            *m = (c.re * c.re + c.im * c.im).sqrt() / FFT_SIZE as f32;
        }
        for (i, &(b0, end)) in self.band_bins.iter().enumerate() {
            let avg = if end > b0 {
                self.magnitudes[b0..end].iter().sum::<f32>() / (end - b0) as f32
            } else {
                0.0
            };
            out[i] = (avg * 28.0 * (1.0 + i as f32 * 0.4)).min(1.0);
        }
    }
}

fn band_bins(sample_rate: f32) -> [(usize, usize); BAND_COUNT] {
    let half = FFT_SIZE / 2;
    let nyquist = sample_rate / 2.0;
    let min_f = 60.0f32;
    let max_f = (nyquist * 0.9).min(14_000.0);
    let ratio = (max_f / min_f).powf(1.0 / BAND_COUNT as f32);
    let bin_width = sample_rate / FFT_SIZE as f32;
    let mut bins = [(0usize, 0usize); BAND_COUNT];
    for (i, slot) in bins.iter_mut().enumerate() {
        let f0 = min_f * ratio.powi(i as i32);
        let f1 = min_f * ratio.powi(i as i32 + 1);
        let b0 = ((f0 / bin_width).floor() as usize).max(1);
        let b1 = ((f1 / bin_width).floor() as usize).max(b0 + 1);
        let end = half.min(b1);
        *slot = (b0.min(half), end);
    }
    bins
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(sample_rate: f32, samples: &[f32]) -> [f32; BAND_COUNT] {
        let mut p = BandProcessor::new(sample_rate);
        let mut out = [0.0; BAND_COUNT];
        assert!(p.push(samples, &mut out));
        out
    }

    #[test]
    fn silence_gives_zero_bands() {
        let out = run(48_000.0, &vec![0.0; FFT_SIZE * 2]);
        assert!(out.iter().all(|&v| v == 0.0), "{out:?}");
    }

    #[test]
    fn sine_1khz_lights_its_band_most() {
        let sr = 48_000.0;
        let samples: Vec<f32> = (0..FFT_SIZE * 2)
            .map(|n| 0.5 * (2.0 * std::f32::consts::PI * 1000.0 * n as f32 / sr).sin())
            .collect();
        let out = run(sr, &samples);

        let bin_width = sr / FFT_SIZE as f32;
        let bin_1k = (1000.0 / bin_width) as usize;
        let expected = band_bins(sr)
            .iter()
            .position(|&(b0, end)| (b0..end).contains(&bin_1k))
            .expect("1 kHz falls in a band");
        let loudest = out
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .unwrap();
        assert_eq!(loudest, expected, "{out:?}");
        assert!(out[expected] > 0.1, "{out:?}");
        assert!(out.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn bands_are_ordered_and_in_range() {
        for sr in [44_100.0, 48_000.0, 96_000.0, 16_000.0] {
            let bins = band_bins(sr);
            for &(b0, end) in &bins {
                assert!(b0 >= 1 && end > b0 && end <= FFT_SIZE / 2, "{sr}: {bins:?}");
            }
        }
    }

    #[test]
    fn smoothing_decays_to_zero() {
        let mut s = [1.0; BAND_COUNT];
        for _ in 0..60 {
            smooth(&mut s, &[0.0; BAND_COUNT]);
        }
        assert!(s.iter().all(|&v| v < 1e-6));
    }
}
