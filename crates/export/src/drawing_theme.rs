//! Shared DrawingML theme envelope. Callers supply escaped values and typed slots.
pub(crate) fn xml(name: &str, palette: &str, fonts: &str) -> String {
    // Each style matrix list needs three entries, even when the drawing
    // specifies its own styles. phClr inherits the reference's colour.
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let fills = fill.repeat(3);
    let lines = [6350, 12700, 19050]
        .map(|w| format!(r#"<a:ln w="{w}">{fill}</a:ln>"#))
        .concat();
    let effects = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="{name}"><a:themeElements><a:clrScheme name="{name}">{palette}</a:clrScheme><a:fontScheme name="syntra">{fonts}</a:fontScheme><a:fmtScheme name="syntra"><a:fillStyleLst>{fills}</a:fillStyleLst><a:lnStyleLst>{lines}</a:lnStyleLst><a:effectStyleLst>{effects}</a:effectStyleLst><a:bgFillStyleLst>{fills}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#,
    )
}
