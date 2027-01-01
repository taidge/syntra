//! Read standard SpreadsheetML features from workbook parts.
use crate::ooxml_import::{self as xml, Archive, Node, warn};
use crate::ooxml_units::{coordinate, percentage};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::BTreeMap;
use syntra_doc_engine::calc::*;
#[derive(Default)]
struct Styles {
    formats: Vec<CellFormat>,
    normal_font: Option<NormalFont>,
    differential: Vec<Differential>,
    colors: Vec<String>,
}
struct Differential {
    format: CellFormat,
    fill: Option<ColorFilter>,
    font: Option<ColorFilter>,
}

impl Differential {
    fn new(dxf: &Node, format: CellFormat) -> Self {
        let pattern = dxf.child("fill").and_then(|fill| fill.child("patternFill"));
        let solid = pattern.filter(|p| matches!(p.attr("patternType"), None | Some("solid")));
        // Calc writes both kinds of automatic criteria as a solid swatch
        // with only the fallback black background, no foreground.
        let automatic = solid.is_some_and(|p| {
            p.attr("patternType") == Some("solid")
                && p.child("fgColor").is_none()
                && format.bg_color.as_deref() == Some("#000000")
        });
        let fill = if automatic || pattern.is_some_and(|p| p.attr("patternType") == Some("none")) {
            Some(ColorFilter {
                font: false,
                rgb: None,
            })
        } else {
            solid.and_then(|_| ColorFilter::parse(false, format.bg_color.as_deref()?))
        };
        let font = match dxf.child("font").and_then(|f| f.child("color")) {
            Some(node) if node.flag("auto") == Some(true) => Some(ColorFilter {
                font: true,
                rgb: None,
            }),
            Some(_) => format
                .text_color
                .as_deref()
                .and_then(|s| ColorFilter::parse(true, s)),
            None if solid.is_some_and(|p| p.attr("patternType") == Some("solid")) => {
                fill.map(|c| ColorFilter { font: true, ..c })
            }
            None => None,
        };
        Self { format, fill, font }
    }
}

fn rgb(node: &Node, colors: &[String]) -> Option<String> {
    let color = if let Some(color) = node.attr("rgb") {
        if !color.is_ascii()
            || !color.bytes().all(|c| c.is_ascii_hexdigit())
            || !matches!(color.len(), 6 | 8)
        {
            return None;
        }
        format!("#{}", if color.len() == 8 { &color[2..] } else { color })
    } else if let Some(index) = node.attr("theme").and_then(|s| s.parse::<usize>().ok()) {
        colors.get(index)?.clone()
    } else {
        let index = node.attr("indexed").and_then(|s| s.parse::<usize>().ok())?;
        let basic = [
            "#000000", "#FFFFFF", "#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#FF00FF", "#00FFFF",
            "#000000", "#FFFFFF", "#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#FF00FF", "#00FFFF",
            "#800000", "#008000", "#000080", "#808000", "#800080", "#008080", "#C0C0C0", "#808080",
            "#9999FF", "#993366", "#FFFFCC", "#CCFFFF", "#660066", "#FF8080", "#0066CC", "#CCCCFF",
            "#000080", "#FF00FF", "#FFFF00", "#00FFFF", "#800080", "#800000", "#008080", "#0000FF",
            "#00CCFF", "#CCFFFF", "#CCFFCC", "#FFFF99", "#99CCFF", "#FF99CC", "#CC99FF", "#FFCC99",
            "#3366FF", "#33CCCC", "#99CC00", "#FFCC00", "#FF9900", "#FF6600", "#666699", "#969696",
            "#003366", "#339966", "#003300", "#333300", "#993300", "#993366", "#333399", "#333333",
        ];
        basic.get(index).copied().unwrap_or("#000000").into()
    };
    if let Some(tint) = node.num("tint") {
        let text = color.trim_start_matches('#');
        if text.len() == 6 && text.is_ascii() {
            let mut values = Vec::new();
            for i in [0, 2, 4] {
                let value = u8::from_str_radix(&text[i..i + 2], 16).ok()? as f64;
                values.push(
                    if tint >= 0.0 {
                        value + (255.0 - value) * tint
                    } else {
                        value * (1.0 + tint)
                    }
                    .clamp(0.0, 255.0) as u8,
                );
            }
            return Some(format!(
                "#{:02X}{:02X}{:02X}",
                values[0], values[1], values[2]
            ));
        }
    }
    Some(color)
}
fn checked_metric(node: &Node, key: &str, min: f64, max: f64) -> Result<Option<f64>, String> {
    let Some(raw) = node.attr(key) else {
        return Ok(None);
    };
    let value = raw
        .parse::<f64>()
        .map_err(|_| format!("Invalid worksheet metric {}.{key}", node.name))?;
    if !value.is_finite() || value < min || value > max {
        return Err(format!(
            "Worksheet metric {}.{key} exceeds the finite layout budget",
            node.name
        ));
    }
    Ok(Some(value))
}
fn font(format: &mut CellFormat, node: &Node, colors: &[String]) {
    format.bold = node
        .child("b")
        .is_some_and(|n| n.flag("val") != Some(false));
    format.italic = node
        .child("i")
        .is_some_and(|n| n.flag("val") != Some(false));
    format.underline = node
        .child("u")
        .is_some_and(|n| n.attr("val") != Some("none"));
    format.font_family = node
        .child("name")
        .and_then(|n| n.attr("val"))
        .map(str::to_owned);
    format.font_size = node
        .child("sz")
        .and_then(|n| n.num("val"))
        .map(|n| n as f32);
    format.text_color = node.child("color").and_then(|n| rgb(n, colors));
}
fn fill(format: &mut CellFormat, node: &Node, colors: &[String], warnings: &mut Vec<String>) {
    if let Some(pattern) = node.child("patternFill") {
        if pattern
            .attr("patternType")
            .is_some_and(|p| p != "none" && p != "solid")
        {
            warn(
                warnings,
                "Pattern fills are approximated as a solid foreground color; the original retains the pattern.",
            );
        }
        if pattern.attr("patternType") != Some("none") {
            format.bg_color = pattern
                .child("fgColor")
                .or_else(|| pattern.child("bgColor"))
                .and_then(|n| rgb(n, colors));
        }
    }
    if let Some(gradient) = node.child("gradientFill") {
        format.bg_color = gradient.desc("color").and_then(|n| rgb(n, colors));
        warn(
            warnings,
            "Gradient cell fills are approximated using the first color; original fill stops are retained in the upload.",
        );
    }
}
fn borders(format: &mut CellFormat, node: &Node, colors: &[String], warnings: &mut Vec<String>) {
    let edge = |name: &str| {
        node.child(name).and_then(|n| {
            let style = match n.attr("style")? {
                "thin" | "hair" => BorderStyle::Thin,
                "medium" => BorderStyle::Medium,
                "thick" => BorderStyle::Thick,
                "dashed" | "mediumDashed" | "dashDot" | "dashDotDot" => BorderStyle::Dashed,
                "dotted" => BorderStyle::Dotted,
                "double" => BorderStyle::Double,
                _ => return None,
            };
            Some(Border {
                style,
                color: n
                    .child("color")
                    .and_then(|n| rgb(n, colors))
                    .unwrap_or_else(|| "#000000".into()),
            })
        })
    };
    format.borders = CellBorders {
        left: edge("left"),
        right: edge("right"),
        top: edge("top"),
        bottom: edge("bottom"),
    };
    if node.flag("diagonalUp") == Some(true) || node.flag("diagonalDown") == Some(true) {
        warn(
            warnings,
            "Diagonal cell borders are not represented; the original retains them.",
        );
    }
}
fn alignment(format: &mut CellFormat, node: &Node, warnings: &mut Vec<String>) {
    format.horizontal_align = match node.attr("horizontal").unwrap_or("general") {
        "center" | "centerContinuous" => HAlign::Center,
        "right" => HAlign::Right,
        "left" => HAlign::Left,
        "general" => HAlign::General,
        _ => {
            warn(
                warnings,
                "Distributed/justified cell alignment is approximated; the original retains exact alignment.",
            );
            HAlign::Left
        }
    };
    format.vertical_align = match node.attr("vertical").unwrap_or("bottom") {
        "top" => VAlign::Top,
        "center" => VAlign::Middle,
        _ => VAlign::Bottom,
    };
    format.wrap_text = node.flag("wrapText").unwrap_or(false);
    if node.num("textRotation").unwrap_or(0.0) != 0.0 || node.num("indent").unwrap_or(0.0) != 0.0 {
        warn(
            warnings,
            "Cell text rotation/indent is not represented by the current format model; original retained.",
        );
    }
}
fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "\"$\"#,##0_);(\"$\"#,##0)",
        6 => "\"$\"#,##0_);[Red](\"$\"#,##0)",
        7 => "\"$\"#,##0.00_);(\"$\"#,##0.00)",
        8 => "\"$\"#,##0.00_);[Red](\"$\"#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "mm-dd-yy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yy h:mm",
        37 => "#,##0_);(#,##0)",
        38 => "#,##0_);[Red](#,##0)",
        39 => "#,##0.00_);(#,##0.00)",
        40 => "#,##0.00_);[Red](#,##0.00)",
        41 => "_(* #,##0_);_(* \\(#,##0\\);_(* \"-\"_);_(@_)",
        42 => "_(\"$\"* #,##0_);_(\"$\"* \\(#,##0\\);_(\"$\"* \"-\"_);_(@_)",
        43 => "_(* #,##0.00_);_(* \\(#,##0.00\\);_(* \"-\"??_);_(@_)",
        44 => "_(\"$\"* #,##0.00_)_(\"$\"* \\(#,##0.00\\)_(\"$\"* \"-\"??_)_(@_)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}
fn styles(
    archive: &mut Archive<'_>,
    path: Option<&str>,
    theme_path: Option<&str>,
    warnings: &mut Vec<String>,
) -> Result<Styles, String> {
    let mut result = Styles::default();
    if let Some(path) = theme_path
        && let Some(root) = xml::optional(archive, path)?
        && let Some(scheme) = root.desc("clrScheme")
    {
        for name in [
            "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5",
            "accent6", "hlink", "folHlink",
        ] {
            result.colors.push(
                scheme
                    .child(name)
                    .and_then(|n| n.children.first())
                    .and_then(|n| n.attr("lastClr").or_else(|| n.attr("val")))
                    .map(|c| format!("#{c}"))
                    .unwrap_or_else(|| "#000000".into()),
            );
        }
    }
    let Some(path) = path else {
        return Ok(result);
    };
    let Some(root) = xml::optional(archive, path)? else {
        return Ok(result);
    };
    for size in root.descendants("sz") {
        checked_metric(size, "val", 1.0, 10000.0)?;
    }
    let numbers: BTreeMap<u32, String> = root
        .descendants("numFmt")
        .iter()
        .filter_map(|n| {
            Some((
                n.attr("numFmtId")?.parse().ok()?,
                n.attr("formatCode")?.into(),
            ))
        })
        .collect();
    let fonts = root
        .child("fonts")
        .map(|n| n.children.as_slice())
        .unwrap_or(&[]);
    let normal_xf = root
        .child("cellStyles")
        .and_then(|styles| {
            styles
                .children
                .iter()
                .find(|n| n.attr("builtinId") == Some("0"))
        })
        .and_then(|n| n.attr("xfId")?.parse::<usize>().ok())
        .unwrap_or(0);
    let normal_font = root
        .child("cellStyleXfs")
        .and_then(|xfs| xfs.children.get(normal_xf))
        .and_then(|xf| xf.attr("fontId")?.parse::<usize>().ok())
        .unwrap_or(0);
    if let Some(node) = fonts.get(normal_font)
        && let Some(family) = node.child("name").and_then(|n| n.attr("val"))
        && let Some(points) = node.child("sz").and_then(|n| n.num("val"))
    {
        result.normal_font = Some(NormalFont {
            family: family.into(),
            points: points as f32,
        });
    }
    let fills = root
        .child("fills")
        .map(|n| n.children.as_slice())
        .unwrap_or(&[]);
    let edges = root
        .child("borders")
        .map(|n| n.children.as_slice())
        .unwrap_or(&[]);
    let bases = root
        .child("cellStyleXfs")
        .map(|n| n.children.as_slice())
        .unwrap_or(&[]);
    if let Some(formats) = root.child("cellXfs") {
        for xf in &formats.children {
            let base = xf
                .attr("xfId")
                .and_then(|s| s.parse::<usize>().ok())
                .and_then(|i| bases.get(i));
            let integer = |key: &str| {
                xf.attr(key)
                    .or_else(|| base.and_then(|n| n.attr(key)))
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0)
            };
            let mut format = CellFormat::default();
            if let Some(node) = fonts.get(integer("fontId")) {
                font(&mut format, node, &result.colors);
            }
            if let Some(node) = fills.get(integer("fillId")) {
                fill(&mut format, node, &result.colors, warnings);
            }
            if let Some(node) = edges.get(integer("borderId")) {
                borders(&mut format, node, &result.colors, warnings);
            }
            let mut alignment_node = base.and_then(|n| n.child("alignment")).cloned();
            if let Some(local) = xf.child("alignment") {
                if let Some(inherited) = &mut alignment_node {
                    inherited.attrs.extend(local.attrs.clone());
                } else {
                    alignment_node = Some(local.clone());
                }
            }
            if let Some(node) = &alignment_node {
                alignment(&mut format, node, warnings);
            }
            let id = integer("numFmtId") as u32;
            format.localized_short_date = id == 14 && !numbers.contains_key(&id);
            format.number_format = numbers
                .get(&id)
                .cloned()
                .or_else(|| builtin(id).map(str::to_owned));
            if id > 0 && format.number_format.is_none() {
                warn(
                    warnings,
                    format!(
                        "Number format {id} is locale-specific or missing its definition; original numeric format remains in the upload."
                    ),
                );
            }
            let elapsed = format.number_format.as_ref().is_some_and(|code| {
                let code = code.to_ascii_lowercase();
                code.contains("[h") || code.contains("[m") || code.contains("[s")
            });
            if elapsed {
                warn(
                    warnings,
                    "Elapsed-time formats are retained as numeric serials; the current Calc display may differ from Office duration formatting.",
                );
            }
            if xf.child("protection").is_some() {
                warn(
                    warnings,
                    "Cell protection flags are not represented; the uploaded original retains workbook protection semantics.",
                );
            }
            result.formats.push(format);
        }
    }
    if let Some(dxfs) = root.child("dxfs") {
        for dxf in &dxfs.children {
            let mut format = CellFormat::default();
            if let Some(node) = dxf.child("font") {
                font(&mut format, node, &result.colors);
            }
            if let Some(node) = dxf.child("fill") {
                fill(&mut format, node, &result.colors, warnings);
            }
            if let Some(node) = dxf.child("border") {
                borders(&mut format, node, &result.colors, warnings);
            }
            if let Some(node) = dxf.child("alignment") {
                alignment(&mut format, node, warnings);
            }
            result.differential.push(Differential::new(dxf, format));
        }
    }
    Ok(result)
}
fn range(reference: &str) -> Option<(CellRef, CellRef)> {
    let mut pieces = reference.trim().split(':');
    let start = CellRef::from_a1(&pieces.next()?.replace('$', ""))?;
    let end = pieces
        .next()
        .map(|s| CellRef::from_a1(&s.replace('$', "")))
        .unwrap_or_else(|| Some(start.clone()))?;
    if pieces.next().is_some()
        || start.row > 1_048_575
        || end.row > 1_048_575
        || start.col > 16_383
        || end.col > 16_383
    {
        return None;
    }
    Some((start, end))
}
fn local_sheet_name(sheet: &str) -> Option<String> {
    if sheet.contains(['[', ']']) {
        return None;
    }
    Some(match sheet.strip_prefix('\'') {
        Some(quoted) => quoted.strip_suffix('\'')?.replace("''", "'"),
        None => sheet.to_owned(),
    })
}
fn qualified(reference: &str) -> Option<(String, CellRef, CellRef)> {
    let (sheet, reference) = reference.trim().rsplit_once('!')?;
    let (start, end) = range(reference)?;
    Some((local_sheet_name(sheet)?, start, end))
}
// Match the complete owner prefix before splitting a union. Quoted sheet
// names can contain commas and escaped apostrophes.
fn print_definition(node: &Node, key: &str, sheets: &mut [Sheet]) -> Option<()> {
    let index = node.attr("localSheetId")?.parse::<usize>().ok()?;
    let sheet = sheets.get_mut(index)?;
    let quoted = format!("'{}'!", sheet.name.replace('\'', "''"));
    let plain = format!("{}!", sheet.name);
    let text = node.all_text();
    let mut rest = text.trim();
    let mut areas = Vec::new();
    let (mut rows, mut columns) = (None, None);
    loop {
        let reference = rest
            .strip_prefix(&quoted)
            .or_else(|| rest.strip_prefix(&plain))?;
        let (part, next) = reference.split_once(',').unwrap_or((reference, ""));
        if key == "_xlnm.Print_Area" {
            let (start, end) = range(part)?;
            if start.row > end.row || start.col > end.col {
                return None;
            }
            areas.push(MergedRange { start, end });
        } else {
            let span = part.trim().replace('$', "");
            let (a, b) = span.split_once(':')?;
            let row = |s: &str| {
                s.parse::<u32>()
                    .ok()?
                    .checked_sub(1)
                    .filter(|&i| i < CellRef::WORKSHEET_ROWS)
            };
            let col = |s: &str| {
                if !s.bytes().all(|b| b.is_ascii_alphabetic()) {
                    return None;
                }
                CellRef::from_a1(&format!("{s}1"))
                    .map(|c| c.col)
                    .filter(|&i| i < 16_384)
            };
            if let (Some(lo), Some(hi)) = (row(a), row(b)) {
                if lo > hi || rows.is_some() {
                    return None;
                }
                rows = Some([lo, hi]);
            } else {
                let (lo, hi) = (col(a)?, col(b)?);
                if lo > hi || columns.is_some() {
                    return None;
                }
                columns = Some([lo, hi]);
            }
        }
        if next.is_empty() {
            break;
        }
        rest = next.trim_start();
    }
    if key == "_xlnm.Print_Area" {
        sheet.print_areas = areas;
    } else {
        sheet.print_title_rows = rows;
        sheet.print_title_columns = columns;
    }
    Some(())
}

fn date_group(node: &Node) -> Option<DateGroup> {
    let precision = node.attr("dateTimeGrouping")?;
    let len = super::DATE_FIELDS
        .iter()
        .position(|&field| field == precision)?
        + 1;
    let mut parts = vec![node.attr("year")?.parse().ok()?];
    for (key, default) in super::DATE_FIELDS[1..len].iter().zip([1, 1, 0, 0, 0]) {
        parts.push(match node.attr(key) {
            Some(text) => text.parse().ok()?,
            None => default,
        });
    }
    DateGroup::try_from(parts).ok()
}

fn worksheet_filter(node: &Node, styles: &Styles) -> Option<AutoFilter> {
    let (start, end) = range(node.attr("ref")?)?;
    let mut columns = BTreeMap::new();
    for column in &node.children {
        if column.name != "filterColumn"
            || column.flag("hiddenButton") == Some(true)
            || column.flag("showButton") == Some(false)
        {
            return None;
        }
        let index = start.col.checked_add(column.attr("colId")?.parse().ok()?)?;
        if index > end.col {
            return None;
        }
        let [rule] = column.children.as_slice() else {
            return None;
        };
        let flag = |key: &str, default| match rule.attr(key) {
            None => Some(default),
            Some("1" | "true") => Some(true),
            Some("0" | "false") => Some(false),
            _ => None,
        };
        let parsed = match rule.name.as_str() {
            "colorFilter" if rule.children.is_empty() => {
                let id = rule.attr("dxfId")?.parse::<usize>().ok()?;
                let dxf = styles.differential.get(id)?;
                FilterRule::Color(if flag("cellColor", true)? {
                    dxf.fill
                } else {
                    dxf.font
                }?)
            }
            "filters" => {
                let mut values = std::collections::BTreeSet::new();
                let mut dates = std::collections::BTreeSet::new();
                for item in &rule.children {
                    match item.name.as_str() {
                        "filter" => {
                            values.insert(item.attr("val")?.to_owned());
                        }
                        "dateGroupItem"
                            if matches!(
                                rule.attr("calendarType"),
                                None | Some("gregorian" | "none")
                            ) =>
                        {
                            dates.insert(date_group(item)?);
                        }
                        _ => return None,
                    }
                }
                FilterRule::Values {
                    values,
                    dates,
                    blank: flag("blank", false)?,
                }
            }
            "top10" if rule.children.is_empty() => {
                let amount: f64 = rule.attr("val")?.parse().ok()?;
                if amount.fract() != 0.0 {
                    return None;
                }
                FilterRule::rank(flag("top", true)?, flag("percent", false)?, amount as u16)?
            }
            "customFilters" => {
                let mut predicates = Vec::new();
                for item in &rule.children {
                    if item.name != "customFilter" {
                        return None;
                    }
                    let operator = match item.attr("operator").unwrap_or("equal") {
                        "equal" => Comparison::Equal,
                        "notEqual" => Comparison::NotEqual,
                        "lessThan" => Comparison::LessThan,
                        "lessThanOrEqual" => Comparison::LessThanOrEqual,
                        "greaterThan" => Comparison::GreaterThan,
                        "greaterThanOrEqual" => Comparison::GreaterThanOrEqual,
                        _ => return None,
                    };
                    predicates.push(Predicate {
                        operator,
                        value: item.attr("val")?.to_owned(),
                    });
                }
                FilterRule::Custom {
                    and: flag("and", false)?,
                    predicates,
                }
            }
            _ => return None,
        };
        if columns.insert(index, parsed).is_some() {
            return None;
        }
    }
    let filter = AutoFilter {
        range: MergedRange { start, end },
        columns,
    };
    filter.validate().ok()?;
    Some(filter)
}

fn defined_range(name: &str, formula: &str, sheets: &[Sheet]) -> Option<NamedRange> {
    let sheet_id = if formula == "#REF!" {
        uuid::Uuid::nil()
    } else if let Some(sheet) = formula.strip_suffix("!#REF!") {
        let target = local_sheet_name(sheet)?;
        sheets
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(&target))?
            .id
    } else {
        return NamedRange::parse(name, formula, sheets);
    };
    Some(NamedRange {
        invalid_reference: true,
        ..NamedRange::rectangle(
            name.to_owned(),
            sheet_id,
            CellRef::new(0, 0),
            CellRef::new(0, 0),
        )
    })
}

fn validation(node: &Node, first: &str, second: Option<&str>) -> Option<ValidationRule> {
    let between = node.attr("operator").unwrap_or("between") == "between";
    Some(match node.attr("type").unwrap_or("none") {
        "whole" if between => {
            ValidationRule::WholeNumberBetween(first.parse().ok()?, second?.parse().ok()?)
        }
        "decimal" if between => {
            ValidationRule::DecimalBetween(first.parse().ok()?, second?.parse().ok()?)
        }
        "textLength" if between => {
            ValidationRule::TextLengthBetween(first.parse().ok()?, second?.parse().ok()?)
        }
        "date" if between => {
            ValidationRule::DateBetween(first.parse().ok()?, second?.parse().ok()?)
        }
        "list" if first.len() >= 2 && first.starts_with('"') && first.ends_with('"') => {
            ValidationRule::List(
                first[1..first.len() - 1]
                    .split(',')
                    .map(|value| value.replace("\"\"", "\""))
                    .collect(),
            )
        }
        "custom" => ValidationRule::CustomFormula(first.trim_start_matches('=').into()),
        _ => return None,
    })
}
fn annotations(sheet: &mut Sheet, root: &Node, styles: &Styles, warnings: &mut Vec<String>) {
    for node in root.descendants("dataValidation") {
        let first = node
            .child("formula1")
            .map(Node::all_text)
            .unwrap_or_default();
        let second = node.child("formula2").map(Node::all_text);
        let Some(rule) = validation(node, first.trim(), second.as_deref().map(str::trim)) else {
            warn(
                warnings,
                "A validation rule uses a range/list binding or operator outside the current model; original validation is retained in the upload.",
            );
            continue;
        };
        for reference in node.attr("sqref").unwrap_or_default().split_whitespace() {
            if let Some((range_start, range_end)) = range(reference) {
                sheet.data_validations.push(DataValidation {
                    range_start,
                    range_end,
                    rule: rule.clone(),
                    input_message: node.attr("prompt").map(str::to_owned),
                    error_message: node.attr("error").map(str::to_owned),
                });
            } else {
                warn(
                    warnings,
                    "A validation range could not be represented; original retained.",
                );
            }
        }
    }
    let mut rules = Vec::new();
    for conditional in root.descendants("conditionalFormatting") {
        for node in conditional.children.iter().filter(|n| n.name == "cfRule") {
            let formulas: Vec<_> = node
                .children
                .iter()
                .filter(|n| n.name == "formula")
                .map(|n| n.all_text().trim().to_owned())
                .collect();
            let rule = match (node.attr("type"), node.attr("operator"), formulas.first()) {
                (Some("cellIs"), Some("greaterThan"), Some(value)) => {
                    value.parse().ok().map(ConditionalRule::GreaterThan)
                }
                (Some("cellIs"), Some("lessThan"), Some(value)) => {
                    value.parse().ok().map(ConditionalRule::LessThan)
                }
                (Some("cellIs"), Some("between"), Some(value)) => value
                    .parse()
                    .ok()
                    .zip(formulas.get(1).and_then(|s| s.parse().ok()))
                    .map(|(a, b)| ConditionalRule::Between(a, b)),
                (Some("cellIs"), Some("equal"), Some(value)) => {
                    Some(ConditionalRule::EqualTo(value.trim_matches('"').into()))
                }
                (Some("containsText"), _, _) => node
                    .attr("text")
                    .map(|s| ConditionalRule::ContainsText(s.into())),
                (Some("containsBlanks"), _, _) => Some(ConditionalRule::IsEmpty),
                (Some("notContainsBlanks"), _, _) => Some(ConditionalRule::IsNotEmpty),
                _ => None,
            };
            let Some(rule) = rule else {
                warn(
                    warnings,
                    "Formula/color-scale/data-bar/icon conditional formatting cannot be represented by the current model; original retained.",
                );
                continue;
            };
            let format = node
                .attr("dxfId")
                .and_then(|s| s.parse::<usize>().ok())
                .and_then(|i| styles.differential.get(i))
                .map(|dxf| dxf.format.clone())
                .unwrap_or_default();
            let priority = node
                .attr("priority")
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|p| *p > 0)
                .unwrap_or(u32::MAX);
            for reference in conditional
                .attr("sqref")
                .unwrap_or_default()
                .split_whitespace()
            {
                if let Some((range_start, range_end)) = range(reference) {
                    rules.push((
                        std::cmp::Reverse(priority),
                        ConditionalFormat {
                            range_start,
                            range_end,
                            rule: rule.clone(),
                            format: format.clone(),
                        },
                    ));
                }
            }
        }
    }
    // Calc resolves from the end. OOXML gives smaller numbers precedence.
    rules.sort_by_key(|(priority, _)| *priority);
    sheet
        .conditional_formats
        .extend(rules.into_iter().map(|(_, rule)| rule));
}
fn chart(
    archive: &mut Archive<'_>,
    part: &str,
    sheet: &Sheet,
    anchor: &Node,
    layout: &SheetDrawingLayout,
    warnings: &mut Vec<String>,
    budget: &mut WorkbookDrawingBudget,
) -> Option<SheetChart> {
    let root = xml::part(archive, part).ok()?;
    let (kind, data) =
        crate::pptx::external_import::chart_data(&root, warnings, &mut budget.points)?;
    let kind = match kind {
        syntra_doc_engine::slides::ChartType::Bar => SheetChartType::Bar,
        syntra_doc_engine::slides::ChartType::Line => SheetChartType::Line,
        syntra_doc_engine::slides::ChartType::Pie => SheetChartType::Pie,
        syntra_doc_engine::slides::ChartType::Area => SheetChartType::Area,
        syntra_doc_engine::slides::ChartType::Doughnut => SheetChartType::Doughnut,
        syntra_doc_engine::slides::ChartType::Scatter => SheetChartType::Scatter,
    };
    let point = |name: &str, default: (u32, u32)| {
        let node = anchor.child(name);
        CellRef::new(
            node.and_then(|n| n.child("row"))
                .and_then(|n| n.all_text().parse().ok())
                .unwrap_or(default.0),
            node.and_then(|n| n.child("col"))
                .and_then(|n| n.all_text().parse().ok())
                .unwrap_or(default.1),
        )
    };
    let anchor_start = point("from", (0, 0));
    let anchor_end = point(
        "to",
        (
            anchor_start.row.saturating_add(15),
            anchor_start.col.saturating_add(8),
        ),
    );
    let sources =
        budget
            .references
            .series(&root, Some(sheet.id), data.datasets.len(), part, warnings);
    let title = root
        .desc("title")
        .map(|n| xml::text(n, "t"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Imported chart".into());
    Some(SheetChart {
        id: uuid::Uuid::new_v4(),
        title,
        chart_type: kind,
        anchor_start,
        anchor_end,
        cached_data: Some(data),
        source: ChartSource::Series(sources),
        drawing: Some(drawing_position(layout, anchor).1),
    })
}

fn drawing_position(layout: &SheetDrawingLayout, anchor: &Node) -> (CellRef, SheetDrawingPosition) {
    let point = |name: &str| {
        let node = anchor.child(name);
        let text = |key: &str| node?.child(key).map(Node::all_text);
        let index = |key| {
            text(key)
                .and_then(|v| v.trim().parse::<u32>().ok())
                .unwrap_or_default()
        };
        let offset = |key| {
            text(key)
                .as_deref()
                .and_then(coordinate)
                .unwrap_or_default()
                .max(0.)
                / 9525.
        };
        (
            CellRef::new(index("row").min(1048575), index("col").min(16383)),
            offset("colOff"),
            offset("rowOff"),
        )
    };
    let (start, mut x, mut y) = point("from");
    let extent = anchor.child("ext");
    let (mut width, mut height) = (
        extent.and_then(|n| n.num("cx")).unwrap_or(0.) / 9525.,
        extent.and_then(|n| n.num("cy")).unwrap_or(0.) / 9525.,
    );
    if anchor.name == "twoCellAnchor" {
        let (end, ex, ey) = point("to");
        width = layout.column_offset(end.col) - layout.column_offset(start.col) + ex - x;
        height = layout.row_offset(end.row) - layout.row_offset(start.row) + ey - y;
    } else if anchor.name == "absoluteAnchor" {
        x = anchor
            .child("pos")
            .and_then(|n| coordinate(n.attr("x")?))
            .unwrap_or(0.)
            / 9525.;
        y = anchor
            .child("pos")
            .and_then(|n| coordinate(n.attr("y")?))
            .unwrap_or(0.)
            / 9525.;
    }
    (
        start,
        SheetDrawingPosition {
            offset_x: x.clamp(0., 100000.) as f32,
            offset_y: y.clamp(0., 100000.) as f32,
            width: width.clamp(1., 100000.) as f32,
            height: height.clamp(1., 100000.) as f32,
        },
    )
}

fn drawing_image(
    archive: &mut Archive<'_>,
    part: &str,
    remaining: &mut usize,
) -> Result<String, String> {
    let bytes = xml::bytes_limit(archive, part, (*remaining).min(16 * 1024 * 1024))?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|e| format!("Invalid or oversized worksheet image: {e}"))?;
    let (mime, bytes) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ("image/png", bytes)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        ("image/jpeg", bytes)
    } else {
        let mut out = std::io::Cursor::new(Vec::new());
        decoded
            .write_to(&mut out, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        ("image/png", out.into_inner())
    };
    *remaining = remaining
        .checked_sub(bytes.len())
        .ok_or("Worksheet images exceed the embedded media budget")?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}
type ChartNameMap = BTreeMap<(Option<uuid::Uuid>, String), Option<String>>;
pub(crate) struct ChartReferences {
    sheet_ids: BTreeMap<String, uuid::Uuid>,
    names: ChartNameMap,
}
struct WorkbookDrawingBudget {
    references: ChartReferences,
    points: usize,
    drawings: usize,
    media_bytes: usize,
}

impl ChartReferences {
    pub(crate) fn series(
        &self,
        root: &Node,
        owner: Option<uuid::Uuid>,
        count: usize,
        part: &str,
        warnings: &mut Vec<String>,
    ) -> Vec<SheetChartSource> {
        let mut binding = |node: Option<&Node>| {
            let Some(f) = node.and_then(|n| n.desc("f")) else {
                return ChartBinding::Literal;
            };
            let formula = f.all_text();
            if formula.trim() == "#REF!" {
                return ChartBinding::Broken;
            }
            if let Some((name, start, end)) = qualified(&formula)
                && let Some(&id) = self.sheet_ids.get(&name.to_lowercase())
                && (start.row == end.row || start.col == end.col)
            {
                return ChartBinding::Cells {
                    sheet_id: (Some(id) != owner).then_some(id),
                    start: CellRef::new(start.row.min(end.row), start.col.min(end.col)),
                    end: CellRef::new(start.row.max(end.row), start.col.max(end.col)),
                };
            }
            if let Some(named) = self.chart_name(&formula, owner) {
                return named;
            }
            warn(
                warnings,
                format!(
                    "{part}: unsupported chart reference {}. Using cached points for this field.",
                    formula.chars().take(120).collect::<String>()
                ),
            );
            ChartBinding::Literal
        };
        root.descendants("ser")
            .into_iter()
            .take(count)
            .map(|series| SheetChartSource {
                name: binding(series.child("tx")),
                labels: binding(series.child("cat").or_else(|| series.child("xVal"))),
                values: binding(series.child("val").or_else(|| series.child("yVal"))),
            })
            .collect()
    }

    fn chart_name(&self, formula: &str, owner: Option<uuid::Uuid>) -> Option<ChartBinding> {
        let (scope, key) = match formula.trim().rsplit_once('!') {
            Some(("[0]" | "", key)) => (None, key),
            Some((prefix, key)) => {
                let sheet = local_sheet_name(prefix)?;
                (Some(*self.sheet_ids.get(&sheet.to_lowercase())?), key)
            }
            None => (owner, formula.trim()),
        };
        let mut slot = (scope, key.to_lowercase());
        // Unsupported local names still shadow a global definition.
        if !formula.contains('!') && !self.names.contains_key(&slot) {
            slot.0 = None;
        }
        // Shape may depend on a cell. The shared projection checks the
        // resolved series header cardinality after calculation.
        let name = self.names.get(&slot)?.as_ref()?;
        Some(ChartBinding::Named {
            scope_sheet_id: slot.0,
            name: name.clone(),
        })
    }
}

fn drawings(
    archive: &mut Archive<'_>,
    sheet: &mut Sheet,
    root: &Node,
    rels: &BTreeMap<String, xml::Relationship>,
    warnings: &mut Vec<String>,
    budget: &mut WorkbookDrawingBudget,
) -> Result<(), String> {
    // Saved hidden flags still include the filter at this point.
    let layout = sheet.drawing_layout_with_filter(FilterMask::default());
    let mut sheet_drawings_remaining =
        MAX_SHEET_DRAWINGS.saturating_sub(sheet.images.len().saturating_add(sheet.charts.len()));
    for drawing in root.children.iter().filter(|n| n.name == "drawing") {
        let Some(relation) = drawing
            .attr("r:id")
            .and_then(|id| rels.get(id))
            .filter(|r| !r.external)
        else {
            continue;
        };
        let data = xml::part(archive, &relation.target)?;
        let count = data
            .descendants("pic")
            .len()
            .saturating_add(data.descendants("chart").len());
        sheet_drawings_remaining = sheet_drawings_remaining
            .checked_sub(count)
            .ok_or("Worksheet exceeds the 1000-drawing limit")?;
        budget.drawings = budget
            .drawings
            .checked_sub(count)
            .ok_or("Workbook exceeds the 5000-drawing limit")?;
        let links = xml::relationships(archive, &relation.target)?;
        for anchor in &data.children {
            if let Some(part) = anchor
                .desc("chart")
                .and_then(|n| n.attr("r:id"))
                .and_then(|id| links.get(id))
                .filter(|r| !r.external)
                && let Some(chart) = chart(
                    archive,
                    &part.target,
                    sheet,
                    anchor,
                    &layout,
                    warnings,
                    budget,
                )
            {
                sheet.charts.push(chart);
            }
            for picture in anchor.descendants("pic") {
                let Some(link) = picture
                    .desc("blip")
                    .and_then(|n| n.attr("r:embed"))
                    .and_then(|id| links.get(id))
                    .filter(|r| !r.external)
                else {
                    warn(
                        warnings,
                        "External or missing worksheet image is not fetched; original retained.",
                    );
                    continue;
                };
                let data_url = drawing_image(archive, &link.target, &mut budget.media_bytes)?;
                let (anchor_start, drawing) = drawing_position(&layout, anchor);
                let crop = picture.desc("srcRect");
                let pct = |key| {
                    crop.and_then(|n| percentage(n.attr(key)?))
                        .unwrap_or_default()
                        .clamp(0., 0.99) as f32
                };
                let rotation = picture
                    .desc("xfrm")
                    .and_then(|n| n.num("rot"))
                    .unwrap_or(0.) as f32
                    / 60000.;
                sheet.images.push(SheetImage {
                    id: uuid::Uuid::new_v4(),
                    name: picture
                        .desc("cNvPr")
                        .and_then(|n| n.attr("name"))
                        .unwrap_or("Worksheet image")
                        .into(),
                    data_url,
                    anchor_start,
                    drawing,
                    rotation,
                    crop: [pct("l"), pct("t"), pct("r"), pct("b")],
                });
            }
            if !anchor.descendants("sp").is_empty() {
                warn(
                    warnings,
                    "Worksheet vector shapes are retained in the original; images and charts are rendered as editable worksheet objects.",
                );
            }
        }
    }
    Ok(())
}
fn cache_value(item: &Node) -> Option<CellValue> {
    Some(match item.name.as_str() {
        "m" => CellValue::Empty,
        "s" => CellValue::Text(item.attr("v")?.into()),
        "n" => CellValue::Number(item.num("v").filter(|v| v.is_finite())?),
        "d" => CellValue::Date(item.attr("v")?.into()),
        "e" => CellValue::Error(item.attr("v")?.into()),
        "b" => CellValue::Boolean(match item.attr("v")? {
            "1" | "true" => true,
            "0" | "false" => false,
            _ => return None,
        }),
        _ => return None,
    })
}

// MS-OE376 2.1.806: pageField.item indexes pivotField.items, whose x
// indexes the cache. Resolve both before source rows can change order.
fn report_filters(
    table: &Node,
    cache: &Node,
    start: u32,
    end: u32,
    row: u32,
    value: u32,
) -> Option<Vec<PivotFilter>> {
    if table.child("filters").is_some() || table.desc("pivotFilters").is_some() {
        return None;
    }
    let fields = table.child("pivotFields").map_or(&[][..], |n| &n.children);
    let mut filters = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for page in table
        .child("pageFields")
        .into_iter()
        .flat_map(|n| &n.children)
    {
        let index = page.attr("fld")?.parse::<u32>().ok()?;
        if index > end.checked_sub(start)? || index == row || index == value || !seen.insert(index)
        {
            return None;
        }
        let field = fields.get(index as usize)?;
        if field.attr("axis") != Some("axisPage") {
            return None;
        }
        let items = field.child("items").map_or(&[][..], |n| &n.children);
        let shared = cache
            .child("cacheFields")?
            .children
            .get(index as usize)?
            .child("sharedItems");
        let resolve = |item: &Node| {
            let x = item.attr("x")?.parse::<usize>().ok()?;
            cache_value(shared?.children.get(x)?)
        };
        let selection = if field.flag("multipleItemSelectionAllowed") == Some(true) {
            if page.attr("item").is_some() {
                return None;
            }
            PivotSelection::Exclude(
                items
                    .iter()
                    .filter(|n| n.flag("h") == Some(true))
                    .map(resolve)
                    .collect::<Option<_>>()?,
            )
        } else {
            if items.iter().any(|n| n.flag("h") == Some(true)) {
                return None;
            }
            match page.attr("item") {
                Some(item) => {
                    PivotSelection::Single(resolve(items.get(item.parse::<usize>().ok()?)?)?)
                }
                None => PivotSelection::All,
            }
        };
        filters.push(PivotFilter {
            col: start + index,
            selection,
        });
    }
    for (index, field) in fields.iter().enumerate() {
        if !seen.contains(&(index as u32))
            && (field.attr("axis") == Some("axisPage")
                || field
                    .descendants("item")
                    .iter()
                    .any(|n| n.flag("h") == Some(true)))
        {
            return None;
        }
    }
    Some(filters)
}

fn pivots(
    archive: &mut Archive<'_>,
    workbook: &Node,
    rels: &BTreeMap<String, xml::Relationship>,
    sheets: &[(Node, xml::Links)],
    result: &mut Workbook,
) -> Result<(), String> {
    let mut caches = BTreeMap::new();
    for cache in workbook.descendants("pivotCache") {
        if let (Some(id), Some(link)) = (
            cache.attr("cacheId"),
            cache
                .attr("r:id")
                .and_then(|id| rels.get(id))
                .filter(|r| !r.external),
        ) {
            caches.insert(id.to_owned(), xml::part(archive, &link.target)?);
        }
    }
    for (si, (_, links)) in sheets.iter().enumerate() {
        for link in links
            .values()
            .filter(|link| !link.external && link.kind.ends_with("/pivotTable"))
        {
            let definition = xml::part(archive, &link.target)?;
            let Some((cache, source)) = definition
                .attr("cacheId")
                .and_then(|id| caches.get(id))
                .and_then(|cache| Some((cache, cache.desc("worksheetSource")?)))
            else {
                warn(
                    &mut result.metadata.import_warnings,
                    "External/OLAP pivot sources are not represented; cached worksheet values and the original file are retained.",
                );
                continue;
            };
            let rows = definition
                .child("rowFields")
                .map(|n| n.children.as_slice())
                .unwrap_or(&[]);
            let fields = definition
                .child("dataFields")
                .map(|n| n.children.as_slice())
                .unwrap_or(&[]);
            if rows.len() != 1 || fields.len() != 1 || definition.child("colFields").is_some() {
                warn(
                    &mut result.metadata.import_warnings,
                    "Multi-axis/multi-value pivots exceed the single-row-field pivot model; original pivot and cached cells retained.",
                );
                continue;
            }
            let source_sheet = source
                .attr("sheet")
                .and_then(|name| result.sheets.iter().position(|s| s.name == name));
            let rect = source.attr("ref").and_then(range);
            let Some((source_sheet, (start, end))) = source_sheet.zip(rect) else {
                warn(
                    &mut result.metadata.import_warnings,
                    "Named-table pivot sources are not yet resolved to a worksheet rectangle; original pivot retained.",
                );
                continue;
            };
            if start.row >= end.row {
                warn(
                    &mut result.metadata.import_warnings,
                    "An empty/header-only pivot source cannot be refreshed by the current model; cached cells and original retained.",
                );
                continue;
            }
            let Some((target, target_end)) = definition
                .child("location")
                .and_then(|n| n.attr("ref"))
                .and_then(range)
            else {
                continue;
            };
            let row_field = rows[0].attr("x").and_then(|s| s.parse::<u32>().ok());
            let value_field = fields[0].attr("fld").and_then(|s| s.parse::<u32>().ok());
            let aggregation = match fields[0].attr("subtotal").unwrap_or("sum") {
                "sum" => PivotAggregation::Sum,
                "count" => PivotAggregation::Count,
                "average" => PivotAggregation::Average,
                _ => {
                    warn(
                        &mut result.metadata.import_warnings,
                        "Unsupported pivot aggregation; original pivot retained.",
                    );
                    continue;
                }
            };
            if fields[0].attr("showDataAs").is_some_and(|s| s != "normal") {
                warn(
                    &mut result.metadata.import_warnings,
                    "Pivot calculated display operations are not represented; original retained.",
                );
                continue;
            }
            if let Some((row_field, value_field)) = row_field.zip(value_field).filter(|(a, b)| {
                *a <= end.col.saturating_sub(start.col) && *b <= end.col.saturating_sub(start.col)
            }) {
                let first_data = definition
                    .child("location")
                    .and_then(|n| n.num("firstDataRow"))
                    .unwrap_or(1.0) as u32;
                let Some(filters) = report_filters(
                    &definition,
                    cache,
                    start.col,
                    end.col,
                    row_field,
                    value_field,
                ) else {
                    warn(
                        &mut result.metadata.import_warnings,
                        "Unsupported or invalid pivot filter. Retained cached cells and original file.",
                    );
                    continue;
                };
                result.pivot_tables.push(PivotTable {
                    filters,
                    id: uuid::Uuid::new_v4(),
                    name: definition.attr("name").unwrap_or("Imported pivot").into(),
                    source_sheet_id: result.sheets[source_sheet].id,
                    source_start: CellRef::new(start.row.saturating_add(1), start.col),
                    source_end: end,
                    target_sheet_id: result.sheets[si].id,
                    target: CellRef::new(target.row.saturating_add(first_data), target.col),
                    output_rows: target_end
                        .row
                        .saturating_add(1)
                        .saturating_sub(target.row.saturating_add(first_data)),
                    row_field_col: start.col + row_field,
                    value_field_col: start.col + value_field,
                    aggregation,
                });
            }
        }
    }
    Ok(())
}
#[path = "xlsx_cells.rs"]
mod cells;
pub(super) use cells::encode;

pub(super) fn shared_strings(
    archive: &mut xml::Archive<'_>,
    main: &str,
    links: &xml::Links,
) -> Result<Option<Node>, syntra_doc_engine::diagnostic::Diagnostic> {
    use syntra_doc_engine::diagnostic::{Category, Diagnostic};
    let Some(path) = xml::target(links, "sharedStrings").map_err(|msg| {
        Diagnostic::new(
            Category::InvalidRelationship,
            &xml::relationships_path(main),
            "sharedStrings",
            msg,
        )
    })?
    else {
        return Ok(None);
    };
    let problem = |category, location: &str, message: &str| {
        Diagnostic::new(category, path, location, message)
    };
    let root =
        xml::part(archive, path).map_err(|msg| problem(Category::InvalidXml, "sst", &msg))?;
    if root.name != "sst" {
        return Err(problem(
            Category::InvalidXml,
            "sst",
            "Invalid shared string table root",
        ));
    }
    let max_unique = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / 200;
    let max_references = 1_000_000u64;
    for (attribute, limit) in [
        ("uniqueCount", max_unique as u64),
        ("count", max_references),
    ] {
        if let Some(raw) = root.attr(attribute) {
            let value = raw.parse::<u64>().map_err(|_| {
                problem(
                    Category::ResourceLimit,
                    attribute,
                    "Invalid shared string allocation budget",
                )
            })?;
            if value > limit {
                return Err(problem(
                    Category::ResourceLimit,
                    attribute,
                    "Shared string count exceeds allocation budget",
                ));
            }
        }
    }
    let mut actual = 0usize;
    let mut text_bytes = 0usize;
    let mut stack = vec![&root];
    while let Some(node) = stack.pop() {
        actual += usize::from(node.name == "si");
        text_bytes = text_bytes.saturating_add(node.text.len());
        if actual > max_unique || text_bytes > syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES {
            return Err(problem(
                Category::ResourceLimit,
                "sst/si",
                "Shared string actual content exceeds allocation budget",
            ));
        }
        stack.extend(&node.children);
    }
    Ok(Some(root))
}
fn rich_text(node: &Node, colors: &[String], warnings: &mut Vec<String>) -> (String, Vec<TextRun>) {
    if let Some(t) = node.child("t") {
        return (cells::decode(&t.text), Vec::new());
    }
    let mut value = String::new();
    let mut runs = Vec::<TextRun>::new();
    let mut unsupported = false;
    for run in node.children.iter().filter(|n| n.name == "r") {
        let Some(text) = run.child("t") else { continue };
        if text.text.is_empty() {
            continue;
        }
        value.push_str(&cells::decode(&text.text));
        let end = value.len();
        let props = run.child("rPr");
        unsupported |= props.is_some_and(|p| p.children.iter().any(|n| n.name != "color"));
        let color = match props.and_then(|p| p.child("color")) {
            None => RunColor::Inherit,
            Some(n) if n.flag("auto") == Some(true) => RunColor::Automatic,
            Some(n) => match rgb(n, colors).and_then(|s| ColorFilter::parse(true, &s)?.rgb) {
                Some(rgb) => RunColor::Rgb(rgb),
                None => {
                    unsupported = true;
                    RunColor::Inherit
                }
            },
        };
        if let Some(last) = runs.last_mut().filter(|last| last.color == color) {
            last.end = end;
        } else {
            runs.push(TextRun { end, color });
        }
    }
    if unsupported {
        warn(
            warnings,
            "Some original per-run formatting is unsupported. Calc preserves resolved text colors.",
        );
    }
    if runs.len() == 1 && runs[0].color == RunColor::Inherit {
        runs.clear();
    }
    (value, runs)
}

fn dynamic_metadata(root: &Node) -> std::collections::BTreeSet<usize> {
    let types = root.child("metadataTypes").map_or(&[][..], |n| &n.children);
    let blocks = root
        .children
        .iter()
        .find(|n| n.name == "futureMetadata" && n.attr("name") == Some("XLDAPR"))
        .map_or(&[][..], |n| &n.children);
    let dynamic: std::collections::BTreeSet<_> = blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| {
            block
                .desc("dynamicArrayProperties")
                .and_then(|d| d.flag("fDynamic"))
                == Some(true)
        })
        .map(|(i, _)| i)
        .collect();
    root.child("cellMetadata")
        .into_iter()
        .flat_map(|n| &n.children)
        .enumerate()
        .filter_map(|(i, b)| {
            b.children
                .iter()
                .any(|rc| {
                    let kind = rc
                        .attr("t")
                        .and_then(|t| t.parse::<usize>().ok())
                        .and_then(|n| n.checked_sub(1))
                        .and_then(|idx| types.get(idx));
                    kind.and_then(|n| n.attr("name")) == Some("XLDAPR")
                        && rc
                            .attr("v")
                            .and_then(|v| v.parse::<usize>().ok())
                            .is_some_and(|v| dynamic.contains(&v))
                })
                .then_some(i + 1)
        })
        .collect()
}

pub(super) fn read(
    archive: &mut xml::Archive<'_>,
    root: &Node,
    links: &xml::Links,
    paths: &[&str],
    strings: Option<Node>,
    workbook: &mut Workbook,
) -> Result<ChartReferences, String> {
    if xml::target(links, "connections")?.is_some() {
        warn(
            &mut workbook.metadata.import_warnings,
            "Workbook data connections were not opened or refreshed. Only the original retains the connections.",
        );
    }
    let dynamic = xml::target(links, "sheetMetadata")?
        .map(|path| xml::part(archive, path).map(|node| dynamic_metadata(&node)))
        .transpose()?
        .unwrap_or_default();
    let style_path = xml::target(links, "styles")?;
    let theme_path = xml::target(links, "theme")?;
    let styles = styles(
        archive,
        style_path,
        theme_path,
        &mut workbook.metadata.import_warnings,
    )?;
    let mut values = cells::Values::new(
        strings,
        &styles.colors,
        &mut workbook.metadata.import_warnings,
    );
    workbook.metadata.comment_people = super::threads::read_people(archive, links)?;
    let mut registry = super::threads::Registry::default();
    let mut remaining_notes = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES;
    let mut remaining_arrays =
        syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / std::mem::size_of::<Cell>();
    workbook.metadata.date1904 = root
        .child("workbookPr")
        .and_then(|n| n.flag("date1904"))
        .unwrap_or(false);
    let mut drawing_budget = WorkbookDrawingBudget {
        references: ChartReferences {
            names: BTreeMap::new(),
            sheet_ids: workbook
                .sheets
                .iter()
                .map(|s| (s.name.to_lowercase(), s.id))
                .collect(),
        },
        points: syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / 200,
        drawings: MAX_WORKBOOK_DRAWINGS,
        media_bytes: syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / 2,
    };
    workbook.metadata.normal_font = styles.normal_font.clone();
    let digit_width = super::styles::digit_width(workbook);
    let mut sheets = Vec::with_capacity(paths.len());
    for (sheet, &path) in workbook.sheets.iter_mut().zip(paths) {
        let mut worksheet = xml::part(archive, path)?;
        if worksheet.name != "worksheet" {
            return Err(format!("Expected worksheet at {path}"));
        }
        let root = &worksheet;
        let relations = xml::relationships(archive, path)?;
        let mut expanded = 0usize;
        let mut column_styles = BTreeMap::new();
        for column in root.descendants("col") {
            let min = column.num("min").unwrap_or(1.0) as u32;
            let max = column.num("max").unwrap_or(min as f64) as u32;
            if min == 0 || max > 16_384 || min > max {
                return Err("Invalid worksheet column dimensions".into());
            }
            expanded = expanded.saturating_add((max - min + 1) as usize);
            if expanded > 100_000 {
                return Err("Worksheet column-style expansion budget exceeded".into());
            }
            if let Some(style) = column.attr("style").and_then(|s| s.parse::<usize>().ok()) {
                for col in min - 1..max {
                    column_styles.insert(col, style);
                }
            }
            if let Some(width) = checked_metric(column, "width", 0.0, 100_000.0)? {
                for col in min - 1..max {
                    sheet
                        .column_widths
                        .insert(col, (width * digit_width) as f32);
                }
            }
            if column.flag("hidden") == Some(true) {
                sheet.hidden_columns.extend(min - 1..max);
            }
        }
        if let Some(props) = root.child("sheetFormatPr") {
            sheet.default_column_width = checked_metric(props, "defaultColWidth", 0., 100_000.)?
                .map(|w| (w * digit_width) as f32);
            sheet.default_row_height =
                checked_metric(props, "defaultRowHeight", 0., 100_000.)?.map(|h| (h / 0.75) as f32);
        }
        let rows = &root
            .child("sheetData")
            .ok_or_else(|| format!("Missing sheetData in {path}"))?
            .children;
        let mut next_row = 0;
        let mut arrays = Vec::new();
        let mut formulas = cells::Formulas::default();
        for row in rows.iter().filter(|r| r.name == "row") {
            let index = cells::row_index(row, next_row)?;
            next_row = index + 1;
            let row_style = row.attr("s").and_then(|s| s.parse::<usize>().ok());
            if let Some(height) = checked_metric(row, "ht", 0., 100_000.)? {
                sheet.row_heights.insert(index, (height / 0.75) as f32);
            }
            if row.flag("hidden") == Some(true) {
                sheet.hidden_rows.insert(index);
            }
            let mut next_col = 0;
            for cell in row.children.iter().filter(|n| n.name == "c") {
                let reference = cells::address(cell, index, next_col)?;
                next_col = reference.col + 1;
                if let Some(formula) = cell.child("f").filter(|f| f.attr("t") == Some("array")) {
                    let address = reference.to_a1();
                    let (first, last) = formula
                        .attr("ref")
                        .and_then(range)
                        .filter(|(a, b)| a == &reference && a.row <= b.row && a.col <= b.col)
                        .ok_or_else(|| {
                            format!("Invalid array formula range at {path}!{address}")
                        })?;
                    let count = (u64::from(last.row - first.row) + 1)
                        * (u64::from(last.col - first.col) + 1);
                    remaining_arrays = usize::try_from(count)
                        .ok()
                        .and_then(|n| remaining_arrays.checked_sub(n))
                        .ok_or("Array formula outputs exceed workbook budget")?;
                    let modern = cell
                        .attr("cm")
                        .and_then(|cm| cm.parse::<usize>().ok())
                        .is_some_and(|id| dynamic.contains(&id));
                    arrays.push((first, last, modern));
                }
                let index = cell
                    .attr("s")
                    .and_then(|s| s.parse::<usize>().ok())
                    .or(row_style)
                    .or_else(|| column_styles.get(&reference.col).copied())
                    .unwrap_or(0);
                let mut stored = values
                    .cell(cell, &styles.colors, &mut workbook.metadata.import_warnings)
                    .map_err(|msg| format!("{path}!{}: {msg}", reference.to_a1()))?;
                if let Some(formula) = cell.child("f") {
                    stored.formula = formulas.read(&reference, formula)?;
                }
                if let Some(format) = styles.formats.get(index) {
                    stored.format = format.clone();
                } else if index > 0 {
                    warn(
                        &mut workbook.metadata.import_warnings,
                        "A cell references a missing style; default formatting was used.",
                    );
                }
                if sheet.cells.insert(reference, stored).is_some() {
                    return Err(format!("Duplicate cell in {path}"));
                }
            }
        }
        formulas.finish(sheet, &mut values)?;
        if let Some(merges) = root.child("mergeCells") {
            for item in merges.children.iter().filter(|n| n.name == "mergeCell") {
                let (start, end) = item
                    .attr("ref")
                    .and_then(range)
                    .filter(|(a, b)| a.row <= b.row && a.col <= b.col)
                    .ok_or_else(|| format!("Invalid merged range in {path}"))?;
                sheet.merged_cells.push(MergedRange { start, end });
            }
        }
        if let Some(pane) = root.desc("pane") {
            if pane
                .attr("state")
                .is_some_and(|s| s == "frozen" || s == "frozenSplit")
            {
                sheet.frozen_cols = pane.num("xSplit").unwrap_or(0.0).clamp(0.0, 16384.0) as u32;
                sheet.frozen_rows = pane.num("ySplit").unwrap_or(0.0).clamp(0.0, 1048576.0) as u32;
            } else {
                warn(
                    &mut workbook.metadata.import_warnings,
                    "Split panes are not represented as frozen rows/columns; original retained.",
                );
            }
        }
        for (first, last, modern) in arrays {
            let formula = sheet
                .cells
                .get(&first)
                .and_then(|cell| cell.formula.as_deref())
                .unwrap_or_default();
            if modern && is_sequence_formula(formula) {
                sheet
                    .attach_spill_cache(&first, &last)
                    .map_err(|msg| format!("{path}: {msg}"))?;
            } else if !modern || first != last {
                if modern {
                    warn(
                        &mut workbook.metadata.import_warnings,
                        "Unsupported dynamic formula retained with a fixed output range.",
                    );
                }
                sheet
                    .attach_array(&first, &last)
                    .map_err(|msg| format!("{path}: {msg}"))?;
            }
        }
        annotations(sheet, root, &styles, &mut workbook.metadata.import_warnings);
        if root.child("hyperlinks").is_some() {
            warn(
                &mut workbook.metadata.import_warnings,
                "Worksheet hyperlinks are outside the current cell model; original link targets remain in the uploaded file.",
            );
        }
        if let Some(node) = root.child("autoFilter") {
            if let Some(filter) = worksheet_filter(node, &styles) {
                sheet.auto_filter = Some(filter);
                // SpreadsheetML stores only one hidden flag. A hidden row
                // passing all criteria (or outside the area) is manual.
                let mask = sheet.filter_mask(workbook.metadata.date1904);
                sheet.hidden_rows.retain(|&row| !mask.hidden(row));
            } else {
                warn(
                    &mut workbook.metadata.import_warnings,
                    "Unsupported worksheet filter criteria. Saved row visibility is retained as manual hiding; original retained.",
                );
            }
        }
        if root.child("tableParts").is_some() {
            warn(
                &mut workbook.metadata.import_warnings,
                "Structured tables and filter state are not represented as editable Calc tables; cell data and the original definitions are retained.",
            );
        }
        if root.child("pageSetup").is_some() || root.child("headerFooter").is_some() {
            warn(
                &mut workbook.metadata.import_warnings,
                "Worksheet print/page/header settings are not represented; download the original for its print layout.",
            );
        }
        let threaded = super::threads::worksheet_part(archive, &relations)?;
        let mut placeholders = std::collections::HashMap::new();
        let mut notes = relations
            .values()
            .filter(|link| link.kind.ends_with("/comments"));
        if let Some(link) = notes.next() {
            if link.external || notes.next().is_some() {
                return Err(format!("Invalid comments relationship in {path}"));
            }
            let comments = xml::part(archive, &link.target)?;
            placeholders =
                super::comments::read(sheet, &comments, &mut remaining_notes, threaded.is_some())
                    .map_err(|message| format!("{}: {message}", link.target))?;
            warn(
                &mut workbook.metadata.import_warnings,
                "Calc keeps note text and authors. Rich formatting and custom note layout remain in the original file.",
            );
        }
        if let Some((path, root)) = threaded {
            let changed = super::threads::read(
                &root,
                sheet,
                &workbook.metadata.comment_people,
                &mut registry,
                placeholders,
                &mut remaining_notes,
            )
            .map_err(|message| format!("{path}: {message}"))?;
            if changed {
                warn(
                    &mut workbook.metadata.import_warnings,
                    "A thread address differed from its legacy placeholder. Calc used the placeholder address.",
                );
            }
            warn(
                &mut workbook.metadata.import_warnings,
                "Calc preserves threaded comments and replies on export. Editing conversations and notifying people are unavailable.",
            );
        }
        if root.desc("sheetProtection").is_some()
            || root.desc("legacyDrawing").is_some()
            || root.desc("extLst").is_some()
        {
            warn(
                &mut workbook.metadata.import_warnings,
                "Worksheet protection, legacy drawings or extension records may not be fully represented; the original file remains available.",
            );
        }
        // Only drawing links survive until local/global chart names are bound.
        worksheet.children.retain(|n| n.name == "drawing");
        sheets.push((worksheet, relations));
    }
    for name in root.descendants("definedName") {
        let Some(key) = name.attr("name") else {
            continue;
        };
        if matches!(key, "_xlnm.Print_Area" | "_xlnm.Print_Titles")
            && print_definition(name, key, &mut workbook.sheets).is_some()
        {
            continue;
        }
        if key == "_xlnm._FilterDatabase"
            && name
                .attr("localSheetId")
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| workbook.sheets.get(i))
                .is_some_and(|sheet| sheet.auto_filter.is_some())
        {
            continue;
        }
        if key.starts_with("_xlnm.") {
            warn(
                &mut workbook.metadata.import_warnings,
                "Unsupported or invalid reserved defined name; original retained.",
            );
            continue;
        }
        let scope = name
            .attr("localSheetId")
            .map(|raw| {
                raw.parse::<usize>()
                    .ok()
                    .and_then(|i| workbook.sheets.get(i))
                    .map(|owner| owner.id)
                    .ok_or("Invalid defined name localSheetId")
            })
            .transpose()?;
        let definition = defined_range(key, name.all_text().trim(), &workbook.sheets);
        let chart_name = definition
            .as_ref()
            .filter(|r| r.chart_eligible())
            .map(|r| r.name.clone());
        if drawing_budget
            .references
            .names
            .insert((scope, key.to_lowercase()), chart_name)
            .is_some()
        {
            return Err("Duplicate defined name in one scope".into());
        }
        if let Some(mut range) = definition {
            range.scope_sheet_id = scope;
            workbook.named_ranges.push(range);
        } else {
            warn(
                &mut workbook.metadata.import_warnings,
                "Unsupported or external defined name expression; original retained.",
            );
        }
    }
    // Resolve drawings only after all sheet IDs and local/global names are known.
    for (index, (root, relations)) in sheets.iter().enumerate() {
        if root.children.is_empty() {
            continue;
        }
        drawings(
            archive,
            &mut workbook.sheets[index],
            root,
            relations,
            &mut workbook.metadata.import_warnings,
            &mut drawing_budget,
        )?;
    }
    if root.desc("externalReferences").is_some() {
        warn(
            &mut workbook.metadata.import_warnings,
            "External workbook bindings are not fetched; cached values/formulas are preserved where available and the original retains its external references.",
        );
    }
    pivots(archive, root, links, &sheets, workbook)?;
    Ok(drawing_budget.references)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_orders_rules_across_noncontiguous_ranges() {
        let root = xml::parse(r#"<worksheet>
            <conditionalFormatting sqref="A1:A2 C1:C2">
              <cfRule type="cellIs" operator="greaterThan" priority="2" dxfId="0"><formula>10</formula></cfRule>
            </conditionalFormatting>
            <conditionalFormatting sqref="A1:C2">
              <cfRule type="cellIs" operator="greaterThan" priority="8" dxfId="1"><formula>0</formula></cfRule>
            </conditionalFormatting>
        </worksheet>"#).unwrap();
        let mut sheet = Sheet::new("Data".into());
        let styles = Styles {
            differential: [
                CellFormat {
                    bold: true,
                    ..Default::default()
                },
                CellFormat {
                    italic: true,
                    ..Default::default()
                },
            ]
            .into_iter()
            .map(|format| Differential {
                format,
                fill: None,
                font: None,
            })
            .collect(),
            ..Default::default()
        };
        annotations(&mut sheet, &root, &styles, &mut Vec::new());
        for col in 0..3 {
            sheet.set_cell(0, col, CellValue::Number(25.));
            let format = sheet.conditional_format_for(0, col).unwrap();
            assert_eq!(format.bold, col != 1);
            assert_eq!(format.italic, col == 1);
        }
    }

    #[test]
    fn list_quotes_are_unescaped_and_truncated_literals_are_rejected() {
        let node = xml::parse(r#"<dataValidation type="list"/>"#).unwrap();
        assert!(validation(&node, "\"", None).is_none());
        assert!(
            matches!(validation(&node,r#""A""B,C""#,None),Some(ValidationRule::List(values)) if values==["A\"B","C"])
        );
    }
}
