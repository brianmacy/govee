//! The board's scenes: those built into its firmware and those pushed to it.
//!
//! Scenes are kept as text and parsed one at a time, because parsed ones take
//! far more memory.

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::api::Refusal;
use crate::calendar::Calendar;
use crate::scene::Scene;

/// The most text all pushed scenes may take, in bytes.
pub const MAX_OWN: usize = 20 * 1024;

/// The most pushed scenes. Many small ones would leave the board's free memory in
/// pieces too small for the YAML reader.
pub const MAX_SCENES: usize = 64;

/// A scene in the firmware.
#[derive(Debug)]
pub struct Builtin {
    /// Its name.
    pub name: &'static str,
    /// Its category.
    pub category: &'static str,
    /// Whether the calendar may pick it.
    pub rotate: bool,
    /// Its entry in the scene file, by itself.
    pub yaml: &'static str,
}

/// A pushed scene.
#[derive(Debug, Clone)]
struct Own {
    name: String,
    category: String,
    rotate: bool,
    yaml: String,
}

/// One line of the list of scenes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    /// Its name.
    pub name: String,
    /// Its category.
    pub category: String,
    /// Whether the calendar may pick it.
    pub rotate: bool,
    /// Pushed (true) or built in (false).
    pub own: bool,
}

/// All scenes the board can play. A pushed one replaces a built-in one of the
/// same name, whatever the case.
#[derive(Debug, Clone)]
pub struct Store {
    builtin: &'static [Builtin],
    own: Vec<Own>,
}

/// `scene` ready to play on `bulbs` bulbs, or why it can't be.
pub fn ready(mut scene: Scene, bulbs: usize) -> Result<Scene, Refusal> {
    let checked = scene.resolve(bulbs).and_then(|()| {
        if scene.param.is_empty() && matches!(scene.scene_type, 1 | 2) {
            return Err(anyhow!("scene {:?} needs an effect or a param", scene.name));
        }
        scene.upload(None).map(|_| ())
    });
    checked.map_err(Refusal::bad)?;
    Ok(scene)
}

impl Own {
    /// From one entry.
    fn new(entry: serde_yaml_ng::Value) -> Result<Self> {
        let yaml = serde_yaml_ng::to_string(&entry)?;
        let scene: Scene = serde_yaml_ng::from_value(entry).context("not a scene")?;
        Ok(Own {
            name: scene.name,
            category: scene.category,
            rotate: scene.rotate,
            yaml,
        })
    }
}

/// `own` for storage: a YAML document for each scene. The reader keeps a whole
/// document in memory, and one with all scenes could be too much for the board.
fn text_of(own: &[Own]) -> String {
    own.iter().map(|o| format!("---\n{}", o.yaml)).collect()
}

impl Store {
    /// The firmware's scenes, and the pushed ones as [`Store::own_yaml`] gave them.
    pub fn new(builtin: &'static [Builtin], own_yaml: Option<&str>) -> Result<Self> {
        // Even an empty text holds one YAML document.
        let own = match own_yaml.filter(|text| !text.is_empty()) {
            Some(text) => serde_yaml_ng::Deserializer::from_str(text)
                .map(|document| Own::new(serde_yaml_ng::Value::deserialize(document)?))
                .collect::<Result<_>>()?,
            None => Vec::new(),
        };
        Ok(Store { builtin, own })
    }

    /// Where the pushed scene called `name` is.
    fn position(&self, name: &str) -> Option<usize> {
        self.own
            .iter()
            .position(|o| o.name.eq_ignore_ascii_case(name))
    }

    /// The scene called `name`, ready to play on `bulbs` bulbs.
    pub fn scene(&self, name: &str, bulbs: usize) -> Result<Scene> {
        let builtin = || {
            let found = self
                .builtin
                .iter()
                .find(|b| b.name.eq_ignore_ascii_case(name));
            found.map(|b| b.yaml)
        };
        let yaml = match self.position(name) {
            Some(i) => &self.own[i].yaml,
            None => builtin().ok_or_else(|| anyhow!("no scene {name:?}"))?,
        };
        let mut scene: Scene =
            serde_yaml_ng::from_str(yaml).with_context(|| format!("scene {name:?}"))?;
        scene.resolve(bulbs)?;
        Ok(scene)
    }

    /// Every scene that can be played, pushed ones first.
    pub fn list(&self) -> Vec<Listed> {
        let own = self.own.iter().map(|o| Listed {
            name: o.name.clone(),
            category: o.category.clone(),
            rotate: o.rotate,
            own: true,
        });
        let builtin = self
            .builtin
            .iter()
            .filter(|b| self.position(b.name).is_none())
            .map(|b| Listed {
                name: b.name.to_string(),
                category: b.category.to_string(),
                rotate: b.rotate,
                own: false,
            });
        own.chain(builtin).collect()
    }

    /// Names of the scenes to pick from in `category`; empty if there are none.
    pub fn rotation(&self, category: &str) -> Vec<String> {
        self.list()
            .into_iter()
            .filter(|s| s.rotate && s.category.eq_ignore_ascii_case(category))
            .map(|s| s.name)
            .collect()
    }

    /// Save a scene from its YAML entry, replacing a pushed one of that name.
    /// Nothing changes if it is refused.
    pub fn put(
        &mut self,
        name: &str,
        yaml: &str,
        bulbs: usize,
        calendar: &Calendar,
    ) -> Result<(), Refusal> {
        let scene: Scene = serde_yaml_ng::from_str(yaml).map_err(Refusal::bad)?;
        if scene.name != name {
            let reason = format!("the URL says {name:?} but the scene {:?}", scene.name);
            return Err(Refusal::new(400, reason));
        }
        ready(scene, bulbs)?;
        let new = serde_yaml_ng::from_str(yaml).map_err(Refusal::bad)?;
        let new = Own::new(new).map_err(Refusal::bad)?;
        let mut own = self.own.clone();
        match self.position(name) {
            Some(i) => own[i] = new,
            None => own.push(new),
        }
        self.replace(own, name, calendar)
    }

    /// Remove a pushed scene; a built-in one of that name comes back.
    pub fn delete(&mut self, name: &str, calendar: &Calendar) -> Result<(), Refusal> {
        let Some(i) = self.position(name) else {
            let builtin = self
                .builtin
                .iter()
                .any(|b| b.name.eq_ignore_ascii_case(name));
            return Err(if builtin {
                Refusal::new(403, format!("{name:?} is built in and can't be removed"))
            } else {
                Refusal::new(404, format!("no scene {name:?}"))
            });
        };
        let mut own = self.own.clone();
        let removed = own.remove(i);
        self.replace(own, &removed.name, calendar)
    }

    /// Use `own` from now on, unless it is too long or takes the last scene
    /// from one of the calendar's categories. `changed` is the scene at issue.
    fn replace(
        &mut self,
        own: Vec<Own>,
        changed: &str,
        calendar: &Calendar,
    ) -> Result<(), Refusal> {
        let length = text_of(&own).len();
        // A smaller store is always welcome, even if it is still too long.
        if own.len() >= self.own.len() && (length > MAX_OWN || own.len() > MAX_SCENES) {
            let reason = format!(
                "no room: there can be {MAX_SCENES} pushed scenes, of {MAX_OWN} bytes in all"
            );
            return Err(Refusal::new(507, reason));
        }
        let new = Store {
            builtin: self.builtin,
            own,
        };
        let emptied = calendar
            .categories()
            .find(|c| new.rotation(c).is_empty() && !self.rotation(c).is_empty());
        if let Some(category) = emptied {
            let reason = format!(
                "{changed:?} is the last scene in {category:?}, which the calendar uses; \
                 add another one first"
            );
            return Err(Refusal::new(409, reason));
        }
        *self = new;
        Ok(())
    }

    /// The calendar in `text`, if every category it uses has a scene.
    pub fn check_calendar(&self, text: &str) -> Result<Calendar, Refusal> {
        let calendar = Calendar::parse(text).map_err(Refusal::bad)?;
        let empty = calendar.categories().find(|c| self.rotation(c).is_empty());
        if let Some(category) = empty {
            let reason = format!("no scene has the category {category:?}");
            return Err(Refusal::new(400, reason));
        }
        Ok(calendar)
    }

    /// The pushed scenes as text, for storage.
    pub fn own_yaml(&self) -> String {
        text_of(&self.own)
    }
}
