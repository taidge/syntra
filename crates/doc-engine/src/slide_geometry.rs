//! DrawingML group transforms map child coordinates into the parent frame.
//! Keep each layer independent: nested non-uniform scale and rotation can
//! introduce shear, which a single rotated rectangle cannot express.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Flip {
    pub horizontal: bool,
    pub vertical: bool,
}

impl Flip {
    pub fn is_none(&self) -> bool {
        !self.horizontal && !self.vertical
    }

    pub fn scale(self) -> (f64, f64) {
        (
            if self.horizontal { -1. } else { 1. },
            if self.vertical { -1. } else { 1. },
        )
    }

    /// Keep the reflected position of each child, but cancel inherited
    /// reflections locally for glyphs. Two flips of the same axis cancel.
    pub fn compose(self, other: Self) -> Self {
        Self {
            horizontal: self.horizontal ^ other.horizontal,
            vertical: self.vertical ^ other.vertical,
        }
    }

    pub fn svg_transform(self, rotation: f64, cx: f64, cy: f64) -> String {
        let mut result = format!("rotate({rotation} {cx} {cy})");
        if !self.is_none() {
            let (sx, sy) = self.scale();
            result.push_str(&format!(
                " translate({cx} {cy}) scale({sx} {sy}) translate({} {})",
                -cx, -cy
            ));
        }
        result
    }

    pub fn text_style(self) -> String {
        if self.is_none() {
            return String::new();
        }
        let (sx, sy) = self.scale();
        format!(
            r#" style="transform-box:fill-box;transform-origin:center;transform:scale({sx},{sy})""#
        )
    }

    pub fn from_element(value: &serde_json::Value) -> Self {
        let flip = &value["flip"];
        Self {
            horizontal: flip["horizontal"] == true,
            vertical: flip["vertical"] == true,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct SlideRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct GroupTransform {
    pub frame: SlideRect,
    pub child: SlideRect,
    pub rotation: f64,
    #[serde(default, skip_serializing_if = "Flip::is_none")]
    pub flip: Flip,
}

impl GroupTransform {
    pub fn validate(&self) -> Result<(), String> {
        for rect in [self.frame, self.child] {
            if rect.width < 0.
                || rect.height < 0.
                || ![rect.x, rect.y, rect.width, rect.height]
                    .into_iter()
                    .all(|v| v.is_finite() && v.abs() <= 10_000_000.)
            {
                return Err("Invalid slide group rectangle".into());
            }
        }
        if !self.rotation.is_finite() || self.rotation.abs() > 360. {
            return Err("Invalid slide group rotation".into());
        }
        if !self.matrix().iter().all(|n| n.is_finite()) {
            return Err("Invalid slide group scale".into());
        }
        Ok(())
    }

    /// SVG/CSS matrix (a,b,c,d,e,f) with the origin at (0,0).
    pub fn matrix(self) -> [f64; 6] {
        let (dst, src) = (self.frame, self.child);
        let (fx, fy) = self.flip.scale();
        let scale = |extent, child| if child == 0. { 1. } else { extent / child };
        let sx = fx * scale(dst.width, src.width);
        let sy = fy * scale(dst.height, src.height);
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        let (a, b, c, d) = (sx * cos, sx * sin, -sy * sin, sy * cos);
        let cx = src.x + src.width / 2.;
        let cy = src.y + src.height / 2.;
        [
            a,
            b,
            c,
            d,
            dst.x + dst.width / 2. - a * cx - c * cy,
            dst.y + dst.height / 2. - b * cx - d * cy,
        ]
    }

    pub fn render(group: &serde_json::Value) -> Result<Option<String>, String> {
        if group["transform"].is_null() {
            return Ok(None);
        }
        let transform: Self =
            serde_json::from_value(group["transform"].clone()).map_err(|e| e.to_string())?;
        transform.validate()?;
        let [a, b, c, d, e, f] = transform.matrix();
        Ok(Some(format!("matrix({a},{b},{c},{d},{e},{f})")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn child_center_maps_to_frame_center_after_reflection_and_rotation() {
        let mut group = GroupTransform {
            frame: SlideRect {
                x: 120.,
                y: 80.,
                width: 400.,
                height: 240.,
            },
            child: SlideRect {
                x: 10.,
                y: 20.,
                width: 200.,
                height: 80.,
            },
            rotation: 90.,
            flip: Flip {
                horizontal: true,
                vertical: false,
            },
        };
        let [a, b, c, d, e, f] = group.matrix();
        for (x, y, u, v) in [
            (110., 60., 320., 200.),
            (10., 20., 440., 400.),
            (210., 100., 200., 0.),
        ] {
            assert!((a * x + c * y + e - u).abs() < 1e-8);
            assert!((b * x + d * y + f - v).abs() < 1e-8);
        }
        group.child.width = 0.;
        assert!(group.validate().is_ok());
        group.child.height = -1.;
        assert!(group.validate().is_err());
    }
}
