//! Jarvis's language: French or English. `lang` in commands.toml picks the speech model (the
//! language of the commands), the game's labels and the admin page's language. `reply_lang`
//! (optional, `lang` when unset) picks the language Jarvis answers in: the voice, the built-in
//! replies and the spoken reasons.

use std::cell::Cell;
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
static REPLY: AtomicU8 = AtomicU8::new(0);

thread_local! {
    /// Inside [`speaking`]: [`lang`] and [`tr`] give the reply language.
    static SPEAKING: Cell<bool> = const { Cell::new(false) };
}

fn load(cell: &AtomicU8) -> Lang {
    if cell.load(Ordering::Relaxed) == Lang::En as u8 { Lang::En } else { Lang::Fr }
}

/// Sets the language for this process (jarvis at start, the admin page on each load and save).
pub fn set(lang: Lang) {
    LANG.store(lang as u8, Ordering::Relaxed);
}

/// Sets the language Jarvis answers in for this process.
pub fn set_reply(lang: Lang) {
    REPLY.store(lang as u8, Ordering::Relaxed);
}

/// The interface's language, or the reply language inside [`speaking`].
pub fn lang() -> Lang {
    if SPEAKING.with(Cell::get) { load(&REPLY) } else { load(&LANG) }
}

/// The language Jarvis answers in.
pub fn reply_lang() -> Lang {
    load(&REPLY)
}

/// Runs `f` with [`lang`] and [`tr`] in the reply language: for text that Jarvis says.
pub fn speaking<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SPEAKING.with(|s| s.set(self.0));
        }
    }
    let _restore = Restore(SPEAKING.with(|s| s.replace(true)));
    f()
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

#[cfg(test)]
mod tests {
    use super::*;

    // The process-wide languages stay at their default (French) for the other tests running
    // in parallel: only the thread's speaking flag is tested here.
    #[test]
    fn speaking_is_scoped_to_the_closure() {
        assert!(!SPEAKING.with(Cell::get));
        speaking(|| {
            assert!(SPEAKING.with(Cell::get));
            speaking(|| assert_eq!(lang(), reply_lang()));
            assert!(SPEAKING.with(Cell::get));
        });
        assert!(!SPEAKING.with(Cell::get));
        let _ = std::panic::catch_unwind(|| speaking(|| panic!("boom")));
        assert!(!SPEAKING.with(Cell::get));
    }
}
