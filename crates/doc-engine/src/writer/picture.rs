use super::*;
use std::fmt::Write;

/// One object replacement character occupies one position in the same
/// character stream as comments, revisions and paragraph edits.
pub const OBJECT: &str = "\u{fffc}";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Picture {
    pub image: ImageBlock,
    /// Left, top, right, bottom in thousandths of a percent.
    pub crop: [i32; 4],
    pub anchor: Option<PictureAnchor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PictureAnchor {
    pub horizontal: PictureAxis,
    pub vertical: PictureAxis,
    /// Simple positioning overrides both axes without deleting their fallback values.
    pub simple: Option<[i32; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contour: Vec<[i32; 2]>,
    #[serde(default)]
    pub contour_edited: bool,
    pub wrap: String,
    pub wrap_side: String,
    pub behind: bool,
    pub layer: u32,
    pub distances: [u32; 4],
    pub allow_overlap: bool,
    pub layout_in_cell: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PictureAxis {
    pub origin: String,
    pub position: PicturePosition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PicturePosition {
    Offset(i32),
    Align(String),
}

impl Picture {
    /// Signed CSS pixel offsets from the note column and the chosen
    /// vertical origin. A line's actual top is resolved during layout.
    pub fn note_bounds(&self) -> Option<[f64; 4]> {
        let a = self.anchor.as_ref()?;
        let (PicturePosition::Offset(x), PicturePosition::Offset(y)) =
            (&a.horizontal.position, &a.vertical.position)
        else {
            return None;
        };
        if a.simple.is_some()
            || !a.layout_in_cell
            || a.horizontal.origin != "column"
            || !matches!(a.vertical.origin.as_str(), "paragraph" | "line")
        {
            return None;
        }
        let (x, y) = (f64::from(*x) / 9525., f64::from(*y) / 9525.);
        Some([
            x,
            y,
            x + f64::from(self.image.width?),
            y + f64::from(self.image.height?),
        ])
    }

    /// A note may need physical paper coordinates on either axis.
    /// The printer projects wrapping frames back into the text column.
    pub fn note_on_paper(&self) -> bool {
        self.anchor.as_ref().is_some_and(PictureAnchor::uses_paper)
    }

    /// Shared editor and print crop window. Word specifies insets relative
    /// to the original bitmap. CSS percentages refer to the visible box.
    pub fn styles(&self) -> Result<(String, String), String> {
        self.frame_styles(false)
    }

    /// Position the crop absolutely on its measured sheet. Text uses a
    /// projection of this box after all collisions have been resolved.
    pub fn paper_styles(&self) -> Result<(String, String), String> {
        self.frame_styles(true)
    }

    pub fn note_styles(&self) -> Result<(String, String), String> {
        self.frame_styles(self.note_bounds().is_some() || self.note_on_paper())
    }

    fn frame_styles(&self, positioned: bool) -> Result<(String, String), String> {
        self.validate()?;
        let [l, t, r, b] = self.crop.map(f64::from);
        let (w, h) = (100000. - l - r, 100000. - t - b);
        let bitmap = format!(
            "position:absolute;max-width:none;max-height:none;left:{}%;top:{}%;width:{}%;height:{}%;",
            -100. * l / w,
            -100. * t / h,
            10000000. / w,
            10000000. / h
        );
        let (width, height) = (self.image.width.unwrap(), self.image.height.unwrap());
        let mut frame = format!(
            "display:inline-block;overflow:hidden;text-indent:0;width:{width}px;height:{height}px;"
        );
        if let Some(a) = &self.anchor {
            a.layout(&mut frame, width, height, positioned);
        } else {
            frame.push_str("position:relative;vertical-align:baseline;");
        }
        Ok((frame, bitmap))
    }
    pub fn validate(&self) -> Result<(), String> {
        let [l, t, r, b] = self.crop;
        if self.crop.iter().any(|x| !(-100_000..=100_000).contains(x))
            || l + r >= 100_000
            || t + b >= 100_000
        {
            return Err("Invalid picture crop".into());
        }
        if [self.image.width, self.image.height]
            .into_iter()
            .any(|v| !v.is_some_and(|x| (0.0..=20_000.).contains(&x) && x > 0.))
        {
            return Err("Invalid picture dimensions".into());
        }
        if let Some(a) = &self.anchor {
            if !matches!(
                a.wrap.as_str(),
                "wrapNone" | "wrapSquare" | "wrapTopAndBottom" | "wrapTight" | "wrapThrough"
            ) || !matches!(
                a.wrap_side.as_str(),
                "bothSides" | "largest" | "left" | "right"
            ) {
                return Err("Invalid picture wrapping".into());
            }
            if matches!(a.wrap.as_str(), "wrapTight" | "wrapThrough") {
                if !(3..=4096).contains(&a.contour.len()) {
                    return Err("Invalid picture contour length".into());
                }
                let [x, y] = a.contour[0];
                let Some(&[u, v]) = a.contour.iter().find(|&&p| p != [x, y]) else {
                    return Err("Empty picture contour".into());
                };
                let diff = |a: i32, b: i32| i128::from(a) - i128::from(b);
                if a.contour
                    .iter()
                    .all(|&[i, j]| diff(i, x) * diff(v, y) == diff(j, y) * diff(u, x))
                {
                    return Err("Degenerate picture contour".into());
                }
            } else if !a.contour.is_empty() {
                return Err("Unexpected picture contour".into());
            }
            for (horizontal, axis) in [(true, &a.horizontal), (false, &a.vertical)] {
                let valid = match axis.origin.as_str() {
                    "page" | "margin" | "insideMargin" | "outsideMargin" => true,
                    "column" | "character" | "leftMargin" | "rightMargin" => horizontal,
                    "paragraph" | "line" | "topMargin" | "bottomMargin" => !horizontal,
                    _ => false,
                };
                if !valid
                    || matches!(&axis.position, PicturePosition::Align(s) if !match s.as_str(){
                        "center"|"inside"|"outside"=>true, "left"|"right"=>horizontal, "top"|"bottom"=>!horizontal,_=>false
                    })
                {
                    return Err("Invalid picture anchor".into());
                }
            }
        }
        Ok(())
    }
}

impl PictureAnchor {
    pub fn in_paper_margin(&self) -> bool {
        self.wrap == "wrapNone" && self.simple.is_none()
            && [&self.horizontal, &self.vertical].iter().any(|axis| {
                axis.origin.ends_with("Margin") || (axis.origin == "page"
                    && matches!(&axis.position, PicturePosition::Align(side) if side != "center"))
            })
    }

    pub fn follows_character(&self) -> bool {
        self.simple.is_none() && self.horizontal.origin == "character"
    }

    pub fn follows_line(&self) -> bool {
        self.simple.is_none() && self.vertical.origin == "line"
    }

    pub fn page_relative(&self) -> bool {
        self.wrap == "wrapNone" && self.uses_paper()
    }

    fn uses_paper(&self) -> bool {
        self.simple.is_some()
            || !matches!(self.horizontal.origin.as_str(), "column" | "character")
            || !matches!(self.vertical.origin.as_str(), "paragraph" | "line")
            || self.horizontal.follows_binding()
            || self.vertical.follows_binding()
    }

    /// A wrapping frame participates in pagination. Unlike an absolute
    /// drawing it must stay in the flow while its physical sheet is measured.
    pub fn binding_wrap(&self) -> bool {
        self.wrap != "wrapNone" && self.simple.is_none() && self.horizontal.follows_binding()
    }

    pub fn sheet_style(even: bool) -> &'static str {
        if even {
            "--writer-even:1;--writer-inside:right;--writer-outside:left;"
        } else {
            "--writer-even:0;--writer-inside:left;--writer-outside:right;"
        }
    }

    pub fn z_index(&self) -> i64 {
        if self.behind {
            -1
        } else {
            i64::from(self.layer)
        }
    }

    pub fn wraps_both_sides(&self) -> bool {
        self.wrap_side == "bothSides"
            && self.simple.is_none()
            && matches!(
                self.wrap.as_str(),
                "wrapSquare" | "wrapTight" | "wrapThrough"
            )
            && self.vertical.origin == "paragraph"
            && (matches!(self.horizontal.origin.as_str(), "column" | "margin")
                && !self.binding_wrap()
                || matches!(
                    self.horizontal.origin.as_str(),
                    "insideMargin" | "outsideMargin"
                ) && matches!(self.horizontal.position, PicturePosition::Offset(_)))
    }

    fn wrap_geometry(&self, frame: &mut String) {
        let [l, t, r, b] = self.distances.map(|v| f64::from(v) / 9525.);
        write!(frame, "--writer-wrap:{} {l} {t} {r} {b}", self.wrap).unwrap();
        for [u, v] in &self.contour {
            write!(frame, " {u} {v}").unwrap();
        }
        frame.push(';');
    }

    fn layout(&self, frame: &mut String, width: f32, height: f32, positioned: bool) {
        let anchored = |axis: &PictureAxis, horizontal, extent| {
            if let Some([x, y]) = self.simple {
                PictureAxis {
                    origin: "page".into(),
                    position: PicturePosition::Offset(if horizontal { x } else { y }),
                }
                .css(horizontal, extent)
            } else {
                axis.css(horizontal, extent)
            }
        };
        let x = anchored(&self.horizontal, true, width);
        let y = anchored(&self.vertical, false, height);
        if positioned {
            write!(
                frame,
                "--writer-float:{};",
                if self.allow_overlap { "allow" } else { "avoid" }
            )
            .unwrap();
            if self.wrap != "wrapNone" {
                write!(frame, "--writer-wrap-side:{};", self.wrap_side).unwrap();
                self.wrap_geometry(frame);
            }
        }
        if positioned || self.wrap == "wrapNone" {
            let layer = self.z_index();
            // An auto inset keeps the static inline position in the browser's
            // actual line, including after page fragmentation. A margin applies
            // the drawing offset without taking space from the text.
            write!(frame, "position:absolute;z-index:{layer};").unwrap();
            if self.follows_character() {
                write!(frame, "left:auto;margin-left:{x};").unwrap();
            } else {
                write!(frame, "left:{x};").unwrap();
            }
            if positioned && self.follows_line() {
                write!(frame, "--writer-float-line:{y};top:var(--writer-box-top,auto);margin-top:var(--writer-float-line);").unwrap();
            } else if self.follows_line() {
                write!(frame, "top:auto;margin-top:{y};translate:none;").unwrap();
            } else {
                write!(
                    frame,
                    "--writer-top:{y};top:var(--writer-box-top,var(--writer-top));"
                )
                .unwrap();
            }
            return;
        }
        let [l, t, r, b] = self.distances.map(|v| f64::from(v) / 9525.);
        if self.wrap == "wrapTopAndBottom" {
            write!(frame,"position:relative;display:block;clear:both;margin-left:{x};margin-top:{t}px;margin-bottom:{b}px;").unwrap();
            return;
        }
        // CSS floats expose only one edge. Retain that fallback when no
        // layout script is available, and publish both edges in CSS pixels.
        if self.wraps_both_sides() {
            write!(frame, "--writer-wrap-x:{x};--writer-wrap-y:{y};").unwrap();
            self.wrap_geometry(frame);
        }
        // Explicit wrapText sides are physical. Otherwise keep text on the
        // available side, reversing both the float and its gap at the binding.
        let right = match self.horizontal.origin.as_str() {
            "insideMargin" | "leftMargin" => false,
            "outsideMargin" | "rightMargin" => true,
            _ => {
                matches!(&self.horizontal.position, PicturePosition::Align(s) if s == "right" || s == "outside")
            }
        };
        let fixed = match self.wrap_side.as_str() {
            "left" => Some(true),
            "right" => Some(false),
            _ => None,
        };
        let from_right = format!("calc(100% - {width}px - {x})");
        let gap = if fixed.is_none() && self.binding_wrap() {
            let side = if right {
                "var(--writer-outside,right)"
            } else {
                "var(--writer-inside,left)"
            };
            let select = |left: &str, right_value: &str| {
                if right {
                    by_parity(right_value, left)
                } else {
                    by_parity(left, right_value)
                }
            };
            let left = select(&x, &format!("{l}px"));
            let right = select(&format!("{r}px"), &from_right);
            write!(
                frame,
                "position:relative;float:{side};margin:{t}px {right} {b}px {left};"
            )
            .unwrap();
            select(&format!("{r}px"), &format!("{l}px"))
        } else {
            let (side, outer, gap) = if fixed.unwrap_or(right) {
                ("right", from_right, l)
            } else {
                ("left", x, r)
            };
            write!(frame, "position:relative;float:{side};margin:{t}px {r}px {b}px {l}px;margin-{side}:{outer};").unwrap();
            format!("{gap}px")
        };
        if !self.contour.is_empty() {
            frame.push_str("shape-outside:polygon(");
            for (i, [u, v]) in self.contour.iter().enumerate() {
                if i > 0 {
                    frame.push(',');
                }
                write!(frame, "{}% {}%", f64::from(*u) / 216., f64::from(*v) / 216.).unwrap();
            }
            write!(frame, ") border-box;shape-margin:{gap};").unwrap();
        }
    }
}

fn by_parity(odd: &str, even: &str) -> String {
    format!("calc((1 - var(--writer-even,0)) * {odd} + var(--writer-even,0) * {even})")
}

impl PictureAxis {
    /// Page coordinates are measured from the content box. The editor supplies
    /// the displacement from the anchor paragraph to its physical page.
    fn css(&self, horizontal: bool, extent: f32) -> String {
        let odd = self.on_page(horizontal, extent, false);
        if !self.follows_binding() {
            return odd;
        }
        // The final page is known only after layout (including blank sheets).
        // Select a whole coordinate so origin and alignment can both reverse.
        let even = self.on_page(horizontal, extent, true);
        by_parity(&odd, &even)
    }

    fn follows_binding(&self) -> bool {
        matches!(self.origin.as_str(), "insideMargin" | "outsideMargin")
            || matches!(&self.position, PicturePosition::Align(v) if matches!(v.as_str(), "inside" | "outside"))
    }

    fn on_page(&self, horizontal: bool, extent: f32, even: bool) -> String {
        let (size, start, end, delta) = if horizontal {
            (
                "var(--writer-page-width,210mm)",
                "var(--writer-margin-left,25.4mm)",
                "var(--writer-margin-right,25.4mm)",
                "var(--writer-dx,0px)",
            )
        } else {
            (
                "var(--writer-page-height,297mm)",
                "var(--writer-margin-top,25.4mm)",
                "var(--writer-margin-bottom,25.4mm)",
                "var(--writer-dy,0px)",
            )
        };
        let origin = match self.origin.as_str() {
            "insideMargin" if even => "outsideMargin",
            "outsideMargin" if even => "insideMargin",
            origin => origin,
        };
        let (base, span) = match origin {
            "page" => (format!("{delta} - {start}"), size.into()),
            "margin" => (delta.to_owned(), format!("{size} - {start} - {end}")),
            "leftMargin" | "topMargin" | "insideMargin" => {
                (format!("{delta} - {start}"), start.into())
            }
            "rightMargin" | "bottomMargin" | "outsideMargin" => {
                (format!("{delta} + {size} - {start} - {end}"), end.into())
            }
            "character" => ("0px".into(), "0px".into()),
            "line" => ("0px".into(), "1lh".into()),
            _ => ("0px".into(), "100%".into()),
        };
        match &self.position {
            PicturePosition::Offset(v) => format!("calc({base} + {}px)", f64::from(*v) / 9525.),
            PicturePosition::Align(v) => match v.as_str() {
                "center" => format!("calc({base} + ({span} - {extent}px) / 2)"),
                edge if matches!(edge, "right" | "bottom")
                    || edge == if even { "inside" } else { "outside" } =>
                {
                    format!("calc({base} + {span} - {extent}px)")
                }
                _ => format!("calc({base})"),
            },
        }
    }
}

impl PageSettings {
    pub fn picture_variables(&self) -> String {
        let (mut width, mut height) = (self.width_mm, self.height_mm);
        if self.orientation == Orientation::Landscape && width < height {
            std::mem::swap(&mut width, &mut height);
        }
        let [top, right, bottom, left] = self.body_margins_mm();
        format!(
            "--writer-page-width:{}mm;--writer-page-height:{}mm;--writer-margin-left:{}mm;--writer-margin-top:{}mm;--writer-margin-right:{}mm;--writer-margin-bottom:{}mm;",
            width, height, left, top, right, bottom
        )
    }
}
