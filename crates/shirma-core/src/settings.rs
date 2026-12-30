//! What the person has chosen once for all documents. Nothing here comes from a document.

use crate::rules::Kind;
use crate::vault::{Form, VaultError, write_private};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// Fields that are not set follow the program: a better default in a new version then reaches everybody.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// How hard the computer may work.
    pub speed: Option<String>,
    /// Kinds of data left visible.
    pub open: Option<BTreeSet<Kind>>,
    /// The version of the program in which the graphics card kept failing: the model does without it. The next
    /// version tries it again.
    pub plain: Option<String>,
    /// The version whose news the person has read. Versions before 0.4 did not keep it.
    pub news: Option<String>,
    /// What a Word document made from paper looks like, as the person has chosen it last.
    pub form: Option<Form>,
}

const FILE: &str = "settings.json";
/// The last version that did not remember whose news were read.
const SILENT: &str = "0.3.1";

fn numbers(version: &str) -> Option<Vec<u32>> {
    let all: Option<Vec<u32>> = version.split('.').map(|n| n.parse().ok()).collect();
    all.filter(|n| n.len() == 3)
}

impl Settings {
    /// Settings are never a reason not to start: anything unreadable means the defaults.
    pub fn load(folder: &Path) -> Self {
        std::fs::read(folder.join(FILE)).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default()
    }

    /// Has the program ever been started with this folder? Asked before anything is created there.
    pub fn used(folder: &Path) -> bool {
        folder.join(FILE).exists() || folder.join("key").exists() || folder.join("cases").exists()
    }

    /// The version after which there is something new for the person to read, if there is.
    pub fn unread_since(&self, current: &str) -> Option<String> {
        let known = self.news.clone().filter(|v| numbers(v).is_some()).unwrap_or_else(|| SILENT.into());
        (numbers(&known) < numbers(current)).then_some(known)
    }

    pub fn save(&self, folder: &Path) -> Result<(), VaultError> {
        let data = serde_json::to_vec(self).map_err(|_| VaultError::Unreadable)?;
        write_private(&folder.join(FILE), &data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_and_damage_means_defaults() {
        let dir = std::env::temp_dir().join(format!("shirma-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        let chosen = Settings {
            speed: Some("quiet".into()),
            open: Some([Kind::Date].into()),
            plain: Some("1".into()),
            form: Some(Form::Copy),
            news: None,
        };
        chosen.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), chosen);
        std::fs::write(dir.join(FILE), "{\"speed\": 7").unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        // Written by a newer version: what is not known here does not stand in the way.
        std::fs::write(dir.join(FILE), r#"{"speed":"cool","news":"9.0.0","colour":{"a":[1]}}"#).unwrap();
        let newer = Settings::load(&dir);
        assert_eq!((newer.speed.as_deref(), newer.unread_since("0.4.0")), (Some("cool"), None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn news_follow_the_version_that_was_read() {
        let since = |news: Option<&str>, current: &str| {
            Settings { news: news.map(Into::into), ..Settings::default() }.unread_since(current)
        };
        assert_eq!(since(None, "0.4.0").as_deref(), Some("0.3.1"));
        assert_eq!(since(Some("0.4.0"), "0.4.0"), None);
        assert_eq!(since(Some("0.4.0"), "0.10.0").as_deref(), Some("0.4.0"), "numbers, not letters");
        assert_eq!(since(Some("0.5.0"), "0.4.0"), None, "an older program");
        assert_eq!(since(Some("nonsense"), "0.4.0").as_deref(), Some("0.3.1"));
    }

    /// A release without a list of news must not go out: the person would see nothing after the update.
    #[test]
    fn this_version_says_what_is_new() {
        let texts = include_str!("../../shirma-app/ui/texts.js");
        let lists = texts.split_once("\n  whatsNew: {").expect("the lists of news").1;
        let lists = lists.split_once("\n  },").expect("the end of the lists").0;
        let head = format!("\n    \"{}\": [", env!("CARGO_PKG_VERSION"));
        let (_, own) = lists.split_once(&head).expect("texts.js: whatsNew has no list for the version in Cargo.toml");
        let points = own.split_once("\n    ],").expect("the end of the list").0;
        let points: Vec<&str> = points.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        assert!((1..=6).contains(&points.len()), "{} points", points.len());
        assert!(points.iter().all(|p| p.starts_with('"') && p.len() > 30), "a point is one line in quotes");
    }
}
