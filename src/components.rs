//! Speech components that are not shipped with the app: the Vosk model, Piper and its voices.
//! They are downloaded on demand from their official sources into `third_party/` (relative
//! to the working folder, as `scripts/fetch-deps` does), with the curl and tar tools that
//! ship with Windows 10 and later.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::i18n::{tr, Lang};

// Same sources and versions as scripts/fetch-deps.ps1.
/// One downloadable component.
struct Spec {
    id: &'static str,
    /// The language it serves; `None`: both.
    lang: Option<Lang>,
    /// (French, English).
    label: (&'static str, &'static str),
    license: &'static str,
    /// Rough download size, for the progress bar.
    size: u64,
    /// Present once this path exists.
    check: &'static str,
    /// (url, where the download goes, unzip into this folder or keep the file).
    files: &'static [(&'static str, &'static str, Unzip)],
    need: Need,
    /// What happens without it, shown on the page (French, English).
    without: (&'static str, &'static str),
}

/// How much jarvis needs a component.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Need {
    /// Voice commands don't work without it.
    Required,
    /// Works without it, but worse (Windows' own voice).
    Recommended,
    Optional,
}

#[derive(Clone, Copy)]
enum Unzip {
    No,
    Into(&'static str),
}

const MB: u64 = 1024 * 1024;

static SPECS: &[Spec] = &[
    Spec {
        id: "model",
        lang: Some(Lang::Fr),
        label: ("Reconnaissance vocale : modèle Vosk français (small 0.22)", "Speech recognition: French Vosk model (small 0.22)"),
        license: "Apache-2.0",
        size: 41 * MB,
        check: "third_party/models/vosk-model-small-fr-0.22",
        files: &[("https://alphacephei.com/vosk/models/vosk-model-small-fr-0.22.zip", "third_party/model.zip", Unzip::Into("third_party/models"))],
        need: Need::Required,
        without: ("jarvis ne peut pas écouter le micro : seul le mode Texte fonctionne.", "jarvis can't listen to the microphone: only Text mode works."),
    },
    Spec {
        id: "piper",
        lang: None,
        label: ("Synthèse vocale : Piper (avec espeak-ng)", "Speech synthesis: Piper (with espeak-ng)"),
        license: "MIT ; espeak-ng : GPL-3.0",
        size: 22 * MB,
        check: "third_party/piper/piper.exe",
        files: &[(
            "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip",
            "third_party/piper.zip",
            Unzip::Into("third_party"),
        )],
        need: Need::Recommended,
        without: ("Jarvis parle avec la voix système de Windows (Hortense). Piper ne sert qu'avec au moins une voix.", "Jarvis speaks with the Windows system voice. Piper needs at least one voice."),
    },
    Spec {
        id: "voice-siwis",
        lang: Some(Lang::Fr),
        label: ("Voix Siwis (femme)", "Siwis voice (female)"),
        license: "CC-BY-4.0",
        size: 63 * MB,
        check: "third_party/piper-voices/fr_FR-siwis-medium.onnx.json",
        files: &[
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/siwis/medium/fr_FR-siwis-medium.onnx", "third_party/piper-voices/fr_FR-siwis-medium.onnx", Unzip::No),
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/siwis/medium/fr_FR-siwis-medium.onnx.json", "third_party/piper-voices/fr_FR-siwis-medium.onnx.json", Unzip::No),
        ],
        need: Need::Recommended,
        without: ("avec Piper, il faut au moins une voix ; sinon la voix de Windows prend le relais.", "Piper needs at least one voice; otherwise the Windows voice takes over."),
    },
    Spec {
        id: "voice-tom",
        lang: Some(Lang::Fr),
        label: ("Voix Tom (homme)", "Tom voice (male)"),
        license: "AGPL-3.0",
        size: 63 * MB,
        check: "third_party/piper-voices/fr_FR-tom-medium.onnx.json",
        files: &[
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/tom/medium/fr_FR-tom-medium.onnx", "third_party/piper-voices/fr_FR-tom-medium.onnx", Unzip::No),
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/tom/medium/fr_FR-tom-medium.onnx.json", "third_party/piper-voices/fr_FR-tom-medium.onnx.json", Unzip::No),
        ],
        need: Need::Optional,
        without: ("une autre voix suffit.", "another voice is enough."),
    },
    Spec {
        id: "voice-upmc",
        lang: Some(Lang::Fr),
        label: ("Voix UPMC (Jessica et Pierre)", "UPMC voice (Jessica and Pierre)"),
        license: "CC-BY-SA-4.0",
        size: 77 * MB,
        check: "third_party/piper-voices/fr_FR-upmc-medium.onnx.json",
        files: &[
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/upmc/medium/fr_FR-upmc-medium.onnx", "third_party/piper-voices/fr_FR-upmc-medium.onnx", Unzip::No),
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/upmc/medium/fr_FR-upmc-medium.onnx.json", "third_party/piper-voices/fr_FR-upmc-medium.onnx.json", Unzip::No),
        ],
        need: Need::Optional,
        without: ("une autre voix suffit.", "another voice is enough."),
    },
    Spec {
        id: "model-en",
        lang: Some(Lang::En),
        label: ("Reconnaissance vocale : modèle Vosk anglais (small en-us 0.15)", "Speech recognition: English Vosk model (small en-us 0.15)"),
        license: "Apache-2.0",
        size: 40 * MB,
        check: "third_party/models/vosk-model-small-en-us-0.15",
        files: &[("https://alphacephei.com/vosk/models/vosk-model-small-en-us-0.15.zip", "third_party/model-en.zip", Unzip::Into("third_party/models"))],
        need: Need::Required,
        without: ("jarvis ne peut pas écouter le micro : seul le mode Texte fonctionne.", "jarvis can't listen to the microphone: only Text mode works."),
    },
    Spec {
        id: "voice-northern",
        lang: Some(Lang::En),
        label: ("Voix Northern English (homme, britannique)", "Northern English voice (male, British)"),
        license: "CC-BY-SA-4.0",
        size: 61 * MB,
        check: "third_party/piper-voices/en_GB-northern_english_male-medium.onnx.json",
        files: &[
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/northern_english_male/medium/en_GB-northern_english_male-medium.onnx", "third_party/piper-voices/en_GB-northern_english_male-medium.onnx", Unzip::No),
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/northern_english_male/medium/en_GB-northern_english_male-medium.onnx.json", "third_party/piper-voices/en_GB-northern_english_male-medium.onnx.json", Unzip::No),
        ],
        need: Need::Recommended,
        without: ("avec Piper, il faut au moins une voix ; sinon la voix de Windows prend le relais.", "Piper needs at least one voice; otherwise the Windows voice takes over."),
    },
    Spec {
        id: "voice-cori",
        lang: Some(Lang::En),
        label: ("Voix Cori (femme, britannique)", "Cori voice (female, British)"),
        license: "Domaine public",
        size: 61 * MB,
        check: "third_party/piper-voices/en_GB-cori-medium.onnx.json",
        files: &[
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/cori/medium/en_GB-cori-medium.onnx", "third_party/piper-voices/en_GB-cori-medium.onnx", Unzip::No),
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/cori/medium/en_GB-cori-medium.onnx.json", "third_party/piper-voices/en_GB-cori-medium.onnx.json", Unzip::No),
        ],
        need: Need::Optional,
        without: ("une autre voix suffit.", "another voice is enough."),
    },
];

#[derive(Clone, Default)]
struct Job {
    running: bool,
    error: Option<String>,
    /// The file being downloaded, for its size on disk.
    current: Option<PathBuf>,
    done: u64,
}

fn jobs() -> &'static Mutex<HashMap<&'static str, Job>> {
    static JOBS: OnceLock<Mutex<HashMap<&'static str, Job>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

/// What the page shows for one component.
#[derive(Serialize)]
pub struct Component {
    pub id: &'static str,
    pub label: &'static str,
    pub license: &'static str,
    pub size: u64,
    pub need: Need,
    pub without: &'static str,
    pub installed: bool,
    pub installing: bool,
    /// Bytes received so far, while installing.
    pub received: u64,
    pub error: Option<String>,
}

pub fn list() -> Vec<Component> {
    let jobs = jobs().lock().unwrap();
    let lang = crate::i18n::lang();
    SPECS
        .iter()
        .filter(|s| s.lang.is_none_or(|l| l == lang))
        .map(|s| {
            let job = jobs.get(s.id).cloned().unwrap_or_default();
            let partial = job.current.as_deref().and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
            Component {
                id: s.id,
                label: tr(s.label.0, s.label.1),
                license: s.license,
                size: s.size,
                need: s.need,
                without: tr(s.without.0, s.without.1),
                installed: Path::new(s.check).exists(),
                installing: job.running,
                received: job.done + partial,
                error: job.error,
            }
        })
        .collect()
}

/// Starts downloading `id` in the background. Errors if unknown or already running.
pub fn install(id: &str) -> Result<()> {
    let spec = SPECS.iter().find(|s| s.id == id).with_context(|| format!("composant inconnu : {id}"))?;
    {
        let mut jobs = jobs().lock().unwrap();
        let job = jobs.entry(spec.id).or_default();
        if job.running {
            bail!("{} : {}", tr(spec.label.0, spec.label.1), tr("téléchargement déjà en cours", "already downloading"));
        }
        *job = Job { running: true, ..Job::default() };
    }
    std::thread::spawn(move || {
        let result = run(spec);
        let mut jobs = jobs().lock().unwrap();
        let job = jobs.entry(spec.id).or_default();
        job.running = false;
        job.current = None;
        job.error = result.err().map(|e| format!("{e:#}"));
    });
    Ok(())
}

fn run(spec: &Spec) -> Result<()> {
    for &(url, dest, unzip) in spec.files {
        let dest = PathBuf::from(dest);
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let part = dest.with_extension("part");
        jobs().lock().unwrap().get_mut(spec.id).unwrap().current = Some(part.clone());
        tool("curl.exe", &["-L", "-f", "-s", "-S", "--retry", "2", "-o", &part.to_string_lossy(), url])
            .with_context(|| format!("{} {url}", tr("téléchargement de", "downloading")))?;
        let got = part.metadata().map_or(0, |m| m.len());
        {
            let mut jobs = jobs().lock().unwrap();
            let job = jobs.get_mut(spec.id).unwrap();
            job.current = None;
            job.done += got;
        }
        match unzip {
            Unzip::No => std::fs::rename(&part, &dest)?,
            Unzip::Into(dir) => {
                std::fs::create_dir_all(dir)?;
                let r = tool("tar.exe", &["-xf", &part.to_string_lossy(), "-C", dir]).context(tr("décompression", "unzipping"));
                let _ = std::fs::remove_file(&part);
                r?;
            }
        }
    }
    if !Path::new(spec.check).exists() {
        bail!("{} {}", spec.check, tr("introuvable après l'installation", "missing after installing"));
    }
    Ok(())
}

fn tool(exe: &str, args: &[&str]) -> Result<()> {
    let out = crate::no_window(std::process::Command::new(exe).args(args))
        .output()
        .with_context(|| format!("{exe} introuvable"))?;
    if !out.status.success() {
        bail!("{exe} : {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}
