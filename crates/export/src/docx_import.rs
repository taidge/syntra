use super::*;
use crate::ooxml_import as opc;
use std::io::Read;

pub(super) struct XmlPart {
    pub path: String,
    pub xml: String,
}

impl XmlPart {
    fn optional(
        archive: &mut opc::Archive<'_>,
        links: &sections::Links,
        source: &str,
        kind: &str,
    ) -> Result<Self, Diagnostic> {
        let target = opc::target(links, kind).map_err(|msg| {
            Diagnostic::new(
                Category::InvalidRelationship,
                &opc::relationships_path(source),
                kind,
                msg,
            )
        })?;
        let Some(path) = target else {
            return Ok(Self {
                path: String::new(),
                xml: String::new(),
            });
        };
        let part = Self::load(archive, path.into())?;
        part.validate(match kind {
            "core-properties" => "coreProperties",
            "fontTable" => "fonts",
            other => other,
        })?;
        Ok(part)
    }

    pub fn load(archive: &mut opc::Archive<'_>, path: String) -> Result<Self, Diagnostic> {
        if archive.index_for_name(&path).is_none() {
            return Err(Diagnostic::new(
                Category::MissingPart,
                &path,
                "/",
                "Referenced DOCX part is missing",
            ));
        }
        let data = opc::bytes(archive, &path)
            .map_err(|message| Diagnostic::new(Category::InvalidPackage, &path, "/", message))?;
        let xml = String::from_utf8(data).map_err(|e| {
            Diagnostic::new(
                Category::InvalidXml,
                &path,
                format!("byte {}", e.utf8_error().valid_up_to()),
                "Invalid XML encoding",
            )
        })?;
        Ok(Self { path, xml })
    }

    pub fn invalid(&self, location: &str, message: impl AsRef<str>) -> Diagnostic {
        Diagnostic::new(Category::InvalidXml, &self.path, location, message)
    }

    // Several projection readers deliberately stop after a matched element.
    // Check the complete stream, including trailing XML, without allocating a DOM.
    pub fn validate(&self, expected: &str) -> Result<(), Diagnostic> {
        self.check_elements(expected, |_, _| Ok(()))
    }

    fn check_elements(
        &self,
        expected: &str,
        mut visit: impl FnMut(&BytesStart<'_>, u64) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let main = expected == "document";
        let mut reader = Reader::from_str(&self.xml);
        let mut depth = 0usize;
        let mut root = false;
        let mut body = false;
        loop {
            let start = reader.buffer_position();
            let at = |reason: &str| self.invalid(&format!("byte {start}"), reason);
            let event = reader.read_event().map_err(|e| at(&e.to_string()))?;
            match &event {
                Event::Start(e) | Event::Empty(e) => {
                    if depth == 0 {
                        if root || e.local_name().as_ref() != expected.as_bytes() {
                            return Err(at("Unexpected DOCX root element"));
                        }
                        root = true;
                    }
                    if main
                        && depth == 1
                        && e.local_name().as_ref() == b"body"
                        && std::mem::replace(&mut body, true)
                    {
                        return Err(at("Duplicate DOCX body"));
                    }
                    for attr in e.attributes() {
                        attr.map_err(|error| at(&error.to_string()))?;
                    }
                    visit(e, start)?;
                    if matches!(event, Event::Start(_)) {
                        depth += 1;
                        if depth > 256 {
                            return Err(Diagnostic::new(
                                Category::ResourceLimit,
                                &self.path,
                                format!("byte {start}"),
                                "DOCX XML depth budget exceeded",
                            ));
                        }
                    }
                }
                Event::End(_) => {
                    depth = depth
                        .checked_sub(1)
                        .ok_or_else(|| at("Unbalanced closing tag"))?
                }
                Event::DocType(_) => return Err(at("DOCX DTD declarations are unsupported")),
                Event::Text(text) if depth == 0 && !text.iter().all(u8::is_ascii_whitespace) => {
                    return Err(at("Text outside the root element"));
                }
                Event::Eof => {
                    if depth != 0 || !root {
                        return Err(at("Incomplete DOCX XML"));
                    }
                    if main && !body {
                        return Err(self.invalid("/document/body", "Missing DOCX body"));
                    }
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

fn safe_links(
    doc: &mut WriterDocument,
    links: &sections::Links,
    path: &str,
) -> HashMap<String, String> {
    let mut hyperlinks = HashMap::new();
    for (id, rel) in links.iter().filter(|(_, r)| r.kind.ends_with("/hyperlink")) {
        if rel.external && safe_hyperlink(&rel.target) {
            hyperlinks.insert(id.clone(), rel.target.clone());
        } else {
            doc.metadata.record_loss(Diagnostic::new(
                Category::Omission,
                &opc::relationships_path(path),
                id,
                "Unsupported hyperlink target omitted.",
            ));
        }
    }
    hyperlinks
}

fn relationships(
    archive: &mut opc::Archive<'_>,
    source: &str,
) -> Result<sections::Links, Diagnostic> {
    opc::relationships(archive, source).map_err(|msg| {
        Diagnostic::new(
            Category::InvalidRelationship,
            &opc::relationships_path(source),
            "/Relationships",
            msg,
        )
    })
}

/// Convert a DOCX package with locations relative to its actual relationship targets.
pub fn docx_to_writer(bytes: &[u8]) -> Result<WriterDocument, Diagnostic> {
    docx_to_writer_with_defaults(bytes, Default::default())
}

/// Use the importing user's separators, never the server's process locale.
/// Persist the resolved symbols so reopening and printing share the grammar.
pub fn docx_to_writer_with_defaults(
    bytes: &[u8],
    defaults: syntra_doc_engine::writer::FieldSymbols,
) -> Result<WriterDocument, Diagnostic> {
    let crate::ooxml::Package {
        mut archive,
        root,
        main: path,
        strict,
        extended_properties,
    } = crate::ooxml::validate(bytes, crate::ExportFormat::Docx)?;
    let core = XmlPart::optional(&mut archive, &root, "", "core-properties")?;
    let title = if core.xml.is_empty() {
        None
    } else {
        let props = opc::parse(&core.xml).map_err(|msg| core.invalid("/coreProperties", msg))?;
        props
            .child("title")
            .map(|n| n.all_text())
            .filter(|name| !name.is_empty())
    };
    let mut doc = WriterDocument::new(title.unwrap_or_else(|| "Imported Document".into()));
    doc.metadata.extended_properties = extended_properties;
    if strict {
        doc.metadata.record_loss(Diagnostic::new(
            Category::Approximation,
            &path,
            "/document",
            crate::ooxml::STRICT_CONVERSION,
        ));
    }
    let main = XmlPart::load(&mut archive, path)?;
    let links = relationships(&mut archive, &main.path)?;
    let mut budget = ImageBudget {
        parts: HashMap::new(),
        remaining: syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES,
    };
    let (images, _) = budget.story(&mut archive, &mut doc, &main, &links, "document")?;
    let hyperlinks = safe_links(&mut doc, &links, &main.path);
    let mut optional = |kind: &str| XmlPart::optional(&mut archive, &links, &main.path, kind);
    let numbers = optional("numbering")?;
    let numbering = if numbers.xml.is_empty() {
        NumberingDefinitions::default()
    } else {
        parse_numbering(&numbers.xml).map_err(|msg| numbers.invalid("/numbering", msg))?
    };
    let styles = optional("styles")?;
    let theme = optional("theme")?;
    let table = optional("fontTable")?;
    let charsets = fonts::read_charsets(&table.xml).map_err(|msg| table.invalid("/fonts", msg))?;
    let settings = optional("settings")?;
    let comments = optional("comments")?;
    use syntra_doc_engine::writer::NoteKind;
    let fonts = fonts::parse(&theme.xml, &settings.xml, charsets)
        .map_err(|msg| theme.invalid("/theme", msg))?;
    // Notes inherit the document styles. Comments, revisions, and hyperlink
    // relationships belong to the part currently being read.
    let note_defaults = sections::read_settings(&mut doc, &settings, defaults)?;
    let mut story = ImportContext {
        note_story: true,
        symbols: doc.professional.field_symbols,
        styles: ImportStyles::parse(&styles.xml, fonts)
            .map_err(|msg| styles.invalid("/styles", msg))?,
        ..Default::default()
    };
    // Keep document defaults separate from reference-run overrides. Changing
    // the document language must still affect inherited labels after a save.
    let typography = &mut story.styles.defaults.run.typography;
    doc.professional.language = typography.language.take();
    doc.professional.east_asia_language = typography.east_asia_language.take();
    let mut notes = notes::Notes::new();
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        let name = format!("{}s", notes::name(kind));
        let part = XmlPart::optional(&mut archive, &links, &main.path, &name)?;
        if part.xml.is_empty() {
            continue;
        }
        let rels = relationships(&mut archive, &part.path)?;
        let targets = safe_links(&mut doc, &rels, &part.path);
        let (local_images, simplified) =
            budget.story(&mut archive, &mut doc, &part, &rels, &name)?;
        notes::read(
            &part.xml,
            kind,
            &mut notes,
            &mut story,
            &local_images,
            &targets,
        )
        .map_err(|msg| part.invalid(&name, msg))?;
        if std::mem::take(&mut story.note_approximation) || simplified {
            doc.metadata.record_loss(Diagnostic::new(
                Category::Approximation,
                &part.path,
                &name,
                "Complex objects, fields, lists or markup inside notes are simplified.",
            ));
        }
    }
    let mut context = ImportContext {
        symbols: doc.professional.field_symbols,
        notes,
        revisions: story.revisions,
        styles: story.styles,
        used_styles: story.used_styles,
        default_language: doc.professional.numbering_language().map(str::to_owned),
        ..Default::default()
    };
    doc.body = parse_body(&main.xml, &numbering, &images, &hyperlinks, &mut context)
        .map_err(|msg| main.invalid("/document/body", msg))?;
    if context.unsupported_nested {
        doc.metadata.record_loss(Diagnostic::new(
            Category::Approximation,
            &main.path,
            "/document/body",
            "Unsupported nested body field. Only the outer cached result is retained.",
        ));
    }
    for name in context.unsupported_fields {
        doc.metadata.record_loss(Diagnostic::new(
            Category::Approximation,
            &main.path,
            "/document/body",
            format!("Unsupported {name} instruction. Only the cached result is retained."),
        ));
    }
    for (id, level, language) in context.unsupported_labels {
        doc.metadata.record_loss(Diagnostic::new(
            Category::Approximation,
            &numbers.path,
            format!("num[{id}]/lvl[{level}]/numFmt"),
            format!(
                "Unsupported list format for {language}. The visible label uses decimal numbering."
            ),
        ));
    }
    for (kind, remaining) in &context.notes {
        if !remaining.is_empty() {
            doc.metadata.record_loss(Diagnostic::new(
                Category::Omission,
                &main.path,
                notes::name(*kind),
                format!("{} unreferenced notes omitted.", remaining.len()),
            ));
        }
    }
    doc.professional.paragraph_formats = context.formats;
    sections::apply(
        &mut doc,
        &mut archive,
        &links,
        context.section_ends,
        &context.styles,
        note_defaults,
        &main,
    )?;
    context
        .comments
        .import(&comments.xml, &mut doc, &comments.path, &main.path)
        .map_err(|msg| comments.invalid("/comments", msg))?;
    context.revisions.apply(&mut doc, &main.xml, &main.path);
    doc.professional.font_metrics = writer_font_metrics::used_metrics(&doc.body);
    doc.professional.list_series = context.list_series;
    doc.professional.styles = context.styles.into_sheet(context.used_styles);
    doc.professional.table_of_contents = main.xml.contains("> TOC ");
    crate::ooxml_import::model_budget(&doc)
        .map_err(|msg| Diagnostic::new(Category::ResourceLimit, &main.path, "/document", msg))?;
    Ok(doc)
}

// Resolve media in reading order. Relationship IDs are local to a story,
// but a shared part only needs one read and one base64 encoding.
struct ImageBudget {
    parts: ImageLinks,
    remaining: usize,
}

impl ImageBudget {
    fn story(
        &mut self,
        archive: &mut opc::Archive<'_>,
        doc: &mut WriterDocument,
        part: &XmlPart,
        links: &sections::Links,
        root: &str,
    ) -> Result<(ImageLinks, bool), Diagnostic> {
        let mut images = ImageLinks::new();
        let mut simplified = false;
        part.check_elements(root, |element, offset| {
            let name = element.local_name();
            if name.as_ref() != b"blip" {
                simplified |= root != "document"
                    && matches!(name.as_ref(), b"pict" | b"numPr" | b"commentReference");
                return Ok(());
            }
            let mut omit = |message: &str| {
                doc.metadata.record_loss(Diagnostic::new(
                    Category::Omission,
                    &part.path,
                    format!("byte {offset}"),
                    message,
                ));
                Ok(())
            };
            let embedded = attr_val(element, b"embed");
            let linked = embedded.is_none();
            let id = embedded
                .or_else(|| attr_val(element, b"link"))
                .unwrap_or_default();
            let Some(rel) = links.get(&id).filter(|r| r.kind.ends_with("/image")) else {
                return omit(&format!(
                    "Missing image relationship {}",
                    if id.is_empty() {
                        "(no image reference)"
                    } else {
                        &id
                    }
                ));
            };
            if rel.external {
                return omit("External image was not fetched.");
            }
            if linked {
                return omit("Linked image does not target an external resource.");
            }
            let target = &rel.target;
            let limit = || {
                Diagnostic::new(
                    Category::ResourceLimit,
                    &part.path,
                    format!("byte {offset}"),
                    "Repeated images exceed the Writer model budget",
                )
            };
            let url = if let Some(url) = self.parts.get(target) {
                url
            } else {
                let extension = target
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase());
                let prefix = match extension.as_deref() {
                    Some("png") => "data:image/png;base64,",
                    Some("jpg" | "jpeg") => "data:image/jpeg;base64,",
                    Some("gif") => "data:image/gif;base64,",
                    _ => return omit("Unsupported image format."),
                };
                let Ok(file) = archive.by_name(target) else {
                    return omit("Referenced image is missing.");
                };
                let size = file.size();
                if size > MAX_EMBEDDED_IMAGE_BYTES as u64 {
                    return omit("Image exceeds import budget.");
                }
                // The size limit above also bounds the encoded length arithmetic.
                let length = prefix.len() + (size as usize).div_ceil(3) * 4;
                if length > self.remaining {
                    return Err(limit());
                }
                let mut bytes = Vec::with_capacity(size as usize);
                crate::ooxml::bounded_with_limit(file, size)
                    .read_to_end(&mut bytes)
                    .map_err(|e| {
                        Diagnostic::new(Category::InvalidPackage, target, &id, e.to_string())
                    })?;
                let mut url = String::with_capacity(length);
                url.push_str(prefix);
                BASE64.encode_string(bytes, &mut url);
                self.parts
                    .entry(target.clone())
                    .or_insert_with(|| url.into())
            };
            // Each placement becomes its own String when projected into the model.
            self.remaining = self.remaining.checked_sub(url.len()).ok_or_else(limit)?;
            images.insert(id, url.clone());
            Ok(())
        })?;
        Ok((images, simplified))
    }
}

#[test]
fn image_budget_counts_placements_across_stories_but_reads_one_shared_part() {
    use std::rc::Rc;
    let bytes = include_bytes!("../tests/fixtures/writer-citations.docx");
    let mut archive = ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let path = "word/media/footnote.png";
    let size = archive.by_name(path).unwrap().size() as usize;
    let cost = "data:image/png;base64,".len() + base64::encoded_len(size, true).unwrap();
    let mut doc = WriterDocument::new(String::new());
    let foot = XmlPart::load(&mut archive, "word/notes/footnote-entries.xml".into()).unwrap();
    let end = XmlPart::load(&mut archive, "word/notes/endnote-entries.xml".into()).unwrap();
    let rels = relationships(&mut archive, &foot.path).unwrap();
    let mut other = relationships(&mut archive, &end.path).unwrap();
    other.get_mut("badge").unwrap().target = path.into();
    for available in [cost * 2 - 1, cost * 2, cost * 2 + 1] {
        let mut budget = ImageBudget {
            parts: HashMap::new(),
            remaining: available,
        };
        let (first, _) = budget
            .story(&mut archive, &mut doc, &foot, &rels, "footnotes")
            .unwrap();
        assert_eq!(first["badge"].len(), cost);
        let second = budget.story(&mut archive, &mut doc, &end, &other, "endnotes");
        assert_eq!(budget.parts.len(), 1);
        if available < cost * 2 {
            let error = second.unwrap_err();
            assert_eq!(error.category, Category::ResourceLimit);
            assert_eq!(error.part, end.path);
            assert!(error.location.starts_with("byte "));
        } else {
            assert!(Rc::ptr_eq(&first["badge"], &second.unwrap().0["badge"]));
            assert_eq!(budget.remaining, available - cost * 2);
        }
    }
    let mut small = ImageBudget {
        parts: HashMap::new(),
        remaining: cost - 1,
    };
    let error = small
        .story(&mut archive, &mut doc, &foot, &rels, "footnotes")
        .unwrap_err();
    assert_eq!(error.category, Category::ResourceLimit);
    assert!(small.parts.is_empty());
}
