//! Convert driver failures to retry policy at the server boundary.
use crate::error::AppError;
use diesel::result::{DatabaseErrorKind, Error};
use std::error::Error as StdError;
use thiserror::Error as DeriveError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, DeriveError)]
pub enum DatabaseCause {
    #[error("database admission capacity exceeded")]
    Capacity,
    #[error("database writer queue timed out")]
    WriterTimeout,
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
        error = if let Some(e) = error.downcast_ref::<Error>() {
            match e {
                Error::QueryBuilderError(inner) => inner.as_ref(),
                Error::DatabaseError(DatabaseErrorKind::UnableToSendCommand, info)
                    if info.message() == WORKER_TIMEOUT =>
                {
                    return OperationTimeout;
                }
                // Extended SQLite results retain the primary code in the low byte.
                Error::DatabaseError(_, info)
                    if info.native_code().is_some_and(|code| {
                        matches!(
                            code & 0xff,
                            libsqlite3_sys::SQLITE_BUSY | libsqlite3_sys::SQLITE_LOCKED
                        )
                    }) =>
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
#[cfg(test)]
mod tests {
    use super::*;
    use diesel::{Connection, RunQueryDsl, SqliteConnection, connection::SimpleConnection};
    use libsqlite3_sys as sqlite;

    fn verify_sqlite_error(error: Error, expected: i32, status: u16) {
        let Error::DatabaseError(_, info) = &error else {
            panic!("missing SQLite diagnostic: {error:?}")
        };
        assert_eq!(info.native_code(), Some(expected), "{error:?}");
        assert_eq!(AppError::observed(&error).status_code(), status);
        let wrapped = AppError::from(error).with_database_context("test operation");
        assert_eq!(wrapped.status_code(), status);
        assert_eq!(wrapped.is_transient_database(), status == 503);
        assert_eq!(AppError::database(wrapped).status_code(), status);
    }

    #[test]
    fn real_busy_and_obsolete_wal_snapshot_use_the_primary_code() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snapshot.db");
        let url = path.to_str().unwrap();
        let mut a = SqliteConnection::establish(url).unwrap();
        a.batch_execute(
            "PRAGMA journal_mode=WAL; CREATE TABLE sample(id INTEGER); BEGIN IMMEDIATE;",
        )
        .unwrap();
        let mut b = SqliteConnection::establish(url).unwrap();
        let busy = b.batch_execute("BEGIN IMMEDIATE").unwrap_err();
        a.batch_execute("ROLLBACK; BEGIN; SELECT * FROM sample;")
            .unwrap();
        b.batch_execute("INSERT INTO sample VALUES (1)").unwrap();
        let snapshot = diesel::sql_query("INSERT INTO sample VALUES (2)")
            .execute(&mut a)
            .unwrap_err();
        a.batch_execute("ROLLBACK").unwrap();
        // Classification must survive rollback and later successful queries.
        verify_sqlite_error(busy, sqlite::SQLITE_BUSY, 503);
        verify_sqlite_error(snapshot, sqlite::SQLITE_BUSY_SNAPSHOT, 503);
    }

    #[test]
    fn real_shared_cache_lock_and_identical_trigger_text_have_different_policies() {
        let url = format!("file:{}?mode=memory&cache=shared", uuid::Uuid::new_v4());
        let mut a = SqliteConnection::establish(&url).unwrap();
        let mut b = SqliteConnection::establish(&url).unwrap();
        a.batch_execute("CREATE TABLE sample(id INTEGER); BEGIN; INSERT INTO sample VALUES (1);")
            .unwrap();
        let blocked = diesel::sql_query("DELETE FROM sample")
            .execute(&mut b)
            .unwrap_err();
        a.batch_execute("ROLLBACK").unwrap();
        verify_sqlite_error(blocked, sqlite::SQLITE_LOCKED_SHAREDCACHE, 503);
        b.batch_execute("CREATE TRIGGER reject BEFORE INSERT ON sample BEGIN SELECT RAISE(ABORT, 'database is locked'); END;").unwrap();
        let invalid = diesel::sql_query("INSERT INTO sample VALUES (1)")
            .execute(&mut b)
            .unwrap_err();
        assert_eq!(invalid.to_string(), "database is locked");
        verify_sqlite_error(invalid, sqlite::SQLITE_CONSTRAINT_TRIGGER, 500);
    }

    #[test]
    fn policy_depends_on_typed_source_and_driver_kind() {
        #[derive(Debug, DeriveError)]
        #[error("new display text")]
        struct Changed(#[source] DatabaseCause);
        for cause in [
            DatabaseCause::Capacity,
            DatabaseCause::WriterTimeout,
            DatabaseCause::CheckoutTimeout,
            DatabaseCause::OperationTimeout,
            DatabaseCause::Backpressure,
        ] {
            let wrapped = Error::QueryBuilderError(Box::new(Changed(cause)));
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
                500
            );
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
