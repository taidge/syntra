use crate::database::DbConnection;
use crate::services::StorageBackend;
use crate::{
    database::models::{DocumentType, File},
    database::schema::documents::dsl as d,
    error::AppError,
};
use diesel::prelude::*;
use horme::{OptionalExtension, RunQueryDsl};
use syntra_export::ExportFormat;

pub(super) struct StoredContent {
    pub bytes: Vec<u8>,
    pub native: bool,
    office: Option<(DocumentType, ExportFormat)>,
}

fn office_format(file: &File, kind: DocumentType) -> Option<ExportFormat> {
    let expected = match kind {
        DocumentType::Writer => ExportFormat::Docx,
        DocumentType::Calc => ExportFormat::Xlsx,
        DocumentType::Slides => ExportFormat::Pptx,
        DocumentType::Whiteboard => return None,
    };
    let extension = std::path::Path::new(&file.name)
        .extension()
        .and_then(|value| value.to_str());
    [
        file.mime_type.as_deref().and_then(ExportFormat::from_mime),
        extension.and_then(ExportFormat::from_extension),
    ]
    .into_iter()
    .flatten()
    .find(|format| *format == expected)
}

/// Preserve the stored representation on copy. Old copies can contain native
/// JSON under an Office extension, while unedited imports already are OOXML.
pub(super) async fn stored(
    conn: &mut impl horme::GetConnection<Connection = DbConnection>,
    storage: &StorageBackend,
    file: &File,
) -> Result<StoredContent, AppError> {
    let native_name =
        file.path.ends_with(".syntra.json") || file.path.ends_with(".\x63ontrix.json");
    let (bytes, kind) = match storage.read_file(&file.path).await {
        Ok(bytes) => {
            if !native_name && bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{')
            {
                return Ok(StoredContent {
                    bytes,
                    native: false,
                    office: None,
                });
            }
            let kind = d::documents
                .filter(d::file_id.eq(&file.id))
                .select(d::doc_type)
                .first::<String>(conn)
                .await
                .optional()?;
            (bytes, kind)
        }
        Err(error) => {
            let document = d::documents
                .filter(d::file_id.eq(&file.id))
                .select((d::doc_type, d::content))
                .first::<(String, Option<String>)>(conn)
                .await
                .optional()?;
            let Some((kind, Some(model))) = document else {
                return Err(error);
            };
            (model.into_bytes(), Some(kind))
        }
    };
    let kind = kind
        .as_deref()
        .map(crate::database::document_type)
        .transpose()?;
    let native = kind.is_some();
    let office = kind.and_then(|kind| office_format(file, kind).map(|format| (kind, format)));
    Ok(StoredContent {
        bytes,
        native,
        office,
    })
}

pub(super) async fn download(
    conn: &mut impl horme::GetConnection<Connection = DbConnection>,
    storage: &StorageBackend,
    file: &File,
) -> Result<(Vec<u8>, String), AppError> {
    let content = stored(conn, storage, file).await?;
    if let Some((kind, format)) = content.office {
        let model = String::from_utf8(content.bytes)
            .map_err(|_| AppError::Internal("Stored document is not UTF-8".into()))?;
        let bytes = super::convert::export_content(model, kind, format, None)
            .await
            .map_err(AppError::Internal)?;
        Ok((bytes, format.mime_type().to_owned()))
    } else {
        Ok((
            content.bytes,
            file.mime_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".into()),
        ))
    }
}
