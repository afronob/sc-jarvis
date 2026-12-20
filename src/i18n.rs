//! Jarvis's language: French or English. One setting (`lang` in commands.toml) picks the speech
//! model, the voice, the spoken reasons, the game's labels and the admin page's language.

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

/// New installs start in English (the app writes the English defaults); a config without
/// `lang` predates the setting and is French.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Fr,
    En,
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// Sets the language for this process (jarvis at start, the admin page on each load and save).
pub fn set(lang: Lang) {
    LANG.store(lang as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == Lang::En as u8 { Lang::En } else { Lang::Fr }
}

/// The text in the current language.
pub fn tr<'a>(fr: &'a str, en: &'a str) -> &'a str {
    match lang() {
        Lang::Fr => fr,
        Lang::En => en,
    }
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Fr => "fr",
            Lang::En => "en",
        }
    }

    /// The Vosk model folder under third_party/models.
    pub fn vosk_model(self) -> &'static str {
        match self {
            Lang::Fr => "vosk-model-small-fr-0.22",
            Lang::En => "vosk-model-small-en-us-0.15",
        }
    }

    /// The Piper voice used when the configured one isn't in this language.
    pub fn default_voice(self) -> &'static str {
        match self {
            Lang::Fr => "fr_FR-siwis-medium",
            Lang::En => "en_GB-northern_english_male-medium",
        }
    }

    /// Prefix of the Piper voices of this language ("fr_", "en_").
    pub fn voice_prefix(self) -> &'static str {
        match self {
            Lang::Fr => "fr_",
            Lang::En => "en_",
        }
    }

    /// The default config of this language (workflows, replies, voice).
    pub fn default_config(self) -> &'static str {
        match self {
            Lang::Fr => include_str!("../defaults/commands.fr.toml"),
            Lang::En => include_str!("../defaults/commands.en.toml"),
        }
    }

    pub fn other(self) -> Lang {
        match self {
            Lang::Fr => Lang::En,
            Lang::En => Lang::Fr,
        }
    }

    /// Windows culture prefix of the system voices ("fr", "en").
    pub fn culture(self) -> &'static str {
        self.code()
    }
}
