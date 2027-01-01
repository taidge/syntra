//! Standard cache/table parts for the single-row-field pivot model.
use super::{XlsxExportStats, escape_xml as escape};
use std::collections::{BTreeMap, BTreeSet};
use syntra_doc_engine::calc::*;
const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(super) struct PivotParts {
    pub index: usize,
    pub target_sheet: usize,
    pub definition: String,
    pub cache: String,
    pub records: String,
}
fn value_xml(value: &CellValue) -> String {
    match value {
        CellValue::Empty => "<m/>".into(),
        CellValue::Number(0.) => "<n v=\"0\"/>".into(),
        CellValue::Number(n) if n.is_finite() => format!("<n v=\"{n}\"/>"),
        CellValue::Boolean(b) => format!("<b v=\"{}\"/>", u8::from(*b)),
        CellValue::Date(d) => format!(
            "<d v=\"{}\"/>",
            escape(&if d.len() == 10 {
                format!("{d}T00:00:00")
            } else {
                d.clone()
            })
        ),
        CellValue::Error(e) => format!("<e v=\"{}\"/>", escape(e)),
        CellValue::Text(text) => format!("<s v=\"{}\"/>", escape(text)),
        _ => "<m/>".into(),
    }
}
#[derive(Default)]
struct Dictionary {
    values: Vec<String>,
    indices: BTreeMap<String, usize>,
    kinds: BTreeSet<u8>,
}
impl Dictionary {
    fn intern(&mut self, value: &CellValue) -> usize {
        let xml = value_xml(value);
        self.kinds.insert(xml.as_bytes()[1]);
        let key = self.values.len();
        *self.indices.entry(xml).or_insert_with_key(|xml| {
            self.values.push(xml.clone());
            key
        })
    }
    fn shared_items(&self) -> String {
        // The cache stores actual typed entries, including blank and mixed fields.
        let has = |kind| u8::from(self.kinds.contains(&kind));
        let number = has(b'n');
        let date = has(b'd');
        let string = has(b's') | has(b'e') | has(b'b');
        let blank = has(b'm');
        let mixed = u8::from(number + date + string > 1);
        let semi = string | blank;
        let non_date = number | string;
        format!(
            r#"<sharedItems count="{}" containsNumber="{number}" containsDate="{date}" containsString="{string}" containsBlank="{blank}" containsMixedTypes="{mixed}" containsSemiMixedTypes="{semi}" containsNonDate="{non_date}">{}</sharedItems>"#,
            self.values.len(),
            self.values.join("")
        )
    }
    fn items(&self, hidden: &BTreeSet<usize>) -> String {
        let mut xml = format!(r#"<items count="{}">"#, self.values.len());
        for index in 0..self.values.len() {
            let h = if hidden.contains(&index) {
                r#" h="1""#
            } else {
                ""
            };
            xml.push_str(&format!(r#"<item x="{index}"{h}/>"#));
        }
        xml.push_str("</items>");
        xml
    }
}

pub(super) fn build(
    workbook: &Workbook,
    stats: &mut XlsxExportStats,
) -> Result<Vec<PivotParts>, String> {
    let mut result = Vec::new();
    let mut remaining = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES * 2;
    for (index, pivot) in workbook.pivot_tables.iter().enumerate() {
        let source = workbook
            .sheets
            .iter()
            .find(|s| s.id == pivot.source_sheet_id)
            .ok_or("Pivot source sheet is missing")?;
        let target_sheet = workbook
            .sheets
            .iter()
            .position(|s| s.id == pivot.target_sheet_id)
            .ok_or("Pivot target sheet is missing")?;
        // SpreadsheetML source rectangles include a header and pivot locations
        // include their heading row. Do not silently consume a data row when
        // a native-only specification provides no room for those headings.
        if pivot.source_start.row == 0 || pivot.target.row == 0 {
            return Err("Standard Office pivot export requires a source header row and target heading row before the data; adjust the pivot source/target rows".into());
        }
        let start = &pivot.source_start;
        let end = &pivot.source_end;
        pivot.validate_source()?;
        if pivot.target.row < pivot.heading_rows() {
            return Err("Insufficient space above pivot for report filters".into());
        }
        let width = end.col - start.col + 1;
        let height = end.row - start.row + 1;
        if u64::from(width) * u64::from(height) > 1_000_000 {
            return Err("Pivot cache expansion budget exceeded".into());
        }
        let row_field = pivot.row_field_col - start.col;
        let value_field = pivot.value_field_col - start.col;
        let mut dictionaries: Vec<_> = (0..width).map(|_| Dictionary::default()).collect();
        let count = pivot.filters.len();
        let visible = pivot.item_visible();
        let mut records = format!("<pivotCacheRecords xmlns=\"{NS}\" count=\"{height}\">");
        let mut row_items = BTreeMap::new();
        for row in start.row..=end.row {
            let mut selected = true;
            let mut group = None;
            records.push_str("<r>");
            for col in start.col..=end.col {
                stats.pivot_cell_lookups += 1;
                let cell = source
                    .get_cell(row, col)
                    .map(|c| &c.value)
                    .unwrap_or(&CellValue::Empty);
                let field = (col - start.col) as usize;
                let key = dictionaries[field].intern(cell);
                records.push_str(&format!("<x v=\"{key}\"/>"));
                if count != 0 && selected {
                    selected = visible(col, cell);
                }
                if col == pivot.row_field_col {
                    group = Some((PivotTable::group_label(cell), key));
                }
            }
            if selected
                && let Some((label, key)) = group
                && !label.is_empty()
            {
                row_items.entry(label).or_insert(key);
            }
            records.push_str("</r>");
        }
        records.push_str("</pivotCacheRecords>");
        let mut pages = String::new();
        let mut page_fields = BTreeMap::new();
        let mut location = String::new();
        if count > 0 {
            location = format!(r#" rowPageCount="{count}" colPageCount="1""#);
            pages.push_str(&format!(r#"<pageFields count="{count}">"#));
            for filter in &pivot.filters {
                let field = filter.col - start.col;
                let dictionary = &mut dictionaries[field as usize];
                // Retain selected and hidden items even while absent from source rows.
                let (item, multi, hidden) = match &filter.selection {
                    PivotSelection::Single(value) => (
                        format!(r#" item="{}""#, dictionary.intern(value)),
                        "",
                        BTreeSet::new(),
                    ),
                    PivotSelection::Exclude(values) => (
                        String::new(),
                        r#" multipleItemSelectionAllowed="1""#,
                        values.iter().map(|v| dictionary.intern(v)).collect(),
                    ),
                    PivotSelection::All => (String::new(), "", BTreeSet::new()),
                };
                pages.push_str(&format!(r#"<pageField fld="{field}"{item} hier="-1"/>"#));
                let items = dictionary.items(&hidden);
                page_fields.insert(
                    field,
                    format!(
                        r#"<pivotField axis="axisPage" showAll="0"{multi}>{items}</pivotField>"#
                    ),
                );
            }
            pages.push_str("</pageFields>");
        }
        let number = index + 1;
        let header = start.row.saturating_sub(1);
        let source_ref = format!(
            "{}:{}",
            CellRef::new(header, start.col).to_a1(),
            end.to_a1()
        );
        let mut cache = format!(
            "<pivotCacheDefinition xmlns=\"{NS}\" xmlns:r=\"{REL}\" r:id=\"rIdRecords\" refreshOnLoad=\"1\" recordCount=\"{height}\"><cacheSource type=\"worksheet\"><worksheetSource ref=\"{source_ref}\" sheet=\"{}\"/></cacheSource><cacheFields count=\"{width}\">",
            escape(&source.name)
        );
        let mut names = Vec::new();
        let mut seen_names = BTreeSet::new();
        for col in start.col..=end.col {
            stats.pivot_cell_lookups += 1;
            let field = (col - start.col) as usize;
            let name = match source.get_cell(header, col).map(|c| &c.value) {
                Some(CellValue::Text(name)) if !name.is_empty() => name.clone(),
                _ => format!("Column{}", col + 1),
            };
            let mut unique = name.clone();
            let mut suffix = 2;
            while !seen_names.insert(unique.clone()) {
                unique = format!("{name}_{suffix}");
                suffix += 1;
            }
            let name = unique;
            names.push(name.clone());
            cache.push_str(&format!(
                r#"<cacheField name="{}" numFmtId="0">{}</cacheField>"#,
                escape(&name),
                dictionaries[field].shared_items()
            ));
        }
        cache.push_str("</cacheFields></pivotCacheDefinition>");
        let header_row = pivot.target.row.saturating_sub(1);
        let first_data = pivot.target.row - header_row;
        // The persisted location grants ownership on import. Source cache items can
        // include new groups since the last refresh. A zero-row result owns only its header.
        let end_row = header_row
            .checked_add(pivot.output_rows)
            .ok_or("Pivot target overflow")?;
        let end_col = pivot
            .target
            .col
            .checked_add(1)
            .filter(|col| *col < 16_384)
            .ok_or("Pivot target column overflow")?;
        if end_row >= 1_048_576 {
            return Err("Pivot target exceeds worksheet dimensions".into());
        }
        let target_ref = format!(
            "{}:{}",
            CellRef::new(header_row, pivot.target.col).to_a1(),
            CellRef::new(end_row, end_col).to_a1()
        );
        let mut definition = format!(
            "<pivotTableDefinition xmlns=\"{NS}\" name=\"{}\" cacheId=\"{index}\" dataCaption=\"Values\" rowGrandTotals=\"0\" colGrandTotals=\"0\" compact=\"0\" compactData=\"0\"><location ref=\"{target_ref}\" firstHeaderRow=\"0\" firstDataRow=\"{first_data}\" firstDataCol=\"1\"{location}/><pivotFields count=\"{width}\">",
            escape(&pivot.name)
        );
        for field in 0..width {
            if field == row_field {
                let items = dictionaries[field as usize].items(&BTreeSet::new());
                definition.push_str(&format!(r#"<pivotField axis="axisRow" showAll="0" sortType="ascending" defaultSubtotal="0">{items}</pivotField>"#));
            } else if let Some(xml) = page_fields.get(&field) {
                definition.push_str(xml);
            } else if field == value_field {
                definition.push_str("<pivotField dataField=\"1\" showAll=\"0\"/>");
            } else {
                definition.push_str("<pivotField showAll=\"0\"/>");
            }
        }
        let subtotal = match pivot.aggregation {
            PivotAggregation::Sum => "sum",
            PivotAggregation::Count => "count",
            PivotAggregation::Average => "average",
        };
        definition.push_str(&format!("</pivotFields><rowFields count=\"1\"><field x=\"{row_field}\"/></rowFields><rowItems count=\"{}\">",row_items.len()));
        for index in row_items.values() {
            definition.push_str(&format!("<i><x v=\"{index}\"/></i>"));
        }
        definition.push_str(&format!("</rowItems>{pages}<dataFields count=\"1\"><dataField name=\"{} of {}\" fld=\"{value_field}\" subtotal=\"{subtotal}\"/></dataFields><pivotTableStyleInfo name=\"PivotStyleLight16\" showRowHeaders=\"1\" showColHeaders=\"1\" showRowStripes=\"0\" showColStripes=\"0\" showLastColumn=\"1\"/></pivotTableDefinition>",subtotal,escape(&names[value_field as usize])));
        let bytes = definition
            .len()
            .saturating_add(cache.len())
            .saturating_add(records.len());
        remaining = remaining
            .checked_sub(bytes)
            .ok_or("Total pivot cache serialization budget exceeded")?;
        result.push(PivotParts {
            index: number,
            target_sheet,
            definition,
            cache,
            records,
        });
    }
    Ok(result)
}
pub(super) fn content_types(parts: &[PivotParts]) -> String {
    parts.iter().flat_map(|p|[
        format!("<Override PartName=\"/xl/pivotTables/pivotTable{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml\"/>",p.index),
        format!("<Override PartName=\"/xl/pivotCache/pivotCacheDefinition{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml\"/>",p.index),
        format!("<Override PartName=\"/xl/pivotCache/pivotCacheRecords{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml\"/>",p.index),
    ]).collect::<Vec<_>>().join("")
}
pub(super) fn workbook_caches(parts: &[PivotParts]) -> String {
    if parts.is_empty() {
        return String::new();
    }
    format!(
        "<pivotCaches>{}</pivotCaches>",
        parts
            .iter()
            .map(|p| format!(
                "<pivotCache cacheId=\"{}\" r:id=\"rIdPivotCache{}\"/>",
                p.index - 1,
                p.index
            ))
            .collect::<Vec<_>>()
            .join("")
    )
}
pub(super) fn workbook_rels(parts: &[PivotParts]) -> String {
    parts.iter().map(|p|format!("<Relationship Id=\"rIdPivotCache{}\" Type=\"{REL}/pivotCacheDefinition\" Target=\"pivotCache/pivotCacheDefinition{}.xml\"/>",p.index,p.index)).collect::<Vec<_>>().join("")
}
pub(super) fn sheet_rels(parts: &[PivotParts], sheet: usize) -> String {
    parts.iter().filter(|p|p.target_sheet==sheet).map(|p|format!("<Relationship Id=\"rIdPivot{}\" Type=\"{REL}/pivotTable\" Target=\"../pivotTables/pivotTable{}.xml\"/>",p.index,p.index)).collect::<Vec<_>>().join("")
}
