//! Jarvis's voice: Piper (local neural speech) when installed, else the system voice.
//!
//! - Piper runs as one long-lived process, so the voice loads once. Each line on its
//!   stdin becomes a WAV file in a temp folder, whose path it prints; we play it with cpal.
//! - The system voice is SAPI on Windows (through PowerShell) and `spd-say` on Linux.
//!
//! While Jarvis speaks, [`Speaker::speaking`] is set: the microphone loop drops audio,
//! so Jarvis never hears itself and re-triggers a command.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use serde::{Deserialize, Serialize};

pub const PIPER_DIR: &str = "third_party/piper";
pub const VOICES_DIR: &str = "third_party/piper-voices";
/// Silence kept muted after speech, for the room's echo.
const TAIL: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    /// Piper if installed, else the system voice.
    Auto,
    /// Piper; the system voice still answers if Piper fails.
    Piper,
    System,
}

/// The `[speech]` table of commands.toml.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpeechSettings {
    pub enabled: bool,
    pub engine: Engine,
    /// File name without extension in third_party/piper-voices.
    pub piper_voice: String,
    /// Speaker of a multi-speaker Piper voice, by name (e.g. "pierre"); empty: the first.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub piper_speaker: String,
    /// Empty: the first French system voice.
    pub system_voice: String,
    /// 0..1
    pub volume: f32,
    /// 0.5..2, 1 is normal.
    pub speed: f32,
    /// Which outcomes Jarvis says aloud.
    pub say_ok: bool,
    pub say_skipped: bool,
    pub say_failed: bool,
}

impl Default for SpeechSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            engine: Engine::Auto,
            piper_voice: "fr_FR-tom-medium".into(),
            piper_speaker: String::new(),
            system_voice: String::new(),
            volume: 1.0,
            speed: 1.0,
            say_ok: true,
            say_skipped: true,
            say_failed: true,
        }
    }
}

impl SpeechSettings {
    pub fn check(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.volume) {
            bail!("speech.volume must be between 0 and 1");
        }
        if !(0.5..=2.0).contains(&self.speed) {
            bail!("speech.speed must be between 0.5 and 2");
        }
        Ok(())
    }

    /// Whether Jarvis says the reply of this outcome kind ("ok", "skipped", "failed").
    pub fn says(&self, kind: &str) -> bool {
        self.enabled
            && match kind {
                "ok" => self.say_ok,
                "skipped" => self.say_skipped,
                "failed" => self.say_failed,
                _ => false,
            }
    }

    fn piper_model(&self) -> PathBuf {
        Path::new(VOICES_DIR).join(format!("{}.onnx", self.piper_voice))
    }

    /// Piper's `--speaker` number for `piper_speaker`; `None` for the voice's default.
    fn piper_speaker_id(&self) -> Result<Option<u32>> {
        if self.piper_speaker.is_empty() {
            return Ok(None);
        }
        let speakers = speaker_map(&self.piper_voice);
        match speakers.iter().find(|(name, _)| *name == self.piper_speaker) {
            Some((_, id)) => Ok(Some(*id)),
            None => bail!("la voix {} n'a pas de locuteur {:?}", self.piper_voice, self.piper_speaker),
        }
    }
}

pub fn piper_binary() -> PathBuf {
    Path::new(PIPER_DIR).join(format!("piper{}", std::env::consts::EXE_SUFFIX))
}

/// Piper voices found in third_party/piper-voices (names without extension).
pub fn piper_voices() -> Vec<String> {
    let mut voices: Vec<String> = std::fs::read_dir(VOICES_DIR)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".onnx").map(str::to_owned))
        .collect();
    voices.sort();
    voices
}

/// Speakers of a Piper voice (name, id), sorted by id, from its `.onnx.json`.
/// Empty for a single-speaker voice or an unreadable file.
fn speaker_map(voice: &str) -> Vec<(String, u32)> {
    let path = Path::new(VOICES_DIR).join(format!("{voice}.onnx.json"));
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { return Vec::new() };
    let mut speakers: Vec<(String, u32)> = json["speaker_id_map"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, id)| Some((name.clone(), u32::try_from(id.as_u64()?).ok()?)))
        .collect();
    speakers.sort_by_key(|(_, id)| *id);
    speakers
}

/// Speaker names of a Piper voice, in Piper's order; empty if it has only one.
pub fn piper_speakers(voice: &str) -> Vec<String> {
    let speakers = speaker_map(voice);
    if speakers.len() < 2 {
        return Vec::new();
    }
    speakers.into_iter().map(|(name, _)| name).collect()
}

/// Installed system voices (Windows SAPI names; empty elsewhere).
pub fn system_voices() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let script = "Add-Type -AssemblyName System.Speech; \
        (New-Object System.Speech.Synthesis.SpeechSynthesizer).GetInstalledVoices() | \
        ForEach-Object { $_.VoiceInfo.Name + '|' + $_.VoiceInfo.Culture.Name }";
    let Ok(out) = crate::no_window(Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script])).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().split_once('|'))
        .map(|(name, culture)| format!("{name} ({culture})"))
        .collect()
}

struct Job {
    text: String,
    settings: SpeechSettings,
}

/// Says texts one after the other on a background thread.
pub struct Speaker {
    tx: mpsc::Sender<Job>,
    speaking: Arc<AtomicBool>,
    pending: Arc<AtomicUsize>,
}

impl Speaker {
    /// `log` receives warnings, e.g. Piper failing and the system voice taking over.
    pub fn new(log: impl Fn(String) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let speaking = Arc::new(AtomicBool::new(false));
        let pending = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (speaking.clone(), pending.clone());
        std::thread::Builder::new()
            .name("speech".into())
            .spawn(move || {
                let mut piper: Option<Piper> = None;
                for job in rx {
                    flag.store(true, Ordering::SeqCst);
                    if let Err(e) = speak(&mut piper, &job, &log) {
                        log(format!("voix : {e:#}"));
                    }
                    std::thread::sleep(TAIL);
                    flag.store(false, Ordering::SeqCst);
                    count.fetch_sub(1, Ordering::SeqCst);
                }
            })
            .expect("spawn speech thread");
        Self { tx, speaking, pending }
    }

    /// Queues `text`. Does nothing when speech is off.
    pub fn say(&self, text: &str, settings: &SpeechSettings) {
        let text = text.replace(['\r', '\n'], " ").trim().to_owned();
        if !settings.enabled || text.is_empty() {
            return;
        }
        self.pending.fetch_add(1, Ordering::SeqCst);
        if self.tx.send(Job { text, settings: settings.clone() }).is_err() {
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Set while Jarvis speaks (plus a short tail). The microphone loop reads it.
    pub fn speaking(&self) -> Arc<AtomicBool> {
        self.speaking.clone()
    }

    /// Waits until everything queued has been said, at most `timeout`.
    pub fn wait_idle(&self, timeout: Duration) {
        let end = std::time::Instant::now() + timeout;
        while self.pending.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn speak(piper: &mut Option<Piper>, job: &Job, log: &impl Fn(String)) -> Result<()> {
    let s = &job.settings;
    let use_piper = match s.engine {
        Engine::System => false,
        Engine::Piper => true,
        Engine::Auto => piper_binary().exists() && s.piper_model().exists(),
    };
    if use_piper {
        match say_piper(piper, &job.text, s) {
            Ok(()) => return Ok(()),
            Err(e) => {
                *piper = None;
                log(format!("{} ({e:#}), {}", crate::i18n::tr("voix : Piper indisponible", "voice: Piper unavailable"), crate::i18n::tr("voix système à la place", "using the system voice")));
            }
        }
    }
    say_system(&job.text, s)
}

// ---- Piper

/// A running Piper process, for one voice and speed.
struct Piper {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    voice: String,
    speaker: String,
    speed: f32,
    dir: PathBuf,
}

impl Drop for Piper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Piper {
    fn start(s: &SpeechSettings) -> Result<Self> {
        let binary = piper_binary();
        if !binary.exists() {
            bail!("{} introuvable : lancez scripts/fetch-deps", binary.display());
        }
        let model = s.piper_model();
        if !model.exists() {
            bail!("voix {} introuvable dans {VOICES_DIR}", s.piper_voice);
        }
        let speaker = s.piper_speaker_id()?;
        let dir = std::env::temp_dir().join(format!("jarvis-piper-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut cmd = Command::new(&binary);
        crate::no_window(&mut cmd);
        cmd.arg("--model").arg(&model).arg("--output_dir").arg(&dir).arg("--length_scale").arg(format!("{:.3}", 1.0 / s.speed));
        if let Some(id) = speaker {
            cmd.arg("--speaker").arg(id.to_string());
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("starting {}", binary.display()))?;
        let stdin = child.stdin.take().context("piper stdin")?;
        let stdout = BufReader::new(child.stdout.take().context("piper stdout")?);
        Ok(Self { child, stdin, stdout, voice: s.piper_voice.clone(), speaker: s.piper_speaker.clone(), speed: s.speed, dir })
    }

    /// Synthesises one line; returns mono samples and their rate.
    fn synth(&mut self, text: &str) -> Result<(Vec<i16>, u32)> {
        writeln!(self.stdin, "{text}")?;
        self.stdin.flush()?;
        let mut path = String::new();
        if self.stdout.read_line(&mut path)? == 0 {
            bail!("piper s'est arrêté");
        }
        let path = PathBuf::from(path.trim());
        let mut reader = hound::WavReader::open(&path).with_context(|| format!("reading {}", path.display()))?;
        let spec = reader.spec();
        let samples: Vec<i16> = reader.samples::<i16>().collect::<Result<_, _>>()?;
        drop(reader);
        let _ = std::fs::remove_file(&path);
        let mono = samples.chunks(spec.channels.max(1) as usize).map(|f| f[0]).collect();
        Ok((mono, spec.sample_rate))
    }
}

fn say_piper(piper: &mut Option<Piper>, text: &str, s: &SpeechSettings) -> Result<()> {
    if piper.as_ref().is_some_and(|p| p.voice != s.piper_voice || p.speaker != s.piper_speaker || p.speed != s.speed) {
        *piper = None;
    }
    if piper.is_none() {
        *piper = Some(Piper::start(s)?);
    }
    let (samples, rate) = piper.as_mut().unwrap().synth(text)?;
    play(&samples, rate, s.volume)
}

// ---- System voice

fn say_system(text: &str, s: &SpeechSettings) -> Result<()> {
    if cfg!(windows) {
        // Text, voice and levels go through the environment: no quoting, no injection.
        let script = "Add-Type -AssemblyName System.Speech; \
            $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
            $v = $env:JARVIS_VOICE; \
            if ($v) { $s.SelectVoice($v) } else { \
              $fr = $s.GetInstalledVoices() | Where-Object { $_.VoiceInfo.Culture.Name -like ($env:JARVIS_CULTURE + '*') } | Select-Object -First 1; \
              if ($fr) { $s.SelectVoice($fr.VoiceInfo.Name) } }; \
            $s.Volume = [int]$env:JARVIS_VOLUME; $s.Rate = [int]$env:JARVIS_RATE; \
            $s.Speak($env:JARVIS_TEXT)";
        let voice = s.system_voice.split(" (").next().unwrap_or("").trim();
        let status = crate::no_window(&mut Command::new("powershell"))
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("JARVIS_TEXT", text)
            .env("JARVIS_VOICE", voice)
            .env("JARVIS_CULTURE", crate::i18n::reply_lang().culture())
            .env("JARVIS_VOLUME", format!("{}", (s.volume * 100.0).round() as i32))
            .env("JARVIS_RATE", format!("{}", ((s.speed - 1.0) * 10.0).round().clamp(-10.0, 10.0) as i32))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .context("starting powershell")?;
        if !status.status.success() {
            bail!("voix système : {}", String::from_utf8_lossy(&status.stderr).lines().next().unwrap_or("erreur"));
        }
        Ok(())
    } else {
        let mut cmd = Command::new("spd-say");
        cmd.args(["-w", "-l", "fr"])
            .arg("-r")
            .arg(format!("{}", ((s.speed - 1.0) * 100.0).round().clamp(-100.0, 100.0) as i32))
            .arg("-i")
            .arg(format!("{}", (s.volume * 200.0 - 100.0).round() as i32));
        if !s.system_voice.is_empty() {
            cmd.arg("-y").arg(&s.system_voice);
        }
        let status = cmd.arg("--").arg(text).status().context("spd-say (speech-dispatcher) not found")?;
        if !status.success() {
            bail!("spd-say failed ({status})");
        }
        Ok(())
    }
}

// ---- Playback

/// Plays mono samples on the default output device and returns when done.
pub fn play(samples: &[i16], rate: u32, volume: f32) -> Result<()> {
    let device = cpal::default_host().default_output_device().context("no audio output")?;
    let config = device.default_output_config().context("audio output config")?;
    let out_rate = config.sample_rate();
    let channels = config.channels() as usize;
    let mono = resample(samples, rate, out_rate as u32, volume);
    let total = mono.len();
    let mono = Arc::new(mono);
    let pos = Arc::new(AtomicUsize::new(0));
    let (done_tx, done_rx) = mpsc::channel::<()>();

    let err = |e| eprintln!("audio output error: {e}");
    let stream_config = config.config();
    macro_rules! stream {
        ($t:ty, $conv:expr) => {{
            let (mono, pos, done_tx) = (mono.clone(), pos.clone(), done_tx.clone());
            device.build_output_stream(
                stream_config,
                move |out: &mut [$t], _: &_| {
                    let mut i = pos.load(Ordering::Relaxed);
                    for frame in out.chunks_mut(channels.max(1)) {
                        let v = mono.get(i).copied().unwrap_or(0.0);
                        frame.fill($conv(v));
                        i += 1;
                    }
                    pos.store(i, Ordering::Relaxed);
                    if i >= mono.len() {
                        let _ = done_tx.send(());
                    }
                },
                err,
                None,
            )?
        }};
    }
    let stream = match config.sample_format() {
        SampleFormat::F32 => stream!(f32, |v: f32| v),
        SampleFormat::I16 => stream!(i16, |v: f32| (v * i16::MAX as f32) as i16),
        SampleFormat::U16 => stream!(u16, |v: f32| ((v + 1.0) * 0.5 * u16::MAX as f32) as u16),
        other => return Err(anyhow!("unsupported output sample format {other:?}")),
    };
    stream.play()?;
    let length = Duration::from_secs_f64(total as f64 / out_rate as f64);
    let _ = done_rx.recv_timeout(length + Duration::from_secs(2));
    // Let the device play its last buffer.
    std::thread::sleep(Duration::from_millis(120));
    Ok(())
}

/// Linear resampling to the device rate, as f32 in -1..1, scaled by `volume`.
fn resample(samples: &[i16], from: u32, to: u32, volume: f32) -> Vec<f32> {
    let gain = volume.clamp(0.0, 1.0) / i16::MAX as f32;
    if samples.is_empty() || from == 0 || to == 0 {
        return Vec::new();
    }
    let n = (samples.len() as u64 * to as u64 / from as u64) as usize;
    let step = from as f64 / to as f64;
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let j = x as usize;
            let frac = (x - j as f64) as f32;
            let a = samples[j.min(samples.len() - 1)] as f32;
            let b = samples[(j + 1).min(samples.len() - 1)] as f32;
            (a + (b - a) * frac) * gain
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_doubles_length_and_applies_volume() {
        let out = resample(&[0, i16::MAX, 0, i16::MAX], 1, 2, 0.5);
        assert_eq!(out.len(), 8);
        assert!((out[2] - 0.5).abs() < 1e-4);
        assert!((out[1] - 0.25).abs() < 1e-4);
    }

    #[test]
    fn settings_parse_with_defaults() {
        let s: SpeechSettings = toml::from_str("engine = \"system\"\nsay_ok = false").unwrap();
        assert_eq!(s.engine, Engine::System);
        assert!(!s.says("ok") && s.says("failed"));
        assert_eq!(s.piper_voice, "fr_FR-tom-medium");
        assert!(toml::from_str::<SpeechSettings>("volum = 1").is_err());
        assert_eq!(s.piper_speaker, "");
        assert_eq!(s.piper_speaker_id().unwrap(), None);
    }

    #[test]
    fn unknown_speaker_is_an_error() {
        let s = SpeechSettings { piper_voice: "no-such-voice".into(), piper_speaker: "pierre".into(), ..Default::default() };
        assert!(s.piper_speaker_id().is_err());
        assert!(piper_speakers("no-such-voice").is_empty());
    }
}
