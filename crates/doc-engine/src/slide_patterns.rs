//! DrawingML background pattern tiles in 96 dpi slide coordinates.
use super::{SlideColor, TileFlip, pattern_svg};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PatternFill {
    // Preserve omissions across edits. Apply MS-OI29500 §20.1.8 base
    // defaults only after the background and theme have been selected.
    pub preset: Option<String>,
    pub foreground: Option<SlideColor>,
    pub background: Option<SlideColor>,
}

impl PatternFill {
    // 96 dpi hatch masks, one byte per row, high bit on the left.
    // The GDI+ hatches use the origin observed in WPS Presentation 12.
    // Cross and LargeGrid share a mask but keep distinct DrawingML names.
    fn tile(&self) -> Result<u64, String> {
        Ok(match self.preset.as_deref().unwrap_or("pct5") {
            "pct5" => 0x0000_0010_0000_0001,
            "pct10" => 0x0010_0001_0010_0001,
            "pct20" => 0x0044_0011_0044_0011,
            "pct25" => 0x4411_4411_4411_4411,
            "pct30" => 0x8855_2255_8855_2255,
            "pct40" => 0xA855_AA55_8A55_AA55,
            "pct50" => 0xAA55_AA55_AA55_AA55,
            "pct60" => 0xAADD_AA77_AADD_AA77,
            "pct70" => 0xBBEE_BBEE_BBEE_BBEE,
            "pct75" => 0xFFBB_FFEE_FFBB_FFEE,
            "pct80" => 0xFF7F_FFF7_FF7F_FFF7,
            "pct90" => 0xFEFF_FFFF_EFFF_FFFF,
            "horz" => 0x0000_0000_0000_00FF,
            "vert" => 0x0101_0101_0101_0101,
            "ltHorz" => 0x0000_00FF_0000_00FF,
            "ltVert" => 0x1111_1111_1111_1111,
            "dkHorz" => 0x0000_FFFF_0000_FFFF,
            "dkVert" => 0x3333_3333_3333_3333,
            "narHorz" => 0x00FF_00FF_00FF_00FF,
            "narVert" => 0xAAAA_AAAA_AAAA_AAAA,
            "dashHorz" => 0x0000_00F0_0000_000F,
            "dashVert" => 0x1010_1010_0101_0101,
            "cross" | "lgGrid" => 0x0101_0101_0101_01FF,
            "dnDiag" => 0x8040_2010_0804_0201,
            "upDiag" => 0x0102_0408_1020_4080,
            "ltDnDiag" => 0x8844_2211_8844_2211,
            "ltUpDiag" => 0x1122_4488_1122_4488,
            "dkDnDiag" => 0x99CC_6633_99CC_6633,
            "dkUpDiag" => 0x9933_66CC_9933_66CC,
            "wdDnDiag" => 0xC1E0_7038_1C0E_0783,
            "wdUpDiag" => 0x8307_0E1C_3870_E0C1,
            "dashDnDiag" => 0x0000_8844_2211_0000,
            "dashUpDiag" => 0x0000_1122_4488_0000,
            "diagCross" => 0x8142_2418_1824_4281,
            "smCheck" => 0x9966_6699_9966_6699,
            "lgCheck" => 0xF0F0_F0F0_0F0F_0F0F,
            "smGrid" => 0x1111_11FF_1111_11FF,
            "dotGrid" => 0x0001_0001_0001_0055,
            "smConfetti" => 0x2004_8008_4002_1001,
            "lgConfetti" => 0xB130_031B_D8C0_0C8D,
            "horzBrick" => 0x1010_10FF_0101_01FF,
            "diagBrick" => 0x8142_2418_1020_4080,
            "solidDmnd" => 0x0008_1C3E_7F3E_1C08,
            "openDmnd" => 0x8041_2214_0814_2241,
            "dotDmnd" => 0x0044_0010_0044_0001,
            "plaid" => 0x0F0F_0F0F_AA55_AA55,
            "sphere" => 0x1F1F_19EE_F1F1_91EE,
            "weave" => 0x8854_2245_8814_2251,
            "divot" => 0x0180_0100_0810_0800,
            "shingle" => 0x0384_4830_0C02_0101,
            "wave" => 0x03A4_1800_03A4_1800,
            "trellis" => 0x99FF_66FF_99FF_66FF,
            "zigZag" => 0x1824_4281_1824_4281,
            _ => return Err("Unsupported slide background pattern".into()),
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        self.tile()?;
        for color in [&self.foreground, &self.background].into_iter().flatten() {
            if !color.valid() {
                return Err("Invalid slide pattern color".into());
            }
        }
        Ok(())
    }

    pub(super) fn paint(&self, id: &str, page: [f64; 2]) -> Result<String, String> {
        let rows = self.tile()?.to_be_bytes();
        // Paint disjoint areas so a translucent foreground shows the page,
        // without an extra layer of the pattern's second color underneath.
        let mut paths = [String::new(), String::new()];
        for (y, bits) in rows.into_iter().enumerate() {
            let ink = |x: usize| bits & (0x80 >> x) != 0;
            let mut x = 0;
            while x < 8 {
                let start = x;
                let bit = ink(x);
                while x < 8 && ink(x) == bit {
                    x += 1;
                }
                let w = x - start;
                write!(paths[bit as usize], "M{start} {y}h{w}v1h-{w}z").unwrap();
            }
        }
        let mut paint = String::new();
        let colors = [(&self.background, "#FFFFFF"), (&self.foreground, "#000000")];
        for (path, (color, default)) in paths.iter().zip(colors) {
            let c = match color {
                Some(value) => value.literal(),
                None => super::DrawingColor::from_css(default),
            }
            .ok_or("Unresolved slide pattern color")?;
            write!(
                paint,
                r##"<path d="{path}" fill="#{}" fill-opacity="{}"/>"##,
                c.hex(),
                f64::from(c.alpha) / 100000.
            )
            .unwrap();
        }
        Ok(pattern_svg(
            id,
            page,
            [0., 0., 8., 8.],
            TileFlip::None,
            paint,
        ))
    }
}
