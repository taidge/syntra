use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimingSource {
    Shape(Uuid),
    Node(u32),
    Slide,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingCondition {
    pub event: Option<String>,
    pub source: Option<TimingSource>,
    /// None is an indefinite wait.
    pub delay_ms: Option<u32>,
}

impl TimingCondition {
    pub fn at(delay: u32) -> Self {
        Self {
            event: None,
            source: None,
            delay_ms: Some(delay),
        }
    }
    pub fn valid_event(event: &str) -> bool {
        matches!(
            event,
            "onBegin"
                | "onEnd"
                | "begin"
                | "end"
                | "onClick"
                | "onDblClick"
                | "onMouseOver"
                | "onMouseOut"
                | "onNext"
                | "onPrev"
                | "onStopAudio"
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeValue {
    Indefinite,
    Value(u32),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeTiming {
    pub id: Option<u32>,
    pub duration_ms: Option<TimeValue>,
    /// OOXML stores the number of repetitions in thousandths.
    pub repeat_count: Option<TimeValue>,
    pub repeat_duration_ms: Option<TimeValue>,
    pub start: Vec<TimingCondition>,
    pub end: Vec<TimingCondition>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingGroup {
    pub index: u32,
    pub sequential: bool,
    pub timing: NodeTiming,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Animation {
    #[serde(default)]
    pub timing_path: Vec<TimingGroup>,
    pub trigger: AnimationTrigger,
    pub order: u32,
    pub timing: NodeTiming,
    pub behaviors: Vec<AnimationBehavior>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimationBehavior {
    /// Containers inside this effect, relative to its trigger node.
    #[serde(default)]
    pub timing_path: Vec<TimingGroup>,
    pub target_id: Uuid,
    pub effect: AnimationEffect,
    pub timing: NodeTiming,
}

impl Animation {
    pub fn fade(target_id: Uuid, order: u32) -> Self {
        Self {
            order,
            timing_path: vec![],
            trigger: AnimationTrigger::OnClick,
            timing: NodeTiming {
                start: vec![TimingCondition::at(0)],
                ..Default::default()
            },
            behaviors: vec![AnimationBehavior {
                timing_path: vec![],
                target_id,
                effect: AnimationEffect::Fade,
                timing: NodeTiming {
                    duration_ms: Some(TimeValue::Value(500)),
                    ..Default::default()
                },
            }],
        }
    }
}

impl Slide {
    /// Validate against the live shape tree. Forward time-node references are legal.
    pub fn timing_ids(&self, has_shape: impl Fn(&Uuid) -> bool) -> Result<HashSet<u32>, String> {
        let mut ids = HashSet::new();
        let mut deps = vec![];
        let mut groups = HashMap::new();
        let mut check = |time: &NodeTiming| -> Result<(), String> {
            if let Some(id) = time.id
                && !ids.insert(id)
            {
                return Err(format!("duplicate animation node {id}"));
            }
            for cond in time.start.iter().chain(&time.end) {
                if cond
                    .event
                    .as_deref()
                    .is_some_and(|v| !TimingCondition::valid_event(v))
                {
                    return Err("invalid animation event".into());
                }
                match cond.source {
                    Some(TimingSource::Shape(id)) if !has_shape(&id) => {
                        return Err(format!("missing animation event source {id}"));
                    }
                    Some(TimingSource::Node(id)) => deps.push(id),
                    _ => {}
                }
            }
            Ok(())
        };
        for (index, a) in self.animations.iter().enumerate() {
            if a.behaviors.is_empty() {
                return Err("empty animation effect".into());
            }
            let outer = std::iter::once((None, &a.timing_path));
            let inner = a.behaviors.iter().map(|b| (Some(index), &b.timing_path));
            for (scope, path) in outer.chain(inner) {
                for (depth, g) in path.iter().enumerate() {
                    let prefix = &path[..=depth];
                    if let Some(old) = groups.insert((scope, g.index), prefix) {
                        if old != prefix {
                            return Err("inconsistent animation group".into());
                        }
                    } else {
                        check(&g.timing)?;
                    }
                }
            }
            check(&a.timing)?;
            for b in &a.behaviors {
                if !has_shape(&b.target_id) {
                    return Err("missing slide animation target".into());
                }
                match &b.effect {
                    AnimationEffect::Motion { path, vectors, .. }
                        if path.as_ref().is_none_or(|s| s.trim().is_empty())
                            && vectors.by.is_none()
                            && vectors.to.is_none() =>
                    {
                        return Err("motion needs a path or destination".into());
                    }
                    AnimationEffect::Scale { vectors, .. }
                        if vectors.by.is_none() && vectors.to.is_none() =>
                    {
                        return Err("scale needs a factor or destination".into());
                    }
                    _ => {}
                }
                check(&b.timing)?;
            }
        }
        for id in deps {
            if !ids.contains(&id) {
                return Err(format!("missing animation time node {id}"));
            }
        }
        Ok(ids)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationEffect {
    Appear,
    Fade,
    FlyIn,
    Zoom,
    Pulse,
    Disappear,
    Visibility(bool),
    Motion {
        path: Option<String>,
        origin: MotionOrigin,
        vectors: AnimationVectors,
        rotation_center: Option<AnimationPoint>,
    },
    Scale {
        vectors: AnimationVectors,
        zoom_contents: Option<bool>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimationPoint {
    /// Signed thousandths of one percent. Keep the exact OOXML units.
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimationVectors {
    pub by: Option<AnimationPoint>,
    pub from: Option<AnimationPoint>,
    pub to: Option<AnimationPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionOrigin {
    Layout,
    Parent,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationTrigger {
    OnClick,
    WithPrevious,
    AfterPrevious,
}
