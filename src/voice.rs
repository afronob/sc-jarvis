//! Microphone capture and closed-grammar speech recognition with Vosk.
//!
//! The audio callback converts samples to mono i16 and sends them to a recognition
//! thread. Each finalised utterance goes out as an [`Utterance`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};
use tokio::sync::mpsc::UnboundedSender;
use vosk::{DecodingState, Model, Recognizer};

/// `[voice]` in commands.toml.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VoiceSettings {
    /// Microphone name as Windows lists it; unset = the Windows default input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_device: Option<String>,
    /// Recognition only while this button is held; unset = always listening.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_to_talk: Option<crate::ptt::PushToTalk>,
}

impl VoiceSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The microphones Windows offers, and which one is its default.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Inputs {
    pub default: Option<String>,
    pub devices: Vec<String>,
}

fn device_name(d: &cpal::Device) -> Option<String> {
    d.description().ok().map(|d| d.to_string())
}

pub fn inputs() -> Result<Inputs> {
    let host = cpal::default_host();
    let default = host.default_input_device().as_ref().and_then(device_name);
    let mut devices: Vec<String> = host.input_devices().context("listing microphones")?.filter_map(|d| device_name(&d)).collect();
    devices.sort();
    devices.dedup();
    Ok(Inputs { default, devices })
}

/// The chosen microphone, or the Windows default when unset or no longer plugged in.
fn open_input(name: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(name) = name {
        if let Some(d) = host.input_devices()?.find(|d| device_name(d).as_deref() == Some(name)) {
            return Ok(d);
        }
        eprintln!("microphone \"{name}\" not found, using the Windows default");
    }
    host.default_input_device().context("no default microphone")
}

/// One recognised phrase and its average word confidence (0..1).
#[derive(Debug, Clone)]
pub struct Utterance {
    pub text: String,
    pub confidence: f32,
}

/// Keeps the microphone stream open. Recognition stops when this is dropped.
pub struct Listener {
    _stream: Stream,
}

/// Opens the microphone from `settings` and starts recognising `grammar` phrases.
/// While `mute` is set (Jarvis speaking), audio is dropped and the recogniser restarts after.
/// With a push-to-talk, only the audio captured while it is held is recognised.
pub fn listen(
    model_path: &str,
    grammar: Vec<String>,
    out: UnboundedSender<Utterance>,
    mute: Arc<AtomicBool>,
    settings: &VoiceSettings,
) -> Result<Listener> {
    let model = load_model(model_path)?;

    let device = open_input(settings.input_device.as_deref())?;
    let ptt = settings.push_to_talk.clone();
    if let Some(p) = &ptt {
        eprintln!("push-to-talk: {}", if p.label.is_empty() { format!("{:?} {}", p.device, p.code) } else { p.label.clone() });
    }
    let config = device.default_input_config().context("microphone config")?;
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let name = device.description().map(|d| d.to_string()).unwrap_or_else(|_| "?".into());
    eprintln!("microphone: {name} ({rate} Hz, {channels} ch, {:?})", config.sample_format());

    // Vosk resamples internally: give it the device rate.
    let mut recognizer = recognizer(&model, rate as f32, &grammar)?;

    let (tx, rx) = mpsc::channel::<Vec<i16>>();
    std::thread::Builder::new().name("vosk".into()).spawn(move || {
        let _model = model; // the recognizer borrows the model's data
        let mut was_muted = false;
        let mut was_held = false;
        for chunk in rx {
            if mute.load(Ordering::SeqCst) {
                was_muted = true;
                continue;
            }
            if was_muted {
                // Forget the half-heard audio from before Jarvis spoke.
                recognizer.reset();
                was_muted = false;
            }
            if let Some(p) = &ptt {
                let held = p.is_down();
                if !held {
                    if was_held {
                        // Released: what was said while held is the phrase.
                        if let Some(u) = to_utterance(recognizer.final_result()) {
                            if out.send(u).is_err() {
                                break;
                            }
                        }
                        recognizer.reset();
                    }
                    was_held = false;
                    continue;
                }
                was_held = true;
            }
            match recognizer.accept_waveform(&chunk) {
                Ok(DecodingState::Finalized) => {
                    if let Some(u) = to_utterance(recognizer.result()) {
                        if out.send(u).is_err() {
                            break;
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("vosk: {e}"),
            }
        }
    })?;

    let err = |e| eprintln!("microphone error: {e}");
    let stream_config = config.config();
    let stream = match config.sample_format() {
        SampleFormat::F32 => device.build_input_stream(
            stream_config,
            move |data: &[f32], _: &_| {
                let _ = tx.send(downmix(data, channels, |s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16));
            },
            err,
            None,
        )?,
        SampleFormat::I16 => device.build_input_stream(
            stream_config,
            move |data: &[i16], _: &_| {
                let _ = tx.send(downmix(data, channels, |s| s));
            },
            err,
            None,
        )?,
        other => return Err(anyhow!("unsupported microphone sample format {other:?}")),
    };
    stream.play()?;
    Ok(Listener { _stream: stream })
}

/// Keeps the first channel of each interleaved frame.
fn downmix<T: Copy>(data: &[T], channels: usize, conv: impl Fn(T) -> i16) -> Vec<i16> {
    data.chunks(channels.max(1)).map(|frame| conv(frame[0])).collect()
}

fn to_utterance(result: vosk::CompleteResult) -> Option<Utterance> {
    let single = result.single()?;
    let text = single.text.trim();
    if text.is_empty() {
        return None;
    }
    // Average over the command words only: [unk] has its own confidence.
    let words: Vec<f32> = single.result.iter().filter(|w| w.word != "[unk]").map(|w| w.conf).collect();
    let confidence = if words.is_empty() { 0.0 } else { words.iter().sum::<f32>() / words.len() as f32 };
    Some(Utterance { text: text.to_owned(), confidence })
}

fn load_model(model_path: &str) -> Result<Model> {
    vosk::set_log_level(vosk::LogLevel::Warn);
    Model::new(model_path).ok_or_else(|| anyhow!("can't load Vosk model {model_path}"))
}

fn recognizer(model: &Model, rate: f32, grammar: &[String]) -> Result<Recognizer> {
    let mut recognizer = Recognizer::new_with_grammar(model, rate, grammar)
        .ok_or_else(|| anyhow!("can't build the Vosk grammar"))?;
    recognizer.set_words(true);
    Ok(recognizer)
}

/// Recognises a 16-bit PCM WAV file as if it came from the microphone. For tests.
pub fn recognize_wav(model_path: &str, grammar: &[String], wav: &str) -> Result<Vec<Utterance>> {
    let model = load_model(model_path)?;
    let mut reader = hound::WavReader::open(wav).with_context(|| format!("opening {wav}"))?;
    let spec = reader.spec();
    if spec.bits_per_sample != 16 || spec.sample_format != hound::SampleFormat::Int {
        return Err(anyhow!("{wav}: only 16-bit PCM WAV is supported"));
    }
    let samples: Vec<i16> = reader.samples::<i16>().collect::<Result<_, _>>()?;
    let mono = downmix(&samples, spec.channels as usize, |s| s);

    let mut recognizer = recognizer(&model, spec.sample_rate as f32, grammar)?;
    let mut out = Vec::new();
    for chunk in mono.chunks(spec.sample_rate as usize / 10) {
        if let Ok(DecodingState::Finalized) = recognizer.accept_waveform(chunk) {
            out.extend(to_utterance(recognizer.result()));
        }
    }
    out.extend(to_utterance(recognizer.final_result()));
    Ok(out)
}
