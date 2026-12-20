//! Speech components that are not shipped with the app: the Vosk model, Piper and its voices.
//! They are downloaded on demand from their official sources into `third_party/` (relative
//! to the working folder, as `scripts/fetch-deps` does), with the curl and tar tools that
//! ship with Windows 10 and later.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{bail, Context, Result};
use serde::Serialize;

// Same sources and versions as scripts/fetch-deps.ps1.
/// One downloadable component.
struct Spec {
    id: &'static str,
    label: &'static str,
    license: &'static str,
    /// Rough download size, for the progress bar.
    size: u64,
    /// Present once this path exists.
    check: &'static str,
    /// (url, where the download goes, unzip into this folder or keep the file).
    files: &'static [(&'static str, &'static str, Unzip)],
    need: Need,
    /// What happens without it, shown on the page.
    without: &'static str,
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
        label: "Reconnaissance vocale : modèle Vosk français (small 0.22)",
        license: "Apache-2.0",
        size: 41 * MB,
        check: "third_party/models/vosk-model-small-fr-0.22",
        files: &[("https://alphacephei.com/vosk/models/vosk-model-small-fr-0.22.zip", "third_party/model.zip", Unzip::Into("third_party/models"))],
        need: Need::Required,
        without: "jarvis ne peut pas écouter le micro : seul le mode Texte fonctionne.",
    },
    Spec {
        id: "piper",
        label: "Synthèse vocale : Piper (avec espeak-ng)",
        license: "MIT ; espeak-ng : GPL-3.0",
        size: 22 * MB,
        check: "third_party/piper/piper.exe",
        files: &[(
            "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip",
            "third_party/piper.zip",
            Unzip::Into("third_party"),
        )],
        need: Need::Recommended,
        without: "Jarvis parle avec la voix système de Windows (Hortense). Piper ne sert qu'avec au moins une voix.",
    },
    Spec {
        id: "voice-siwis",
        label: "Voix Siwis (femme)",
        license: "CC-BY-4.0",
        size: 63 * MB,
        check: "third_party/piper-voices/fr_FR-siwis-medium.onnx.json",
        files: &[
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/siwis/medium/fr_FR-siwis-medium.onnx", "third_party/piper-voices/fr_FR-siwis-medium.onnx", Unzip::No),
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/siwis/medium/fr_FR-siwis-medium.onnx.json", "third_party/piper-voices/fr_FR-siwis-medium.onnx.json", Unzip::No),
        ],
        need: Need::Recommended,
        without: "avec Piper, il faut au moins une voix ; sinon la voix de Windows prend le relais.",
    },
    Spec {
        id: "voice-tom",
        label: "Voix Tom (homme)",
        license: "AGPL-3.0",
        size: 63 * MB,
        check: "third_party/piper-voices/fr_FR-tom-medium.onnx.json",
        files: &[
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/tom/medium/fr_FR-tom-medium.onnx", "third_party/piper-voices/fr_FR-tom-medium.onnx", Unzip::No),
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/tom/medium/fr_FR-tom-medium.onnx.json", "third_party/piper-voices/fr_FR-tom-medium.onnx.json", Unzip::No),
        ],
        need: Need::Optional,
        without: "une autre voix suffit.",
    },
    Spec {
        id: "voice-upmc",
        label: "Voix UPMC (Jessica et Pierre)",
        license: "CC-BY-SA-4.0",
        size: 77 * MB,
        check: "third_party/piper-voices/fr_FR-upmc-medium.onnx.json",
        files: &[
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/upmc/medium/fr_FR-upmc-medium.onnx", "third_party/piper-voices/fr_FR-upmc-medium.onnx", Unzip::No),
            ("https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR/upmc/medium/fr_FR-upmc-medium.onnx.json", "third_party/piper-voices/fr_FR-upmc-medium.onnx.json", Unzip::No),
        ],
        need: Need::Optional,
        without: "une autre voix suffit.",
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
    SPECS
        .iter()
        .map(|s| {
            let job = jobs.get(s.id).cloned().unwrap_or_default();
            let partial = job.current.as_deref().and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
            Component {
                id: s.id,
                label: s.label,
                license: s.license,
                size: s.size,
                need: s.need,
                without: s.without,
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
            bail!("{} : téléchargement déjà en cours", spec.label);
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
            .with_context(|| format!("téléchargement de {url}"))?;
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
                let r = tool("tar.exe", &["-xf", &part.to_string_lossy(), "-C", dir]).context("décompression");
                let _ = std::fs::remove_file(&part);
                r?;
            }
        }
    }
    if !Path::new(spec.check).exists() {
        bail!("{} introuvable après l'installation", spec.check);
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
