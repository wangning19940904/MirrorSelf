//! The index database: SQLCipher, keyed from the vault key, migrated forward only.

use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{Connection, ErrorCode};

use crate::codes;
use crate::labs::Dictionary;
use crate::crypto::SubKeys;

/// In file-number order. A migration's position here is its
/// `PRAGMA user_version`, so entries are only ever appended.
const MIGRATIONS: &[&str] = &[
    include_str!("schema/0001_init.sql"),
    include_str!("schema/0002_items.sql"),
    include_str!("schema/0003_finance.sql"),
    include_str!("schema/0004_sync.sql"),
    include_str!("schema/0005_enrich.sql"),
    include_str!("schema/0006_timeline.sql"),
    include_str!("schema/0007_checkup_reports.sql"),
    include_str!("schema/0008_report_details.sql"),
    include_str!("schema/0009_file_text.sql"),
    include_str!("schema/0010_collections.sql"),
    include_str!("schema/0011_proposals.sql"),
    include_str!("schema/0012_printed_values.sql"),
];

/// Opens the index and brings it up to date: migrations, metric codes, and
/// the lab codes of `labs` (the dictionary this home runs with).
pub fn open(path: &Path, keys: &SubKeys, labs: &Dictionary) -> Result<Connection> {
    let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    pragma(&conn, &format!("PRAGMA key = \"x'{}'\"", keys.index_key_hex()))?;
    if let Err(e) = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)) {
        // The first read also creates the WAL files, so a home that cannot
        // be written (an agent's sandbox) fails here with the right key.
        let what = match e.sqlite_error_code() {
            Some(ErrorCode::CannotOpen | ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => {
                "cannot open the index: MirrorSelf needs write access to its home directory"
            }
            _ => "cannot read the index: wrong vault key, or not a MirrorSelf index",
        };
        return Err(anyhow::Error::from(e).context(what));
    }
    pragma(&conn, "PRAGMA journal_mode = WAL")?;
    pragma(&conn, "PRAGMA foreign_keys = ON")?;
    pragma(&conn, "PRAGMA synchronous = NORMAL")?;
    migrate(&conn)?;
    codes::seed(&conn)?;
    labs.seed(&conn)?;
    Ok(conn)
}

/// Runs a PRAGMA and discards any rows it returns (SQLCipher's `key` and
/// `journal_mode` both answer with a row).
fn pragma(conn: &Connection, sql: &str) -> Result<()> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query([])?;
    while rows.next()?.is_some() {}
    Ok(())
}

fn migrate(conn: &Connection) -> Result<()> {
    let current: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)
            .with_context(|| format!("applying migration {}", i + 1))?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
        tx.commit()?;
    }
    Ok(())
}

pub fn schema_version() -> usize {
    MIGRATIONS.len()
}
