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

/// Export extensions grouped by the component that produces the bytes.
#[derive(Debug, Serialize)]
pub struct ExportCapabilities {
    pub server: &'static [&'static str],
    pub browser: &'static [&'static str],
}

impl DocumentType {
    pub const ALL: [Self; 4] = [Self::Writer, Self::Calc, Self::Slides, Self::Whiteboard];

    pub const fn exports(self) -> ExportCapabilities {
        let server: &'static [&'static str] = match self {
            Self::Writer => &["docx", "pdf", "html", "md", "txt", "json"],
            Self::Calc => &["xlsx", "csv", "pdf", "json"],
            Self::Slides => &["pptx", "pdf", "json"],
            Self::Whiteboard => &["pdf", "json"],
        };
        ExportCapabilities {
            server,
            browser: if matches!(self, Self::Whiteboard) {
                &["svg", "png"]
            } else {
                &[]
            },
        }
    }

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
}

macro_rules! stored_enum {
    ($($ty:ty),+) => {$(
        impl std::str::FromStr for $ty {
            type Err = serde::de::value::Error;
            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::deserialize(serde::de::value::StrDeserializer::new(value))
            }
        }
    )+};
}
stored_enum!(
    UserRole,
    SharePermission,
    RoomType,
    NotificationType,
    DocumentType
);

#[cfg(test)]
#[test]
fn stored_enums_accept_only_wire_values() {
    macro_rules! check {
        ($ty:ident, $($v:ident),+) => {{
            for item in [$($ty::$v),+] {
                assert_eq!(item.as_str().parse::<$ty>().unwrap(), item);
                assert_eq!(serde_json::to_value(item).unwrap(), item.as_str());
            }
            for bad in ["", "ADMIN", "read ", "edtor", "future", "disabled"] {
                assert!(bad.parse::<$ty>().is_err());
            }
        }};
    }
    check!(UserRole, Admin, Editor, Viewer);
    check!(SharePermission, Read, Write, Admin);
    check!(RoomType, Collaboration, Custom, Public);
    check!(NotificationType, Share, Comment, Mention, System);
}

#[cfg(test)]
mod document_type_tests {
    use super::DocumentType;
    use crate::dto::CreateDocumentRequest;

    #[test]
    fn native_types_round_trip_through_storage_and_request_json() {
        for kind in DocumentType::ALL {
            let name = kind.as_str();
            assert_eq!(name.parse::<DocumentType>().unwrap(), kind);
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
        }
    }
}
