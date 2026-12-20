//! The game's own names and descriptions for its actions, read from the player's install:
//! `defaultProfile.xml` gives each action its label keys (`UILabel`, `UIDescription`), and the
//! language's `global.ini` gives the text. Nothing from the game is stored in this repository.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

const PROFILE: &str = r"Data\Libs\Config\defaultProfile.xml";

/// The game's localisation folder for a Jarvis language.
pub fn locale_dir(lang: &str) -> &'static str {
    match lang {
        "en" => "english",
        _ => "french_(france)",
    }
}

/// One action, as the game's key binding screen names it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The action map's name in the game (its group in the key bindings), e.g. "Vol - Train".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
}

/// Action name -> its label in `lang` ("fr" or "en"), read from `archive` (Data.p4k).
pub fn read(archive: &Path, lang: &str) -> Result<HashMap<String, Label>> {
    let ini_path = format!(r"Data\Localization\{}\global.ini", locale_dir(lang));
    let mut files = crate::p4k::read_files(archive, &[PROFILE, &ini_path])?.into_iter();
    let profile = files.next().flatten().context("defaultProfile.xml isn't in the archive")?;
    let ini = files.next().flatten().with_context(|| format!("{ini_path} isn't in the archive"))?;
    let texts = parse_ini(&String::from_utf8_lossy(&ini));
    let text = |key: &str| -> String {
        let key = key.trim().trim_start_matches('@').to_lowercase();
        texts.get(&key).cloned().unwrap_or_default()
    };

    let xml = CryXml::parse(&profile)?;
    let mut out = HashMap::new();
    for (i, node) in xml.nodes.iter().enumerate() {
        if xml.str(node.name) != "action" {
            continue;
        }
        let attrs = xml.attrs(i);
        let Some(name) = attrs.get("name") else { continue };
        let group = xml
            .parent(i)
            .map(|p| xml.attrs(p))
            .and_then(|a| a.get("UILabel").map(|k| text(k)))
            .unwrap_or_default();
        let label = attrs.get("UILabel").map(|k| text(k)).unwrap_or_default();
        if label.is_empty() {
            continue;
        }
        let description = attrs.get("UIDescription").map(|k| text(k)).unwrap_or_default();
        // An action bound in several maps keeps its first one (ships before ground vehicles).
        out.entry((*name).to_owned()).or_insert(Label { label, description, group });
    }
    Ok(out)
}

/// Labels in `lang`, completed from English where the game's translation lacks an action.
pub fn read_with_fallback(archive: &Path, lang: &str) -> Result<HashMap<String, Label>> {
    let mut labels = read(archive, lang)?;
    if lang != "en" {
        for (k, v) in read(archive, "en")? {
            labels.entry(k).or_insert(v);
        }
    }
    Ok(labels)
}

/// `key=value` lines; keys lowercase, without the `,P` some keys carry.
fn parse_ini(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.trim_start_matches('\u{feff}').split_once('=')?;
            let k = k.split(',').next()?.trim().to_lowercase();
            Some((k, clean(v)))
        })
        .collect()
}

/// Drops the game's markup (`<EM4>…</EM4>`, `\n`) from a text.
fn clean(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut in_tag = false;
    for c in v.replace("\\n", " ").chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// CryEngine binary XML: a node table, an attribute table and a string table.
struct CryXml<'a> {
    nodes: Vec<Node>,
    attributes: Vec<(u32, u32)>,
    strings: &'a [u8],
}

struct Node {
    name: u32,
    attr_count: u16,
    parent: i32,
    first_attr: i32,
}

impl<'a> CryXml<'a> {
    fn parse(b: &'a [u8]) -> Result<Self> {
        if b.len() < 44 || &b[..8] != b"CryXmlB\0" {
            bail!("not a CryXmlB file");
        }
        let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
        let (node_pos, node_count, attr_pos, attr_count, str_pos, str_size) = (u(12), u(16), u(20), u(24), u(36), u(40));
        if node_pos + node_count * 28 > b.len() || attr_pos + attr_count * 8 > b.len() || str_pos + str_size > b.len() {
            bail!("damaged CryXmlB file");
        }
        let nodes = (0..node_count)
            .map(|n| {
                let o = node_pos + n * 28;
                Node {
                    name: u(o) as u32,
                    attr_count: u16::from_le_bytes([b[o + 8], b[o + 9]]),
                    parent: u(o + 12) as i32,
                    first_attr: u(o + 16) as i32,
                }
            })
            .collect();
        let attributes = (0..attr_count).map(|a| (u(attr_pos + a * 8) as u32, u(attr_pos + a * 8 + 4) as u32)).collect();
        Ok(Self { nodes, attributes, strings: &b[str_pos..str_pos + str_size] })
    }

    fn str(&self, offset: u32) -> &'a str {
        let rest = self.strings.get(offset as usize..).unwrap_or_default();
        let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
        std::str::from_utf8(&rest[..end]).unwrap_or_default()
    }

    fn attrs(&self, node: usize) -> HashMap<&'a str, &'a str> {
        let n = &self.nodes[node];
        let start = n.first_attr.max(0) as usize;
        self.attributes
            .get(start..start + n.attr_count as usize)
            .unwrap_or_default()
            .iter()
            .map(|&(k, v)| (self.str(k), self.str(v)))
            .collect()
    }

    fn parent(&self, node: usize) -> Option<usize> {
        usize::try_from(self.nodes[node].parent).ok().filter(|&p| p < self.nodes.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_keys_and_markup() {
        let m = parse_ini("\u{feff}ui_CIGearToggle=Train d'atterrissage\r\nui_x,P=<EM4>Gras</EM4>\\nsuite\r\n");
        assert_eq!(m["ui_cigeartoggle"], "Train d'atterrissage");
        assert_eq!(m["ui_x"], "Gras suite");
    }
}
