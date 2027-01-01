//! Follow the chart part's own internal package relationship. Use the
//! SpreadsheetML importer's scope index, including unsupported local names.
use crate::ooxml_import::{self as xml, Archive, Node, warn};
use syntra_doc_engine::{
    calc::ChartWorkbook,
    slides::{ChartData, ChartType},
};

pub(super) struct Budget<'a> {
    pub bytes: &'a mut u64,
    pub points: &'a mut usize,
}

pub(super) fn load(
    archive: &mut Archive<'_>,
    part: &str,
    root: &Node,
    kind: ChartType,
    data: &mut ChartData,
    budget: Budget<'_>,
    warnings: &mut Vec<String>,
) -> Option<Box<ChartWorkbook>> {
    let remaining = budget.bytes;
    let link = root.child("externalData")?;
    let mut read = || -> Result<_, String> {
        let id = link.attr("r:id").ok_or("missing workbook id")?;
        let mut rels = xml::relationships(archive, part)?;
        let rel = rels.remove(id).ok_or("missing workbook relationship")?;
        if rel.external
            || !rel.kind.ends_with("/package")
            || !rel.target.to_ascii_lowercase().ends_with(".xlsx")
        {
            return Err("unsupported or external chart workbook".into());
        }
        let bytes = xml::bytes_limit(
            archive,
            &rel.target,
            (*remaining).min(crate::ooxml::MAX_PART_BYTES) as usize,
        )?;
        // Charge every opening, including repeated references to one zip.
        // The XLSX reader verifies actual lengths and applies its own
        // per-part and sparse-cell limits.
        let budget = "chart workbook expansion budget exceeded";
        *remaining = remaining.checked_sub(bytes.len() as u64).ok_or(budget)?;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes))
            .map_err(|_| "invalid chart workbook ZIP")?;
        if zip.len() > crate::ooxml::MAX_PARTS {
            return Err(budget.into());
        }
        for i in 0..zip.len() {
            let size = zip
                .by_index_raw(i)
                .map_err(|_| "invalid chart workbook entry")?
                .size();
            *remaining = remaining.checked_sub(size).ok_or(budget)?;
        }
        crate::xlsx::read_with_chart_references(&bytes)
            .map_err(|_| "invalid or unsupported chart workbook".into())
    };

    let (mut book, references) = match read() {
        Ok(value) => value,
        Err(reason) => {
            warn(
                warnings,
                format!(
                    "{part}: {reason}. Only chart caches are available. The original retains the binding."
                ),
            );
            return None;
        }
    };
    for warning in book.metadata.import_warnings.drain(..) {
        warn(warnings, format!("{part}: {warning}"));
    }
    let bindings = references.series(root, None, data.datasets.len(), part, warnings);
    let mut source = ChartWorkbook { book, bindings };
    let projection = match source.refresh(kind, data, *budget.points) {
        Ok(value) => value,
        Err(reason) => {
            warn(
                warnings,
                format!("{part}: cannot read a single chart range. {reason}. Using cached points."),
            );
            return None;
        }
    };
    *budget.points -= projection.lookups;
    let fresh = projection.data;
    if data.labels != fresh.labels
        || data
            .datasets
            .iter()
            .zip(&fresh.datasets)
            .any(|(a, b)| a.name != b.name || a.values != b.values || a.x_values != b.x_values)
    {
        warn(
            warnings,
            format!(
                "{part}: embedded worksheet differs from its chart cache. Using embedded worksheet values."
            ),
        );
    }
    *data = fresh;
    Some(Box::new(source))
}
