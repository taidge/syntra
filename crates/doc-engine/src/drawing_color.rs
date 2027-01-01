//! Slide colors use CSS at the renderer boundary. Keep DrawingML's full
//! 1/1000-percent opacity precision instead of quantizing it to an 8-bit byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawingColor {
    pub rgb: [u8; 3],
    pub alpha: u32,
}

impl DrawingColor {
    pub const OPAQUE: u32 = 100_000;

    pub fn from_css(value: &str) -> Option<Self> {
        if value.len() > 64 {
            return None;
        }
        if let Some(hex) = value.strip_prefix('#') {
            if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let byte = |i| u8::from_str_radix(&hex[i..i + 2], 16).ok();
            return Some(Self {
                rgb: [byte(0)?, byte(2)?, byte(4)?],
                alpha: if hex.len() == 8 {
                    (u32::from(byte(6)?) * Self::OPAQUE + 127) / 255
                } else {
                    Self::OPAQUE
                },
            });
        }
        let mut parts = value
            .strip_prefix("rgba(")?
            .strip_suffix(')')?
            .split(',')
            .map(str::trim);
        let rgb = [
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        ];
        let alpha: f64 = parts.next()?.parse().ok()?;
        if parts.next().is_some() || !(0.0..=1.0).contains(&alpha) {
            return None;
        }
        Some(Self {
            rgb,
            alpha: (alpha * Self::OPAQUE as f64).round() as u32,
        })
    }

    pub fn hex(self) -> String {
        let [r, g, b] = self.rgb;
        format!("{r:02X}{g:02X}{b:02X}")
    }

    pub fn css(self) -> String {
        if self.alpha == Self::OPAQUE {
            return format!("#{}", self.hex());
        }
        let [r, g, b] = self.rgb;
        format!(
            "rgba({r},{g},{b},{:.5})",
            self.alpha as f64 / Self::OPAQUE as f64
        )
    }
}

/// DrawingML transforms use thousandths of a percent. Order and repeated
/// operations are significant, especially around saturation boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ColorTransform {
    LumMod(i32),
    LumOff(i32),
    Shade(i32),
    Tint(i32),
    Alpha(i32),
    AlphaMod(i32),
    AlphaOff(i32),
}

impl ColorTransform {
    pub fn parts(self) -> (&'static str, i32) {
        match self {
            Self::LumMod(v) => ("lumMod", v),
            Self::LumOff(v) => ("lumOff", v),
            Self::Tint(v) => ("tint", v),
            Self::Shade(v) => ("shade", v),
            Self::Alpha(v) => ("alpha", v),
            Self::AlphaOff(v) => ("alphaOff", v),
            Self::AlphaMod(v) => ("alphaMod", v),
        }
    }
    pub fn valid(self) -> bool {
        match self {
            Self::Alpha(v) | Self::Shade(v) | Self::Tint(v) => (0..=100000).contains(&v),
            Self::AlphaMod(v) => v >= 0,
            Self::AlphaOff(v) => (-100000..=100000).contains(&v),
            _ => true,
        }
    }
}

impl DrawingColor {
    pub fn transform(self, steps: &[ColorTransform]) -> Self {
        let mut rgb = self.rgb.map(|c| f64::from(c) / 255.);
        let mut alpha = f64::from(self.alpha) / f64::from(Self::OPAQUE);
        for &step in steps {
            let factor = f64::from(step.parts().1) / 100000.;
            use ColorTransform::*;
            match step {
                Alpha(_) => alpha = factor,
                AlphaOff(_) => alpha += factor,
                AlphaMod(_) => alpha *= factor,
                LumMod(_) | LumOff(_) => {
                    // HSL lightness. The distance of each component from
                    // lightness scales with chroma when hue and saturation stay fixed.
                    let [r, g, b] = rgb;
                    let light = (r.max(g).max(b) + r.min(g).min(b)) * 0.5;
                    let new = if matches!(step, LumMod(_)) {
                        light * factor
                    } else {
                        light + factor
                    }
                    .clamp(0., 1.);
                    let span = light.min(1. - light);
                    let scale = if span > 0. {
                        new.min(1. - new) / span
                    } else {
                        0.
                    };
                    rgb = rgb.map(|c| (new + (c - light) * scale).clamp(0., 1.));
                }
                Tint(_) | Shade(_) => {
                    // Mix with white or black in linear light. The percentage
                    // is the retained fraction of the input color.
                    rgb = rgb.map(|v| {
                        let linear = if v <= 0.04045 {
                            v / 12.92
                        } else {
                            ((v + 0.055) / 1.055).powf(2.4)
                        };
                        let mixed = linear * factor
                            + if matches!(step, Tint(_)) {
                                1. - factor
                            } else {
                                0.
                            };
                        if mixed <= 0.0031308 {
                            mixed * 12.92
                        } else {
                            1.055 * mixed.powf(1. / 2.4) - 0.055
                        }
                    })
                }
            }
            alpha = alpha.clamp(0., 1.);
        }
        Self {
            rgb: rgb.map(|n| (n * 255.).round() as u8),
            alpha: (alpha * f64::from(Self::OPAQUE)).round() as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DrawingColor;
    #[test]
    fn opacity_roundtrips_without_byte_quantization() {
        for alpha in [0, 1, 12345, 50000, 99999, 100000] {
            let c = DrawingColor {
                rgb: [255, 0, 128],
                alpha,
            };
            assert_eq!(DrawingColor::from_css(&c.css()), Some(c));
        }
        assert_eq!(DrawingColor::from_css("#01020380").unwrap().alpha, 50196);
        for invalid in [
            "rgba(1,2,3,NaN)",
            "rgba(0,0,0,1.1)",
            "rgba(0,0,0,0,0)",
            "#12345aZZ",
            "rgba(1,2,3,0.4)\"><g>",
        ] {
            assert!(DrawingColor::from_css(invalid).is_none());
        }
    }
}
