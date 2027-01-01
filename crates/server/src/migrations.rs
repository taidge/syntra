//! Append migrations here. Published batches are immutable.
use anyhow::{Context, ensure};
use diesel::{
    Connection, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{Integer, Text},
};
use sha2::{Digest, Sha256};

const BATCHES: &[&str] = &[
    include_str!("baseline.sql"),
    "
ALTER TABLE conversion_jobs ADD COLUMN attempt TEXT;
ALTER TABLE conversion_jobs ADD COLUMN lease_until INTEGER;
CREATE INDEX conversion_ready ON conversion_jobs(status,lease_until,created_at);
",
    "ALTER TABLE conversion_jobs ADD COLUMN sheet_id TEXT;",
    "
ALTER TABLE conversion_jobs ADD COLUMN reclaims INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversion_jobs ADD COLUMN failure_stage TEXT;
DROP INDEX conversion_ready;
CREATE INDEX conversion_fifo ON conversion_jobs(created_at,id)
    WHERE status IN ('pending','processing');
",
    "ALTER TABLE conversion_jobs ADD COLUMN diagnostics_json TEXT;",
    "CREATE UNIQUE INDEX users_username ON users(username); DROP INDEX idx_users_email;",
];

#[derive(diesel::QueryableByName, PartialEq)]
struct Definition {
    #[diesel(sql_type=Text)]
    sql: String,
}

fn definitions(conn: &mut SqliteConnection) -> anyhow::Result<Vec<Definition>> {
    Ok(diesel::sql_query("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' AND name <> 'schema_migrations' ORDER BY name,type").load(conn)?)
}

#[derive(diesel::QueryableByName)]
struct Applied {
    #[diesel(sql_type=Integer)]
    version: i32,
    #[diesel(sql_type=Text)]
    checksum: String,
}

pub fn run(conn: &mut SqliteConnection) -> anyhow::Result<()> {
    apply(conn, BATCHES).map(drop)
}

fn apply(conn: &mut SqliteConnection, batches: &[&str]) -> anyhow::Result<usize> {
    conn.immediate_transaction(|conn| apply_locked(conn, batches))
}

fn apply_locked(conn: &mut SqliteConnection, batches: &[&str]) -> anyhow::Result<usize> {
    conn.batch_execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations(
        version INTEGER PRIMARY KEY, checksum TEXT NOT NULL
    )",
    )?;
    let applied =
        diesel::sql_query("SELECT version, checksum FROM schema_migrations ORDER BY version")
            .load::<Applied>(conn)?;
    ensure!(
        applied.len() <= batches.len(),
        "Database schema is newer than this server"
    );
    for (index, sql) in batches.iter().enumerate() {
        let version = i32::try_from(index + 1)?;
        let sql = sql.replace("\r\n", "\n");
        let checksum = format!("{:x}", Sha256::digest(sql.as_bytes()));
        if let Some(row) = applied.get(index) {
            ensure!(
                row.version == version && row.checksum == checksum,
                "Migration {version} checksum or sequence mismatch"
            );
            continue;
        }
        if index != 0 || !adopt_baseline(conn, &sql)? {
            conn.batch_execute(&sql)
                .with_context(|| format!("Migration {version} failed"))?;
        }
        diesel::sql_query("INSERT INTO schema_migrations(version, checksum) VALUES (?, ?)")
            .bind::<Integer, _>(version)
            .bind::<Text, _>(checksum)
            .execute(conn)?;
    }
    Ok(batches.len() - applied.len())
}

fn adopt_baseline(conn: &mut SqliteConnection, sql: &str) -> anyhow::Result<bool> {
    let existing = definitions(conn)?;
    if existing.is_empty() {
        return Ok(false);
    }
    let mut reference = SqliteConnection::establish(":memory:")?;
    reference.batch_execute(sql)?;
    ensure!(
        existing == definitions(&mut reference)?,
        "Unversioned database differs from the baseline. Back it up and import into a fresh database."
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::Connection;
    use diesel::sql_types::BigInt;

    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type = BigInt)]
        total: i64,
    }
    fn count(conn: &mut SqliteConnection, sql: &str) -> i64 {
        diesel::RunQueryDsl::get_result::<Count>(diesel::sql_query(sql), conn)
            .unwrap()
            .total
    }

    #[test]
    fn all_real_migrations_support_two_starts_without_losing_business_rows() {
        let mut conn = SqliteConnection::establish(":memory:").unwrap();
        run(&mut conn).unwrap();
        conn.batch_execute("INSERT INTO users(id,username,email,password_hash) VALUES ('survivor','survivor','survivor@example.test','hash')").unwrap();
        run(&mut conn).unwrap();
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS total FROM users WHERE id='survivor'"
            ),
            1
        );
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS total FROM sqlite_master WHERE type='table' AND name IN ('retained_blobs','operation_receipts','operation_clients','storage_gc','upload_chunks','upload_results')"
            ),
            6
        );
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS total FROM pragma_table_info('users') WHERE name='tenant_id'"
            ),
            1
        );
    }

    #[test]
    fn duplicate_usernames_block_migration_without_reassigning_accounts() {
        let mut conn = SqliteConnection::establish(":memory:").unwrap();
        let previous = &BATCHES[..5];
        apply(&mut conn, previous).unwrap();
        conn.batch_execute(
            "INSERT INTO users(id,username,email,password_hash) VALUES
            ('one','same','a@example.test','a'), ('two','same','b@example.test','b')",
        )
        .unwrap();
        assert!(run(&mut conn).is_err());
        assert_eq!(
            count(
                &mut conn,
                "SELECT count(*) AS total FROM users WHERE username='same'"
            ),
            2
        );
        assert_eq!(apply(&mut conn, previous).unwrap(), 0);
        conn.batch_execute("UPDATE users SET username='different' WHERE id='two'")
            .unwrap();
        run(&mut conn).unwrap();
        assert!(
            conn.batch_execute("UPDATE users SET username='same' WHERE id='two'")
                .is_err()
        );
        assert!(
            conn.batch_execute("UPDATE users SET email='a@example.test' WHERE id='two'")
                .is_err()
        );
    }

    #[test]
    fn document_search_maintains_native_formats() {
        let mut conn = SqliteConnection::establish(":memory:").unwrap();
        run(&mut conn).unwrap();
        conn.batch_execute(r#"INSERT INTO users(id,username,email,password_hash) VALUES ('owner','owner','owner@example.org','unused');
            INSERT INTO files(id,name,path,owner_id) VALUES ('w','old','','owner'),('c','sheet','','owner'),('s','slides','','owner'),('b','board','','owner');
            INSERT INTO documents(id,file_id,doc_type,content) VALUES
              ('w','w','writer','{"body":[{"runs":[{"text":"inter"},{"text":"national","bold":true}]}]}'),
              ('c','c','calc','{"sheets":[{"name":"Sheet1","cells":[[{"row":0,"col":0},{"value":{"type":"Text","value":"international"}}]]}]}'),
              ('s','s','slides','{"slides":[{"elements":[{"content":[{"text":"inter"},{"text":"national"}]}]}]}'),
              ('b','b','whiteboard','{"layers":[{"elements":[{"type":"Text","text":"international"}]}]}');"#).unwrap();
        for _ in 0..2 {
            run(&mut conn).unwrap();
            assert_eq!(
                count(
                    &mut conn,
                    "SELECT count(*) AS total FROM document_search_fts WHERE document_search_fts MATCH 'international'"
                ),
                4
            );
            assert_eq!(
                count(
                    &mut conn,
                    "SELECT count(*) AS total FROM document_search_fts WHERE document_search_fts MATCH 'bold'"
                ),
                0
            );
        }
        conn.batch_execute("DELETE FROM documents WHERE id='w'")
            .unwrap();
        assert_eq!(
            count(
                &mut conn,
                "SELECT count(*) AS total FROM document_search_fts WHERE document_search_fts MATCH 'international'"
            ),
            3
        );
    }

    #[test]
    fn verifies_history_and_rolls_back_failed_batches() {
        let mut conn = SqliteConnection::establish(":memory:").unwrap();
        let first = "CREATE TABLE sample(id INTEGER);";
        assert_eq!(apply(&mut conn, &[first]).unwrap(), 1);
        assert_eq!(apply(&mut conn, &[first]).unwrap(), 0);
        assert!(apply(&mut conn, &["CREATE TABLE sample(id TEXT);"]).is_err());
        assert!(apply(&mut conn, &[first, "CREATE TABLE partial(id); INVALID;"]).is_err());
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS total FROM sqlite_master WHERE name='partial'"
            ),
            0
        );
        assert_eq!(
            count(&mut conn, "SELECT COUNT(*) AS total FROM schema_migrations"),
            1
        );
    }
    #[test]
    fn concurrent_starts_register_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup.db");
        let workers = [0, 1].map(|_| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut conn = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
                conn.batch_execute("PRAGMA busy_timeout=5000").unwrap();
                apply(&mut conn, BATCHES).unwrap()
            })
        });
        assert_eq!(
            workers
                .into_iter()
                .map(|w| w.join().unwrap())
                .sum::<usize>(),
            BATCHES.len()
        );
    }
    #[test]
    fn adopts_only_matching_unversioned_schema() {
        let mut conn = SqliteConnection::establish(":memory:").unwrap();
        conn.batch_execute(BATCHES[0]).unwrap();
        run(&mut conn).unwrap();
        conn.batch_execute(
            "DROP TABLE schema_migrations; ALTER TABLE users ADD COLUMN unexpected TEXT",
        )
        .unwrap();
        assert!(run(&mut conn).is_err());
    }
}
