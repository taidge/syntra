//! Pure operation planning and replay, in committed server order.
use crate::{OpType, Operation};
use serde_json::Value;
use syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES;

#[derive(Debug, PartialEq, Eq)]
pub enum EditError {
    Conflict(String),
    Validation(String),
}

/// A pending edit is prepared against the original document for text deletions.
/// Feed committed effects in order, then apply the returned effects in order.
pub struct PendingEdit {
    kind: String,
    op: Operation,
    deletion: Option<DeletionIntent>,
}

impl PendingEdit {
    pub fn new(mut op: Operation, kind: &str, base: &Value) -> Result<Self, EditError> {
        validate_operation_budget(&op.op_type)?;
        canonicalize_operation(&mut op.op_type, kind);
        let deletion = if matches!(op.op_type, OpType::Delete { .. }) {
            Some(DeletionIntent::from_content(base, &op.op_type)?)
        } else {
            None
        };
        Ok(Self {
            kind: kind.into(),
            op,
            deletion,
        })
    }
    pub fn after(mut self, previous: &mut Operation) -> Result<Self, EditError> {
        validate_operation_budget(&previous.op_type)?;
        canonicalize_operation(&mut previous.op_type, &self.kind);
        if let Some(intent) = &mut self.deletion {
            intent.rebase(&self.op, previous)?;
        } else {
            self.op = rebase_operation(self.op, previous)?;
        }
        Ok(self)
    }
    pub fn finish(mut self, version: u64) -> Result<(Operation, Vec<OpType>), EditError> {
        let effects = self
            .deletion
            .map(|intent| intent.effects())
            .unwrap_or_else(|| vec![self.op.op_type.clone()]);
        for effect in &effects {
            validate_operation_budget(effect)?;
        }
        self.op.op_type = effects[0].clone();
        self.op.base_version = version;
        Ok((self.op, effects))
    }
}

fn operation_path_mut(op: &mut OpType) -> &mut Vec<String> {
    match op {
        OpType::Insert { path, .. }
        | OpType::Delete { path, .. }
        | OpType::Replace { path, .. }
        | OpType::SetProperty { path, .. }
        | OpType::DeleteProperty { path, .. }
        | OpType::InsertElement { path, .. }
        | OpType::RemoveElement { path, .. }
        | OpType::MoveElement { path, .. } => path,
    }
}

fn operation_path(op: &OpType) -> &[String] {
    match op {
        OpType::Insert { path, .. }
        | OpType::Delete { path, .. }
        | OpType::Replace { path, .. }
        | OpType::SetProperty { path, .. }
        | OpType::DeleteProperty { path, .. }
        | OpType::InsertElement { path, .. }
        | OpType::RemoveElement { path, .. }
        | OpType::MoveElement { path, .. } => path,
    }
}

fn moved_element(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < to && index > from && index <= to {
        index - 1
    } else if to < from && index >= to && index < from {
        index + 1
    } else {
        index
    }
}

fn element_after(index: usize, previous: &OpType) -> Result<usize, EditError> {
    match previous {
        OpType::InsertElement {
            index: inserted, ..
        } if index >= *inserted => index.checked_add(1).ok_or_else(invalid),
        OpType::RemoveElement { index: removed, .. } if index == *removed => Err(conflict()),
        OpType::RemoveElement { index: removed, .. } if index > *removed => Ok(index - 1),
        OpType::MoveElement {
            from_index,
            to_index,
            ..
        } => Ok(moved_element(index, *from_index, *to_index)),
        _ => Ok(index),
    }
}

/// Array edits move addressed descendants too, not only operations targeting
/// the array itself. Otherwise an edit to body[1] can silently hit its neighbour
/// after someone inserts, removes or moves body[0].
fn rebase_operation(mut op: Operation, previous: &Operation) -> Result<Operation, EditError> {
    let previous_path = operation_path(&previous.op_type);
    let replaced = match &previous.op_type {
        OpType::Replace { path, .. } => Some(path.clone()),
        OpType::SetProperty { path, key, .. } | OpType::DeleteProperty { path, key } => {
            let mut target = path.clone();
            target.push(key.clone());
            Some(target)
        }
        _ => None,
    };
    if let Some(replaced) = replaced {
        let path = operation_path(&op.op_type);
        if path.starts_with(&replaced) {
            // Replacement requests have their own old-value compare. Positional
            // edits cannot safely infer an index through an arbitrary replacement.
            if !matches!(&op.op_type, OpType::Replace { path, .. } if path == &replaced) {
                return Err(conflict());
            }
        }
    }
    if matches!(
        previous.op_type,
        OpType::InsertElement { .. } | OpType::RemoveElement { .. } | OpType::MoveElement { .. }
    ) {
        let path = operation_path_mut(&mut op.op_type);
        if path.len() > previous_path.len() && path.starts_with(previous_path) {
            let index = path[previous_path.len()]
                .parse::<usize>()
                .map_err(|_| invalid())?;
            path[previous_path.len()] = element_after(index, &previous.op_type)?.to_string();
        } else if path == previous_path {
            match &mut op.op_type {
                OpType::MoveElement {
                    from_index,
                    to_index,
                    ..
                } => {
                    *from_index = element_after(*from_index, &previous.op_type)?;
                    *to_index = element_after(*to_index, &previous.op_type)?;
                    return Ok(op);
                }
                OpType::RemoveElement { index, .. }
                    if matches!(previous.op_type, OpType::MoveElement { .. }) =>
                {
                    *index = element_after(*index, &previous.op_type)?;
                    return Ok(op);
                }
                OpType::InsertElement { index, .. } => {
                    if let OpType::MoveElement {
                        from_index,
                        to_index,
                        ..
                    } = &previous.op_type
                    {
                        let after_removal = if *index > *from_index {
                            *index - 1
                        } else {
                            *index
                        };
                        *index = if after_removal > *to_index {
                            after_removal.checked_add(1).ok_or_else(invalid)?
                        } else {
                            after_removal
                        };
                        return Ok(op);
                    }
                }
                _ => {}
            }
        }
    }
    match (&mut op.op_type, &previous.op_type) {
        (
            OpType::Insert { path, index, .. },
            OpType::Insert {
                path: other,
                index: at,
                content,
            },
        ) if path == other && *index >= *at => {
            *index = index
                .checked_add(content.chars().count())
                .ok_or_else(invalid)?;
        }
        (
            OpType::Insert { path, index, .. },
            OpType::Delete {
                path: other,
                index: at,
                length,
                ..
            },
        ) if path == other && *index > *at => {
            *index = index.saturating_sub(*length).max(*at);
        }
        (
            OpType::InsertElement { path, index, .. },
            OpType::InsertElement {
                path: other,
                index: at,
                ..
            },
        ) if path == other && *index >= *at => {
            *index = index.checked_add(1).ok_or_else(invalid)?;
        }
        (
            OpType::InsertElement { path, index, .. },
            OpType::RemoveElement {
                path: other,
                index: at,
                ..
            },
        ) if path == other && *index > *at => *index -= 1,
        (
            OpType::RemoveElement { path, index, .. },
            OpType::RemoveElement {
                path: other,
                index: at,
                ..
            },
        ) if path == other && index == at => {
            op.op_type = OpType::Delete {
                path: std::mem::take(path),
                index: 0,
                length: 0,
                removed_content: None,
            };
        }
        (OpType::RemoveElement { path, index, .. }, prior) if path == previous_path => {
            *index = element_after(*index, prior)?;
        }
        _ => {}
    }
    Ok(op)
}

struct DeletionSpan {
    start: usize,
    end: usize,
    removed: String,
}

/// A selection refers to original characters, not to whatever happens to occupy
/// the same numeric range after another author inserts text inside it.
struct DeletionIntent {
    path: Vec<String>,
    spans: Vec<DeletionSpan>,
}

fn char_byte(text: &str, index: usize) -> Result<usize, EditError> {
    text.char_indices()
        .map(|(byte, _)| byte)
        .chain(std::iter::once(text.len()))
        .nth(index)
        .ok_or_else(invalid)
}

impl DeletionIntent {
    fn from_content(content: &Value, op: &OpType) -> Result<Self, EditError> {
        let OpType::Delete {
            path,
            index,
            length,
            removed_content,
        } = op
        else {
            return Err(invalid());
        };
        let mut value = content;
        for part in path {
            value = if value.is_array() {
                value.get(part.parse::<usize>().map_err(|_| invalid())?)
            } else {
                value.get(part)
            }
            .ok_or_else(invalid)?;
        }
        let text = value.as_str().ok_or_else(invalid)?;
        let end = index.checked_add(*length).ok_or_else(invalid)?;
        let selected = &text[char_byte(text, *index)?..char_byte(text, end)?];
        if removed_content
            .as_ref()
            .is_some_and(|removed| removed != selected)
        {
            return Err(conflict());
        }
        Ok(Self {
            path: path.clone(),
            spans: if *length == 0 {
                vec![]
            } else {
                vec![DeletionSpan {
                    start: *index,
                    end,
                    removed: selected.to_owned(),
                }]
            },
        })
    }

    fn rebase(&mut self, template: &Operation, previous: &Operation) -> Result<(), EditError> {
        if operation_path(&previous.op_type) == self.path {
            match &previous.op_type {
                OpType::Insert { index, content, .. } => {
                    let inserted = content.chars().count();
                    let mut next = Vec::with_capacity(self.spans.len() + 1);
                    for span in self.spans.drain(..) {
                        if *index <= span.start {
                            next.push(DeletionSpan {
                                start: span.start.checked_add(inserted).ok_or_else(invalid)?,
                                end: span.end.checked_add(inserted).ok_or_else(invalid)?,
                                removed: span.removed,
                            });
                        } else if *index >= span.end {
                            next.push(span);
                        } else {
                            let split = char_byte(&span.removed, index - span.start)?;
                            next.push(DeletionSpan {
                                start: span.start,
                                end: *index,
                                removed: span.removed[..split].to_owned(),
                            });
                            next.push(DeletionSpan {
                                start: index.checked_add(inserted).ok_or_else(invalid)?,
                                end: span.end.checked_add(inserted).ok_or_else(invalid)?,
                                removed: span.removed[split..].to_owned(),
                            });
                        }
                    }
                    self.spans = next;
                    self.merge_adjacent();
                    return Ok(());
                }
                OpType::Delete { index, length, .. } => {
                    let removed_end = index.checked_add(*length).ok_or_else(invalid)?;
                    let shifted = |position: usize| {
                        if position <= *index {
                            position
                        } else if position >= removed_end {
                            position - length
                        } else {
                            *index
                        }
                    };
                    let mut next = Vec::with_capacity(self.spans.len());
                    for span in self.spans.drain(..) {
                        let left_end = span.end.min(*index);
                        if span.start < left_end {
                            let end_byte = char_byte(&span.removed, left_end - span.start)?;
                            next.push(DeletionSpan {
                                start: shifted(span.start),
                                end: shifted(left_end),
                                removed: span.removed[..end_byte].to_owned(),
                            });
                        }
                        let right_start = span.start.max(removed_end);
                        if right_start < span.end {
                            let start_byte = char_byte(&span.removed, right_start - span.start)?;
                            next.push(DeletionSpan {
                                start: shifted(right_start),
                                end: shifted(span.end),
                                removed: span.removed[start_byte..].to_owned(),
                            });
                        }
                    }
                    self.spans = next;
                    self.merge_adjacent();
                    return Ok(());
                }
                _ => {}
            }
        }
        let mut probe = template.clone();
        probe.op_type = OpType::Delete {
            path: self.path.clone(),
            index: 0,
            length: 0,
            removed_content: None,
        };
        self.path = operation_path(&rebase_operation(probe, previous)?.op_type).to_vec();
        Ok(())
    }

    fn merge_adjacent(&mut self) {
        let mut merged: Vec<DeletionSpan> = Vec::with_capacity(self.spans.len());
        for span in self.spans.drain(..) {
            if let Some(previous) = merged.last_mut()
                && previous.end == span.start
            {
                previous.end = span.end;
                previous.removed.push_str(&span.removed);
            } else {
                merged.push(span);
            }
        }
        self.spans = merged;
    }

    fn effects(&self) -> Vec<OpType> {
        if self.spans.is_empty() {
            return vec![OpType::Delete {
                path: self.path.clone(),
                index: 0,
                length: 0,
                removed_content: Some(String::new()),
            }];
        }
        self.spans
            .iter()
            .rev()
            .map(|span| OpType::Delete {
                path: self.path.clone(),
                index: span.start,
                length: span.end - span.start,
                removed_content: Some(span.removed.clone()),
            })
            .collect()
    }
}

fn canonicalize_operation(op: &mut OpType, kind: &str) {
    let path = operation_path_mut(op);
    if path
        .first()
        .is_some_and(|segment| segment == kind || (kind == "calc" && segment == "workbook"))
    {
        path.remove(0);
    }
}

pub fn validate_operation_budget(op: &OpType) -> Result<(), EditError> {
    let (path, offsets): (&[String], Vec<usize>) = match op {
        OpType::Insert { path, index, .. }
        | OpType::InsertElement { path, index, .. }
        | OpType::RemoveElement { path, index, .. } => (path, vec![*index]),
        OpType::Delete {
            path,
            index,
            length,
            ..
        } => (path, vec![*index, *length]),
        OpType::MoveElement {
            path,
            from_index,
            to_index,
        } => (path, vec![*from_index, *to_index]),
        OpType::Replace { path, .. }
        | OpType::SetProperty { path, .. }
        | OpType::DeleteProperty { path, .. } => (path, vec![]),
    };
    if path.len() > 128
        || offsets
            .iter()
            .any(|offset| *offset > MAX_DOCUMENT_CONTENT_BYTES)
    {
        return Err(EditError::Validation(
            "Operation path or index exceeds the document budget".into(),
        ));
    }
    Ok(())
}

fn conflict() -> EditError {
    EditError::Conflict(
        "Operation no longer matches current content; synchronize before retrying".into(),
    )
}
fn invalid() -> EditError {
    EditError::Validation("Invalid document operation path or index".into())
}
fn target<'a>(
    root: &'a mut Value,
    kind: &str,
    path: &[String],
) -> Result<&'a mut Value, EditError> {
    let path = if path
        .first()
        .is_some_and(|s| s == kind || (kind == "calc" && s == "workbook"))
    {
        &path[1..]
    } else {
        path
    };
    let mut value = root;
    for part in path {
        value = match value {
            Value::Array(array) => array
                .get_mut(part.parse::<usize>().map_err(|_| invalid())?)
                .ok_or_else(invalid)?,
            Value::Object(object) => object.get_mut(part).ok_or_else(invalid)?,
            _ => return Err(invalid()),
        };
    }
    Ok(value)
}

pub fn apply(root: &mut Value, kind: &str, op: &OpType) -> Result<(), EditError> {
    match op {
        OpType::Replace {
            path,
            old_value,
            new_value,
        } => {
            let current = target(root, kind, path)?;
            if current != old_value {
                return Err(conflict());
            }
            *current = new_value.clone();
        }
        OpType::SetProperty {
            path,
            key,
            value,
            old_value,
        } => {
            if kind == "calc" && path.last().is_some_and(|part| part == "cells") {
                let cells = target(root, kind, path)?
                    .as_array_mut()
                    .ok_or_else(invalid)?;
                let (row, col) = key.split_once(':').ok_or_else(invalid)?;
                let (row, col) = (
                    row.parse::<u32>().map_err(|_| invalid())?,
                    col.parse::<u32>().map_err(|_| invalid())?,
                );
                if row >= 1_048_576 || col >= 16_384 {
                    return Err(invalid());
                }
                let index = cells
                    .iter()
                    .position(|pair| pair[0]["row"] == row && pair[0]["col"] == col);
                let existing = index.map(|i| cells[i][1].clone()).unwrap_or(Value::Null);
                if old_value.as_ref().is_some_and(|old| *old != existing) {
                    return Err(conflict());
                }
                if value.is_null() {
                    if let Some(i) = index {
                        cells.remove(i);
                    }
                } else {
                    let pair = serde_json::json!([{"row":row,"col":col},value]);
                    if let Some(i) = index {
                        cells[i] = pair;
                    } else {
                        cells.push(pair);
                    }
                }
            } else {
                let object = target(root, kind, path)?
                    .as_object_mut()
                    .ok_or_else(invalid)?;
                if old_value
                    .as_ref()
                    .is_some_and(|old| object.get(key).unwrap_or(&Value::Null) != old)
                {
                    return Err(conflict());
                }
                object.insert(key.clone(), value.clone());
            }
        }
        OpType::DeleteProperty { path, key } => {
            target(root, kind, path)?
                .as_object_mut()
                .ok_or_else(invalid)?
                .remove(key);
        }
        OpType::Insert {
            path,
            index,
            content,
        } => {
            let text = target(root, kind, path)?;
            let current = text.as_str().ok_or_else(invalid)?;
            let byte = current
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(current.len()))
                .nth(*index)
                .ok_or_else(invalid)?;
            let mut next = current.to_owned();
            next.insert_str(byte, content);
            *text = Value::String(next);
        }
        OpType::Delete {
            path,
            index,
            length,
            removed_content,
        } => {
            let text = target(root, kind, path)?;
            // The OT representation uses an empty delete as the idempotent
            // result of two removals of the same array element.
            if *length == 0 && text.is_array() {
                return Ok(());
            }
            let current = text.as_str().ok_or_else(invalid)?;
            let end = index.checked_add(*length).ok_or_else(invalid)?;
            let (start, end) = (char_byte(current, *index)?, char_byte(current, end)?);
            if removed_content
                .as_ref()
                .is_some_and(|removed| current[start..end] != *removed)
            {
                return Err(conflict());
            }
            let mut next = current.to_owned();
            next.replace_range(start..end, "");
            *text = Value::String(next);
        }
        OpType::InsertElement {
            path,
            index,
            element,
        } => {
            let array = target(root, kind, path)?
                .as_array_mut()
                .ok_or_else(invalid)?;
            if *index > array.len() {
                return Err(invalid());
            }
            array.insert(*index, element.clone());
        }
        OpType::RemoveElement {
            path,
            index,
            removed_element,
        } => {
            let array = target(root, kind, path)?
                .as_array_mut()
                .ok_or_else(invalid)?;
            let previous = array.get(*index).ok_or_else(invalid)?;
            if removed_element
                .as_ref()
                .is_some_and(|removed| removed != previous)
            {
                return Err(conflict());
            }
            array.remove(*index);
        }
        OpType::MoveElement {
            path,
            from_index,
            to_index,
        } => {
            let array = target(root, kind, path)?
                .as_array_mut()
                .ok_or_else(invalid)?;
            if *from_index >= array.len() || *to_index >= array.len() {
                return Err(invalid());
            }
            let moved = array.remove(*from_index);
            array.insert(*to_index, moved);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;
    #[test]
    fn concurrent_inserts_follow_commit_order_on_replay() {
        let insert = |text: &str| {
            Operation::new(
                uuid::Uuid::new_v4(),
                uuid::Uuid::new_v4(),
                1,
                OpType::Insert {
                    path: vec!["title".into()],
                    index: 0,
                    content: text.into(),
                },
            )
        };
        for (first, second) in [("A", "B"), ("B", "A"), ("中🦀", "B")] {
            let committed = insert(first);
            let pending = rebase_operation(insert(second), &committed).unwrap();
            let mut value = serde_json::json!({"title":""});
            for op in [committed, pending] {
                apply(&mut value, "writer", &op.op_type).unwrap();
            }
            assert_eq!(value["title"], format!("{first}{second}"));
        }
    }

    #[test]
    fn operations_use_unicode_character_offsets_and_check_old_values() {
        let mut value = serde_json::json!({"title":"甲乙"});
        apply(
            &mut value,
            "writer",
            &OpType::Insert {
                path: vec!["title".into()],
                index: 1,
                content: "中".into(),
            },
        )
        .unwrap();
        assert_eq!(value["title"], "甲中乙");
        apply(
            &mut value,
            "writer",
            &OpType::Delete {
                path: vec!["title".into()],
                index: 1,
                length: 1,
                removed_content: Some("中".into()),
            },
        )
        .unwrap();
        assert_eq!(value["title"], "甲乙");
        let before = value.clone();
        assert!(
            apply(
                &mut value,
                "writer",
                &OpType::Replace {
                    path: vec!["writer".into()],
                    old_value: Value::Null,
                    new_value: Value::Null
                }
            )
            .is_err()
        );
        assert_eq!(value, before);
    }

    #[test]
    fn untrusted_indices_are_bounded_before_ot_arithmetic() {
        assert!(
            validate_operation_budget(&OpType::Delete {
                path: vec!["title".into()],
                index: usize::MAX,
                length: usize::MAX,
                removed_content: None,
            })
            .is_err()
        );
        let mut aliased = OpType::Insert {
            path: vec!["writer".into(), "title".into()],
            index: 0,
            content: "x".into(),
        };
        canonicalize_operation(&mut aliased, "writer");
        assert!(matches!(aliased, OpType::Insert { path, .. } if path == ["title"]));
    }

    #[test]
    fn array_reordering_rebases_descendant_paths_and_concurrent_duplicate_removals() {
        let operation = |op_type| Operation::new(Uuid::new_v4(), Uuid::new_v4(), 1, op_type);
        for previous in [
            OpType::InsertElement {
                path: vec!["body".into()],
                index: 0,
                element: serde_json::json!({"text":"X"}),
            },
            OpType::RemoveElement {
                path: vec!["body".into()],
                index: 0,
                removed_element: None,
            },
            OpType::MoveElement {
                path: vec!["body".into()],
                from_index: 0,
                to_index: 1,
            },
        ] {
            let mut root = serde_json::json!({"body":[{"text":"A"},{"text":"B"}]});
            apply(&mut root, "writer", &previous).unwrap();
            let op = operation(OpType::Replace {
                path: vec!["body".into(), "1".into(), "text".into()],
                old_value: serde_json::json!("B"),
                new_value: serde_json::json!("edited-B"),
            });
            let rebased = rebase_operation(op, &operation(previous)).unwrap();
            apply(&mut root, "writer", &rebased.op_type).unwrap();
            assert!(
                root["body"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|block| block["text"] == "edited-B")
            );
            assert!(
                !root["body"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|block| block["text"] == "B")
            );
        }
        let removal = operation(OpType::RemoveElement {
            path: vec!["body".into()],
            index: 0,
            removed_element: None,
        });
        let mut root = serde_json::json!({"body":["A","B"]});
        apply(&mut root, "writer", &removal.op_type).unwrap();
        let no_op = rebase_operation(removal.clone(), &removal).unwrap();
        apply(&mut root, "writer", &no_op.op_type).unwrap();
        assert_eq!(root, serde_json::json!({"body":["B"]}));
    }

    #[test]
    fn concurrent_deletion_preserves_inserts_and_converges_in_both_application_orders() {
        let base = serde_json::json!({"title":"甲乙丙丁"});
        for start in 0..=4 {
            for end in start..=4 {
                for insertion in 0..=4 {
                    let deletion = OpType::Delete {
                        path: vec!["title".into()],
                        index: start,
                        length: end - start,
                        removed_content: None,
                    };
                    let insertion = Operation::new(
                        Uuid::new_v4(),
                        Uuid::new_v4(),
                        1,
                        OpType::Insert {
                            path: vec!["title".into()],
                            index: insertion,
                            content: "新X".into(),
                        },
                    );
                    let mut insert_first = base.clone();
                    apply(&mut insert_first, "writer", &insertion.op_type).unwrap();
                    let mut intent = DeletionIntent::from_content(&base, &deletion).unwrap();
                    let deleting =
                        Operation::new(Uuid::new_v4(), Uuid::new_v4(), 1, deletion.clone());
                    intent.rebase(&deleting, &insertion).unwrap();
                    for effect in intent.effects() {
                        apply(&mut insert_first, "writer", &effect).unwrap();
                    }
                    let mut delete_first = base.clone();
                    apply(&mut delete_first, "writer", &deletion).unwrap();
                    let inserting = rebase_operation(insertion, &deleting).unwrap();
                    apply(&mut delete_first, "writer", &inserting.op_type).unwrap();
                    assert_eq!(insert_first, delete_first, "delete range {start}..{end}");
                    assert!(insert_first["title"].as_str().unwrap().contains("新X"));
                }
            }
        }
    }
    #[test]
    fn replay_split_deletion_and_reject_changed_ancestor() {
        let op = |kind| Operation::new(Uuid::new_v4(), Uuid::new_v4(), 1, kind);
        let path = vec!["body".into(), "0".into(), "text".into()];
        let base = serde_json::json!({"body":[{"text":"abcd"}]});
        let mut insertion = op(OpType::Insert {
            path: path.clone(),
            index: 2,
            content: "X".into(),
        });
        let deletion = op(OpType::Delete {
            path: path.clone(),
            index: 1,
            length: 2,
            removed_content: Some("bc".into()),
        });
        let (_, effects) = PendingEdit::new(deletion, "writer", &base)
            .unwrap()
            .after(&mut insertion)
            .unwrap()
            .finish(1)
            .unwrap();
        assert_eq!(effects.len(), 2);
        let log = serde_json::to_string(&effects).unwrap();
        let mut live = base.clone();
        apply(&mut live, "writer", &insertion.op_type).unwrap();
        let mut replay = live.clone();
        for effect in effects {
            apply(&mut live, "writer", &effect).unwrap();
        }
        for effect in serde_json::from_str::<Vec<OpType>>(&log).unwrap() {
            apply(&mut replay, "writer", &effect).unwrap();
        }
        assert_eq!(live, replay);
        assert_eq!(live["body"][0]["text"], "aXd");
        let mut replace = op(OpType::Replace {
            path: vec!["body".into()],
            old_value: base["body"].clone(),
            new_value: serde_json::json!([]),
        });
        assert!(matches!(
            PendingEdit::new(insertion, "writer", &base)
                .unwrap()
                .after(&mut replace),
            Err(EditError::Conflict(_))
        ));
    }

    #[test]
    fn array_insert_ties_are_scoped_to_the_same_path() {
        let insert = |name: &str| {
            Operation::new(
                Uuid::new_v4(),
                Uuid::new_v4(),
                1,
                OpType::InsertElement {
                    path: vec![name.into()],
                    index: 0,
                    element: serde_json::json!(name),
                },
            )
        };
        for (path, expected) in [("body", 1), ("other", 0)] {
            let pending = rebase_operation(insert(path), &insert("body")).unwrap();
            assert!(matches!(pending.op_type,OpType::InsertElement{index,..} if index==expected));
        }
    }
}
