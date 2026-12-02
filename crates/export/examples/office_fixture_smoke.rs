//! Generate standard Office files for independent-reader smoke verification.
//! Usage: cargo run -p syntra-export --example office_fixture_smoke -- <output-dir>
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args_os()
        .nth(1)
        .ok_or("Pass an explicit output directory")?;
    let output = std::path::PathBuf::from(output);
    std::fs::create_dir_all(&output)?;
    let workbook = syntra_export::xlsx::xlsx_to_workbook(include_bytes!(
        "../tests/fixtures/external-rich.xlsx"
    ))?;
    let presentation = syntra_export::pptx::pptx_to_presentation(include_bytes!(
        "../tests/fixtures/external-rich.pptx"
    ))?;
    std::fs::write(
        output.join("imported-standard.xlsx"),
        syntra_export::xlsx::workbook_to_xlsx(&workbook)?,
    )?;
    std::fs::write(
        output.join("imported-standard.pptx"),
        syntra_export::pptx::presentation_to_pptx(&presentation)?,
    )?;
    let mut writer = syntra_doc_engine::WriterDocument::new("Review changes".into());
    writer.add_heading("Alpha", 1).add_paragraph("Beta");
    let original = serde_json::to_value(writer)?;
    let mut edited = original.clone();
    edited["body"][0]["runs"][0]["text"] = "Al中pha".into();
    edited["body"][1]["runs"][0]["text"] = "Bet".into();
    syntra_doc_engine::writer::track_text_changes(&original, &mut edited, Some("Reviewer"));
    std::fs::write(
        output.join("tracked-standard.docx"),
        syntra_export::docx::writer_to_docx(&serde_json::from_value(edited)?)?,
    )?;
    let mut changed = original.clone();
    let mut end = changed["body"][1].clone();
    end["id"] = serde_json::json!(uuid::Uuid::new_v4());
    end["runs"][0]["text"] = "Conclusion".into();
    changed["body"][1] = end;
    syntra_doc_engine::writer::track_text_changes(&original, &mut changed, Some("Reviewer"));
    std::fs::write(
        output.join("tracked-paragraphs.docx"),
        syntra_export::docx::writer_to_docx(&serde_json::from_value(changed)?)?,
    )?;
    println!("{}", output.display());
    Ok(())
}
