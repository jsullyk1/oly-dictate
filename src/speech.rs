//! Cached, CPU sherpa-onnx recognition. Audio stays in memory.
use crate::{
    audio::{Clip, MAX_SECONDS},
    local_job::{self, Control, Job},
};
use sherpa_onnx_sys as sys;
use std::{
    ffi::{CStr, CString},
    sync::Mutex,
};
use std::{path::PathBuf, sync::Arc, time::Instant};

const MAX_TRANSCRIPT_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    Auto,
    English,
    Norwegian,
}
impl Language {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto detect",
            Self::English => "English",
            Self::Norwegian => "Norwegian",
        }
    }
    fn code(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::English => Some("en"),
            Self::Norwegian => Some("no"),
        }
    }
}

#[derive(Debug)]
pub struct Transcript {
    pub text: String,
    pub language: String,
    pub audio_seconds: f64,
    pub elapsed_seconds: f64,
}
pub type Request = Job<Transcript>;

pub fn models_dir() -> PathBuf {
    std::env::var_os("OLY_MODELS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models"))
}

pub fn check_assets() -> Result<(), String> {
    let model = std::env::var_os("OLY_STT_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| models_dir().join("sherpa-onnx-whisper-small"));
    for size in ["small", "base", "tiny"] {
        if [
            format!("{size}-encoder.int8.onnx"),
            format!("{size}-decoder.int8.onnx"),
            format!("{size}-tokens.txt"),
        ]
        .iter()
        .all(|name| model.join(name).is_file())
        {
            return Ok(());
        }
    }
    Err(format!(
        "Whisper assets missing in {}. Run bash scripts/setup-speech.sh",
        model.display()
    ))
}

pub fn start(clip: Arc<Clip>, language: Language, wake: impl Fn() + Send + 'static) -> Request {
    let model = std::env::var_os("OLY_STT_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| models_dir().join("sherpa-onnx-whisper-small"));
    local_job::spawn(move |stop| transcribe(&clip, language, &model, stop), wake)
}

fn transcribe(
    clip: &Clip,
    language: Language,
    model: &std::path::Path,
    stop: Arc<Control>,
) -> Result<Transcript, String> {
    let start = Instant::now();
    stop.check()?;
    let samples = resample(clip)?;
    // Avoid running a language model on near-digital silence (hallucinated text).
    if samples.iter().map(|s| s * s).sum::<f32>() / (samples.len() as f32) < 1e-8 {
        return Err("No speech detected. Check the microphone level and try again.".into());
    }
    // Serialize access and retain the expensive ONNX sessions between turns.
    let mut cache = loop {
        stop.check()?;
        match ENGINE.try_lock() {
            Ok(cache) => break cache,
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            Err(_) => return Err("Speech engine lock poisoned. Restart the app.".into()),
        }
    };
    if cache
        .as_ref()
        .is_none_or(|e| e.model != model || e.language != language)
    {
        *cache = Some(Engine::new(model, language)?);
    }
    stop.check()?;
    let engine = cache.as_ref().unwrap();
    let mut text = String::new();
    let mut detected = String::new();
    for chunk in recognition_chunks(&samples) {
        stop.check()?;
        let stream = Stream(unsafe { sys::SherpaOnnxCreateOfflineStream(engine.ptr) });
        if stream.0.is_null() {
            return Err("Cannot create speech stream.".into());
        }
        // This sherpa version budgets six output tokens per audio second, which
        // truncates fast Norwegian. Real silence extends that budget. Keep each
        // padded chunk below its 30-second encoder limit.
        let mut padded = chunk.to_vec();
        padded.resize(padded.len() + 3 * 16_000, 0.0);
        // Offline decode cannot be interrupted; cancelled results are discarded.
        unsafe {
            sys::SherpaOnnxAcceptWaveformOffline(
                stream.0,
                16_000,
                padded.as_ptr(),
                padded.len() as i32,
            );
            sys::SherpaOnnxDecodeOfflineStream(engine.ptr, stream.0);
        }
        stop.check()?;
        let result = ResultGuard(unsafe { sys::SherpaOnnxGetOfflineStreamResultAsJson(stream.0) });
        if result.0.is_null() {
            return Err("Speech recognition returned no result.".into());
        }
        let result_json: serde_json::Value = serde_json::from_str(&unsafe { string(result.0) })
            .map_err(|e| format!("Invalid speech result: {e}"))?;
        let part = result_json["text"]
            .as_str()
            .ok_or("Missing recognized text")?;
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(part.trim());
        let lang = result_json["lang"].as_str().unwrap_or_default().to_owned();
        if detected.is_empty() {
            detected = lang;
        }
    }
    let detected = if detected.is_empty() {
        language.code().unwrap_or("unknown").to_owned()
    } else {
        detected
    };
    if !matches!(detected.as_str(), "en" | "no" | "nn") {
        return Err(format!(
            "Detected language '{detected}', not English/Norwegian. Select the spoken language and retry."
        ));
    }
    if text.is_empty() {
        return Err(
            "No speech detected. Try a longer phrase and check microphone playback.".into(),
        );
    }
    if text.len() > MAX_TRANSCRIPT_BYTES {
        return Err("Transcript is too long. Record a shorter clip.".into());
    }
    Ok(Transcript {
        text,
        language: detected,
        audio_seconds: clip.seconds() as f64,
        elapsed_seconds: start.elapsed().as_secs_f64(),
    })
}

// Access is exclusively protected by ENGINE, including destruction/replacement.
struct Engine {
    ptr: *const sys::OfflineRecognizer,
    model: PathBuf,
    language: Language,
}
unsafe impl Send for Engine {}
static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);
impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { sys::SherpaOnnxDestroyOfflineRecognizer(self.ptr) }
    }
}
struct Stream(*const sys::OfflineStream);
impl Drop for Stream {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sys::SherpaOnnxDestroyOfflineStream(self.0) }
        }
    }
}
struct ResultGuard(*const std::ffi::c_char);
impl Drop for ResultGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sys::SherpaOnnxDestroyOfflineStreamResultJson(self.0) }
        }
    }
}
unsafe fn string(ptr: *const std::ffi::c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}
impl Engine {
    fn new(model: &std::path::Path, language: Language) -> Result<Self, String> {
        crate::runtime::require_runtime()?;
        let path = |name: &str| -> Result<CString, String> {
            let file = model.join(name);
            if !file.is_file() {
                return Err(format!(
                    "Speech model missing: {}. Run bash scripts/setup-speech.sh.",
                    file.display()
                ));
            }
            CString::new(file.to_str().ok_or("Model path must be UTF-8")?)
                .map_err(|e| e.to_string())
        };
        let size = ["small", "base", "tiny"]
            .into_iter()
            .find(|size| model.join(format!("{size}-tokens.txt")).is_file())
            .ok_or_else(|| {
                format!(
                    "Speech model missing in {}. Run bash scripts/setup-speech.sh.",
                    model.display()
                )
            })?;
        let encoder = path(&format!("{size}-encoder.int8.onnx"))?;
        let decoder = path(&format!("{size}-decoder.int8.onnx"))?;
        let tokens = path(&format!("{size}-tokens.txt"))?;
        let lang = CString::new(language.code().unwrap_or("")).unwrap();
        // All pointers remain valid until CreateOfflineRecognizer copies config.
        let mut config: sys::OfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        config.feat_config.sample_rate = 16_000;
        config.feat_config.feature_dim = 80;
        config.model_config.whisper.encoder = encoder.as_ptr();
        config.model_config.whisper.decoder = decoder.as_ptr();
        config.model_config.whisper.language = lang.as_ptr();
        config.model_config.whisper.task = c"transcribe".as_ptr();
        config.model_config.whisper.tail_paddings = -1;
        config.model_config.tokens = tokens.as_ptr();
        config.model_config.num_threads =
            std::thread::available_parallelism().map_or(2, |n| n.get().min(4)) as i32;
        config.model_config.provider = c"cpu".as_ptr();
        config.model_config.model_type = c"whisper".as_ptr();
        config.decoding_method = c"greedy_search".as_ptr();
        let ptr = unsafe { sys::SherpaOnnxCreateOfflineRecognizer(&config) };
        if ptr.is_null() {
            return Err("Cannot initialize sherpa-onnx speech model.".into());
        }
        Ok(Self {
            ptr,
            model: model.to_owned(),
            language,
        })
    }
}

fn recognition_chunks(mut samples: &[f32]) -> Vec<&[f32]> {
    let mut chunks = Vec::new();
    while samples.len() > 24 * 16_000 {
        // Prefer a quiet 100-ms boundary in the last four seconds.
        let offset = samples[20 * 16_000..24 * 16_000]
            .as_chunks::<1600>()
            .0
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let energy = |s: &[f32]| s.iter().map(|v| v * v).sum::<f32>();
                energy(&a[..]).total_cmp(&energy(&b[..]))
            })
            .map_or(24 * 16_000, |(i, _)| 20 * 16_000 + i * 1600 + 800);
        chunks.push(&samples[..offset]);
        samples = &samples[offset..];
    }
    if !samples.is_empty() {
        chunks.push(samples);
    }
    chunks
}

pub fn resample(clip: &Clip) -> Result<Vec<f32>, String> {
    if clip.rate == 0
        || clip.rate > 384_000
        || clip.samples.is_empty()
        || clip.samples.len() > clip.rate as usize * MAX_SECONDS
    {
        return Err("Invalid or empty audio clip.".into());
    }
    let count = (clip.samples.len() as u64 * 16_000 / clip.rate as u64) as usize;
    if count < 1600 {
        return Err("Record at least 0.1 seconds of speech.".into());
    }
    let mut samples = Vec::with_capacity(count);
    // Area averaging when downsampling reduces aliasing compared with point sampling.
    for frame in 0..count {
        let start = frame as u64 * clip.rate as u64 / 16_000;
        let end = ((frame + 1) as u64 * clip.rate as u64 / 16_000).max(start + 1);
        let input = &clip.samples[start as usize..(end as usize).min(clip.samples.len())];
        let sample = input
            .iter()
            .map(|s| {
                if s.is_finite() {
                    s.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            })
            .sum::<f32>()
            / input.len() as f32;
        samples.push(sample);
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resamples_and_sanitizes_audio() {
        let samples = resample(&Clip {
            samples: vec![0.5; 48_000],
            rate: 48_000,
        })
        .unwrap();
        assert_eq!(samples.len(), 16_000);
        assert!(samples.iter().all(|s| *s == 0.5));
        let samples = resample(&Clip {
            samples: vec![f32::NAN; 8_000],
            rate: 8_000,
        })
        .unwrap();
        assert_eq!(samples.len(), 16_000);
        assert!(samples.iter().all(|s| *s == 0.0));
    }
    #[test]
    fn chunks_preserve_all_audio_and_leave_padding_room() {
        for seconds in [1, 24, 25, 30] {
            let samples = vec![0.5; seconds * 16_000];
            let chunks = recognition_chunks(&samples);
            assert_eq!(chunks.iter().map(|c| c.len()).sum::<usize>(), samples.len());
            assert!(
                chunks
                    .iter()
                    .all(|c| !c.is_empty() && c.len() <= 24 * 16_000)
            );
            assert_eq!(chunks.concat(), samples);
        }
        let mut samples = vec![0.5; 30 * 16_000];
        samples[22 * 16_000..22 * 16_000 + 1600].fill(0.0);
        assert_eq!(recognition_chunks(&samples)[0].len(), 22 * 16_000 + 800);
    }

    #[test]
    fn missing_model_is_actionable() {
        assert!(
            Engine::new(
                std::path::Path::new("/nonexistent/oly-model"),
                Language::English
            )
            .err()
            .unwrap()
            .contains("setup-speech.sh")
        );
    }

    #[test]
    fn rejects_bad_audio() {
        assert!(
            resample(&Clip {
                samples: vec![],
                rate: 48_000
            })
            .is_err()
        );
        assert!(
            resample(&Clip {
                samples: vec![0.0],
                rate: 0
            })
            .is_err()
        );
    }
    fn detect_wav(path: &std::path::Path) -> Transcript {
        crate::runtime::require_runtime().unwrap();
        let filename = CString::new(path.to_str().unwrap()).unwrap();
        let wave = unsafe { sys::SherpaOnnxReadWave(filename.as_ptr()) };
        assert!(!wave.is_null(), "Cannot read {}", path.display());
        let clip = unsafe {
            let clip = Clip {
                samples: std::slice::from_raw_parts((*wave).samples, (*wave).num_samples as usize)
                    .to_vec(),
                rate: (*wave).sample_rate as u32,
            };
            sys::SherpaOnnxFreeWave(wave);
            clip
        };
        start(Arc::new(clip), Language::default(), || {})
            .events
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap()
            .unwrap()
    }

    #[test]
    #[ignore = "requires downloaded Whisper model and OLY_ENGLISH_TEST_WAV"]
    fn native_detects_english() {
        let wav = PathBuf::from(
            std::env::var_os("OLY_ENGLISH_TEST_WAV")
                .expect("Set OLY_ENGLISH_TEST_WAV to a short mono English PCM WAV file"),
        );
        let transcript = detect_wav(&wav);
        assert_eq!(transcript.language, "en");
        assert!(!transcript.text.is_empty());
    }

    #[test]
    #[ignore = "requires downloaded Whisper model and OLY_NORWEGIAN_TEST_WAV"]
    fn native_detects_norwegian() {
        let wav = PathBuf::from(
            std::env::var_os("OLY_NORWEGIAN_TEST_WAV")
                .expect("Set OLY_NORWEGIAN_TEST_WAV to a short mono Norwegian PCM WAV file"),
        );
        let transcript = detect_wav(&wav);
        assert!(matches!(transcript.language.as_str(), "no" | "nn"));
        assert!(!transcript.text.is_empty());
    }

    #[test]
    fn silence_never_hallucinates_even_without_model() {
        let clip = Arc::new(Clip {
            samples: vec![0.0; 16_000],
            rate: 16_000,
        });
        let request = start(clip, Language::Auto, || {});
        assert!(
            request
                .events
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap()
                .unwrap_err()
                .contains("No speech")
        );
    }
}
