//! Voice command table: loads commands.toml, builds the Vosk grammar, matches phrases.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::flow::Flow;
use crate::speech::SpeechSettings;
use crate::state::When;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CommandTable {
    #[serde(default = "default_confidence")]
    pub min_confidence: f32,
    /// Default replies, for commands that don't set their own.
    #[serde(default, skip_serializing_if = "Replies::is_empty")]
    pub replies: Replies,
    /// fr or en: speech model (the commands' language), game labels and admin page.
    #[serde(default)]
    pub lang: crate::i18n::Lang,
    /// fr or en: the language Jarvis answers in (voice, built-in replies, spoken reasons).
    /// Unset: `lang`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_lang: Option<crate::i18n::Lang>,
    /// Jarvis's voice.
    #[serde(default)]
    pub speech: SpeechSettings,
    /// Microphone and push-to-talk.
    #[serde(default, skip_serializing_if = "crate::voice::VoiceSettings::is_default")]
    pub voice: crate::voice::VoiceSettings,
    #[serde(rename = "command", default)]
    pub commands: Vec<Command>,
    /// Workflows: several steps per phrase (see [`crate::flow`]).
    #[serde(rename = "flow", default, skip_serializing_if = "Vec::is_empty")]
    pub flows: Vec<Flow>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Command {
    pub phrases: Vec<String>,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<u32>,
    /// Flight state the command needs; it is skipped otherwise.
    #[serde(default, skip_serializing_if = "When::is_empty")]
    pub when: When,
    /// Replies for this command; an empty list falls back to the table's.
    #[serde(default, skip_serializing_if = "Replies::is_empty")]
    pub replies: Replies,
}

/// What Jarvis can answer, per outcome. One reply is picked at random.
/// Placeholders: `{phrase}`, `{action}`, `{reason}`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Replies {
    /// The game ran the action.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ok: Vec<String>,
    /// The `when` condition didn't hold: nothing was sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    /// The game refused the action, or isn't reachable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<String>,
}

impl Replies {
    pub fn is_empty(&self) -> bool {
        self.ok.is_empty() && self.skipped.is_empty() && self.failed.is_empty()
    }

    fn tidy(&mut self) {
        for list in [&mut self.ok, &mut self.skipped, &mut self.failed] {
            list.iter_mut().for_each(|r| *r = r.trim().to_owned());
            list.retain(|r| !r.is_empty());
        }
    }
}

/// Comment written at the top of commands.toml on save (the admin page rewrites the file).
const SAVE_HEADER: &str = "# Voice commands: each phrase the player says maps to one game action.
# Edited by jarvis-admin; comments other than this header are not kept.
#
# - `lang`: fr or en (speech model, game labels, admin page). Phrases are lowercase words of
#   that language that the Vosk model knows.
# - `reply_lang` (optional): fr or en, the language Jarvis answers in; `lang` when unset.
# - `action` must be an id from `list-actions` (the game's allowlist).
# - `hold_ms` (optional) holds the action; only for actions listed as holdable.
# - `when` (optional) runs the command only in that flight state, e.g. { gear = \"retracted\" }.
#   Keys: gear, vtol, transformation (retracted | deploying | deployed | retracting),
#   landed, lights (true | false), master_mode (nav | scm | stealth).
# - `replies` (optional) what Jarvis answers: ok, skipped, failed. Placeholders {phrase},
#   {action}, {reason}. A command without its own replies uses the top-level [replies].
# - [[flow]] workflows: phrases, start, and [flow.nodes.<id>] steps of type if, action,
#   wait, wait_state, say, reply. See src/flow.rs.
# - [speech] Jarvis's voice: engine auto | piper | system, piper_voice (file name in
#   third_party/piper-voices), piper_speaker (multi-speaker voices, e.g. \"pierre\"), volume 0..1, speed 0.5..2, and say_ok / say_skipped / say_failed.

";

fn default_confidence() -> f32 {
    0.6
}

/// Lowercases and collapses whitespace, so typed and recognised text compare equal.
pub fn normalize(text: &str) -> String {
    text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

impl CommandTable {
    /// The language Jarvis answers in.
    pub fn reply_lang(&self) -> crate::i18n::Lang {
        self.reply_lang.unwrap_or(self.lang)
    }

    /// Puts in `to` the replies and default workflows' texts that are another language's
    /// defaults (after a change of language). Texts the user wrote are kept.
    pub fn localize_default_texts(&mut self, to: crate::i18n::Lang) -> Result<()> {
        use crate::flow::Node;
        use crate::i18n::Lang;
        fn text(node: &Node) -> Option<&Vec<String>> {
            match node {
                Node::Say { text, .. } | Node::Reply { text, .. } => Some(text),
                _ => None,
            }
        }
        let defaults = |l: Lang| -> Result<CommandTable> { toml::from_str::<CommandTable>(l.default_config())?.normalized() };
        let target = defaults(to)?;
        let others = [Lang::Fr, Lang::En].into_iter().filter(|&l| l != to).map(defaults).collect::<Result<Vec<_>>>()?;
        if self.replies.is_empty() || others.iter().any(|o| o.replies == self.replies) {
            self.replies = target.replies.clone();
        }
        let default_text = |table: &CommandTable, flow: &str, id: &str| -> Option<Vec<String>> {
            table.flows.iter().find(|f| f.name == flow).and_then(|f| f.nodes.get(id)).and_then(text).filter(|t| !t.is_empty()).cloned()
        };
        for flow in &mut self.flows {
            let name = flow.name.clone();
            for (id, node) in &mut flow.nodes {
                let (Node::Say { text, .. } | Node::Reply { text, .. }) = node else { continue };
                let Some(new) = default_text(&target, &name, id) else { continue };
                if others.iter().any(|o| default_text(o, &name, id).as_ref() == Some(text)) {
                    *text = new;
                }
            }
        }
        Ok(())
    }

    /// Swaps a voice of another language than the replies' for the reply language's default.
    pub fn fit_voice(&mut self) {
        let lang = self.reply_lang();
        if !self.speech.piper_voice.starts_with(lang.voice_prefix()) {
            self.speech.piper_voice = lang.default_voice().into();
            self.speech.piper_speaker.clear();
            self.speech.system_voice.clear();
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))?;
        let table: CommandTable =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        table.normalized()
    }

    /// Normalises every phrase, drops empty ones, and checks the table.
    pub fn normalized(mut self) -> Result<Self> {
        self.replies.tidy();
        for command in &mut self.commands {
            command.replies.tidy();
            command.action = command.action.trim().to_owned();
            command.phrases = command.phrases.iter().map(|p| normalize(p)).filter(|p| !p.is_empty()).collect();
        }
        self.flows.iter_mut().for_each(Flow::normalize);
        self.check()?;
        Ok(self)
    }

    /// Writes the table as TOML, through a temporary file so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> Result<()> {
        let body = toml::to_string(self).context("serialising commands")?;
        let text = format!("{SAVE_HEADER}{body}");
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }

    fn check(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.min_confidence) {
            bail!("min_confidence must be between 0 and 1");
        }
        self.speech.check()?;
        let mut seen = std::collections::HashSet::new();
        for command in &self.commands {
            if command.action.is_empty() {
                bail!("a command has no action");
            }
            if command.phrases.is_empty() {
                bail!("command {} has no phrase", command.action);
            }
            command.when.validate().map_err(|e| anyhow::anyhow!("command {}: {e}", command.action))?;
            for phrase in &command.phrases {
                if phrase.contains('"') {
                    bail!("phrase {phrase:?} contains a double quote");
                }
                if !seen.insert(phrase.as_str()) {
                    bail!("phrase {phrase:?} is used by two commands");
                }
            }
        }
        for flow in &self.flows {
            flow.check()?;
            for phrase in &flow.phrases {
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
        let mut grammar: Vec<String> = self
            .commands
            .iter()
            .flat_map(|c| c.phrases.iter())
            .chain(self.flows.iter().flat_map(|f| f.phrases.iter()))
            .cloned()
            .collect();
        grammar.push("[unk]".to_owned());
        grammar
    }

    /// The command whose phrase is exactly `text`, after normalisation.
    pub fn find(&self, text: &str) -> Option<&Command> {
        let text = normalize(text);
        self.commands.iter().find(|c| c.phrases.contains(&text))
    }

    /// Every command as a workflow, then the workflows: what jarvis runs.
    pub fn all_flows(&self) -> Vec<Flow> {
        self.commands.iter().map(Flow::from).chain(self.flows.iter().cloned()).collect()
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
    fn localizes_only_default_texts() {
        use crate::flow::Node;
        use crate::i18n::Lang;
        let mut t: CommandTable = toml::from_str::<CommandTable>(Lang::Fr.default_config()).unwrap().normalized().unwrap();
        // A text the user wrote stays as it is.
        let Some(Node::Reply { text, .. }) = t.flows[1].nodes.get_mut("ok") else { panic!("no reply node") };
        *text = vec!["Train rentré, chef.".into()];
        t.reply_lang = Some(Lang::En);
        t.localize_default_texts(t.reply_lang()).unwrap();
        t.fit_voice();
        let en: CommandTable = toml::from_str::<CommandTable>(Lang::En.default_config()).unwrap().normalized().unwrap();
        assert_eq!(t.replies, en.replies);
        assert_eq!(t.flows[0].nodes["ok"], en.flows[0].nodes["ok"]);
        assert!(matches!(&t.flows[1].nodes["ok"], Node::Reply { text, .. } if text == &vec!["Train rentré, chef.".to_owned()]));
        assert!(t.speech.piper_voice.starts_with("en_"));
        // The phrases stay in French.
        assert_eq!(t.flows[0].phrases, vec!["sort le train"]);
    }

    #[test]
    fn grammar_ends_with_unk() {
        assert_eq!(table().grammar(), vec!["sortir le train", "[unk]"]);
    }
}
