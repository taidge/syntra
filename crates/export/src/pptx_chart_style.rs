use super::*;
use syntra_doc_engine::slides::{ChartAxis, ChartLabelStyle, ChartLabels, ChartPresentation};

pub(super) fn title_xml(title: Option<&str>, style: Option<&ChartPresentation>) -> String {
    let Some(title) = title.filter(|v| !v.is_empty()) else {
        return "<c:autoTitleDeleted val=\"1\"/>".into();
    };
    let font = escape_xml(
        style
            .and_then(|s| s.font_family.as_deref())
            .unwrap_or("Arial"),
    );
    let size = style.and_then(|s| s.title_font_size).unwrap_or(24.) * 75.;
    format!(
        "<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"{}\" b=\"1\"><a:latin typeface=\"{font}\"/><a:ea typeface=\"{font}\"/></a:defRPr></a:pPr><a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title><c:autoTitleDeleted val=\"0\"/>",
        size as i64,
        escape_xml(title)
    )
}
pub(super) fn labels_xml(
    style: &ChartPresentation,
    series: Option<usize>,
    values: &[f64],
) -> String {
    let empty = ChartLabels::default();
    let labels = match series {
        Some(i) => style.series_labels.get(i).unwrap_or(&empty),
        None => &style.labels,
    };
    let defaults = &labels.defaults;
    let parent = &style.labels.defaults;
    // Impress otherwise renders negative values as magnitudes. Explicit
    // point switches keep the sign while the series owns the number format.
    let signed = defaults.show_value.or(parent.show_value) == Some(true)
        && defaults.delete.or(parent.delete) != Some(true);
    let negative = values.iter().enumerate().filter(|(i, v)| {
        signed
            && **v < 0.
            && !labels.points.contains_key(&(*i as u32))
            && !style.labels.points.contains_key(&(*i as u32))
    });
    if labels.points.is_empty() && defaults == &empty.defaults && negative.clone().next().is_none()
    {
        return String::new();
    }
    let properties = |xml: &mut String, label: &ChartLabelStyle, index: Option<u32>| {
        if let Some(delete) = label.delete {
            xml.push_str(&format!(r#"<c:delete val="{}"/>"#, u8::from(delete)));
            if delete {
                return;
            }
        }
        if let Some(format) = &label.number_format {
            // Some consumers display formatCode even when linked. Keep it
            // synchronized without detaching the label from the worksheet.
            let source_code = |i: usize| {
                let codes = style.value_formats.get(i)?;
                codes
                    .get(index.unwrap_or(0) as usize)
                    .or_else(|| codes.first())
            };
            let linked = series.map_or_else(
                || {
                    source_code(0).filter(|code| {
                        (1..style.value_formats.len()).all(|i| source_code(i) == Some(code))
                    })
                },
                source_code,
            );
            let format = linked.filter(|_| label.source_linked).unwrap_or(format);
            xml.push_str(&format!(
                r#"<c:numFmt formatCode="{}" sourceLinked="{}"/>"#,
                escape_xml(format),
                u8::from(label.source_linked)
            ));
        }
        if let Some(position) = &label.position {
            xml.push_str(&format!(r#"<c:dLblPos val="{}"/>"#, escape_xml(position)));
        }
        // Omitted switches can turn into visible series/category names on
        // import. Write effective flags, including inherited false values.
        let flag = |f: fn(&ChartLabelStyle) -> Option<bool>| {
            f(label)
                .or_else(|| f(&labels.defaults))
                .or_else(|| f(&style.labels.defaults))
                .unwrap_or(false)
        };
        for (name, value) in [
            ("showLegendKey", false),
            ("showVal", flag(|l| l.show_value)),
            ("showCatName", flag(|l| l.show_category)),
            ("showSerName", flag(|l| l.show_series)),
            ("showPercent", flag(|l| l.show_percent)),
        ] {
            xml.push_str(&format!(r#"<c:{name} val="{}"/>"#, u8::from(value)));
        }
        if let Some(separator) = &label.separator {
            xml.push_str(&format!(
                "<c:separator>{}</c:separator>",
                escape_xml(separator)
            ));
        }
    };
    let mut xml = String::from("<c:dLbls>");
    for (index, point) in &labels.points {
        xml.push_str(&format!(r#"<c:dLbl><c:idx val="{index}"/>"#));
        properties(&mut xml, point, Some(*index));
        xml.push_str("</c:dLbl>");
    }
    for (index, _) in negative {
        xml.push_str(&format!(r#"<c:dLbl><c:idx val="{index}"/>"#));
        properties(&mut xml, &empty.defaults, Some(index as u32));
        xml.push_str("</c:dLbl>");
    }
    if series.is_some() {
        // A series label group replaces chart-level formatting in consumers
        // that do not cascade the two groups.
        let mut effective = defaults.clone();
        effective.position = effective.position.or_else(|| parent.position.clone());
        effective.separator = effective.separator.or_else(|| parent.separator.clone());
        if effective.number_format.is_none() {
            effective.number_format = parent.number_format.clone();
            effective.source_linked = parent.source_linked;
        }
        properties(&mut xml, &effective, None);
    } else {
        properties(&mut xml, defaults, None);
    }
    xml.push_str("</c:dLbls>");
    xml
}

pub(super) fn series_color(color: Option<&SlideColor>, index: usize) -> SlideColor {
    const PALETTE: [&str; 6] = [
        "#336699", "#D97706", "#16A34A", "#9333EA", "#0891B2", "#DC2626",
    ];
    color
        .filter(|s| s.valid())
        .cloned()
        .unwrap_or_else(|| PALETTE[index % PALETTE.len()].into())
}
pub(super) fn axis_xml(
    tag: &str,
    id: u32,
    cross: u32,
    axis: Option<&ChartAxis>,
    style: Option<&ChartPresentation>,
) -> String {
    let default = ChartAxis::default();
    let axis = axis.unwrap_or(&default);
    let mut xml = format!(
        "<c:{tag}><c:axId val=\"{id}\"/><c:scaling><c:orientation val=\"{}\"/>",
        if axis.reversed { "maxMin" } else { "minMax" }
    );
    for (tag, value) in [("max", axis.maximum), ("min", axis.minimum)] {
        if let Some(v) = value.filter(|n| n.is_finite()) {
            xml.push_str(&format!("<c:{tag} val=\"{v}\"/>"));
        }
    }
    let horizontal = style.is_some_and(|s| s.horizontal);
    let position = if (id == 123456) != horizontal {
        "b"
    } else {
        "l"
    };
    xml.push_str(&format!(
        "</c:scaling><c:delete val=\"{}\"/><c:axPos val=\"{position}\"/>",
        u8::from(axis.hidden)
    ));
    if axis.major_gridlines {
        xml.push_str(&format!(
            "<c:majorGridlines><c:spPr><a:ln w=\"{}\">{}</a:ln></c:spPr></c:majorGridlines>",
            (axis.grid_width.unwrap_or(1.) * 9525.) as i64,
            solid_fill_xml(axis.grid_color.as_ref().unwrap_or(&"#D3DAE2".into()))
        ));
    }
    if axis.title.is_some() {
        xml.push_str(
            &title_xml(axis.title.as_deref(), style).replace("<c:autoTitleDeleted val=\"0\"/>", ""),
        );
    }
    if let Some(format) = &axis.number_format {
        xml.push_str(&format!(
            "<c:numFmt formatCode=\"{}\" sourceLinked=\"0\"/>",
            escape_xml(format)
        ));
    }
    xml.push_str(&format!(
        "<c:crossAx val=\"{cross}\"/><c:crosses val=\"autoZero\"/>"
    ));
    if tag == "valAx"
        && let Some(unit) = axis.major_unit.filter(|n| n.is_finite() && *n > 0.)
    {
        xml.push_str(&format!("<c:majorUnit val=\"{unit}\"/>"));
    }
    xml.push_str(&format!("</c:{tag}>"));
    xml
}
pub(super) fn text_properties_xml(style: &ChartPresentation) -> String {
    let font = escape_xml(style.font_family.as_deref().unwrap_or("Arial"));
    let size = style.font_size.unwrap_or(12.) * 75.;
    format!(
        "<c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"{}\"><a:latin typeface=\"{font}\"/><a:ea typeface=\"{font}\"/></a:defRPr></a:pPr><a:endParaRPr/></a:p></c:txPr>",
        size as i64
    )
}
