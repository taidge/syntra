//! Access required for a file or room operation. Membership and directed grants
//! are read separately. Neither source can promote a file grant to room rights.
use syntra_core::error::AppError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AccessLevel {
    Viewer,
    Editor,
    Admin,
}

pub(crate) enum GrantSource<'a> {
    Room(&'a str),
    // SQL projection in persistence::direct_grant_query, scoped to one file.
    Direct(i32),
}

impl AccessLevel {
    pub(crate) fn required(name: &str) -> Option<Self> {
        match name {
            "viewer" => Some(Self::Viewer),
            "editor" => Some(Self::Editor),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    pub(crate) fn allowed_by(self, grant: GrantSource<'_>) -> bool {
        let actual = match grant {
            GrantSource::Room("member") | GrantSource::Direct(1) => Some(Self::Viewer),
            GrantSource::Direct(2) => Some(Self::Editor),
            GrantSource::Room("owner") | GrantSource::Direct(3) => Some(Self::Admin),
            GrantSource::Room(role) => Self::required(role),
            GrantSource::Direct(_) => None,
        };
        actual.is_some_and(|level| level >= self)
    }
}

/// Called after tenant validation and a fresh membership lookup in each path.
pub(crate) fn require_membership(member: Option<&str>, required: &str) -> Result<(), AppError> {
    let member = member.ok_or_else(|| AppError::Forbidden("Not a member of this room".into()))?;
    if AccessLevel::required(required)
        .is_some_and(|level| level.allowed_by(GrantSource::Room(member)))
    {
        Ok(())
    } else {
        Err(AppError::Forbidden("Insufficient room permissions".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_membership_matrix_rejects_unknown_roles_and_requirements() {
        for (member, expected) in [
            (None, [false, false, false]),
            (Some("unknown"), [false, false, false]),
            (Some("viewer"), [true, false, false]),
            (Some("member"), [true, false, false]),
            (Some("editor"), [true, true, false]),
            (Some("owner"), [true, true, true]),
            (Some("admin"), [true, true, true]),
        ] {
            for (required, allowed) in ["viewer", "editor", "admin"].into_iter().zip(expected) {
                assert_eq!(
                    require_membership(member, required).is_ok(),
                    allowed,
                    "{member:?} / {required}"
                );
            }
            for invalid in ["", "member", "owner", "unknown"] {
                assert!(matches!(
                    require_membership(member, invalid),
                    Err(AppError::Forbidden(_))
                ));
            }
        }
    }
}
