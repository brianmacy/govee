//! Scenes: Govee's built-in library entries and your own, as YAML.
//!
//! A scene file is `scenes:` followed by entries with `name`, `category`,
//! `code`, `type` and `param` (base64 effect data), plus optional `speed`
//! presets. `fetch_scenes.py` writes Govee's library in this form.

use std::path::Path;

use anyhow::{Context, Result};
use base64::Engine;
use serde::Deserialize;

use crate::effect::{self, CUSTOM_CODE, Effect};

/// A scene: Govee's (from the library) or your own.
#[derive(Debug, Clone, Deserialize)]
pub struct Scene {
    /// Name to select it by (case-insensitive).
    pub name: String,
    /// Govee's category, or "Custom".
    #[serde(default)]
    pub category: String,
    /// Activation code (`33 05 04 <code LE>`).
    pub code: u16,
    /// Scene type: 1 = RGB and 2 = RGBIC need their effect data uploaded first.
    #[serde(rename = "type")]
    pub scene_type: u8,
    /// Base64 effect data.
    #[serde(default)]
    pub param: String,
    /// Speed presets the Govee app offers for this scene.
    #[serde(default)]
    pub speed: Vec<effect::SpeedPage>,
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

impl Scene {
    /// A custom scene playing `effect` under [`CUSTOM_CODE`].
    pub fn custom(name: &str, effect: &Effect) -> Result<Self> {
        Ok(Scene {
            name: name.to_string(),
            category: "Custom".to_string(),
            code: CUSTOM_CODE,
            scene_type: 2,
            param: base64::engine::general_purpose::STANDARD.encode(effect.encode()?),
            speed: Vec::new(),
        })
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
