//! Colour themes. Built-in themes are embedded TOML in the same format users write their own in.

use crate::config::ConfigPaths;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const BUILTIN: [&str; 6] = [
    include_str!("../themes/ember.toml"),
    include_str!("../themes/winter.toml"),
    include_str!("../themes/velo.toml"),
    include_str!("../themes/midnight.toml"),
    include_str!("../themes/paper.toml"),
    include_str!("../themes/minimal.toml"),
];
const FALLBACK_ID: &str = "ember";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parses `#RRGGBB`; the leading `#` is optional.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.trim();
        let digits = hex.strip_prefix('#').unwrap_or(hex);
        if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
        Some(Self { r, g, b })
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

impl Serialize for RgbColor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for RgbColor {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let hex = String::deserialize(deserializer)?;
        Self::from_hex(&hex)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid hex colour: {hex}")))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ThemeBranding {
    pub display_name: Option<String>,
    pub tagline: Option<String>,
    pub badge: Option<String>,
    /// Three-line logo shown in the header.
    pub logo: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemePalette {
    pub bg: RgbColor,
    pub surface: RgbColor,
    pub surface_alt: RgbColor,
    pub border: RgbColor,
    pub border_focused: RgbColor,
    pub text: RgbColor,
    pub text_muted: RgbColor,
    pub primary: RgbColor,
    pub accent: RgbColor,
    pub success: RgbColor,
    pub warning: RgbColor,
    pub error: RgbColor,
    pub diff_add: RgbColor,
    pub diff_add_bg: RgbColor,
    pub diff_remove: RgbColor,
    pub diff_remove_bg: RgbColor,
    pub code_bg: RgbColor,
    pub badge_fg: RgbColor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub branding: ThemeBranding,
    pub palette: ThemePalette,
}

#[derive(Debug, Clone)]
pub struct ThemeRegistry {
    themes: BTreeMap<String, Theme>,
}

impl ThemeRegistry {
    /// Built-in themes first, then organisation themes, then the user's; a later
    /// theme replaces an earlier one with the same id.
    pub fn load(paths: &ConfigPaths) -> Self {
        let builtin = BUILTIN
            .iter()
            .map(|raw| toml::from_str(raw).expect("built-in themes are valid"));
        let org_dir = paths.org_dir.iter().map(|dir| dir.join("themes"));
        let custom = org_dir
            .chain([paths.user_themes_dir.clone()])
            .flat_map(|dir| themes_in(&dir));

        let themes = builtin
            .chain(custom)
            .map(|theme: Theme| (theme.id.clone(), theme))
            .collect();
        Self { themes }
    }

    /// Unknown ids resolve to the default theme so a stale config never breaks the UI.
    pub fn get(&self, id: &str) -> Theme {
        self.themes
            .get(id)
            .or_else(|| self.themes.get(FALLBACK_ID))
            .cloned()
            .expect("built-in themes are always registered")
    }

    pub fn list(&self) -> Vec<&Theme> {
        self.themes.values().collect()
    }
}

/// Files that do not parse are skipped: one broken theme must not block startup.
fn themes_in(dir: &Path) -> Vec<Theme> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .filter_map(|path| toml::from_str(&fs::read_to_string(path).ok()?).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colours_parse_strictly() {
        // (input, parsed)
        let cases = [
            ("#D97757", Some(RgbColor::new(217, 119, 87))),
            ("d97757", Some(RgbColor::new(217, 119, 87))),
            ("  #000000 ", Some(RgbColor::new(0, 0, 0))),
            ("#FFF", None),
            ("#GGGGGG", None),
            ("#+12345", None),
            ("##123456", None),
            ("#1234567", None),
            ("aé1bc", None),
            ("", None),
        ];
        for (input, expected) in cases {
            assert_eq!(RgbColor::from_hex(input), expected, "{input:?}");
        }
        assert_eq!(RgbColor::new(217, 119, 87).to_hex(), "#D97757");
    }

    #[test]
    fn builtin_themes_are_complete() {
        let dir = tempfile::tempdir().unwrap();
        let registry = ThemeRegistry::load(&ConfigPaths::new(dir.path().into(), None));

        let ids: Vec<&str> = registry.list().iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            ["ember", "midnight", "minimal", "paper", "velo", "winter"]
        );
        for theme in registry.list() {
            assert!(!theme.name.is_empty() && !theme.description.is_empty());
        }
        assert_eq!(registry.get("winter").branding.logo.unwrap().len(), 3);
        assert_eq!(registry.get("no-such-theme").id, FALLBACK_ID);
    }

    #[test]
    fn custom_themes_extend_and_override_builtin_ones() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::new(dir.path().join("user"), Some(dir.path().join("org")));
        let ember: Theme = toml::from_str(BUILTIN[0]).unwrap();
        let write = |file: &str, theme: &Theme| {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, toml::to_string(theme).unwrap()).unwrap();
        };
        let named = |id: &str, name: &str| Theme {
            id: id.into(),
            name: name.into(),
            ..ember.clone()
        };
        write("org/themes/corporate.toml", &named("corporate", "Org"));
        write("org/themes/ember.toml", &named("ember", "Org Ember"));
        write("user/themes/corporate.toml", &named("corporate", "Mine"));
        write("user/themes/ignored.txt", &named("ignored", "Not TOML"));
        fs::write(dir.path().join("user/themes/broken.toml"), "id = 1").unwrap();

        let registry = ThemeRegistry::load(&paths);

        assert_eq!(registry.list().len(), BUILTIN.len() + 1);
        assert_eq!(registry.get("corporate").name, "Mine");
        assert_eq!(registry.get("ember").name, "Org Ember");
        assert_eq!(registry.get("ember").palette.bg, ember.palette.bg);
    }
}
