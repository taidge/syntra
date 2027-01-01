//! Chrome alone knows which sheet holds the first fragment of a paragraph.
//! Measure the page, paragraph and footnote boxes using temporary PDF links.
//! Absolute probe rectangles do not consume space in the text flow.
use super::load_pdf;
use lopdf::{Dictionary, Object};
use syntra_print::{PageProbe, PageProbes};

fn rect(dict: &Dictionary, key: &[u8]) -> Result<[f32; 4], String> {
    let coords = dict
        .get(key)
        .and_then(Object::as_array)
        .map_err(|e| e.to_string())?;
    let mut values = [0.; 4];
    if coords.len() != values.len() {
        return Err("Invalid PDF anchor rectangle".into());
    }
    for (v, n) in values.iter_mut().zip(coords) {
        *v = n.as_float().map_err(|e| e.to_string())?;
        if !v.is_finite() {
            return Err("Invalid PDF anchor coordinate".into());
        }
    }
    Ok(values)
}

pub fn writer_anchor_origins(
    bytes: &[u8],
    prefix: &str,
    count: usize,
) -> Result<PageProbes, String> {
    if count > super::MAX_PDF_OBJECTS {
        return Err("Too many PDF anchor probes".into());
    }
    let (pdf, _) = load_pdf(bytes)?;
    let mut offsets: Vec<Option<PageProbe>> = vec![None; count];
    let mut pages = 0;
    // Interior lines share height probes. Bound the total number of
    // fragments across paragraphs independently of the PDF link count.
    let mut remaining = super::MAX_PDF_OBJECTS;
    let mut line_heights = std::collections::BTreeMap::new();
    let mut line_starts = std::collections::BTreeMap::new();
    for (number, page) in pdf.page_iter().enumerate() {
        pages = number + 1;
        for link in pdf.get_page_annotations(page).map_err(|e| e.to_string())? {
            let Ok(uri) = link
                .get(b"A")
                .and_then(Object::as_dict)
                .and_then(|a| a.get(b"URI"))
                .and_then(Object::as_str)
            else {
                continue;
            };
            let Some(id) = uri.strip_prefix(prefix.as_bytes()) else {
                continue;
            };
            // Chrome replicates thead links on continuation pages. A
            // body field is evaluated once, at its first occurrence.
            let source = id.strip_prefix(b"source/");
            let end = id.strip_prefix(b"end/");
            let index = std::str::from_utf8(source.or(end).unwrap_or(id))
                .map_err(|_| "Invalid PDF anchor index")?;
            let (index, query) = index
                .split_once('?')
                .map_or((index, None), |(i, q)| (i, Some(q)));
            let index = index
                .parse::<usize>()
                .map_err(|_| "Invalid PDF anchor index")?;
            let slot = offsets.get_mut(index).ok_or("Invalid PDF anchor index")?;
            if let Some(query) = query {
                if source.is_some() || end.is_some() {
                    return Err("Unexpected PDF line offsets".into());
                }
                if let Some(lines) = query.strip_prefix("lines=") {
                    line_starts.insert(index, parse_lines(lines, &mut remaining)?);
                } else if let Some(heights) = query.strip_prefix("heights=") {
                    line_heights.insert(index, parse_heights(heights, &mut remaining)?);
                } else {
                    return Err("Invalid PDF line measurement".into());
                }
            }
            if source.is_some() && slot.is_some() {
                continue;
            }
            let [left, bottom, right, top] = rect(link, b"Rect")?;
            let [x0, _, _, y1] = rect(
                pdf.get_dictionary(page).map_err(|e| e.to_string())?,
                b"MediaBox",
            )?;
            let probe = PageProbe {
                page: number,
                pages: 0,
                x: left - x0,
                y: y1 - top,
                width: right - left,
                height: top - bottom,
            };
            if let Some(first) = slot.replace(probe) {
                // Chromium clips a row's bottom marker at the printable
                // boundary. Only its final fragment measures the row end.
                if end.is_none()
                    || number != first.page + 1
                    || first.y <= probe.y
                    || first.height + probe.height > 1.5
                {
                    return Err("Repeated PDF anchor probe".into());
                }
            }
        }
    }
    let positions = offsets
        .into_iter()
        .enumerate()
        .map(|(i, value)| {
            let probe = value.ok_or_else(|| format!("Missing PDF anchor probe {i}"))?;
            Ok(PageProbe { pages, ..probe })
        })
        .collect::<Result<_, String>>()?;
    Ok(PageProbes {
        positions,
        line_starts,
        line_heights,
    })
}

fn parse_heights(value: &str, remaining: &mut usize) -> Result<Vec<f32>, String> {
    value
        .split(',')
        .map(|s| {
            *remaining = remaining.checked_sub(1).ok_or("Too many PDF line probes")?;
            s.parse::<f32>()
                .ok()
                .filter(|h| h.is_finite() && *h > 0.)
                .ok_or_else(|| "Invalid PDF line height".into())
        })
        .collect()
}

fn parse_lines(value: &str, remaining: &mut usize) -> Result<Vec<(usize, usize)>, String> {
    let mut result = Vec::new();
    if value.is_empty() {
        return Ok(result);
    }
    for pair in value.split(',') {
        let (a, b) = pair.split_once('.').ok_or("Invalid PDF line offset")?;
        let point = (
            a.parse().map_err(|_| "Invalid PDF run index")?,
            b.parse().map_err(|_| "Invalid PDF byte index")?,
        );
        if point <= result.last().copied().unwrap_or_default() {
            return Err("Invalid PDF line sequence".into());
        }
        *remaining = remaining.checked_sub(1).ok_or("Too many PDF line probes")?;
        result.push(point);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{parse_heights, parse_lines};

    #[test]
    fn heights_are_positive_finite_and_share_the_line_budget() {
        for bad in ["", "0", "-1", "12,", "NaN", "inf", "1e50", "a"] {
            assert!(parse_heights(bad, &mut 3).is_err(), "{bad}");
        }
        let mut remaining = 3;
        assert_eq!(parse_lines("1.0", &mut remaining).unwrap(), [(1, 0)]);
        assert_eq!(
            parse_heights("16.125,22", &mut remaining).unwrap(),
            [16.125, 22.]
        );
        assert!(parse_heights("12", &mut remaining).is_err());
    }

    #[test]
    fn paragraph_line_starts_are_strictly_ordered_and_bounded() {
        let mut remaining = 10_002;
        assert!(parse_lines("", &mut remaining).unwrap().is_empty());
        for bad in ["0.0", "0.1,", "1", "x.1", "0.2,0.2", "2.0,1.5", "0.4,0.3"] {
            assert!(parse_lines(bad, &mut 12).is_err(), "{bad}");
        }
        let starts = (1..=10_001)
            .map(|i| format!("0.{i}"))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(parse_lines(&starts, &mut remaining).unwrap().len(), 10_001);
        assert_eq!(parse_lines("1.0", &mut remaining).unwrap(), [(1, 0)]);
        assert_eq!(
            parse_lines("1.0", &mut remaining).unwrap_err(),
            "Too many PDF line probes"
        );
    }
}
