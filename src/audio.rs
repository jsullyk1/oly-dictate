//! Portable CPAL worker. Device/stream operations never run on the GUI thread.
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

pub const MAX_SECONDS: usize = 30;

pub enum Command {
    Refresh,
    Record(Option<usize>),
    Stop,
    Play,
    PlayVoice(Arc<Clip>),
    Discard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Recording,
    Playing,
}

pub enum Event {
    Devices(Vec<String>),
    State(State),
    Level { peak: f32, seconds: f32 },
    Clip { clip: Arc<Clip>, peak: f32 },
    Cleared,
    Error(String),
}

pub struct Audio {
    commands: mpsc::Sender<Command>,
    pub events: mpsc::Receiver<Event>,
}

impl Audio {
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        let (commands, receiver) = mpsc::channel();
        let (sender, events) = mpsc::channel();
        thread::spawn(move || {
            // CPAL's ALSA enumeration can retain raw hardware handles and block
            // PipeWire from capturing through the default device. Refresh only on request.
            let mut worker = Worker::new(sender, Box::new(wake));
            loop {
                match receiver.recv_timeout(Duration::from_millis(40)) {
                    Ok(command) => {
                        if let Err(error) = worker.command(command) {
                            worker.active = None;
                            worker.emit(Event::Error(error));
                            worker.emit(Event::State(State::Idle));
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                worker.tick();
            }
            // Dropping streams here stops capture/playback when the app closes.
        });
        Self { commands, events }
    }

    pub fn send(&self, command: Command) -> Result<(), String> {
        self.commands
            .send(command)
            .map_err(|_| "Audio worker stopped. Restart the application.".into())
    }
}

pub struct Clip {
    pub samples: Vec<f32>, // Mono; preserve the device sample rate for later resampling.
    pub rate: u32,
}

impl Clip {
    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / self.rate as f32
    }
}

#[derive(Default)]
struct Progress {
    peak: AtomicU32,
    frames: AtomicUsize,
}

#[derive(Default)]
struct Capture {
    samples: Vec<f32>,
    peak: f32,
}

impl Capture {
    fn append<T>(&mut self, input: &[T], channels: usize, limit: usize)
    where
        T: Sample + Copy,
        f32: FromSample<T>,
    {
        for frame in input.chunks_exact(channels) {
            if self.samples.len() == limit {
                break;
            }
            let mono = frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32;
            self.peak = self.peak.max(mono.abs());
            self.samples.push(mono);
        }
    }
}

struct Active {
    _stream: cpal::Stream,
    errors: mpsc::Receiver<String>,
    kind: ActiveKind,
}

enum ActiveKind {
    Recording {
        buffer: Arc<Mutex<Capture>>,
        progress: Arc<Progress>,
        rate: u32,
    },
    Playing {
        finished: Arc<std::sync::atomic::AtomicBool>,
    },
}

struct Worker {
    events: mpsc::Sender<Event>,
    wake: Box<dyn Fn() + Send>,
    devices: Vec<cpal::Device>,
    active: Option<Active>,
    clip: Option<Arc<Clip>>,
}

impl Worker {
    fn new(events: mpsc::Sender<Event>, wake: Box<dyn Fn() + Send>) -> Self {
        Self {
            events,
            wake,
            devices: Vec::new(),
            active: None,
            clip: None,
        }
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
        (self.wake)();
    }

    fn refresh(&mut self) {
        match cpal::default_host().input_devices() {
            Ok(devices) => {
                self.devices = devices.collect();
                self.emit(Event::Devices(
                    self.devices
                        .iter()
                        .enumerate()
                        .map(|(i, d)| d.name().unwrap_or_else(|_| format!("Input {}", i + 1)))
                        .collect(),
                ));
            }
            Err(error) => self.emit(Event::Error(format!(
                "Cannot enumerate microphones: {error}"
            ))),
        }
    }

    fn command(&mut self, command: Command) -> Result<(), String> {
        match command {
            Command::Refresh => {
                if self.active.is_none() {
                    self.refresh();
                }
            }
            Command::Stop => self.stop(),
            Command::Discard => {
                self.active = None;
                self.clip = None;
                self.emit(Event::Cleared);
                self.emit(Event::State(State::Idle));
            }
            Command::Record(index) if self.active.is_none() => {
                let device = match index {
                    Some(i) => self.devices.get(i).cloned(),
                    None => cpal::default_host().default_input_device(),
                }
                .ok_or("No microphone available. Check WSLg/PulseAudio and refresh devices.")?;
                let config = device
                    .default_input_config()
                    .map_err(|e| format!("Microphone configuration: {e}"))?;
                let rate = config.sample_rate().0;
                let buffer = Arc::new(Mutex::new(Capture {
                    samples: Vec::with_capacity(rate as usize * MAX_SECONDS),
                    peak: 0.0,
                }));
                let (errors, receiver) = mpsc::channel();
                let progress = Arc::new(Progress::default());
                let stream =
                    dispatch_input(&device, &config, buffer.clone(), progress.clone(), errors)?;
                stream
                    .play()
                    .map_err(|e| format!("Start microphone: {e}"))?;
                self.clip = None;
                self.emit(Event::Cleared);
                self.active = Some(Active {
                    _stream: stream,
                    errors: receiver,
                    kind: ActiveKind::Recording {
                        buffer,
                        progress,
                        rate,
                    },
                });
                self.emit(Event::State(State::Recording));
            }
            Command::Play if self.active.is_none() => {
                let clip = self.clip.clone().ok_or("Record a clip first.")?;
                self.play(clip)?;
            }
            Command::PlayVoice(clip) if self.active.is_none() => self.play(clip)?,
            _ => {}
        }
        Ok(())
    }

    fn play(&mut self, clip: Arc<Clip>) -> Result<(), String> {
        if clip.rate == 0 || clip.samples.is_empty() {
            return Err("Cannot play empty or invalid audio.".into());
        }
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No default output device available.")?;
        let config = device
            .default_output_config()
            .map_err(|e| format!("Speaker configuration: {e}"))?;
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (errors, receiver) = mpsc::channel();
        let stream = dispatch_output(&device, &config, clip, finished.clone(), errors)?;
        stream.play().map_err(|e| format!("Start playback: {e}"))?;
        self.active = Some(Active {
            _stream: stream,
            errors: receiver,
            kind: ActiveKind::Playing { finished },
        });
        self.emit(Event::State(State::Playing));
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(active) = self.active.take() {
            // Stop callbacks before taking ownership of their recorded samples.
            drop(active._stream);
            if let ActiveKind::Recording { buffer, rate, .. } = active.kind {
                let samples = std::mem::take(&mut buffer.lock().unwrap().samples);
                if !samples.is_empty() {
                    let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
                    let clip = Arc::new(Clip { samples, rate });
                    self.clip = Some(clip.clone());
                    self.emit(Event::Clip { clip, peak });
                }
            }
        }
        self.emit(Event::State(State::Idle));
    }

    fn tick(&mut self) {
        let Some(active) = &self.active else { return };
        if let Ok(error) = active.errors.try_recv() {
            self.active = None;
            self.emit(Event::Error(format!("Audio stream failed: {error}")));
            self.emit(Event::State(State::Idle));
            return;
        }
        let stop = match &active.kind {
            ActiveKind::Recording { progress, rate, .. } => {
                let peak = f32::from_bits(progress.peak.swap(0, Ordering::Relaxed));
                let count = progress.frames.load(Ordering::Relaxed);
                self.emit(Event::Level {
                    peak,
                    seconds: count as f32 / *rate as f32,
                });
                count >= *rate as usize * MAX_SECONDS
            }
            ActiveKind::Playing { finished } => finished.load(std::sync::atomic::Ordering::Relaxed),
        };
        if stop {
            self.stop();
        }
    }
}

// CPAL devices can use different native formats. Convert at the boundary.
macro_rules! dispatch {
    ($format:expr, $function:ident, $($arg:expr),*) => {
        match $format {
            SampleFormat::I8 => $function::<i8>($($arg),*),
            SampleFormat::I16 => $function::<i16>($($arg),*),
            SampleFormat::I32 => $function::<i32>($($arg),*),
            SampleFormat::I64 => $function::<i64>($($arg),*),
            SampleFormat::U8 => $function::<u8>($($arg),*),
            SampleFormat::U16 => $function::<u16>($($arg),*),
            SampleFormat::U32 => $function::<u32>($($arg),*),
            SampleFormat::U64 => $function::<u64>($($arg),*),
            SampleFormat::F32 => $function::<f32>($($arg),*),
            SampleFormat::F64 => $function::<f64>($($arg),*),
            format => Err(format!("Unsupported audio sample format: {format}")),
        }
    };
}

fn dispatch_input(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    buffer: Arc<Mutex<Capture>>,
    progress: Arc<Progress>,
    errors: mpsc::Sender<String>,
) -> Result<cpal::Stream, String> {
    dispatch!(
        config.sample_format(),
        input_stream,
        device,
        config,
        buffer,
        progress,
        errors
    )
}

fn input_stream<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    buffer: Arc<Mutex<Capture>>,
    progress: Arc<Progress>,
    errors: mpsc::Sender<String>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels() as usize;
    let limit = config.sample_rate().0 as usize * MAX_SECONDS;
    device
        .build_input_stream(
            &config.clone().into(),
            move |data: &[T], _| {
                // Only this callback accesses the buffer until the stream is dropped.
                // Meter polling uses atomics, so it cannot block or lose audio frames.
                let mut buffer = buffer.lock().unwrap();
                buffer.peak = 0.0;
                buffer.append(data, channels, limit);
                progress
                    .peak
                    .fetch_max(buffer.peak.to_bits(), Ordering::Relaxed);
                progress
                    .frames
                    .store(buffer.samples.len(), Ordering::Relaxed);
            },
            move |e| {
                let _ = errors.send(e.to_string());
            },
            None,
        )
        .map_err(|e| format!("Open microphone: {e}"))
}

struct Playback {
    clip: Arc<Clip>,
    position: f64,
    step: f64,
}

impl Playback {
    fn next(&mut self) -> Option<f32> {
        let index = self.position as usize;
        let first = *self.clip.samples.get(index)?;
        let second = self.clip.samples.get(index + 1).copied().unwrap_or(first);
        let sample = first + (second - first) * self.position.fract() as f32;
        self.position += self.step;
        Some(sample)
    }
}

fn dispatch_output(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    clip: Arc<Clip>,
    finished: Arc<std::sync::atomic::AtomicBool>,
    errors: mpsc::Sender<String>,
) -> Result<cpal::Stream, String> {
    dispatch!(
        config.sample_format(),
        output_stream,
        device,
        config,
        clip,
        finished,
        errors
    )
}

fn output_stream<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    clip: Arc<Clip>,
    finished: Arc<std::sync::atomic::AtomicBool>,
    errors: mpsc::Sender<String>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels() as usize;
    let mut playback = Playback {
        step: clip.rate as f64 / config.sample_rate().0 as f64,
        clip,
        position: 0.0,
    };
    // Allow a short silence tail so the final samples reach the device before drop.
    let mut tail = config.sample_rate().0 as usize / 4;
    device
        .build_output_stream(
            &config.clone().into(),
            move |output: &mut [T], _| {
                for frame in output.chunks_mut(channels) {
                    let sample = match playback.next() {
                        Some(sample) => sample,
                        None => {
                            tail = tail.saturating_sub(1);
                            if tail == 0 {
                                finished.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            0.0
                        }
                    };
                    frame.fill(T::from_sample(sample));
                }
            },
            move |e| {
                let _ = errors.send(e.to_string());
            },
            None,
        )
        .map_err(|e| format!("Open speakers: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_downmixes_and_limits_duration() {
        let mut capture = Capture::default();
        capture.append(&[1.0_f32, 0.0, -0.5, -0.5, 1.0, 1.0], 2, 2);
        assert_eq!(capture.samples, vec![0.5, -0.5]);
        assert_eq!(capture.peak, 0.5);
    }

    #[test]
    fn capture_converts_signed_pcm() {
        let mut capture = Capture::default();
        capture.append(&[i16::MIN, 0], 1, 10);
        assert_eq!(capture.samples, vec![-1.0, 0.0]);
    }

    #[test]
    fn capture_limit_applies_across_callbacks() {
        let mut capture = Capture::default();
        capture.append(&[0.25_f32, 0.5], 1, 3);
        capture.append(&[0.75_f32, 1.0], 1, 3);
        assert_eq!(capture.samples, vec![0.25, 0.5, 0.75]);
        assert_eq!(capture.peak, 0.75);
    }

    #[test]
    fn unsigned_pcm_silence_is_zero() {
        let mut capture = Capture::default();
        capture.append(&[32768_u16; 4], 1, 10);
        assert_eq!(capture.samples, vec![0.0; 4]);
        assert_eq!(capture.peak, 0.0);
    }

    #[test]
    fn worker_does_not_probe_devices_at_startup() {
        let audio = Audio::new(|| {});
        audio.send(Command::Discard).unwrap();
        // An implicit refresh would emit Devices or Error before processing Discard.
        assert!(matches!(
            audio.events.recv_timeout(Duration::from_secs(2)).unwrap(),
            Event::Cleared
        ));
    }

    #[test]
    fn discard_clears_clip_and_returns_to_idle() {
        let (sender, events) = mpsc::channel();
        let mut worker = Worker::new(sender, Box::new(|| {}));
        worker.clip = Some(Arc::new(Clip {
            samples: vec![0.5],
            rate: 16000,
        }));
        worker.command(Command::Discard).unwrap();
        assert!(worker.clip.is_none());
        assert!(matches!(events.recv().unwrap(), Event::Cleared));
        assert!(matches!(events.recv().unwrap(), Event::State(State::Idle)));
    }

    #[test]
    fn playback_resamples_and_finishes() {
        let clip = Arc::new(Clip {
            samples: vec![0.0, 1.0],
            rate: 2,
        });
        let mut playback = Playback {
            clip,
            position: 0.0,
            step: 0.5,
        };
        assert_eq!(playback.next(), Some(0.0));
        assert_eq!(playback.next(), Some(0.5));
        assert_eq!(playback.next(), Some(1.0));
        assert_eq!(playback.next(), Some(1.0));
        assert_eq!(playback.next(), None);
    }
}
