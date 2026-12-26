//! Scenes: Govee's built-in library entries and your own, as YAML.
//!
//! A scene file is `scenes:` followed by entries with `name`, `category`,
//! `code`, `type` and `param` (base64 effect data), plus optional `speed`
//! presets. `fetch_scenes.py` writes Govee's library in this form.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use serde::Deserialize;

use crate::effect::{self, CUSTOM_CODE, Effect, EffectSpec};

/// A scene: Govee's (from the library) or your own.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    /// Name to select it by (case-insensitive).
    pub name: String,
    /// Govee's category, "Custom", or one from the calendar (see
    /// [`Calendar`](crate::calendar::Calendar)).
    #[serde(default)]
    pub category: String,
    /// Whether the calendar may pick it for a night; false = only by hand.
    #[serde(default = "yes")]
    pub rotate: bool,
    /// Activation code (`33 05 04 <code LE>`); defaults to [`CUSTOM_CODE`].
    #[serde(default = "custom_code")]
    pub code: u16,
    /// Scene type: 1 = RGB and 2 = RGBIC need their effect data uploaded first.
    #[serde(rename = "type", default = "rgbic")]
    pub scene_type: u8,
    /// Base64 effect data.
    #[serde(default)]
    pub param: String,
    /// Speed presets the Govee app offers for this scene.
    #[serde(default)]
    pub speed: Vec<effect::SpeedPage>,
    /// A readable effect (pattern, movement, speed) instead of `param`;
    /// [`Scene::resolve`] turns it into `param` for a bulb count.
    #[serde(default)]
    pub effect: Option<EffectSpec>,
}

fn yes() -> bool {
    true
}

fn custom_code() -> u16 {
    CUSTOM_CODE
}

fn rgbic() -> u8 {
    2
}

impl Scene {
    /// Effect data to upload and its upload `comm` byte, if this scene needs one,
    /// with speed preset `speed` applied (None = the app's default preset).
    pub fn upload(&self, speed: Option<usize>) -> Result<Option<(Vec<u8>, u8)>> {
        if self.param.is_empty() || !matches!(self.scene_type, 1 | 2) {
            return Ok(None);
        }
        let mut data = base64::engine::general_purpose::STANDARD
            .decode(&self.param)
            .with_context(|| format!("scene {:?} has bad effect data", self.name))?;
        if self.scene_type == 2 && !self.speed.is_empty() {
            effect::apply_speed(&mut data, &self.speed, speed)
                .with_context(|| format!("scene {:?}", self.name))?;
        }
        Ok(Some((data, self.scene_type)))
    }

    /// Number of speed levels (0 = the scene has no speed setting).
    pub fn speed_levels(&self) -> usize {
        effect::speed_levels(&self.speed)
    }
}

#[derive(Deserialize)]
struct SceneFile {
    scenes: Vec<Scene>,
}

/// Read the scenes in a YAML scene file.
pub fn load_scenes(path: &Path) -> Result<Vec<Scene>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(serde_yaml_ng::from_str::<SceneFile>(&text)
        .with_context(|| format!("parsing {}", path.display()))?
        .scenes)
}

/// The entries of a scene file's text, each as YAML by itself.
pub fn entries(text: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct File {
        scenes: Vec<serde_yaml_ng::Value>,
    }
    let file: File = serde_yaml_ng::from_str(text).context("not a scene file")?;
    file.scenes
        .iter()
        .map(|entry| Ok(serde_yaml_ng::to_string(entry)?))
        .collect()
}

/// The scene named `target` (case-insensitive) or with code `target`; the first match.
pub fn find_scene<'a>(scenes: &'a [Scene], target: &str) -> Result<&'a Scene> {
    let code = target.parse::<u16>().ok();
    scenes
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(target) || Some(s.code) == code)
        .ok_or_else(|| anyhow!("unknown scene {target:?}; run the scenes command to list them"))
}

impl Scene {
    /// A custom scene playing `effect` under [`CUSTOM_CODE`].
    pub fn custom(name: &str, effect: &Effect) -> Result<Self> {
        Ok(Scene {
            name: name.to_string(),
            category: "Custom".to_string(),
            rotate: true,
            code: CUSTOM_CODE,
            scene_type: 2,
            param: base64::engine::general_purpose::STANDARD.encode(effect.encode()?),
            speed: Vec::new(),
            effect: None,
        })
    }

    /// Build `param` from the scene's `effect:` spec for `bulbs` bulbs.
    /// Scenes without a spec are unchanged; a spec with a `param` is an error.
    pub fn resolve(&mut self, bulbs: usize) -> Result<()> {
        let Some(spec) = &self.effect else {
            return Ok(());
        };
        if !self.param.is_empty() {
            anyhow::bail!("scene {:?} has both effect and param", self.name);
        }
        let built = spec
            .build(bulbs)
            .with_context(|| format!("scene {:?}", self.name))?;
        self.param = base64::engine::general_purpose::STANDARD.encode(built.encode()?);
        self.scene_type = 2;
        if self.category.is_empty() {
            self.category = "Custom".to_string();
        }
        Ok(())
    }

    /// The scene's effect data decoded into layers (type 2 scenes).
    pub fn effect(&self) -> Result<Effect> {
        let data = base64::engine::general_purpose::STANDARD
            .decode(&self.param)
            .with_context(|| format!("scene {:?} has bad effect data", self.name))?;
        Effect::decode(&data).with_context(|| format!("scene {:?}", self.name))
    }

    /// This scene as a scene-file entry (without speed presets).
    pub fn to_yaml(&self) -> String {
        format!(
            "  - name: {:?}\n    category: {:?}\n    code: {}\n    type: {}\n    param: {:?}\n",
            self.name, self.category, self.code, self.scene_type, self.param
        )
    }
}
