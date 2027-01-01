//! Resolve overlap only after the printer has assigned physical sheets.
//! Use the browser's own alignment, parity and crop boxes. Neither links
//! nor the saved DrawingML positions need to change when a frame moves.
use super::*;
use std::collections::BTreeMap;

pub(super) const ALLOW: &str = r#" data-overlap="yes""#;
pub(super) const AVOID: &str = r#" data-overlap="no""#;

pub(super) const WRAPPED: &str = r#" data-writer-exclusion=""#;
pub(super) type Exclusions = BTreeMap<String, [f32; 4]>;

struct Drawing {
    sheet: usize,
    allow: bool,
    note: Option<String>,
    exclusion: Option<(String, [f32; 2])>,
}

#[derive(Default)]
pub(super) struct Placement {
    probes: BTreeMap<usize, String>,
    items: Vec<Drawing>,
}

#[derive(Default)]
pub(super) struct Resolved {
    pub shifts: String,
    pub notes: BTreeMap<String, NoteBox>,
    pub wraps: Exclusions,
}

#[derive(serde::Serialize)]
pub struct NoteBox {
    page: usize,
    paper: [f32; 2],
    rect: [f32; 4],
}

impl Placement {
    pub fn register(
        &mut self,
        sheet: usize,
        origin: [f32; 2],
        tag: &str,
        position: &str,
        offset: &str,
        image: &str,
    ) -> Result<String, String> {
        let allow = tag.contains(ALLOW);
        if !allow && !tag.contains(AVOID) {
            return Ok(String::new());
        }
        let index = self.items.len();
        let attribute = |name: &str| {
            tag.split_once(name)
                .map(|(_, suffix)| {
                    suffix
                        .split_once('"')
                        .map(|(key, _)| key.to_owned())
                        .ok_or("Missing drawing identity")
                })
                .transpose()
        };
        self.items.push(Drawing {
            sheet,
            allow,
            note: attribute(r#" data-note-box=""#)?,
            exclusion: attribute(WRAPPED)?.map(|key| (key, origin)),
        });
        let (style, _) = image.split_once('"').ok_or("Incomplete Writer frame")?;
        let probes = self.probes.entry(sheet).or_default();
        write!(probes, r#"<div style="{position}"><a href="https://writer.invalid/place/{index}" style="{offset}{style}"></a></div>"#).unwrap();
        Ok(format!(";margin:var(--writer-move-{index},0pt)"))
    }

    pub fn resolve(
        self,
        layers: &PaperLayers<'_>,
        mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
        mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Resolved, String> {
        let mut result = Resolved::default();
        if self.items.len() < 2
            && self
                .items
                .iter()
                .all(|d| d.note.is_none() && d.exclusion.is_none())
        {
            return Ok(result);
        }
        let mut css = String::new();
        let mut body = String::new();
        let mut sheets = Vec::new();
        for (i, (sheet, probes)) in self.probes.into_iter().enumerate() {
            let (settings, _) = layers
                .get(&(sheet, false))
                .or_else(|| layers.get(&(sheet, true)))
                .ok_or("Missing drawing sheet")?;
            let size = paper_sheet(i, settings, &probes, &mut css, &mut body)?;
            sheets.push((sheet, size));
        }
        let layout = super::super::html("Drawing bounds", &css, &body, 0., 0.);
        let bytes = print(&layout.html)?;
        let frames = origins(&bytes, "https://writer.invalid/place/", self.items.len())?.positions;
        if frames.len() != self.items.len() {
            return Err("Missing drawing bounds".into());
        }
        let mut occupied = vec![Vec::new(); sheets.len()];
        let mut shifts = String::from(":root{");
        for (index, (drawing, mut frame)) in self.items.into_iter().zip(frames).enumerate() {
            let Drawing {
                sheet,
                allow,
                note,
                exclusion,
            } = drawing;
            let &(target, size) = sheets.get(frame.page).ok_or("Unexpected drawing sheet")?;
            if target != sheet || frame.width <= 0. || frame.height <= 0. {
                return Err("Invalid drawing bounds".into());
            }
            let placed = &mut occupied[frame.page];
            let [x, y] = place(frame, allow, placed, size)?;
            if (x, y) != (frame.x, frame.y) {
                write!(
                    shifts,
                    "--writer-move-{index}:{}pt 0 0 {}pt;",
                    y - frame.y,
                    x - frame.x
                )
                .unwrap();
                frame.x = x;
                frame.y = y;
            }
            if let Some((key, [left, top])) = exclusion
                && result
                    .wraps
                    .insert(key, [x - left, y - top, frame.width, frame.height])
                    .is_some()
            {
                return Err("Duplicate Writer exclusion".into());
            }
            if let Some(key) = note {
                let bounds = NoteBox {
                    page: target + 1,
                    paper: size,
                    rect: [x, y, frame.width, frame.height],
                };
                if result.notes.insert(key, bounds).is_some() {
                    return Err("Duplicate note picture placement".into());
                }
            }
            placed.push((frame, allow));
        }
        shifts.push('}');
        result.shifts = shifts;
        Ok(result)
    }
}

// Keep the requested column if possible. When a tall drawing blocks all
// vertical space, search the other axis using the same interval rule.
fn place(
    frame: PageProbe,
    allow: bool,
    placed: &[(PageProbe, bool)],
    [width, height]: [f32; 2],
) -> Result<[f32; 2], String> {
    if let Some(y) = free_band(frame, allow, placed.iter().copied(), height) {
        return Ok([frame.x, y]);
    }
    let transpose = |p: PageProbe| PageProbe {
        x: p.y,
        y: p.x,
        width: p.height,
        height: p.width,
        ..p
    };
    let obstacles = placed.iter().map(|&(p, a)| (transpose(p), a));
    free_band(transpose(frame), allow, obstacles, width)
        .map(|x| [x, frame.y])
        .ok_or_else(|| "No space on either axis for non-overlapping Writer drawings".into())
}

fn free_band(
    frame: PageProbe,
    allow: bool,
    above: impl Iterator<Item = (PageProbe, bool)>,
    height: f32,
) -> Option<f32> {
    let mut bands = Vec::new();
    for (other, permits) in above {
        if (allow && permits)
            || other.x >= frame.x + frame.width
            || frame.x >= other.x + other.width
        {
            continue;
        }
        bands.push((other.y - frame.height, other.y + other.height));
    }
    bands.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    // Chromium rounds link rectangles and image edges independently.
    // Leave one point only when moving a colliding frame.
    const GAP: f32 = 1.;
    let mut y = frame.y;
    for &(start, end) in &bands {
        if y > start && y < end {
            y = end + GAP;
        }
    }
    if y == frame.y || y + frame.height <= height {
        return Some(y);
    }
    y = frame.y;
    for &(start, end) in bands.iter().rev() {
        if y > start && y < end {
            y = start - GAP;
        }
    }
    (y >= 0. && y + frame.height <= height).then_some(y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(x: f32, y: f32) -> PageProbe {
        PageProbe {
            x,
            y,
            width: 48.,
            height: 28.,
            ..Default::default()
        }
    }

    #[test]
    fn wrapped_drawings_stay_visible_in_the_reader_and_project_only_on_paper() {
        let mut doc = WriterDocument::new("Wrapping".into());
        let mut runs = Vec::new();
        for (i, wrap) in ["wrapSquare", "wrapNone"].into_iter().enumerate() {
            let mut run = TextRun::plain(OBJECT);
            run.picture = Some(Box::new(Picture {
                image: ImageBlock {
                    id: uuid::Uuid::new_v4(),
                    url: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC".into(),
                    alt_text: format!("frame{i}"),
                    alignment: Alignment::Left,
                    width: Some(64.),
                    height: Some(48.),
                },
                crop: [0;4],
                anchor: Some(PictureAnchor {
                    horizontal: PictureAxis {origin:"column".into(), position:PicturePosition::Offset(0)},
                    vertical: PictureAxis {origin:"paragraph".into(), position:PicturePosition::Offset(0)},
                    simple: None,
                    contour: Vec::new(),
                    contour_edited: false,
                    wrap: wrap.into(),
                    wrap_side: "bothSides".into(),
                    behind: false,
                    layer: 1,
                    allow_overlap: i == 0,
                    layout_in_cell: true,
                    distances: [0;4],
                }),
            }));
            runs.push(run);
        }
        runs.push(TextRun::plain("Body"));
        doc.body = vec![Block::Paragraph(Paragraph {
            id: uuid::Uuid::new_v4(),
            runs,
            alignment: Default::default(),
            spacing: Default::default(),
        })];
        let reader = document_to_reader_html(&serde_json::json!(&doc), "writer")
            .unwrap()
            .html;
        assert!(!reader.contains(FRAME));
        assert_eq!(reader.matches("<img ").count(), 2);
        assert!(reader.contains("--writer-float:avoid;"));
        let plan = LayoutPlan::new(&doc);
        let html = render_layout(
            &doc,
            &plan,
            None,
            false,
            &pages::BodyPages::seed(false),
            &[],
        )
        .unwrap()
        .html;
        assert_eq!(html.matches(FRAME).count(), 2);
        assert_eq!(html.matches(WRAPPED).count(), 1);
        assert!(html.contains(ALLOW) && html.contains(AVOID));
        assert!(!html.contains(" data-note-box="));
    }

    #[test]
    fn overlapping_bands_move_together_regardless_of_input_order() {
        let object = frame(15., 14.);
        let mut earlier = [(frame(5., 35.), true), (frame(0., 10.), true)];
        assert_eq!(
            place(object, true, &earlier, [150., 120.]).unwrap(),
            [15., 14.]
        );
        assert_eq!(
            place(object, false, &earlier, [150., 120.]).unwrap(),
            [15., 64.]
        );
        earlier.reverse();
        assert_eq!(
            place(object, false, &earlier, [150., 120.]).unwrap(),
            [15., 64.]
        );
        assert_eq!(
            place(frame(53., 15.), false, &earlier, [150., 120.]).unwrap(),
            [53., 15.]
        );
    }

    #[test]
    fn prefer_space_above_then_lateral_space_without_crossing_the_page() {
        let previous = [(frame(0., 65.), false)];
        assert_eq!(
            place(frame(10., 70.), true, &previous, [150., 100.]).unwrap(),
            [10., 36.]
        );
        let crowded = [(frame(0., 10.), false)];
        assert_eq!(
            place(frame(10., 5.), true, &crowded, [150., 50.]).unwrap(),
            [49., 5.]
        );
        assert!(place(frame(10., 5.), true, &crowded, [90., 50.]).is_err());
    }
}
