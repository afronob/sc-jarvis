//! Voice command table: loads commands.toml, builds the Vosk grammar, matches phrases.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct CommandTable {
    #[serde(default = "default_confidence")]
    pub min_confidence: f32,
    #[serde(rename = "command")]
    pub commands: Vec<Command>,
}

#[derive(Debug, Deserialize)]
pub struct Command {
    pub phrases: Vec<String>,
    pub action: String,
    pub hold_ms: Option<u32>,
}

fn default_confidence() -> f32 {
    0.6
}

/// Lowercases and collapses whitespace, so typed and recognised text compare equal.
pub fn normalize(text: &str) -> String {
    text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

impl CommandTable {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))?;
        let mut table: CommandTable =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        for command in &mut table.commands {
            for phrase in &mut command.phrases {
                *phrase = normalize(phrase);
            }
        }
        table.check()?;
        Ok(table)
    }

    fn check(&self) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for command in &self.commands {
            if command.phrases.is_empty() {
                bail!("command {} has no phrase", command.action);
            }
            for phrase in &command.phrases {
                if phrase.contains('"') {
                    bail!("phrase {phrase:?} contains a double quote");
                }
                if !seen.insert(phrase.as_str()) {
                    bail!("phrase {phrase:?} is used by two commands");
                }
            }
        }
        Ok(())
    }

    /// The Vosk grammar: every phrase, plus `[unk]` so other speech is rejected
    /// instead of being forced onto the closest command.
    pub fn grammar(&self) -> Vec<String> {
        let mut grammar: Vec<String> =
            self.commands.iter().flat_map(|c| c.phrases.iter().cloned()).collect();
        grammar.push("[unk]".to_owned());
        grammar
    }

    /// The command whose phrase is exactly `text`, after normalisation.
    pub fn find(&self, text: &str) -> Option<&Command> {
        let text = normalize(text);
        self.commands.iter().find(|c| c.phrases.contains(&text))
    }
}

/// Drops `[unk]` words at the start and end of a recognised text: unrelated speech
/// just before or after a command ("euh… boucliers avant"). Returns `None` if an
/// `[unk]` remains inside, or if nothing else is left.
pub fn trim_unknown(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let start = words.iter().position(|w| *w != "[unk]")?;
    let end = words.iter().rposition(|w| *w != "[unk]")?;
    let core = &words[start..=end];
    if core.contains(&"[unk]") {
        return None;
    }
    Some(core.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> CommandTable {
        let mut t: CommandTable = toml::from_str(
            r#"
            [[command]]
            phrases = ["Sortir   le train"]
            action = "v_toggle_landing_system"
            "#,
        )
        .unwrap();
        for c in &mut t.commands {
            for p in &mut c.phrases {
                *p = normalize(p);
            }
        }
        t
    }

    #[test]
    fn matches_after_normalisation() {
        let t = table();
        assert_eq!(t.find("  sortir LE train ").unwrap().action, "v_toggle_landing_system");
        assert!(t.find("sortir le train [unk]").is_none());
        assert_eq!(t.min_confidence, 0.6);
    }

    #[test]
    fn trims_unknown_only_at_the_edges() {
        assert_eq!(trim_unknown("[unk] mode quantique [unk]").as_deref(), Some("mode quantique"));
        assert_eq!(trim_unknown("ping").as_deref(), Some("ping"));
        assert_eq!(trim_unknown("sortir [unk] train"), None);
        assert_eq!(trim_unknown("[unk] [unk]"), None);
    }

    #[test]
    fn grammar_ends_with_unk() {
        assert_eq!(table().grammar(), vec!["sortir le train", "[unk]"]);
    }
}
