//! Traditional sheet notes use a sheet-local author table and a VML note shape.
use super::threads;
use super::{CellRef, PackageWriter, Sheet, escape_xml};
use crate::ooxml_import::Node;
use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{self, Write};
use syntra_doc_engine::calc::{CellComment, CellNote};
use uuid::Uuid;

pub(super) fn types(sheet: usize) -> String {
    format!(
        r#"<Override PartName="/xl/comments{sheet}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml"/><Override PartName="/xl/drawings/notes{sheet}.vml" ContentType="application/vnd.openxmlformats-officedocument.vmlDrawing"/>"#
    )
}

pub(super) fn links(sheet: usize) -> String {
    format!(
        r#"<Relationship Id="rIdComments" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments{sheet}.xml"/><Relationship Id="rIdNotes" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing" Target="../drawings/notes{sheet}.vml"/>"#
    )
}

pub(super) fn encoded(value: &str) -> io::Result<String> {
    if value.chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid XML character in cell note"));
    }
    Ok(escape_xml(value).replace('\r', "&#13;"))
}

pub(super) fn write_parts(
    zip: &mut PackageWriter,
    sheet: usize,
    notes: &[(&CellRef, &CellComment)],
) -> io::Result<()> {
    let mut conversations = Vec::new();
    let mut legacy = Vec::with_capacity(notes.len());
    for &(address, comment) in notes {
        match comment {
            CellComment::Note(note) => legacy.push((address, Cow::Borrowed(note), None)),
            CellComment::Thread { messages } => {
                conversations.push((address, messages.as_slice()));
                let uid = threads::guid(messages[0].id);
                let note = CellNote {
                    author: format!("tc={uid}"),
                    text: messages
                        .iter()
                        .map(|m| m.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                };
                legacy.push((address, Cow::Owned(note), Some(uid)));
            }
        }
    }
    if !conversations.is_empty() {
        threads::write_parts(zip, sheet, &conversations)?;
    }
    zip.start_file(format!("xl/comments{sheet}.xml"))
        .map_err(io::Error::other)?;
    let extensions = if conversations.is_empty() {
        ""
    } else {
        r#" xmlns:xr="http://schemas.microsoft.com/office/spreadsheetml/2014/revision" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="xr""#
    };
    write!(
        zip,
        r#"<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"{extensions}><authors>"#
    )?;
    let mut authors = HashMap::new();
    for (_, note, _) in &legacy {
        let next = authors.len();
        if let std::collections::hash_map::Entry::Vacant(entry) = authors.entry(&note.author) {
            entry.insert(next);
            write!(zip, "<author>{}</author>", encoded(&note.author)?)?;
        }
    }
    write!(zip, "</authors><commentList>")?;
    for (address, note, uid) in &legacy {
        let uid = uid
            .as_ref()
            .map(|id| format!(r#" xr:uid="{id}""#))
            .unwrap_or_default();
        write!(
            zip,
            r#"<comment ref="{}" authorId="{}"{uid}><text><t xml:space="preserve">{}</t></text></comment>"#,
            address.to_a1(),
            authors[&note.author],
            encoded(&note.text)?
        )?;
    }
    write!(zip, "</commentList></comments>")?;

    zip.start_file(format!("xl/drawings/notes{sheet}.vml"))
        .map_err(io::Error::other)?;
    zip.write_all(br#"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:x="urn:schemas-microsoft-com:office:excel" xmlns:o="urn:schemas-microsoft-com:office:office">
<v:shapetype id="_x0000_t202" coordsize="21600,21600" o:spt="202" path="m,l,21600r21600,l21600,xe"><v:stroke joinstyle="miter"/><v:path o:connecttype="rect"/></v:shapetype>"#)?;
    for (i, (address, _)) in notes.iter().enumerate() {
        write!(
            zip,
            r##"<v:shape id="_x0000_s{}" type="#_x0000_t202" style="position:absolute;width:108pt;height:60pt;visibility:hidden" fillcolor="#ffffe1"><v:textbox><div/></v:textbox><x:ClientData ObjectType="Note"><x:MoveWithCells/><x:SizeWithCells/><x:AutoFill>False</x:AutoFill><x:Row>{}</x:Row><x:Column>{}</x:Column></x:ClientData></v:shape>"##,
            1025 + i,
            address.row,
            address.col
        )?;
    }
    zip.write_all(b"</xml>")
}

pub(super) fn address(cell: &str) -> Result<CellRef, String> {
    CellRef::from_a1(cell)
        .filter(|r| r.row < CellRef::WORKSHEET_ROWS && r.col < CellRef::WORKSHEET_COLUMNS)
        .ok_or_else(|| format!("Invalid comment reference {cell}"))
}

pub(super) fn read(
    sheet: &mut Sheet,
    root: &Node,
    remaining: &mut usize,
    threaded: bool,
) -> Result<HashMap<Uuid, CellRef>, String> {
    let mut placeholders = HashMap::new();
    if root.name != "comments" {
        return Err("Expected comments root".into());
    }
    let authors = root
        .child("authors")
        .ok_or("Missing authors")?
        .descendants("author");
    let list = root.child("commentList").ok_or("Missing comment list")?;
    for note in list.descendants("comment") {
        let cell = note.attr("ref").ok_or("Missing comment reference")?;
        let address = address(cell)?;
        if sheet
            .get_cell(address.row, address.col)
            .is_some_and(|c| c.comment.is_some())
        {
            return Err(format!("Duplicate comment at {cell}"));
        }
        let author = note
            .attr("authorId")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|index| authors.get(index))
            .ok_or_else(|| format!("Invalid comment author at {cell}"))?;
        if threaded
            && let Some((_, suffix)) = author.text.split_once("tc=")
            && let Some(key) = suffix.get(..38).and_then(|s| s.parse::<Uuid>().ok())
        {
            if placeholders.insert(key, address).is_some() {
                return Err(format!("Duplicate thread placeholder at {cell}"));
            }
            continue;
        }
        let content = note
            .child("text")
            .ok_or_else(|| format!("Missing comment text at {cell}"))?;
        // Phonetic guides (rPh/t) are not part of the visible note.
        let text: String = content
            .children
            .iter()
            .filter_map(|node| match node.name.as_str() {
                "t" => Some(node.text.as_str()),
                "r" => node.child("t").map(|t| t.text.as_str()),
                _ => None,
            })
            .collect();
        *remaining = remaining
            .checked_sub(author.text.len() + text.len() + std::mem::size_of::<CellComment>())
            .ok_or("Cell notes exceed workbook budget")?;
        sheet.set_comment(address.row, address.col, author.text.clone(), text);
    }
    Ok(placeholders)
}
