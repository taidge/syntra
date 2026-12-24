//! Convert driver failures to retry policy at the server boundary.
use crate::error::AppError;
use diesel::result::{DatabaseErrorKind, Error};
use std::error::Error as StdError;
use thiserror::Error as DeriveError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, DeriveError)]
pub enum DatabaseCause {
    #[error("database admission capacity exceeded")]
    Capacity,
    #[error("database checkout timed out")]
    CheckoutTimeout,
    #[error("database operation timed out; cleanup remains admitted")]
    OperationTimeout,
    #[error("collaboration database backpressure deadline exceeded")]
    Backpressure,
    #[error("SQLite lock contention")]
    Busy,
    #[error("unexpected database failure")]
    Unexpected,
}

// SyncConnectionWrapper erases a SpawnBlocking error into the information
// string of UnableToSendCommand. Pass a private code, never a display message.
const WORKER_TIMEOUT: &str = "syntra.db.worker_timeout";

#[derive(Debug, DeriveError)]
#[error("{WORKER_TIMEOUT}")]
pub(super) struct WorkerTimeout;

type Source = Box<dyn StdError + Send + Sync>;

#[derive(Debug, DeriveError)]
#[error("{message}")]
pub struct DatabaseFailure {
    pub cause: DatabaseCause,
    pub(crate) message: String,
    #[source]
    source: Option<Source>,
}

impl DatabaseFailure {
    pub(crate) fn owned(source: Source) -> Self {
        let mut failure = Self::observed(source.as_ref());
        failure.source = Some(source);
        failure
    }
    pub(crate) fn observed(error: &(dyn StdError + 'static)) -> Self {
        let cause = classify(error);
        let message = if cause == DatabaseCause::OperationTimeout {
            cause.to_string()
        } else {
            error.to_string()
        };
        Self {
            cause,
            message,
            source: None,
        }
    }
}

fn classify(mut error: &(dyn StdError + 'static)) -> DatabaseCause {
    use DatabaseCause::*;
    loop {
        if error.is::<WorkerTimeout>() {
            return OperationTimeout;
        }
        if let Some(cause) = error.downcast_ref::<DatabaseCause>() {
            return *cause;
        }
        if let Some(failure) = error.downcast_ref::<DatabaseFailure>() {
            return failure.cause;
        }
        if let Some(AppError::Database(failure)) = error.downcast_ref::<AppError>() {
            return failure.cause;
        }
        error = if let Some(e) = error.downcast_ref::<horme::Error>() {
            match e {
                horme::Error::Query(inner) => inner,
                horme::Error::Acquire(inner) => inner.as_ref(),
            }
        } else if let Some(e) = error.downcast_ref::<Error>() {
            match e {
                Error::QueryBuilderError(inner) => inner.as_ref(),
                Error::DatabaseError(DatabaseErrorKind::UnableToSendCommand, info)
                    if info.message() == WORKER_TIMEOUT =>
                {
                    return OperationTimeout;
                }
                // Pinned Diesel discards SQLite BUSY/LOCKED result codes.
                // Only SQLite's unclassified database errors reach this fallback.
                Error::DatabaseError(DatabaseErrorKind::Unknown, info)
                    if sqlite_busy(info.message()) =>
                {
                    return Busy;
                }
                _ => return Unexpected,
            }
        } else if let Some(inner) = error.source() {
            inner
        } else {
            return Unexpected;
        };
    }
}
fn sqlite_busy(message: &str) -> bool {
    matches!(
        message,
        "database is locked"
            | "database is busy"
            | "database table is locked"
            | "database schema is locked"
    ) || ["database table is locked: ", "database schema is locked: "]
        .iter()
        .any(|p| {
            message
                .strip_prefix(p)
                .is_some_and(|table| !table.is_empty() && !table.contains('\n'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_depends_on_typed_source_and_driver_kind() {
        #[derive(Debug, DeriveError)]
        #[error("new display text")]
        struct Changed(#[source] DatabaseCause);
        for cause in [
            DatabaseCause::Capacity,
            DatabaseCause::CheckoutTimeout,
            DatabaseCause::OperationTimeout,
            DatabaseCause::Backpressure,
        ] {
            let wrapped = horme::Error::Acquire(Box::new(Changed(cause)));
            let e = AppError::database(wrapped).with_database_context("save");
            assert_eq!(e.status_code(), 503);
            assert_eq!(classify(&e), cause);
            assert_eq!(AppError::database(cause.to_string()).status_code(), 500);
        }
        for message in [
            "database is locked",
            "database is busy",
            "database schema is locked: main",
            "database table is locked: documents",
        ] {
            assert_eq!(AppError::database(message).status_code(), 500);
            let db_error = |kind| Error::DatabaseError(kind, Box::new(message.to_owned()));
            assert_eq!(
                AppError::from(db_error(DatabaseErrorKind::UniqueViolation)).status_code(),
                500
            );
            assert_eq!(
                AppError::from(db_error(DatabaseErrorKind::Unknown)).status_code(),
                503
            );
        }
        for msg in [
            "database disk image is malformed",
            "database schema is locked: ",
            "no such table: database is locked",
            "database admission capacity exceeded",
            "disk I/O error",
        ] {
            assert!(!sqlite_busy(msg));
        }
        assert_eq!(classify(&WorkerTimeout), DatabaseCause::OperationTimeout);
        assert_eq!(WorkerTimeout.to_string(), WORKER_TIMEOUT);
        let timeout = Error::DatabaseError(
            DatabaseErrorKind::UnableToSendCommand,
            Box::new(WORKER_TIMEOUT.to_owned()),
        );
        assert_eq!(classify(&timeout), DatabaseCause::OperationTimeout);
        assert_eq!(AppError::database(WORKER_TIMEOUT).status_code(), 500);
        assert_eq!(
            super::super::document_type("unknown")
                .unwrap_err()
                .status_code(),
            500
        );
    }
}
