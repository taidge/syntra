//! A Word run is a formatting boundary, not necessarily a Unicode boundary.
use super::TextRun;
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

/// Let the first scalar of an extended grapheme own its formatting. Keep all
/// code points in order so comment and revision offsets need no adjustment.
pub fn join_run_graphemes(runs: &mut Vec<TextRun>) {
    join(
        runs,
        |r| (!r.is_object()).then_some((&r.text, r.link.as_deref())),
        |r, text| r.text = text.to_owned(),
    );
}

pub(super) fn join_json_runs(runs: &mut Vec<Value>) {
    join(
        runs,
        |r| {
            if super::is_inline_object(r) {
                return None;
            }
            Some((r["text"].as_str()?, r["link"].as_str()))
        },
        |r, text| r["text"] = text.into(),
    );
}

fn join<R>(
    runs: &mut Vec<R>,
    read: impl Fn(&R) -> Option<(&str, Option<&str>)>,
    write: impl Fn(&mut R, &str),
) {
    if runs.len() < 2 {
        return;
    }
    let mut removed = Vec::new();
    let mut offset = 0;
    // Never move a character into or out of a hyperlink or across an object.
    for group in runs
        .chunk_by_mut(|a, b| matches!((read(a), read(b)), (Some((_, l)), Some((_, r))) if l == r))
    {
        let start = offset;
        offset += group.len();
        if group.len() < 2
            || group.iter().all(|r| {
                let s = read(r).unwrap().0;
                s.is_ascii() && !s.ends_with('\r')
            })
        {
            continue;
        }
        // Segment once across the whole span. Pairwise comparisons lose the
        // context of regional indicators and ZWJ sequences spanning many runs.
        let text: String = group.iter().map(|r| read(r).unwrap().0).collect();
        let mut clusters = text.graphemes(true);
        let (mut source, mut aligned) = (0, 0);
        for (index, run) in group.iter_mut().enumerate() {
            let len = read(run).unwrap().0.len();
            if len == 0 {
                continue;
            }
            let begin = aligned;
            let original = source;
            source += len;
            while aligned < source {
                aligned += clusters.next().unwrap().len();
            }
            if aligned == begin {
                removed.push(start + index);
            } else if original != begin || source != aligned {
                write(run, &text[begin..aligned]);
            }
        }
    }
    if !removed.is_empty() {
        let mut removed = removed.into_iter().peekable();
        let mut index = 0;
        runs.retain(|_| {
            let keep = removed.next_if_eq(&index).is_none();
            index += 1;
            keep
        });
    }
}
