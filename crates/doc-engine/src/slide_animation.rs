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
pub enum TimingGroupKind {
    Parallel,
    Sequence,
    /// Independent of the slide's main sequence. The start conditions belong
    /// to this group, not to the first effect listening inside it.
    Interactive {
        restart: Option<String>,
        event_filter: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingGroup {
    pub index: u32,
    pub kind: TimingGroupKind,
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
    pub(super) fn timings_mut(&mut self) -> impl Iterator<Item = &mut NodeTiming> {
        self.timing_path
            .iter_mut()
            .map(|g| &mut g.timing)
            .chain([&mut self.timing])
            .chain(self.behaviors.iter_mut().flat_map(|b| {
                b.timing_path
                    .iter_mut()
                    .map(|g| &mut g.timing)
                    .chain([&mut b.timing])
            }))
    }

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
    /// Remove a shape (or a whole subtree) and its unreachable effects. IDs are
    /// local to this slide, even when it was duplicated with the same targets.
    pub fn remove_element(&mut self, id: Uuid) -> bool {
        fn remove(items: &mut Vec<SlideElement>, id: Uuid, removed: &mut HashSet<Uuid>) -> bool {
            for i in 0..items.len() {
                if items[i].id() == id {
                    items.remove(i).collect_ids(removed);
                    return true;
                }
                if let SlideElement::Group(group) = &mut items[i]
                    && remove(&mut group.elements, id, removed)
                {
                    if group.elements.is_empty() {
                        removed.insert(group.id);
                        items.remove(i);
                    }
                    return true;
                }
            }
            false
        }
        let mut removed = HashSet::new();
        if !remove(&mut self.elements, id, &mut removed) {
            return false;
        }
        if self.animations.is_empty() {
            return true;
        }

        // A timing node lives as long as any behavior under it survives.
        // Every start list on the path is required, but its conditions are
        // alternatives. Propagate losses once per edge, even for forward links.
        let mut owners = HashMap::<u32, usize>::new();
        let mut listeners = HashMap::<u32, Vec<usize>>::new();
        let mut starts = Vec::new();
        let mut paths = Vec::new();
        let mut pending = Vec::new();
        for effect in &self.animations {
            for behavior in &effect.behaviors {
                let index = paths.len();
                let mut ids = Vec::new();
                if removed.contains(&behavior.target_id) {
                    pending.push(index);
                }
                for node in effect
                    .timing_path
                    .iter()
                    .map(|g| &g.timing)
                    .chain([&effect.timing])
                    .chain(behavior.timing_path.iter().map(|g| &g.timing))
                    .chain([&behavior.timing])
                {
                    if let Some(id) = node.id {
                        ids.push(id);
                        *owners.entry(id).or_default() += 1;
                    }
                    if node.start.is_empty() {
                        continue;
                    }
                    let mut count = 0usize;
                    for condition in &node.start {
                        match condition.source {
                            Some(TimingSource::Shape(id)) if removed.contains(&id) => continue,
                            Some(TimingSource::Node(id)) => {
                                listeners.entry(id).or_default().push(starts.len())
                            }
                            _ => {}
                        }
                        count += 1;
                    }
                    if count == 0 {
                        pending.push(index);
                    }
                    starts.push((index, count));
                }
                paths.push(ids);
            }
        }
        let mut keep = vec![true; paths.len()];
        while let Some(index) = pending.pop() {
            if !std::mem::replace(&mut keep[index], false) {
                continue;
            }
            for id in &paths[index] {
                let remaining = owners.get_mut(id).unwrap();
                *remaining -= 1;
                if *remaining == 0 {
                    for &list in listeners.get(id).into_iter().flatten() {
                        let (target, alternatives) = &mut starts[list];
                        *alternatives -= 1;
                        if *alternatives == 0 {
                            pending.push(*target);
                        }
                    }
                }
            }
        }

        // Losing an optional end event leaves the natural end intact.
        let clean = |timing: &mut NodeTiming| {
            let live = |c: &TimingCondition| match c.source {
                Some(TimingSource::Shape(id)) => !removed.contains(&id),
                Some(TimingSource::Node(id)) => owners.get(&id) != Some(&0),
                _ => true,
            };
            timing.start.retain(live);
            timing.end.retain(live);
        };
        let mut keep = keep.into_iter();
        self.animations.retain_mut(|effect| {
            effect.behaviors.retain(|_| keep.next().unwrap());
            if effect.behaviors.is_empty() {
                return false;
            }
            effect.timings_mut().for_each(clean);
            true
        });
        true
    }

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
                    if matches!(g.kind, TimingGroupKind::Interactive { .. }) {
                        if depth != 0 || scope.is_some() {
                            return Err("interactive sequence must be a root group".into());
                        }
                        if g.timing.start.is_empty() {
                            return Err("interactive sequence requires a trigger".into());
                        }
                    }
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
                    AnimationEffect::Motion(MotionPath { path, vectors, .. })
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
    Motion(MotionPath),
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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionOrigin {
    Layout,
    #[default]
    Parent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionEditMode {
    Fixed,
    Relative,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MotionPath {
    pub origin: MotionOrigin,
    pub path: Option<String>,
    pub vectors: AnimationVectors,
    pub rotation_center: Option<AnimationPoint>,
    /// Relative angle in 1/60000 degree units. The stored path already
    /// describes the trajectory, so never apply this rotation again.
    pub relative_angle: Option<i32>,
    pub edit_mode: Option<MotionEditMode>,
    pub point_types: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationTrigger {
    OnClick,
    WithPrevious,
    AfterPrevious,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(node: u32) -> TimingCondition {
        TimingCondition {
            event: Some("end".into()),
            source: Some(TimingSource::Node(node)),
            delay_ms: Some(25),
        }
    }

    fn group(id: u32) -> TimingGroup {
        TimingGroup {
            index: id,
            kind: TimingGroupKind::Parallel,
            timing: NodeTiming {
                id: Some(id),
                ..Default::default()
            },
        }
    }

    #[test]
    fn deletion_keeps_shared_groups_and_alternative_conditions() {
        let mut slide = Slide::new(SlideLayout::Blank);
        let a = slide.add_text_box(0., 0., 10., 10., "remove");
        let b = slide.add_text_box(0., 0., 10., 10., "keep");
        let mut first = Animation::fade(a, 1);
        first.timing_path.push(group(1));
        first.timing.id = Some(2);
        first.behaviors[0].timing_path.push(group(3));
        first.behaviors[0].timing.id = Some(4);
        let mut other = Animation::fade(b, 2).behaviors.remove(0);
        other.timing.start = vec![after(4), TimingCondition::at(15)];
        other.timing.end = vec![after(3), TimingCondition::at(250)];
        first.behaviors.push(other);

        let mut second = Animation::fade(b, 3);
        second.timing_path.push(group(1));
        second.timing.start = vec![after(2), after(3)];
        let mut dependent = Animation::fade(b, 4);
        dependent.timing.start = vec![after(3), after(4)];
        slide.animations = vec![first, second, dependent];
        slide.timing_ids(|id| *id == a || *id == b).unwrap();
        assert!(slide.remove_element(a));
        assert!(!slide.remove_element(a));
        assert_eq!(
            slide.timing_ids(|id| *id == b).unwrap(),
            HashSet::from([1, 2])
        );
        assert_eq!(slide.animations.len(), 2);
        let first = &slide.animations[0];
        assert_eq!(first.behaviors.len(), 1);
        assert_eq!(first.behaviors[0].timing.start, [TimingCondition::at(15)]);
        assert_eq!(first.behaviors[0].timing.end, [TimingCondition::at(250)]);
        assert_eq!(slide.animations[1].timing.start, [after(2)]);
    }

    #[test]
    fn deleting_a_trigger_or_its_parent_drops_the_entire_nested_branch() {
        let mut slide = Slide::new(SlideLayout::Blank);
        let a = slide.add_text_box(0., 0., 10., 10., "click");
        let group_id = Uuid::new_v4();
        let elements = std::mem::take(&mut slide.elements);
        slide.elements.push(SlideElement::Group(ElementGroup {
            id: group_id,
            elements,
            transform: None,
        }));
        let b = slide.add_text_box(0., 0., 10., 10., "keep");
        let mut gated = Animation::fade(b, 1);
        let mut gate = group(10);
        gate.timing.start = vec![TimingCondition {
            event: Some("onClick".into()),
            source: Some(TimingSource::Shape(a)),
            delay_ms: Some(0),
        }];
        gated.timing_path.push(gate);
        let mut follow = Animation::fade(b, 2);
        let mut inner = group(11);
        inner.timing.start = vec![after(10)];
        follow.behaviors[0].timing_path.push(inner);
        slide.animations = vec![
            follow,
            gated,
            Animation::fade(group_id, 3),
            Animation::fade(a, 4),
        ];
        for target in [a, group_id] {
            let mut copy = slide.clone();
            assert!(copy.remove_element(target));
            assert_eq!(copy.elements.len(), 1);
            assert_eq!(copy.elements[0].id(), b);
            assert!(copy.animations.is_empty());
        }
    }

    #[test]
    fn deletion_propagates_through_long_forward_references_without_recursion() {
        let mut slide = Slide::new(SlideLayout::Blank);
        let a = slide.add_text_box(0., 0., 10., 10., "source");
        let b = slide.add_text_box(0., 0., 10., 10., "keep");
        for n in 1..=10000 {
            let mut effect = Animation::fade(if n == 10000 { a } else { b }, n);
            effect.timing.id = Some(n);
            if n < 10000 {
                effect.timing.start = vec![after(n + 1)];
            }
            slide.animations.push(effect);
        }
        assert!(slide.remove_element(a));
        assert!(slide.animations.is_empty());
    }
}
