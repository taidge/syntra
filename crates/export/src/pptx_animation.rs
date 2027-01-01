use super::{HashMap, Uuid, escape_xml};
use std::fmt::Write;
use syntra_doc_engine::slides::*;

fn value(v: &TimeValue) -> String {
    match v {
        TimeValue::Indefinite => "indefinite".into(),
        TimeValue::Value(n) => n.to_string(),
    }
}

// Some players ignore repeatDur when both limits are present. Emit only
// the binding limit when it can be determined without rounding or guessing
// the implicit duration of a container. Keep both on the editable model.
fn repeat_limits(t: &NodeTiming) -> (Option<&TimeValue>, Option<&TimeValue>) {
    use TimeValue::{Indefinite, Value};
    let count = t.repeat_count.as_ref();
    let limit = t.repeat_duration_ms.as_ref();
    match (count, limit, &t.duration_ms) {
        (Some(Indefinite), Some(_), _) | (Some(_), Some(_), Some(Indefinite)) => (None, limit),
        (Some(_), Some(Indefinite), _) => (count, None),
        (Some(Value(n)), Some(Value(ms)), Some(Value(duration))) => {
            if u64::from(*n) * u64::from(*duration) <= u64::from(*ms) * 1000 {
                (count, None)
            } else {
                (None, limit)
            }
        }
        _ => (count, limit),
    }
}

fn begin(
    xml: &mut String,
    t: &NodeTiming,
    attributes: &str,
    shapes: &HashMap<Uuid, u32>,
    allocate: &mut impl FnMut() -> u32,
) {
    let id = t.id.unwrap_or_else(allocate);
    write!(xml, r#"<p:cTn id="{id}"{attributes}"#).unwrap();
    let (count, limit) = repeat_limits(t);
    for (name, v) in [
        ("dur", t.duration_ms.as_ref()),
        ("repeatCount", count),
        ("repeatDur", limit),
    ] {
        if let Some(v) = v {
            write!(xml, " {name}=\"{}\"", value(v)).unwrap();
        }
    }
    xml.push('>');
    for (tag, list) in [("stCondLst", &t.start), ("endCondLst", &t.end)] {
        if list.is_empty() {
            continue;
        }
        write!(xml, "<p:{tag}>").unwrap();
        for cond in list {
            let delay = cond
                .delay_ms
                .map_or_else(|| "indefinite".into(), |v| v.to_string());
            write!(xml, "<p:cond delay=\"{delay}\"").unwrap();
            if let Some(event) = &cond.event {
                // A timing-node dependency is a syncbase reference. Impress
                // waits forever on an onEnd event with a p:tn source. Leave
                // shape/slide events alone: those are actual event listeners.
                let event = match (event.as_str(), &cond.source) {
                    ("onEnd", Some(TimingSource::Node(_))) => "end",
                    (name, _) => name,
                };
                write!(xml, " evt=\"{}\"", escape_xml(event)).unwrap();
            }
            match &cond.source {
                None => xml.push_str("/>"),
                Some(TimingSource::Node(n)) => {
                    write!(xml, "><p:tn val=\"{n}\"/></p:cond>").unwrap()
                }
                Some(TimingSource::Shape(id)) => write!(
                    xml,
                    "><p:tgtEl><p:spTgt spid=\"{}\"/></p:tgtEl></p:cond>",
                    shapes[id]
                )
                .unwrap(),
                Some(TimingSource::Slide) => {
                    xml.push_str("><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond>")
                }
            }
        }
        write!(xml, "</p:{tag}>").unwrap();
    }
}

fn effect(e: &AnimationEffect) -> (&'static str, u32, &'static str) {
    use AnimationEffect::*;
    match e {
        Appear | Visibility(true) => ("appear", 1, "entr"),
        Fade => ("fade", 10, "entr"),
        FlyIn => ("slide", 2, "entr"),
        Zoom => ("zoom", 23, "entr"),
        Pulse => ("pulse", 26, "emph"),
        Disappear | Visibility(false) => ("fade", 10, "exit"),
        Scale { .. } => ("", 6, "emph"),
        Motion(_) => ("", 0, "path"),
    }
}

fn close_groups(xml: &mut String, groups: &[TimingGroup]) {
    for group in groups.iter().rev() {
        xml.push_str(if group.kind != TimingGroupKind::Parallel {
            "</p:childTnLst></p:cTn></p:seq>"
        } else {
            "</p:childTnLst></p:cTn></p:par>"
        });
    }
}

// Native slideshow readers expect a click group and a parallel start group
// between mainSeq and its effects. Preserve existing explicit timelines.
fn playback_paths(animations: &[&Animation]) -> Vec<Vec<TimingGroup>> {
    let used = animations
        .iter()
        .flat_map(|a| a.timing_path.iter().map(|g| g.index))
        .collect::<std::collections::HashSet<_>>();
    let mut free = (0..).filter(|i| !used.contains(i));
    let mut group = |delay_ms| TimingGroup {
        index: free.next().unwrap(),
        kind: TimingGroupKind::Parallel,
        timing: NodeTiming {
            start: vec![TimingCondition {
                delay_ms,
                ..TimingCondition::at(0)
            }],
            ..Default::default()
        },
    };
    let mut wrappers = HashMap::new();
    for animation in animations {
        if let [g] = animation.timing_path.as_slice()
            && g.kind == TimingGroupKind::Parallel
        {
            wrappers.entry(g.index).or_insert_with(|| {
                let click = matches!(animation.trigger, AnimationTrigger::OnClick);
                group((!click).then_some(0))
            });
        }
    }
    let mut flat = Vec::new();
    animations
        .iter()
        .map(|a| {
            let mut path = a.timing_path.clone();
            if let Some(first) = path.first() {
                flat.clear();
                if let Some(wrapper) = wrappers.get(&first.index) {
                    if first.timing.start.iter().any(|c| c.delay_ms.is_none()) {
                        if path.len() == 1 {
                            let mut inner = wrapper.clone();
                            inner.timing.start = vec![TimingCondition::at(0)];
                            path.push(inner);
                        }
                    } else {
                        path.insert(0, wrapper.clone());
                    }
                }
                return path;
            }
            let click = matches!(a.trigger, AnimationTrigger::OnClick);
            if flat.is_empty() || click {
                flat = vec![group((!click).then_some(0)), group(Some(0))];
            }
            flat.clone()
        })
        .collect()
}

fn enter_path(
    xml: &mut String,
    previous: &[TimingGroup],
    path: &[TimingGroup],
    opened: &mut std::collections::HashSet<u32>,
    shapes: &HashMap<Uuid, u32>,
    allocate: &mut impl FnMut() -> u32,
) -> Result<(), String> {
    let common = previous
        .iter()
        .zip(path)
        .take_while(|(a, b)| a == b)
        .count();
    close_groups(xml, &previous[common..]);
    for g in &path[common..] {
        if !opened.insert(g.index) {
            return Err("animation group split by reordering".into());
        }
        let mut attrs = String::from(r#" fill="hold""#);
        match &g.kind {
            TimingGroupKind::Parallel => xml.push_str("<p:par>"),
            TimingGroupKind::Sequence => xml.push_str("<p:seq>"),
            TimingGroupKind::Interactive {
                restart,
                event_filter,
            } => {
                xml.push_str(r#"<p:seq concurrent="1" nextAc="seek">"#);
                attrs.push_str(r#" nodeType="interactiveSeq""#);
                for (name, value) in [("restart", restart), ("evtFilter", event_filter)] {
                    if let Some(value) = value {
                        write!(attrs, r#" {name}="{}""#, escape_xml(value)).unwrap();
                    }
                }
            }
        }
        begin(xml, &g.timing, &attrs, shapes, allocate);
        xml.push_str("<p:childTnLst>");
    }
    Ok(())
}

pub fn write(
    slide: &Slide,
    page: &PresentationMetadata,
    shapes: &HashMap<Uuid, u32>,
    xml: &mut String,
) -> Result<(), String> {
    if slide.animations.is_empty() {
        return Ok(());
    }
    let ids = slide.timing_ids(|id| shapes.contains_key(id))?;
    let mut free = (1..).filter(|i| !ids.contains(i));
    let mut allocate = || free.next().unwrap();
    let root = allocate();
    let seq = allocate();
    write!(xml,r#"<p:timing><p:tnLst><p:par><p:cTn id="{root}" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="{seq}" dur="indefinite" nodeType="mainSeq"><p:childTnLst>"#).unwrap();
    let (mut interactive, mut main): (Vec<_>, Vec<_>) = slide.animations.iter().partition(|a| {
        a.timing_path
            .first()
            .is_some_and(|g| matches!(g.kind, TimingGroupKind::Interactive { .. }))
    });
    let project = motion_projector(
        &slide.elements,
        (page.slide_width.into(), page.slide_height.into()),
    );
    write_effects(&mut main, shapes, xml, &project, &mut allocate)?;
    xml.push_str(
        r#"</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq>"#,
    );
    write_effects(&mut interactive, shapes, xml, &project, &mut allocate)?;
    xml.push_str("</p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>");
    Ok(())
}

fn write_effects(
    animations: &mut [&Animation],
    shapes: &HashMap<Uuid, u32>,
    xml: &mut String,
    project: &impl Fn(&Uuid, &MotionPath) -> Result<Option<AnimationVectors>, String>,
    mut allocate: impl FnMut() -> u32,
) -> Result<(), String> {
    animations.sort_by_key(|a| a.order);
    let mut previous: &[TimingGroup] = &[];
    let mut opened = std::collections::HashSet::new();
    let paths = playback_paths(animations);
    for (animation, path) in animations.iter().zip(&paths) {
        enter_path(xml, previous, path, &mut opened, shapes, &mut allocate)?;
        previous = path;
        let trigger = match animation.trigger {
            AnimationTrigger::OnClick => "clickEffect",
            AnimationTrigger::WithPrevious => "withEffect",
            AnimationTrigger::AfterPrevious => "afterEffect",
        };
        let primary = animation
            .behaviors
            .iter()
            .find(|b| !matches!(b.effect, AnimationEffect::Visibility(_)))
            .unwrap_or(&animation.behaviors[0]);
        let (_, preset, class) = effect(&primary.effect);
        xml.push_str("<p:par>");
        begin(
            xml,
            &animation.timing,
            &format!(
                r#" presetID="{preset}" presetClass="{class}" nodeType="{trigger}" fill="hold""#
            ),
            shapes,
            &mut allocate,
        );
        xml.push_str("<p:childTnLst>");
        let mut inner = &[][..];
        let mut inner_opened = std::collections::HashSet::new();
        for b in &animation.behaviors {
            enter_path(
                xml,
                inner,
                &b.timing_path,
                &mut inner_opened,
                shapes,
                &mut allocate,
            )?;
            inner = &b.timing_path;
            let mut projected = None;
            let tag = match &b.effect {
                AnimationEffect::Motion(motion) => {
                    projected = project(&b.target_id, motion)?;
                    let origin = match (motion.origin, projected) {
                        (MotionOrigin::Parent, None) => "parent",
                        _ => "layout",
                    };
                    write!(xml, r#"<p:animMotion origin="{origin}""#).unwrap();
                    if let Some(line) = projected.and_then(vector_line) {
                        write!(xml, r#" path="{line}""#).unwrap();
                    } else if let Some(path) = &motion.path {
                        write!(xml, r#" path="{}""#, escape_xml(path)).unwrap();
                    }
                    if let Some(angle) = motion.relative_angle {
                        write!(xml, r#" rAng="{angle}""#).unwrap();
                    }
                    if let Some(mode) = motion.edit_mode {
                        let value = match mode {
                            MotionEditMode::Fixed => "fixed",
                            MotionEditMode::Relative => "relative",
                        };
                        write!(xml, r#" pathEditMode="{value}""#).unwrap();
                    }
                    if let Some(types) = &motion.point_types {
                        write!(xml, r#" ptsTypes="{}""#, escape_xml(types)).unwrap();
                    }
                    xml.push('>');
                    "animMotion"
                }
                AnimationEffect::Scale { zoom_contents, .. } => {
                    xml.push_str("<p:animScale");
                    if let Some(zoom) = zoom_contents {
                        write!(xml, r#" zoomContents="{}""#, u8::from(*zoom)).unwrap();
                    }
                    xml.push('>');
                    "animScale"
                }
                AnimationEffect::Visibility(_) => {
                    xml.push_str("<p:set>");
                    "set"
                }
                e => {
                    let (filter, _, class) = effect(e);
                    write!(
                        xml,
                        r#"<p:animEffect transition="{}" filter="{filter}">"#,
                        if class == "exit" { "out" } else { "in" }
                    )
                    .unwrap();
                    "animEffect"
                }
            };
            xml.push_str("<p:cBhvr>");
            begin(xml, &b.timing, " fill=\"hold\"", shapes, &mut allocate);
            write!(
                xml,
                r#"</p:cTn><p:tgtEl><p:spTgt spid="{}"/></p:tgtEl>"#,
                shapes[&b.target_id]
            )
            .unwrap();
            if let AnimationEffect::Visibility(show) = b.effect {
                write!(xml,r#"<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="{}"/></p:to>"#,if show{"visible"}else{"hidden"}).unwrap();
            } else if let Some((x, y, vectors, center)) = match &b.effect {
                AnimationEffect::Motion(m) => Some((
                    "ppt_x",
                    "ppt_y",
                    projected.as_ref().unwrap_or(&m.vectors),
                    m.rotation_center,
                )),
                AnimationEffect::Scale { vectors, .. } => Some(("ppt_w", "ppt_h", vectors, None)),
                _ => None,
            } {
                write!(xml,"<p:attrNameLst><p:attrName>{x}</p:attrName><p:attrName>{y}</p:attrName></p:attrNameLst></p:cBhvr>").unwrap();
                for (name, point) in [
                    ("by", vectors.by),
                    ("from", vectors.from),
                    ("to", vectors.to),
                    ("rCtr", center),
                ] {
                    if let Some(AnimationPoint { x, y }) = point {
                        write!(xml, r#"<p:{name} x="{x}" y="{y}"/>"#).unwrap();
                    }
                }
            } else {
                xml.push_str("</p:cBhvr>");
            }
            write!(xml, "</p:{tag}>").unwrap();
        }
        close_groups(xml, inner);
        xml.push_str("</p:childTnLst></p:cTn></p:par>");
    }
    close_groups(xml, previous);
    Ok(())
}

// Both Office and Impress require an explicit path for reliable playback.
pub(super) fn vector_line(vectors: AnimationVectors) -> Option<String> {
    let AnimationVectors { from, to, by } = vectors;
    let start = from.unwrap_or(AnimationPoint { x: 0, y: 0 });
    let (end, relative) = match (to, by) {
        (Some(to), None) => (to, false),
        (None, Some(by)) => (by, true),
        _ => return None,
    };
    let axis = |a: i32, b: i32| {
        let a = i64::from(a);
        let b = i64::from(b) + if relative { a } else { 0 };
        (a as f64 / 100_000., b as f64 / 100_000.)
    };
    let (x, u) = axis(start.x, end.x);
    let (y, v) = axis(start.y, end.y);
    Some(format!("M {x} {y} L {u} {v} E"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vector_line_requires_unambiguous_layout_offsets_and_wide_addition() {
        let delta = AnimationPoint {
            x: i32::MAX,
            y: i32::MIN,
        };
        let mut vectors = AnimationVectors {
            by: Some(delta),
            ..Default::default()
        };
        assert_eq!(
            vector_line(vectors).as_deref(),
            Some("M 0 0 L 21474.83647 -21474.83648 E")
        );
        vectors.from = Some(delta);
        assert_eq!(
            vector_line(vectors).as_deref(),
            Some("M 21474.83647 -21474.83648 L 42949.67294 -42949.67296 E")
        );
        vectors.to = Some(delta);
        assert_eq!(vector_line(vectors), None);
    }

    #[test]
    fn tighter_repeat_bound_is_selected_without_rounding() {
        use TimeValue::{Indefinite, Value};
        let mut t = NodeTiming {
            duration_ms: Some(Value(1201)),
            repeat_count: Some(Value(1500)),
            repeat_duration_ms: Some(Value(1801)),
            ..Default::default()
        };
        assert_eq!(repeat_limits(&t), (None, Some(&Value(1801))));
        t.repeat_duration_ms = Some(Value(1802));
        assert_eq!(repeat_limits(&t), (Some(&Value(1500)), None));
        t.duration_ms = None;
        assert_eq!(repeat_limits(&t), (Some(&Value(1500)), Some(&Value(1802))));
        t.repeat_duration_ms = Some(Indefinite);
        assert_eq!(repeat_limits(&t), (Some(&Value(1500)), None));
        t.duration_ms = Some(Indefinite);
        assert_eq!(repeat_limits(&t), (None, Some(&Indefinite)));
        t.repeat_count = Some(Indefinite);
        t.repeat_duration_ms = Some(Value(800));
        assert_eq!(repeat_limits(&t), (None, Some(&Value(800))));
        t.duration_ms = Some(Value(u32::MAX));
        t.repeat_count = Some(Value(u32::MAX));
        assert_eq!(repeat_limits(&t), (None, Some(&Value(800))));
    }

    #[test]
    fn only_node_end_dependencies_use_syncbase_timing() {
        let shape = Uuid::new_v4();
        let write = |event: &str, source: TimingSource| {
            let mut xml = String::new();
            let cond = TimingCondition {
                event: Some(event.into()),
                source: Some(source),
                delay_ms: Some(350),
            };
            let t = NodeTiming {
                start: vec![cond.clone()],
                end: vec![cond],
                ..Default::default()
            };
            begin(&mut xml, &t, "", &HashMap::from([(shape, 9)]), &mut || 7);
            xml
        };
        let canonical = write("end", TimingSource::Node(50));
        assert_eq!(write("onEnd", TimingSource::Node(50)), canonical);
        assert_eq!(
            canonical
                .matches(r#"delay="350" evt="end"><p:tn val="50"/>"#)
                .count(),
            2
        );
        for source in [TimingSource::Slide, TimingSource::Shape(shape)] {
            assert_eq!(write("onEnd", source).matches(r#"evt="onEnd""#).count(), 2);
        }
        assert!(write("onClick", TimingSource::Node(50)).contains(r#"evt="onClick""#));
    }
}
