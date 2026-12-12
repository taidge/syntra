//! Shared wire enums used in the API and persisted in database records.
use serde::{Deserialize, Serialize};

/// Role assigned to a user, controlling access throughout the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserRole {
    Admin,
    Editor,
    Viewer,
}

impl UserRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            UserRole::Admin => "admin",
            UserRole::Editor => "editor",
            UserRole::Viewer => "viewer",
        }
    }

    pub fn parse_lossy(s: &str) -> Self {
        match s {
            "admin" => UserRole::Admin,
            "viewer" => UserRole::Viewer,
            _ => UserRole::Editor,
        }
    }
}

/// The kind of document managed by the doc-engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentType {
    Writer,
    Calc,
    Slides,
    Whiteboard,
}

impl DocumentType {
    pub fn native_mime_type(&self) -> &'static str {
        match self {
            Self::Writer => "application/vnd.syntra.writer",
            Self::Calc => "application/vnd.syntra.calc",
            Self::Slides => "application/vnd.syntra.slides",
            Self::Whiteboard => "application/vnd.syntra.whiteboard",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            DocumentType::Writer => "writer",
            DocumentType::Calc => "calc",
            DocumentType::Slides => "slides",
            DocumentType::Whiteboard => "whiteboard",
        }
    }

    /// Invalid persisted types are a database error, not malformed client input.
    pub fn from_stored(value: &str) -> Result<Self, crate::error::AppError> {
        value.parse().map_err(|error| {
            crate::error::AppError::database(error)
                .with_database_context("Invalid stored document type")
        })
    }
}

impl std::str::FromStr for DocumentType {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        // Reuse the wire contract so storage and API identifiers cannot drift.
        Self::deserialize(serde::de::value::StrDeserializer::new(value))
    }
}

/// Permission level granted via a share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SharePermission {
    Read,
    Write,
    Admin,
}

impl SharePermission {
    pub fn as_str(&self) -> &'static str {
        match self {
            SharePermission::Read => "read",
            SharePermission::Write => "write",
            SharePermission::Admin => "admin",
        }
    }

    pub fn parse_lossy(s: &str) -> Self {
        match s {
            "write" => SharePermission::Write,
            "admin" => SharePermission::Admin,
            _ => SharePermission::Read,
        }
    }
}

/// Category of a notification delivered to a user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationType {
    Share,
    Comment,
    Mention,
    System,
}

impl NotificationType {
    pub fn as_str(&self) -> &'static str {
        match self {
            NotificationType::Share => "share",
            NotificationType::Comment => "comment",
            NotificationType::Mention => "mention",
            NotificationType::System => "system",
        }
    }

    pub fn parse_lossy(s: &str) -> Self {
        match s {
            "share" => NotificationType::Share,
            "comment" => NotificationType::Comment,
            "mention" => NotificationType::Mention,
            _ => NotificationType::System,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoomType {
    Collaboration,
    Custom,
    Public,
}

impl RoomType {
    pub fn as_str(&self) -> &'static str {
        match self {
            RoomType::Collaboration => "collaboration",
            RoomType::Custom => "custom",
            RoomType::Public => "public",
        }
    }

    pub fn parse_lossy(s: &str) -> Self {
        match s {
            "custom" => RoomType::Custom,
            "public" => RoomType::Public,
            _ => RoomType::Collaboration,
        }
    }
}

#[cfg(test)]
mod document_type_tests {
    use super::DocumentType;
    use crate::dto::CreateDocumentRequest;

    #[test]
    fn native_types_round_trip_through_storage_and_request_json() {
        for kind in [
            DocumentType::Writer,
            DocumentType::Calc,
            DocumentType::Slides,
            DocumentType::Whiteboard,
        ] {
            let name = kind.as_str();
            assert_eq!(DocumentType::from_stored(name).unwrap(), kind);
            assert_eq!(serde_json::to_value(kind).unwrap(), name);
            let request = serde_json::json!({"name":"test","document_type":name});
            assert_eq!(
                serde_json::from_value::<CreateDocumentRequest>(request)
                    .unwrap()
                    .document_type,
                kind
            );
        }
    }

    #[test]
    fn unknown_types_cannot_turn_into_whiteboards() {
        for name in [
            "",
            "presentation",
            "pdf",
            "Whiteboard",
            "whiteboard ",
            "future",
        ] {
            let request = serde_json::json!({"name":"test","document_type":name});
            assert!(serde_json::from_value::<CreateDocumentRequest>(request).is_err());
            assert!(name.parse::<DocumentType>().is_err());
            let error = DocumentType::from_stored(name).unwrap_err();
            assert_eq!(error.status_code(), 500);
            assert!(error.to_string().contains("Invalid stored document type"));
            assert!(error.to_string().contains(name));
        }
    }
}
