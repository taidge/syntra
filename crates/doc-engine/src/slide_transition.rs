//! Transition parameters and page navigation are independent. A slide may
//! advance automatically without displaying a visual effect. Use a direct cut
//! for this case. An empty transition loses its timer in Impress.
use serde::{Deserialize, Serialize};

/// A stop action silences a previous slide's loop. No action lets it continue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransitionSound {
    Start {
        url: std::sync::Arc<str>,
        name: Option<String>,
        looped: bool,
        built_in: bool,
    },
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<TransitionSound>,
    pub effect: TransitionEffect,
    /// Fast, medium or slow is not an exact duration.
    pub speed: Option<TransitionSpeed>,
    pub duration_ms: Option<u32>,
    pub advance_on_click: bool,
    pub advance_after_ms: Option<u32>,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            sound: None,
            effect: TransitionEffect::Cut {
                through_black: false,
            },
            speed: None,
            duration_ms: None,
            advance_on_click: true,
            advance_after_ms: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransitionSpeed {
    Fast,
    Med,
    Slow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum TransitionEffect {
    Blinds {
        #[serde(default)]
        dir: Orientation,
    },
    Checker {
        #[serde(default)]
        dir: Orientation,
    },
    Circle,
    Dissolve,
    Comb {
        #[serde(default)]
        dir: Orientation,
    },
    Cover {
        #[serde(default)]
        dir: EightDirection,
    },
    Cut {
        #[serde(default)]
        through_black: bool,
    },
    Diamond,
    Fade {
        #[serde(default)]
        through_black: bool,
    },
    Newsflash,
    Plus,
    Pull {
        #[serde(default)]
        dir: EightDirection,
    },
    Push {
        #[serde(default)]
        dir: SideDirection,
    },
    Random,
    RandomBar {
        #[serde(default)]
        dir: Orientation,
    },
    Split {
        #[serde(default)]
        orient: Orientation,
        #[serde(default)]
        dir: InOut,
    },
    Strips {
        #[serde(default)]
        dir: CornerDirection,
    },
    Wedge,
    Wheel {
        #[serde(default = "four")]
        spokes: u32,
    },
    Wipe {
        #[serde(default)]
        dir: SideDirection,
    },
    Zoom {
        #[serde(default)]
        dir: InOut,
    },
    Flip {
        #[serde(default)]
        dir: HorizontalDirection,
    },
}

fn four() -> u32 {
    4
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    #[default]
    #[serde(rename = "horz")]
    Horizontal,
    #[serde(rename = "vert")]
    Vertical,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InOut {
    In,
    #[default]
    Out,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HorizontalDirection {
    #[default]
    #[serde(rename = "l")]
    Left,
    #[serde(rename = "r")]
    Right,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SideDirection {
    #[default]
    #[serde(rename = "l")]
    Left,
    #[serde(rename = "r")]
    Right,
    #[serde(rename = "u")]
    Up,
    #[serde(rename = "d")]
    Down,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CornerDirection {
    #[default]
    #[serde(rename = "lu")]
    TopLeft,
    #[serde(rename = "ru")]
    TopRight,
    #[serde(rename = "ld")]
    BottomLeft,
    #[serde(rename = "rd")]
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EightDirection {
    Side(SideDirection),
    Corner(CornerDirection),
}

impl Default for EightDirection {
    fn default() -> Self {
        Self::Side(SideDirection::Left)
    }
}

impl Transition {
    pub const EFFECTS: [&'static str; 22] = [
        "fade",
        "wipe",
        "zoom",
        "flip",
        "push",
        "dissolve",
        "cover",
        "pull",
        "cut",
        "blinds",
        "checker",
        "circle",
        "comb",
        "diamond",
        "newsflash",
        "plus",
        "random",
        "randomBar",
        "split",
        "strips",
        "wedge",
        "wheel",
    ];

    pub fn preset(key: &str) -> Option<Self> {
        let effect = serde_json::from_value(serde_json::json!({"kind":key})).ok()?;
        Some(Self {
            effect,
            duration_ms: Some(500),
            ..Self::default()
        })
    }

    /// Replacing or clearing the effect must not re-enable a locked slide
    /// or cancel its timer or audio action.
    pub fn change_effect(current: Option<Self>, key: &str) -> Option<Self> {
        if key == "none" {
            let current = current?;
            let advance = Self {
                sound: current.sound,
                advance_on_click: current.advance_on_click,
                advance_after_ms: current.advance_after_ms,
                ..Self::default()
            };
            return (advance != Self::default()).then_some(advance);
        }
        let Some(preset) = Self::preset(key) else {
            return current;
        };
        let Some(mut transition) = current else {
            return Some(preset);
        };
        if transition.effect == Self::default().effect && transition.speed.is_none() {
            transition.duration_ms = transition.duration_ms.or(preset.duration_ms);
        }
        transition.effect = preset.effect;
        Some(transition)
    }
}
