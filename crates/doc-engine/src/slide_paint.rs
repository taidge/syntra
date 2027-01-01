//! Shared paint rules for the SVG canvas and the HTML print view.
use serde_json::Value;
use std::fmt::Write;

/// DrawingML alphaModFix values multiply the existing alpha, including
/// translucent pixels. Do not bake the effect into a shared bitmap.
pub const MAX_IMAGE_ALPHA_STEPS: usize = 16;

pub fn check_alpha_steps(steps: &[u32]) -> Result<(), String> {
    if steps.len() > MAX_IMAGE_ALPHA_STEPS || steps.iter().any(|&n| n > i32::MAX as u32) {
        return Err("Unsupported slide image alpha modifiers".into());
    }
    Ok(())
}

/// Return SVG definitions and the CSS to apply to the picture, before cropping.
pub fn image_alpha_style(element: &Value, id: impl std::fmt::Display) -> (String, String) {
    let Some(values) = element["alpha_modifiers"]
        .as_array()
        .filter(|v| !v.is_empty())
    else {
        return Default::default();
    };
    let factors = values
        .iter()
        .take(MAX_IMAGE_ALPHA_STEPS)
        .filter_map(Value::as_u64)
        .map(|v| v.min(i32::MAX as u64) as f64 / 100_000.);
    if factors.clone().all(|n| n <= 1.) {
        return (
            String::new(),
            format!("opacity:{}", factors.product::<f64>()),
        );
    }
    // Amplification can saturate individual pixels. Group opacity cannot
    // represent it, especially when another multiplier follows saturation.
    let mut defs = format!(
        r#"<filter id="alpha{id}" x="0" y="0" width="100%" height="100%" color-interpolation-filters="sRGB">"#
    );
    for slope in factors {
        write!(
            defs,
            r#"<feComponentTransfer><feFuncA type="linear" slope="{slope}"/></feComponentTransfer>"#
        )
        .unwrap();
    }
    defs.push_str("</filter>");
    (defs, format!("filter:url(#alpha{id})"))
}
