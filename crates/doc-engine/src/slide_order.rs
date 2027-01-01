//! Sections are ordered, possibly empty spans over the slide sequence.
//! Only the presentation owns page order. PPTX slide numbers are resolved
//! from that order at export, never copied into a parallel membership list.
use super::*;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SlideSection {
    pub id: Uuid,
    pub name: String,
    pub slide_count: usize,
}

pub(super) fn validate(sections: &[SlideSection], pages: usize) -> Result<(), String> {
    if sections.is_empty() {
        return Ok(());
    }
    let mut ids = HashSet::new();
    let mut remaining = pages;
    for section in sections {
        if !ids.insert(section.id) {
            return Err(format!("Duplicate slide section ID {}", section.id));
        }
        remaining = remaining
            .checked_sub(section.slide_count)
            .ok_or_else(|| format!("Section {} exceeds slide count", section.id))?;
    }
    if remaining != 0 {
        return Err(format!("{remaining} slides outside sections"));
    }
    Ok(())
}

fn owner(sections: &[SlideSection], mut page: usize) -> Option<usize> {
    sections.iter().position(|s| {
        if page < s.slide_count {
            return true;
        }
        page -= s.slide_count;
        false
    })
}

pub enum SlideEdit {
    Append(SlideLayout),
    Duplicate(usize),
    Remove(usize),
    Move { from: usize, to: usize },
}

impl SlideEdit {
    // Resolve both positions before moving. The dragged slide enters the
    // destination section, even if its original section becomes empty.
    fn apply<T: Clone>(
        self,
        pages: &mut Vec<T>,
        sections: &mut [SlideSection],
        create: impl FnOnce(SlideLayout) -> T,
        renew: impl FnOnce(&mut T) -> Option<()>,
    ) -> Option<usize> {
        let len = pages.len();
        match self {
            Self::Append(layout) => {
                pages.push(create(layout));
                if let Some(last) = sections.last_mut() {
                    last.slide_count += 1;
                }
                Some(len)
            }
            Self::Duplicate(i) => {
                let mut copy = pages.get(i)?.clone();
                renew(&mut copy)?;
                pages.insert(i + 1, copy);
                if let Some(s) = owner(sections, i) {
                    sections[s].slide_count += 1;
                }
                Some(i + 1)
            }
            Self::Remove(i) if i < len => {
                pages.remove(i);
                if let Some(s) = owner(sections, i) {
                    sections[s].slide_count -= 1;
                }
                Some(i.min(pages.len().saturating_sub(1)))
            }
            Self::Move { from, to } if from < len && to < len => {
                if let (Some(src), Some(dst)) = (owner(sections, from), owner(sections, to)) {
                    sections[src].slide_count -= 1;
                    sections[dst].slide_count += 1;
                }
                let slide = pages.remove(from);
                pages.insert(to, slide);
                Some(to)
            }
            _ => None,
        }
    }

    /// Edit only the page sequence and spans. Leave all unedited slide JSON
    /// verbatim, including fields outside the typed drawing model.
    pub fn apply_json(self, content: &mut Value) -> Option<usize> {
        let mut sections = match content.get("sections") {
            Some(v) => Vec::<SlideSection>::deserialize(v).ok()?,
            None => Vec::new(),
        };
        let pages = content.get_mut("slides")?.as_array_mut()?;
        validate(&sections, pages.len()).ok()?;
        let current = self.apply(
            pages,
            &mut sections,
            |layout| json!(Slide::new(layout)),
            |copy| {
                let fields = copy.as_object_mut()?;
                fields.insert("id".into(), json!(Uuid::new_v4()));
                fields.remove("pptx_id");
                Some(())
            },
        )?;
        if !sections.is_empty() {
            content["sections"] = json!(sections);
        }
        Some(current)
    }
}

impl Presentation {
    fn edit_pages(&mut self, edit: SlideEdit) -> Option<usize> {
        edit.apply(&mut self.slides, &mut self.sections, Slide::new, |copy| {
            copy.id = Uuid::new_v4();
            copy.pptx_id = None;
            Some(())
        })
    }

    pub fn add_slide(&mut self, layout: SlideLayout) -> &mut Slide {
        self.edit_pages(SlideEdit::Append(layout));
        self.slides.last_mut().unwrap()
    }

    pub fn remove_slide(&mut self, index: usize) {
        self.edit_pages(SlideEdit::Remove(index))
            .expect("invalid slide index");
    }

    pub fn reorder_slide(&mut self, from: usize, to: usize) {
        self.edit_pages(SlideEdit::Move { from, to })
            .expect("invalid slide index");
    }

    pub fn duplicate_slide(&mut self, index: usize) -> Option<usize> {
        self.edit_pages(SlideEdit::Duplicate(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_edits_keep_page_spans_and_untyped_fields() {
        let mut deck = Presentation::new(String::new());
        deck.add_slide(SlideLayout::Blank);
        deck.sections = [1, 0, 1]
            .map(|n| SlideSection {
                id: Uuid::new_v4(),
                name: "Section".into(),
                slide_count: n,
            })
            .into();
        let mut content = json!(deck);
        content["slides"][0]["pptx_id"] = json!(544);
        content["slides"][0]["extra"] = json!({"precision":0.134567890123});
        let first = content["slides"][0].clone();
        for (op, index, counts) in [
            (SlideEdit::Duplicate(0), 1, [2, 0, 1]),
            (SlideEdit::Move { from: 1, to: 2 }, 2, [1, 0, 2]),
            (SlideEdit::Move { from: 2, to: 0 }, 0, [2, 0, 1]),
            (SlideEdit::Remove(2), 1, [2, 0, 0]),
            (SlideEdit::Append(SlideLayout::Blank), 2, [2, 0, 1]),
        ] {
            assert_eq!(op.apply_json(&mut content), Some(index));
            let deck = Presentation::deserialize(&content).unwrap();
            assert_eq!(
                deck.sections
                    .iter()
                    .map(|s| s.slide_count)
                    .collect::<Vec<_>>(),
                counts
            );
            assert!(deck.pptx_slide_ids().is_ok());
        }
        assert_eq!(content["slides"][1], first);
        assert_eq!(content["slides"][0]["extra"], first["extra"]);
        assert_ne!(content["slides"][0]["id"], first["id"]);
        assert!(content["slides"][0].get("pptx_id").is_none());
        content["sections"][1]["slide_count"] = json!(9);
        let before = content.clone();
        assert!(SlideEdit::Duplicate(0).apply_json(&mut content).is_none());
        assert_eq!(content, before);
    }
}
