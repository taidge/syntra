//! Resolve vector-only motion against the geometry at the time of the edit
//! or export. DrawingML paths are already authored and must not be rotated.
use super::*;
use std::cell::OnceCell;
use std::collections::HashMap;

/// The nearest parent's child coordinate box and the linear part of the
/// transformation from that coordinate system to the slide. Translation
/// cancels when taking the difference between a point and a shape centre.
#[derive(Clone, Copy)]
struct Space {
    rect: SlideRect,
    axes: [f64; 4],
}

impl Space {
    fn index(self, elements: &[SlideElement], targets: &mut HashMap<Uuid, (Self, SlideRect)>) {
        for element in elements {
            targets.insert(element.id(), (self, element.bounds()));
            if let SlideElement::Group(group) = element {
                let transform = group.resolved_transform();
                if [transform.frame, transform.child]
                    .iter()
                    .any(|r| r.width <= 0. || r.height <= 0.)
                {
                    // A collapsed ancestor has no usable child coordinate system.
                    continue;
                }
                let [a, b, c, d] = self.axes;
                let [p, q, r, s, _, _] = transform.matrix();
                let child = Space {
                    rect: transform.child,
                    axes: [a * p + c * q, b * p + d * q, a * r + c * s, b * r + d * s],
                };
                child.index(&group.elements, targets);
            }
        }
    }

    fn offsets(
        self,
        mut vectors: AnimationVectors,
        frame: SlideRect,
        page: (f64, f64),
    ) -> Result<AnimationVectors, String> {
        let [a, b, c, d] = self.axes;
        let r = self.rect;
        if r.width <= 0. || r.height <= 0. || page.0 <= 0. || page.1 <= 0. {
            return Err("Motion requires a non-empty parent coordinate space".into());
        }
        let units = |value: f64| {
            let n = value.round();
            if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&n) {
                return Err("Motion offset outside PPTX coordinate range".to_owned());
            }
            Ok(n as i32)
        };
        let relative = |point: &mut AnimationPoint, absolute: bool| -> Result<(), String> {
            let mut x = f64::from(point.x) * r.width;
            let mut y = f64::from(point.y) * r.height;
            if absolute {
                x -= (frame.x + frame.width / 2. - r.x) * 100_000.;
                y -= (frame.y + frame.height / 2. - r.y) * 100_000.;
            }
            // Keep all intermediate positions in floating point. Only the
            // final slide offsets use integer thousandths of a percent.
            point.x = units((a * x + c * y) / page.0)?;
            point.y = units((b * x + d * y) / page.1)?;
            Ok(())
        };
        for p in [&mut vectors.from, &mut vectors.to].into_iter().flatten() {
            relative(p, true)?;
        }
        if let Some(delta) = &mut vectors.by {
            relative(delta, false)?;
        }
        Ok(vectors)
    }
}

/// Build the geometry index once, only if a parent-space vector needs it.
pub fn motion_projector(
    elements: &[SlideElement],
    page: (f64, f64),
) -> impl Fn(&Uuid, &MotionPath) -> Result<Option<AnimationVectors>, String> + '_ {
    let targets = OnceCell::new();
    move |id, motion| {
        if motion.path.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            return Ok(None);
        }
        let mut vectors = motion.vectors;
        if vectors.to.is_some() {
            vectors.by = None;
        }
        if motion.origin == MotionOrigin::Parent {
            let targets = targets.get_or_init(|| {
                let mut targets = HashMap::new();
                Space {
                    rect: SlideRect {
                        x: 0.,
                        y: 0.,
                        width: page.0,
                        height: page.1,
                    },
                    axes: [1., 0., 0., 1.],
                }
                .index(elements, &mut targets);
                targets
            });
            let (space, frame) = targets
                .get(id)
                .ok_or("Missing motion target or empty parent coordinate space")?;
            vectors = space.offsets(vectors, *frame, page)?;
        }
        Ok(Some(vectors))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_motion_keeps_precision_across_rotations_and_rejects_collapsed_ancestors() {
        let mut slide = Slide::new(SlideLayout::Blank);
        let id = slide.add_shape(10., 20., 40., 20., ShapeType::Rectangle);
        let other = slide.add_shape(50., 20., 40., 20., ShapeType::Rectangle);
        let page = (400., 200.);
        let inner = slide.group_elements(&[id, other], page).unwrap();
        let sibling = slide.add_shape(90., 20., 80., 20., ShapeType::Rectangle);
        slide.group_elements(&[inner, sibling], page).unwrap();
        let path = MotionPath {
            origin: MotionOrigin::Parent,
            vectors: AnimationVectors {
                from: Some(AnimationPoint { x: 25000, y: 50000 }),
                by: Some(AnimationPoint { x: 50000, y: 0 }),
                ..Default::default()
            },
            ..Default::default()
        };
        let SlideElement::Group(outer) = &mut slide.elements[0] else {
            panic!()
        };
        let t = outer.transform.as_mut().unwrap();
        t.frame.width *= 2.;
        t.frame.x += 130.;
        t.rotation = -30.;
        let SlideElement::Group(inner) = &mut outer.elements[0] else {
            panic!()
        };
        inner.transform.as_mut().unwrap().rotation = 30.;
        // A local 40-unit shift becomes (20√3,20), then (40√3,20),
        // then (70,-10√3). Outer translation cannot affect the delta.
        let v = motion_projector(&slide.elements, page)(&id, &path)
            .unwrap()
            .unwrap();
        assert_eq!(v.from, Some(AnimationPoint { x: 0, y: 0 }));
        assert_eq!(v.by, Some(AnimationPoint { x: 17500, y: -8660 }));
        let SlideElement::Group(outer) = &mut slide.elements[0] else {
            panic!()
        };
        outer.transform.as_mut().unwrap().child.height = 0.;
        assert!(motion_projector(&slide.elements, page)(&id, &path).is_err());
        assert_eq!(
            motion_projector(&slide.elements, page)(
                &sibling,
                &MotionPath {
                    path: Some("M 0 0 L 1 1 E".into()),
                    ..path
                }
            )
            .unwrap(),
            None
        );
    }
}
