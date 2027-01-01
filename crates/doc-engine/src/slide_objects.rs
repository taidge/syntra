//! Object edits retain the IDs of existing shapes, including nested children.
use super::*;
use std::collections::{HashMap, HashSet};

impl Slide {
    fn selection(&self, ids: &[Uuid]) -> Result<HashSet<Uuid>, String> {
        let selected: HashSet<_> = ids.iter().copied().collect();
        if ids.is_empty()
            || selected.len() != ids.len()
            || self
                .elements
                .iter()
                .filter(|e| selected.contains(&e.id()))
                .count()
                != ids.len()
        {
            return Err("Select distinct objects on the current slide".into());
        }
        Ok(selected)
    }

    /// Children keep their coordinates and stacking order. Place the new
    /// group at the level of its frontmost member.
    pub fn group_elements(&mut self, ids: &[Uuid], page: (f64, f64)) -> Result<Uuid, String> {
        if ids.len() < 2 {
            return Err("Select at least two objects to group".into());
        }
        let selected = self.selection(ids)?;
        let transform =
            GroupTransform::enclosing(self.elements.iter().filter(|e| selected.contains(&e.id())));
        transform.validate()?;
        // Only direct children change parent. Preserve their existing slide
        // paths before reparenting, and commit only if every offset fits.
        {
            let project = motion_projector(&self.elements, page);
            let mut changes = Vec::new();
            for b in self.animations.iter_mut().flat_map(|a| &mut a.behaviors) {
                if selected.contains(&b.target_id)
                    && let AnimationEffect::Motion(path) = &mut b.effect
                    && path.origin == MotionOrigin::Parent
                    && let Some(vectors) = project(&b.target_id, path)?
                {
                    changes.push((path, vectors));
                }
            }
            for (path, vectors) in changes {
                path.origin = MotionOrigin::Layout;
                path.vectors = vectors;
            }
        }
        let mut children = Vec::with_capacity(ids.len());
        let mut remaining = Vec::with_capacity(self.elements.len() - ids.len() + 1);
        let mut index = 0;
        for element in std::mem::take(&mut self.elements) {
            if selected.contains(&element.id()) {
                children.push(element);
                index = remaining.len();
            } else {
                remaining.push(element);
            }
        }
        let id = Uuid::new_v4();
        let group = ElementGroup {
            id,
            transform: Some(transform),
            elements: children,
        };
        remaining.insert(index, SlideElement::Group(group));
        self.elements = remaining;
        Ok(id)
    }

    /// Duplicate a selection as a single operation. Only references internal
    /// to the copied portion of the timeline are redirected.
    pub fn duplicate_elements(
        &mut self,
        ids: &[Uuid],
        dx: f32,
        dy: f32,
    ) -> Result<Vec<Uuid>, String> {
        let selected = self.selection(ids)?;
        if !dx.is_finite() || !dy.is_finite() {
            return Err("Invalid copy offset".into());
        }
        let mut shapes = HashMap::new();
        let mut copies = Vec::with_capacity(ids.len());
        for item in &self.elements {
            if selected.contains(&item.id()) {
                let mut copy = item.clone();
                copy.reidentify(&mut shapes, dx, dy)?;
                copies.push(copy);
            }
        }
        let effects = self.copied_effects(&shapes)?;
        let ids = copies.iter().map(SlideElement::id).collect();
        self.elements.extend(copies);
        self.animations.extend(effects);
        Ok(ids)
    }

    fn copied_effects(&self, shapes: &HashMap<Uuid, Uuid>) -> Result<Vec<Animation>, String> {
        if self.animations.is_empty() {
            return Ok(Vec::new());
        }
        let mut live = HashSet::new();
        for element in &self.elements {
            element.collect_ids(&mut live);
        }
        let used = self.timing_ids(|id| live.contains(id))?;
        let mut free = (1..).filter(|id| !used.contains(id));
        let groups: HashSet<_> = self
            .animations
            .iter()
            .flat_map(|a| a.timing_path.iter().map(|g| g.index))
            .collect();
        let mut free_groups = (1..).filter(|id| !groups.contains(id));
        let mut group_ids = HashMap::new();
        let mut nodes = HashMap::new();
        let mut copies = Vec::new();
        let mut order = 0;
        for effect in &self.animations {
            order = order.max(effect.order);
            let behaviors: Vec<_> = effect
                .behaviors
                .iter()
                .filter_map(|b| {
                    let target = shapes.get(&b.target_id)?;
                    Some(AnimationBehavior {
                        target_id: *target,
                        ..b.clone()
                    })
                })
                .collect();
            if behaviors.is_empty() {
                continue;
            }
            let mut copy = Animation {
                order: effect.order,
                trigger: effect.trigger,
                timing: effect.timing.clone(),
                timing_path: effect.timing_path.clone(),
                behaviors,
            };
            // Outer paths are shared across effects. Inner group indices
            // are scoped to a single effect and can stay local.
            for group in &mut copy.timing_path {
                group.index = *group_ids
                    .entry(group.index)
                    .or_insert_with(|| free_groups.next().unwrap());
            }
            for time in copy.timings_mut() {
                if let Some(id) = &mut time.id {
                    *id = *nodes.entry(*id).or_insert_with(|| free.next().unwrap());
                }
            }
            copies.push(copy);
        }
        // Resolve forward links only once all the copied IDs are known.
        copies.sort_by_key(|a| a.order);
        for effect in &mut copies {
            order = order.saturating_add(1);
            effect.order = order;
            for time in effect.timings_mut() {
                for condition in time.start.iter_mut().chain(&mut time.end) {
                    match &mut condition.source {
                        Some(TimingSource::Shape(id)) => *id = *shapes.get(id).unwrap_or(id),
                        Some(TimingSource::Node(id)) => *id = *nodes.get(id).unwrap_or(id),
                        _ => {}
                    }
                }
            }
        }
        Ok(copies)
    }
}

impl SlideElement {
    fn reidentify(
        &mut self,
        shapes: &mut HashMap<Uuid, Uuid>,
        dx: f32,
        dy: f32,
    ) -> Result<(), String> {
        let id = Uuid::new_v4();
        shapes.insert(self.id(), id);
        let (key, x, y) = match self {
            Self::TextBox(v) => {
                // A copy is independent of the original layout slot.
                v.placeholder = None;
                v.role = Some(TextBoxRole::Other);
                (&mut v.id, &mut v.x, &mut v.y)
            }
            Self::Image(v) => (&mut v.id, &mut v.x, &mut v.y),
            Self::Shape(v) => (&mut v.id, &mut v.x, &mut v.y),
            Self::Chart(v) => (&mut v.id, &mut v.x, &mut v.y),
            Self::Table(v) => (&mut v.id, &mut v.x, &mut v.y),
            Self::Video(v) => (&mut v.id, &mut v.x, &mut v.y),
            Self::Group(group) => {
                group.id = id;
                if dx != 0. || dy != 0. {
                    let mut t = group.resolved_transform();
                    t.frame.x += f64::from(dx);
                    t.frame.y += f64::from(dy);
                    t.validate()?;
                    group.transform = Some(t);
                }
                for element in &mut group.elements {
                    element.reidentify(shapes, 0., 0.)?;
                }
                return Ok(());
            }
        };
        *key = id;
        *x += dx;
        *y += dy;
        if !x.is_finite() || !y.is_finite() {
            return Err("Invalid copy position".into());
        }
        Ok(())
    }

    /// Axis-aligned box in the immediate parent's coordinates, after rotation.
    pub fn bounds(&self) -> SlideRect {
        let rect = |x: f32, y: f32, w: f32, h: f32, angle: f32| {
            (
                SlideRect {
                    x: x.into(),
                    y: y.into(),
                    width: w.into(),
                    height: h.into(),
                },
                f64::from(angle),
            )
        };
        let (frame, rotation) = match self {
            Self::Group(g) => {
                let t = g.resolved_transform();
                (t.frame, t.rotation)
            }
            Self::TextBox(v) => rect(v.x, v.y, v.width, v.height, v.rotation),
            Self::Image(v) => rect(v.x, v.y, v.width, v.height, v.rotation),
            Self::Shape(v) => rect(v.x, v.y, v.width, v.height, v.rotation),
            Self::Chart(v) => rect(v.x, v.y, v.width, v.height, v.rotation),
            Self::Table(v) => rect(v.x, v.y, v.width, v.height, v.rotation),
            Self::Video(v) => rect(v.x, v.y, v.width, v.height, v.rotation),
        };
        let (sin, cos) = rotation.to_radians().sin_cos();
        let width = frame.width * cos.abs() + frame.height * sin.abs();
        let height = frame.height * cos.abs() + frame.width * sin.abs();
        SlideRect {
            x: frame.x + (frame.width - width) / 2.,
            y: frame.y + (frame.height - height) / 2.,
            width,
            height,
        }
    }
}

impl ElementGroup {
    pub fn resolved_transform(&self) -> GroupTransform {
        self.transform
            .unwrap_or_else(|| GroupTransform::enclosing(self.elements.iter()))
    }
}

impl GroupTransform {
    fn enclosing<'a>(items: impl Iterator<Item = &'a SlideElement>) -> Self {
        let mut frames = items.map(SlideElement::bounds);
        let mut frame = frames.next().unwrap_or(SlideRect {
            x: 0.,
            y: 0.,
            width: 1.,
            height: 1.,
        });
        for r in frames {
            let right = (frame.x + frame.width).max(r.x + r.width);
            let bottom = (frame.y + frame.height).max(r.y + r.height);
            frame.x = frame.x.min(r.x);
            frame.y = frame.y.min(r.y);
            frame.width = right - frame.x;
            frame.height = bottom - frame.y;
        }
        frame.width = frame.width.max(1.);
        frame.height = frame.height.max(1.);
        Self {
            frame,
            child: frame,
            rotation: 0.,
            flip: Flip::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(slide: &mut Slide, x: f32) -> Uuid {
        slide.add_shape(x, 10., 40., 20., ShapeType::Rectangle)
    }

    #[test]
    fn grouping_preserves_rotated_extents_and_stacking() {
        let mut slide = Slide::new(SlideLayout::Blank);
        let a = rect(&mut slide, 10.);
        let b = rect(&mut slide, 60.);
        let c = rect(&mut slide, 110.);
        let d = rect(&mut slide, 160.);
        let SlideElement::Shape(shape) = &mut slide.elements[0] else {
            panic!()
        };
        shape.rotation = 90.;
        assert!(slide.group_elements(&[a, a], (1920., 1080.)).is_err());
        assert!(
            slide
                .duplicate_elements(&[b, Uuid::new_v4()], 0., 0.)
                .is_err()
        );
        assert!(slide.duplicate_elements(&[a], f32::NAN, 0.).is_err());
        let id = slide.group_elements(&[c, a], (1920., 1080.)).unwrap();
        assert_eq!(
            slide
                .elements
                .iter()
                .map(SlideElement::id)
                .collect::<Vec<_>>(),
            [b, id, d]
        );
        let SlideElement::Group(group) = &slide.elements[1] else {
            panic!()
        };
        let t = group.resolved_transform();
        assert_eq!(t.frame, t.child);
        assert!((t.frame.x - 20.).abs() < 1e-6 && t.frame.y.abs() < 1e-6);
        assert_eq!((t.frame.width, t.frame.height), (130., 40.));
        assert_eq!(group.elements[0].id(), a);
        assert_eq!(group.elements[1].id(), c);
        assert!(slide.group_elements(&[a, b], (1920., 1080.)).is_err());
    }

    #[test]
    fn copies_remap_shared_groups_and_forward_links_in_both_condition_lists() {
        let mut slide = Slide::new(SlideLayout::Blank);
        let a = rect(&mut slide, 0.);
        let b = rect(&mut slide, 50.);
        let external = rect(&mut slide, 100.);
        let cond = |source| TimingCondition {
            event: Some("onClick".into()),
            source: Some(source),
            delay_ms: Some(0),
        };
        let mut first = Animation::fade(a, 3);
        first.timing_path.push(TimingGroup {
            index: 1,
            kind: TimingGroupKind::Parallel,
            timing: NodeTiming {
                id: Some(10),
                start: vec![cond(TimingSource::Shape(b))],
                ..Default::default()
            },
        });
        first.timing.start = vec![
            cond(TimingSource::Node(31)),
            cond(TimingSource::Shape(external)),
        ];
        first.timing.end = vec![cond(TimingSource::Node(32))];
        first
            .behaviors
            .extend(Animation::fade(external, 0).behaviors);
        let mut last = Animation::fade(b, 5);
        last.timing_path = first.timing_path.clone();
        last.behaviors[0].timing_path.push(TimingGroup {
            index: 1,
            kind: TimingGroupKind::Parallel,
            timing: NodeTiming {
                id: Some(31),
                ..Default::default()
            },
        });
        last.behaviors[0].timing.id = Some(32);
        last.behaviors[0].timing.end = vec![cond(TimingSource::Shape(a))];
        slide.animations = vec![first, last];
        let ids = slide.duplicate_elements(&[b, a], 24., 24.).unwrap();
        let (x, y) = (&slide.animations[2], &slide.animations[3]);
        assert_eq!((x.order, y.order), (6, 7));
        assert_eq!(x.timing_path, y.timing_path);
        assert_ne!(x.timing_path[0].index, 1);
        assert_eq!(
            x.timing_path[0].timing.start,
            [cond(TimingSource::Shape(ids[1]))]
        );
        assert_eq!(x.behaviors.len(), 1);
        assert_eq!(x.behaviors[0].target_id, ids[0]);
        let tail = &y.behaviors[0];
        assert_eq!(tail.target_id, ids[1]);
        assert_eq!(
            x.timing.start,
            [
                cond(TimingSource::Node(tail.timing_path[0].timing.id.unwrap())),
                cond(TimingSource::Shape(external))
            ]
        );
        assert_eq!(
            x.timing.end,
            [cond(TimingSource::Node(tail.timing.id.unwrap()))]
        );
        assert_eq!(tail.timing.end, [cond(TimingSource::Shape(ids[0]))]);
        assert_eq!(slide.timing_ids(|_| true).unwrap().len(), 6);
        assert!(slide.remove_element(b));
        assert_eq!(slide.animations.len(), 2);
        assert_eq!(
            slide
                .timing_ids(|id| ids.contains(id) || *id == external)
                .unwrap()
                .len(),
            3
        );
    }
}
