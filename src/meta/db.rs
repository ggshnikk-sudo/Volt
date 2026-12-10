use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Transaction};

use crate::error::{Error, Result};
use crate::hash::Hash;
use crate::meta::metadata::FileMeta;
use crate::path::RawPath;

pub struct Db {
    conn: Connection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRow {
    pub path: RawPath,
    pub file_id: Option<Vec<u8>>,
    pub kind: String,
    pub mode: u32,
    pub uid: Option<i64>,
    pub gid: Option<i64>,
    pub mtime_ns: i64,
    pub size: u64,
    pub symlink_target: Option<String>,
    pub xattrs: Option<Vec<u8>>,
    /// Git submodule (gitlink) commit SHA. Present only for `kind = "gitlink"`.
    pub gitlink_sha: Option<[u8; 20]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRow {
    pub id: Hash,
    /// First parent; kept for backward compatibility and single-parent commits.
    pub parent: Option<Hash>,
    /// All parents in order. For legacy commits this contains at most one entry.
    pub parents: Vec<Hash>,
    pub tree_id: Hash,
    pub message: String,
    pub author: String,
    pub created_at: i64,
}

/// Annotated tag metadata imported from Git. The target commit lives in the
/// `refs` table as `refs/tags/<name>`; this row only carries the annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitTagRow {
    /// Full ref name, for example `refs/tags/v1.0.0`.
    pub name: String,
    pub annotated: bool,
    pub tagger_name: Option<String>,
    pub tagger_email: Option<String>,
    pub tagger_time: Option<i64>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeState {
    pub ours: Hash,
    pub theirs: Hash,
    pub base: Hash,
    pub message: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct PackLocation {
    pub pack_id: Hash,
    pub offset: u64,
    pub length: u64,
}

/// Best VCDIFF base found by chunk-hash containment.
#[derive(Debug, Clone, Copy)]
pub struct DeltaBase {
    pub id: Hash,
    pub size: u64,
    pub chunk_count: usize,
    pub shared: usize,
}

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn blob_hash(bytes: Vec<u8>, label: &str) -> Result<Hash> {
    bytes
        .try_into()
        .map_err(|_| Error::Config(format!("{label} with wrong length in SQL")))
}

fn git_sha(bytes: Vec<u8>, label: &str) -> Result<[u8; 20]> {
    bytes
        .try_into()
        .map_err(|_| Error::Config(format!("{label} with wrong length in SQL")))
}

/// `CREATE TABLE IF NOT EXISTS` cannot add a column to an existing database, so
/// new bridge fields are applied with an additive `ALTER TABLE` on open.
fn ensure_column(conn: &Connection, table: &str, column: &str, decl: &str) -> Result<()> {
    let mut statement = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = statement.query_map([], |row| row.get::<_, String>(1))?;
    let mut present = false;
    for name in names {
        if name? == column {
            present = true;
            break;
        }
    }
    if !present {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
    }
    Ok(())
}

/// Older databases stored paths as TEXT. Rebuild the four path tables with
/// BLOB keys so non-UTF-8 bytes survive. Existing UTF-8 rows keep their bytes.
fn migrate_text_paths(conn: &Connection) -> Result<()> {
    let text_paths = {
        let mut statement = conn.prepare("PRAGMA table_info(entries)")?;
        let mut rows = statement.query([])?;
        let mut text_paths = false;
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            if name == "path" {
                let declaration: String = row.get(2)?;
                text_paths = !declaration.eq_ignore_ascii_case("BLOB");
                break;
            }
        }
        text_paths
    };
    if !text_paths {
        return Ok(());
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    match migrate_path_tables(conn) {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

fn migrate_path_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "DROP INDEX IF EXISTS entries_by_file;
         ALTER TABLE entries RENAME TO entries_text;
         CREATE TABLE entries (
             path           BLOB PRIMARY KEY,
             file_id        BLOB REFERENCES files(id),
             kind           TEXT NOT NULL,
             mode           INTEGER NOT NULL,
             uid            INTEGER,
             gid            INTEGER,
             mtime_ns       INTEGER NOT NULL,
             size           INTEGER NOT NULL,
             symlink_target TEXT,
             xattrs         BLOB,
             gitlink_sha    BLOB,
             updated_at     INTEGER NOT NULL
         );
         INSERT INTO entries(
             path, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha, updated_at
         )
         SELECT CAST(path AS BLOB), file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha, updated_at
         FROM entries_text;
         DROP TABLE entries_text;
         CREATE INDEX IF NOT EXISTS entries_by_file ON entries(file_id);

         ALTER TABLE tree_entries RENAME TO tree_entries_text;
         CREATE TABLE tree_entries (
             tree_id        BLOB    NOT NULL REFERENCES trees(id),
             path           BLOB    NOT NULL,
             file_id        BLOB    REFERENCES files(id),
             kind           TEXT    NOT NULL,
             mode           INTEGER NOT NULL,
             uid            INTEGER,
             gid            INTEGER,
             mtime_ns       INTEGER NOT NULL,
             size           INTEGER NOT NULL,
             symlink_target TEXT,
             xattrs         BLOB,
             gitlink_sha    BLOB,
             PRIMARY KEY (tree_id, path)
         );
         INSERT INTO tree_entries(
             tree_id, path, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
         )
         SELECT tree_id, CAST(path AS BLOB), file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
         FROM tree_entries_text;
         DROP TABLE tree_entries_text;

         ALTER TABLE merge_conflicts RENAME TO merge_conflicts_text;
         CREATE TABLE merge_conflicts (
             path   BLOB PRIMARY KEY,
             reason TEXT NOT NULL
         );
         INSERT INTO merge_conflicts(path, reason)
         SELECT CAST(path AS BLOB), reason FROM merge_conflicts_text;
         DROP TABLE merge_conflicts_text;

         ALTER TABLE merge_entries RENAME TO merge_entries_text;
         CREATE TABLE merge_entries (
             path           BLOB NOT NULL,
             side           INTEGER NOT NULL CHECK (side IN (0, 1, 2)),
             file_id        BLOB,
             kind           TEXT NOT NULL,
             mode           INTEGER NOT NULL,
             uid            INTEGER,
             gid            INTEGER,
             mtime_ns       INTEGER NOT NULL,
             size           INTEGER NOT NULL,
             symlink_target TEXT,
             xattrs         BLOB,
             gitlink_sha    BLOB,
             PRIMARY KEY (path, side)
         );
         INSERT INTO merge_entries(
             path, side, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
         )
         SELECT CAST(path AS BLOB), side, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
         FROM merge_entries_text;
         DROP TABLE merge_entries_text;",
    )?;
    Ok(())
}

fn entry_path(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<RawPath> {
    let bytes: Vec<u8> = row.get(index)?;
    RawPath::from_bytes(bytes).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, Box::new(error))
    })
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;",
        )?;
        conn.execute_batch(include_str!("schema.sql"))?;
        // Additive bridge columns for databases created before gitlinks.
        ensure_column(&conn, "entries", "gitlink_sha", "BLOB")?;
        ensure_column(&conn, "tree_entries", "gitlink_sha", "BLOB")?;
        ensure_column(&conn, "merge_entries", "gitlink_sha", "BLOB")?;
        // Paths became BLOB in v0.4.0; migrate old TEXT tables in place.
        migrate_text_paths(&conn)?;
        Ok(Self { conn })
    }

    /// Write a self-contained SQL snapshot. Unfinished merge state is dropped
    /// so a transferred repository never inherits a half-finished operation.
    pub fn snapshot_to(&self, path: &Path) -> Result<()> {
        if path.exists() {
            return Err(Error::Config(format!(
                "snapshot target {} already exists",
                path.display()
            )));
        }
        let staging = tempfile::tempdir()?;
        let staged = staging.path().join("snapshot.sqlite3");
        self.conn
            .execute("VACUUM INTO ?1", params![staged.to_string_lossy().as_ref()])?;
        let staged_db = Connection::open(&staged)?;
        staged_db.execute_batch(
            "DELETE FROM merge_state;
             DELETE FROM merge_conflicts;
             DELETE FROM merge_entries;",
        )?;
        staged_db.execute("VACUUM INTO ?1", params![path.to_string_lossy().as_ref()])?;
        Ok(())
    }

    pub fn state_get(&self, key: &str) -> Result<Option<String>> {
        let mut statement = self
            .conn
            .prepare("SELECT value FROM state WHERE key = ?1")?;
        Ok(statement
            .query_row(params![key], |row| row.get(0))
            .optional()?)
    }

    pub fn set_state(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO state(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// One writer per command: CPU work happens outside this transaction.
    pub fn transaction<T>(
        &mut self,
        work: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let tx = self.conn.transaction()?;
        let result = work(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn list_entries(&self) -> Result<Vec<EntryRow>> {
        self.query_entries(
            "SELECT path, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
             FROM entries ORDER BY path",
            [],
        )
    }

    pub fn tree_entries(&self, tree_id: &Hash) -> Result<Vec<EntryRow>> {
        self.query_entries(
            "SELECT path, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
             FROM tree_entries WHERE tree_id = ?1 ORDER BY path",
            params![&tree_id[..]],
        )
    }

    fn query_entries(&self, sql: &str, params: impl rusqlite::Params) -> Result<Vec<EntryRow>> {
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement
            .query_map(params, |row| {
                Ok(EntryRow {
                    path: entry_path(row, 0)?,
                    file_id: row.get(1)?,
                    kind: row.get(2)?,
                    mode: row.get::<_, i64>(3)? as u32,
                    uid: row.get(4)?,
                    gid: row.get(5)?,
                    mtime_ns: row.get(6)?,
                    size: row.get::<_, i64>(7)? as u64,
                    symlink_target: row.get(8)?,
                    xattrs: row.get(9)?,
                    gitlink_sha: row
                        .get::<_, Option<Vec<u8>>>(10)?
                        .and_then(|bytes| bytes.try_into().ok()),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn entry_file_id(&self, path: &RawPath) -> Result<Option<Hash>> {
        let mut statement = self
            .conn
            .prepare("SELECT file_id FROM entries WHERE path = ?1")?;
        let bytes = statement
            .query_row(params![path.as_bytes()], |row| {
                row.get::<_, Option<Vec<u8>>>(0)
            })
            .optional()?
            .flatten();
        bytes
            .map(|blob| blob_hash(blob, "entry file id"))
            .transpose()
    }

    /// SHA-1 recorded for a Volt object by the optional Git bridge.
    pub fn git_mapping(
        &self,
        kind: &str,
        volt_id: &Hash,
        context: &str,
    ) -> Result<Option<[u8; 20]>> {
        let mut statement = self.conn.prepare(
            "SELECT git_sha FROM git_sha_map
             WHERE kind = ?1 AND volt_id = ?2 AND context = ?3",
        )?;
        let bytes = statement
            .query_row(params![kind, &volt_id[..], context], |row| {
                row.get::<_, Vec<u8>>(0)
            })
            .optional()?;
        bytes.map(|blob| git_sha(blob, "git mapping")).transpose()
    }

    /// Reverse lookup used by `git import` and by tests.
    pub fn git_mapping_by_sha(
        &self,
        kind: &str,
        sha: &[u8; 20],
        context: &str,
    ) -> Result<Option<Hash>> {
        let mut statement = self.conn.prepare(
            "SELECT volt_id FROM git_sha_map
             WHERE kind = ?1 AND git_sha = ?2 AND context = ?3
             ORDER BY created_at DESC LIMIT 1",
        )?;
        let bytes = statement
            .query_row(params![kind, &sha[..], context], |row| {
                row.get::<_, Vec<u8>>(0)
            })
            .optional()?;
        bytes
            .map(|blob| blob_hash(blob, "git mapping volt_id"))
            .transpose()
    }

    pub fn ref_get(&self, name: &str) -> Result<Option<Hash>> {
        let mut statement = self
            .conn
            .prepare("SELECT commit_id FROM refs WHERE name = ?1")?;
        let blob = statement
            .query_row(params![name], |row| row.get::<_, Option<Vec<u8>>>(0))
            .optional()?
            .flatten();
        match blob {
            None => Ok(None),
            Some(bytes) => Ok(Some(blob_hash(bytes, "commit id")?)),
        }
    }

    pub fn commit(&self, id: &Hash) -> Result<CommitRow> {
        let mut statement = self.conn.prepare(
            "SELECT id, parent, tree_id, message, author, created_at FROM commits WHERE id = ?1",
        )?;
        let row = statement
            .query_row(params![&id[..]], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Option<Vec<u8>>>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })
            .optional()?;
        let (id, parent, tree, message, author, created_at) = row.ok_or_else(|| {
            Error::Config(format!(
                "commit {} not found in SQL",
                crate::hash::to_hex(id)
            ))
        })?;
        let id_hash = blob_hash(id, "commit id")?;
        let parent = parent
            .map(|bytes| blob_hash(bytes, "parent commit id"))
            .transpose()?;
        let mut parents = self.commit_parents(&id_hash)?;
        if parents.is_empty() {
            parents = parent.into_iter().collect();
        }
        Ok(CommitRow {
            id: id_hash,
            parent,
            parents,
            tree_id: blob_hash(tree, "tree id")?,
            message,
            author,
            created_at,
        })
    }

    pub fn commit_parents(&self, id: &Hash) -> Result<Vec<Hash>> {
        let mut statement = self
            .conn
            .prepare("SELECT parent FROM commit_parents WHERE commit_id = ?1 ORDER BY ordinal")?;
        let rows = statement
            .query_map(params![&id[..]], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        rows.into_iter()
            .map(|bytes| blob_hash(bytes, "merge parent id"))
            .collect()
    }

    pub fn chunk_hashes(&self) -> Result<Vec<Hash>> {
        let mut statement = self.conn.prepare("SELECT hash FROM chunks ORDER BY hash")?;
        let rows = statement
            .query_map([], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|bytes| {
                bytes
                    .try_into()
                    .map_err(|_| Error::Config("chunk hash with wrong length in SQL".to_string()))
            })
            .collect()
    }

    pub fn all_chunk_hashes(&self) -> Result<HashSet<Hash>> {
        Ok(self.chunk_hashes()?.into_iter().collect())
    }

    /// Chunks that still exist as loose objects and are not indexed in a pack.
    pub fn loose_chunk_hashes(&self, limit: u64) -> Result<Vec<Hash>> {
        let mut statement = self.conn.prepare(
            "SELECT hash FROM chunks
             WHERE hash NOT IN (SELECT chunk_hash FROM pack_chunks)
             ORDER BY hash LIMIT ?1",
        )?;
        let rows = statement
            .query_map(params![limit as i64], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|bytes| {
                bytes
                    .try_into()
                    .map_err(|_| Error::Config("chunk hash with wrong length in SQL".to_string()))
            })
            .collect()
    }

    /// All pack index entries, used by `add` to decide whether a chunk needs healing.
    pub fn pack_locations(&self) -> Result<HashMap<Hash, PackLocation>> {
        let mut statement = self
            .conn
            .prepare("SELECT chunk_hash, pack_id, offset, length FROM pack_chunks")?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut result = HashMap::with_capacity(rows.len());
        for (chunk, pack, offset, length) in rows {
            let chunk = chunk
                .try_into()
                .map_err(|_| Error::Config("chunk hash with wrong length in SQL".to_string()))?;
            let pack_id = pack
                .try_into()
                .map_err(|_| Error::Config("pack id with wrong length in SQL".to_string()))?;
            result.insert(
                chunk,
                PackLocation {
                    pack_id,
                    offset: offset as u64,
                    length: length as u64,
                },
            );
        }
        Ok(result)
    }

    pub fn file_chunks(&self, file_id: &Hash) -> Result<Vec<Hash>> {
        let mut statement = self
            .conn
            .prepare("SELECT chunk_hash FROM file_chunks WHERE file_id = ?1 ORDER BY ordinal")?;
        let rows = statement
            .query_map(params![&file_id[..]], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|bytes| {
                bytes
                    .try_into()
                    .map_err(|_| Error::Config("chunk hash with wrong length in SQL".to_string()))
            })
            .collect()
    }

    /// Choose a cached-delta base by chunk-hash containment. Only files whose
    /// size fits the configured window are considered; the target itself is excluded.
    pub fn find_delta_base(
        &self,
        target_id: &Hash,
        target_chunks: &[Hash],
        target_size: u64,
        min_similarity: f64,
        min_size: u64,
        max_size: u64,
    ) -> Result<Option<DeltaBase>> {
        if target_chunks.is_empty() {
            return Ok(None);
        }
        self.conn.execute(
            "CREATE TEMP TABLE IF NOT EXISTS delta_target_chunks(hash BLOB PRIMARY KEY)",
            [],
        )?;
        self.conn.execute("DELETE FROM delta_target_chunks", [])?;
        {
            let mut insert = self
                .conn
                .prepare("INSERT OR IGNORE INTO delta_target_chunks(hash) VALUES (?1)")?;
            for hash in target_chunks {
                insert.execute(params![&hash[..]])?;
            }
        }

        let target_count = i64::try_from(target_chunks.len())
            .map_err(|_| Error::Config("too many chunks for delta base search".to_string()))?;
        let target_size = i64::try_from(target_size)
            .map_err(|_| Error::Config("file is too large for delta base search".to_string()))?;

        let mut statement = self.conn.prepare(
            "SELECT f.id, f.size, f.chunk_count, COUNT(*) AS shared
             FROM files f
             JOIN file_chunks fc ON fc.file_id = f.id
             JOIN delta_target_chunks t ON t.hash = fc.chunk_hash
             WHERE f.id <> ?1
               AND f.size >= ?2 AND f.size <= ?3
             GROUP BY f.id
             HAVING 1.0 * COUNT(*) / MIN(f.chunk_count, ?4) >= ?5
             ORDER BY 1.0 * COUNT(*) / MIN(f.chunk_count, ?4) DESC,
                      ABS(f.size - ?6) ASC, f.id ASC
             LIMIT 1",
        )?;
        let row = statement
            .query_row(
                params![
                    &target_id[..],
                    min_size as i64,
                    max_size as i64,
                    target_count,
                    min_similarity,
                    target_size,
                ],
                |row| {
                    Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, size, chunk_count, shared)) = row else {
            return Ok(None);
        };
        Ok(Some(DeltaBase {
            id: blob_hash(id, "delta base id")?,
            size: size as u64,
            chunk_count: chunk_count as usize,
            shared: shared as usize,
        }))
    }

    pub fn delta_exists(&self, base: &Hash, target: &Hash) -> Result<bool> {
        let mut statement = self
            .conn
            .prepare("SELECT 1 FROM deltas WHERE base_id = ?1 AND target_id = ?2 LIMIT 1")?;
        Ok(statement
            .query_row(params![&base[..], &target[..]], |_| Ok(()))
            .optional()?
            .is_some())
    }

    pub fn delta_stats(&self) -> Result<(usize, u64)> {
        let mut statement = self
            .conn
            .prepare("SELECT COUNT(*), COALESCE(SUM(stored_len), 0) FROM deltas")?;
        let row =
            statement.query_row([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
        Ok((row.0 as usize, row.1 as u64))
    }

    pub fn commit_ids(&self) -> Result<Vec<Hash>> {
        let mut statement = self
            .conn
            .prepare("SELECT id FROM commits ORDER BY created_at, id")?;
        let rows = statement
            .query_map([], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|bytes| {
                bytes
                    .try_into()
                    .map_err(|_| Error::Config("commit id with wrong length in SQL".to_string()))
            })
            .collect()
    }

    pub fn list_refs(&self, prefix: &str) -> Result<Vec<(String, Hash)>> {
        let mut statement = self
            .conn
            .prepare("SELECT name, commit_id FROM refs WHERE name LIKE ?1 ORDER BY name")?;
        let pattern = format!("{prefix}%");
        let rows = statement
            .query_map(params![pattern], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(name, bytes)| {
                let commit = bytes
                    .try_into()
                    .map_err(|_| Error::Config("commit id with wrong length in SQL".to_string()))?;
                Ok((name, commit))
            })
            .collect()
    }

    pub fn git_tag(&self, name: &str) -> Result<Option<GitTagRow>> {
        let mut statement = self.conn.prepare(
            "SELECT name, annotated, tagger_name, tagger_email, tagger_time, message
             FROM git_tags WHERE name = ?1",
        )?;
        Ok(statement
            .query_row(params![name], |row| {
                Ok(GitTagRow {
                    name: row.get(0)?,
                    annotated: row.get(1)?,
                    tagger_name: row.get(2)?,
                    tagger_email: row.get(3)?,
                    tagger_time: row.get(4)?,
                    message: row.get(5)?,
                })
            })
            .optional()?)
    }

    pub fn list_git_tags(&self) -> Result<Vec<GitTagRow>> {
        let mut statement = self.conn.prepare(
            "SELECT name, annotated, tagger_name, tagger_email, tagger_time, message
             FROM git_tags ORDER BY name",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(GitTagRow {
                name: row.get(0)?,
                annotated: row.get(1)?,
                tagger_name: row.get(2)?,
                tagger_email: row.get(3)?,
                tagger_time: row.get(4)?,
                message: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn pack_location(&self, hash: &Hash) -> Result<Option<PackLocation>> {
        let mut statement = self
            .conn
            .prepare("SELECT pack_id, offset, length FROM pack_chunks WHERE chunk_hash = ?1")?;
        let row = statement
            .query_row(params![&hash[..]], |row| {
                let pack_bytes: Vec<u8> = row.get(0)?;
                let offset: i64 = row.get(1)?;
                let length: i64 = row.get(2)?;
                Ok((pack_bytes, offset, length))
            })
            .optional()?;
        match row {
            None => Ok(None),
            Some((pack_bytes, offset, length)) => {
                let pack_id = pack_bytes
                    .try_into()
                    .map_err(|_| Error::Config("pack id with wrong length in SQL".to_string()))?;
                Ok(Some(PackLocation {
                    pack_id,
                    offset: offset as u64,
                    length: length as u64,
                }))
            }
        }
    }

    pub fn merge_state(&self) -> Result<Option<MergeState>> {
        let mut statement = self.conn.prepare(
            "SELECT ours, theirs, base, message, created_at FROM merge_state WHERE id = 1",
        )?;
        let row = statement
            .query_row([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .optional()?;
        let Some((ours, theirs, base, message, created_at)) = row else {
            return Ok(None);
        };
        Ok(Some(MergeState {
            ours: blob_hash(ours, "merge ours")?,
            theirs: blob_hash(theirs, "merge theirs")?,
            base: blob_hash(base, "merge base")?,
            message,
            created_at,
        }))
    }

    pub fn merge_conflicts(&self) -> Result<Vec<(RawPath, String)>> {
        let mut statement = self
            .conn
            .prepare("SELECT path, reason FROM merge_conflicts ORDER BY path")?;
        let rows = statement
            .query_map([], |row| {
                Ok((entry_path(row, 0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Side: 0 = merge base, 1 = ours, 2 = theirs.
    pub fn merge_entry(&self, path: &RawPath, side: u8) -> Result<Option<EntryRow>> {
        let rows = self.query_entries(
            "SELECT path, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
             FROM merge_entries WHERE path = ?1 AND side = ?2",
            params![path.as_bytes(), side as i64],
        )?;
        Ok(rows.into_iter().next())
    }
}

pub fn insert_pack(
    conn: &Connection,
    id: &Hash,
    path: &str,
    chunk_count: usize,
    total_bytes: u64,
) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO packs(id, path, chunk_count, total_bytes, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            &id[..],
            path,
            chunk_count as i64,
            total_bytes as i64,
            now_secs()
        ],
    )?;
    Ok(())
}

pub fn link_pack_chunk(
    conn: &Connection,
    hash: &Hash,
    pack_id: &Hash,
    offset: u64,
    length: u64,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO pack_chunks(chunk_hash, pack_id, offset, length)
         VALUES (?1, ?2, ?3, ?4)",
        params![&hash[..], &pack_id[..], offset as i64, length as i64],
    )?;
    Ok(())
}

pub fn insert_chunk(
    conn: &Connection,
    hash: &Hash,
    raw_len: u64,
    stored_len: u64,
    codec: &str,
) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO chunks(hash, raw_len, stored_len, codec, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            &hash[..],
            raw_len as i64,
            stored_len as i64,
            codec,
            now_secs()
        ],
    )?;
    Ok(())
}

/// A chunk was rewritten from its source bytes: refresh its accounting and
/// drop the stale pack index entry so future reads use the healed loose object.
pub fn mark_chunk_repaired(conn: &Connection, hash: &Hash, stored_len: u64) -> Result<()> {
    conn.execute(
        "UPDATE chunks SET stored_len = ?2 WHERE hash = ?1",
        params![&hash[..], stored_len as i64],
    )?;
    conn.execute(
        "DELETE FROM pack_chunks WHERE chunk_hash = ?1",
        params![&hash[..]],
    )?;
    Ok(())
}

pub fn insert_file(conn: &Connection, id: &Hash, size: u64, chunk_count: usize) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO files(id, size, chunk_count, created_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![&id[..], size as i64, chunk_count as i64, now_secs()],
    )?;
    Ok(())
}

pub fn insert_delta(
    conn: &Connection,
    base: &Hash,
    target: &Hash,
    raw_len: u64,
    stored_len: u64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO deltas(base_id, target_id, raw_len, stored_len, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(base_id, target_id) DO UPDATE SET
             raw_len = excluded.raw_len,
             stored_len = excluded.stored_len,
             created_at = excluded.created_at",
        params![
            &base[..],
            &target[..],
            raw_len as i64,
            stored_len as i64,
            now_secs()
        ],
    )?;
    Ok(())
}

pub fn link_file_chunk(
    conn: &Connection,
    file_id: &Hash,
    ordinal: usize,
    chunk_hash: &Hash,
) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO file_chunks(file_id, ordinal, chunk_hash)
         VALUES (?1, ?2, ?3)",
        params![&file_id[..], ordinal as i64, &chunk_hash[..]],
    )?;
    Ok(())
}

pub fn upsert_entry(
    conn: &Connection,
    path: &RawPath,
    file_id: Option<&Hash>,
    meta: &FileMeta,
) -> Result<()> {
    let file_blob = file_id.map(|hash| &hash[..]);
    conn.execute(
        "INSERT INTO entries(
             path, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, ?11)
         ON CONFLICT(path) DO UPDATE SET
             file_id = excluded.file_id,
             kind = excluded.kind,
             mode = excluded.mode,
             uid = excluded.uid,
             gid = excluded.gid,
             mtime_ns = excluded.mtime_ns,
             size = excluded.size,
             symlink_target = excluded.symlink_target,
             xattrs = excluded.xattrs,
             gitlink_sha = NULL,
             updated_at = excluded.updated_at",
        params![
            path.as_bytes(),
            file_blob,
            meta.kind.as_str(),
            meta.mode as i64,
            meta.uid,
            meta.gid,
            meta.mtime_ns,
            meta.size as i64,
            meta.symlink_target.as_deref(),
            meta.xattrs.as_deref(),
            now_secs()
        ],
    )?;
    Ok(())
}

pub fn upsert_git_mapping(
    conn: &Connection,
    kind: &str,
    volt_id: &Hash,
    sha: &[u8; 20],
    context: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO git_sha_map(kind, volt_id, git_sha, context, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(kind, volt_id, context) DO UPDATE SET
             git_sha = excluded.git_sha,
             created_at = excluded.created_at",
        params![kind, &volt_id[..], &sha[..], context, now_secs()],
    )?;
    Ok(())
}

pub fn insert_tree(conn: &Connection, id: &Hash, entries: &[EntryRow]) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO trees(id, created_at) VALUES (?1, ?2)",
        params![&id[..], now_secs()],
    )?;
    for entry in entries {
        conn.execute(
            "INSERT OR REPLACE INTO tree_entries(
                 tree_id, path, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                &id[..],
                entry.path.as_bytes(),
                entry.file_id.as_deref(),
                entry.kind,
                entry.mode as i64,
                entry.uid,
                entry.gid,
                entry.mtime_ns,
                entry.size as i64,
                entry.symlink_target.as_deref(),
                entry.xattrs.as_deref(),
                entry.gitlink_sha.as_ref().map(|sha| sha.as_slice())
            ],
        )?;
    }
    Ok(())
}

pub fn insert_commit(conn: &Connection, commit: &CommitRow) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO commits(id, parent, tree_id, message, author, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            &commit.id[..],
            commit.parent.as_ref().map(|hash| &hash[..]),
            &commit.tree_id[..],
            commit.message,
            commit.author,
            commit.created_at
        ],
    )?;
    let parents: Vec<&Hash> = if commit.parents.is_empty() {
        commit.parent.as_ref().into_iter().collect()
    } else {
        commit.parents.iter().collect()
    };
    for (ordinal, parent) in parents.into_iter().enumerate() {
        conn.execute(
            "INSERT OR REPLACE INTO commit_parents(commit_id, ordinal, parent)
             VALUES (?1, ?2, ?3)",
            params![&commit.id[..], ordinal as i64, &parent[..]],
        )?;
    }
    Ok(())
}

pub fn set_ref(conn: &Connection, name: &str, commit: &Hash) -> Result<()> {
    conn.execute(
        "INSERT INTO refs(name, commit_id) VALUES (?1, ?2)
         ON CONFLICT(name) DO UPDATE SET commit_id = excluded.commit_id",
        params![name, &commit[..]],
    )?;
    Ok(())
}

pub fn upsert_git_tag(conn: &Connection, tag: &GitTagRow) -> Result<()> {
    conn.execute(
        "INSERT INTO git_tags(name, annotated, tagger_name, tagger_email, tagger_time, message)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(name) DO UPDATE SET
             annotated = excluded.annotated,
             tagger_name = excluded.tagger_name,
             tagger_email = excluded.tagger_email,
             tagger_time = excluded.tagger_time,
             message = excluded.message",
        params![
            tag.name,
            tag.annotated,
            tag.tagger_name,
            tag.tagger_email,
            tag.tagger_time,
            tag.message
        ],
    )?;
    Ok(())
}

pub fn delete_entry(conn: &Connection, path: &RawPath) -> Result<()> {
    conn.execute(
        "DELETE FROM entries WHERE path = ?1",
        params![path.as_bytes()],
    )?;
    Ok(())
}

pub fn delete_ref(conn: &Connection, name: &str) -> Result<()> {
    conn.execute("DELETE FROM refs WHERE name = ?1", params![name])?;
    Ok(())
}

pub fn delete_git_tag(conn: &Connection, name: &str) -> Result<()> {
    conn.execute("DELETE FROM git_tags WHERE name = ?1", params![name])?;
    Ok(())
}

pub fn insert_merge_state(conn: &Connection, state: &MergeState) -> Result<()> {
    conn.execute(
        "INSERT INTO merge_state(id, ours, theirs, base, message, created_at)
         VALUES (1, ?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET
             ours = excluded.ours,
             theirs = excluded.theirs,
             base = excluded.base,
             message = excluded.message,
             created_at = excluded.created_at",
        params![
            &state.ours[..],
            &state.theirs[..],
            &state.base[..],
            state.message,
            state.created_at
        ],
    )?;
    Ok(())
}

pub fn insert_merge_conflict(conn: &Connection, path: &RawPath, reason: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO merge_conflicts(path, reason) VALUES (?1, ?2)
         ON CONFLICT(path) DO UPDATE SET reason = excluded.reason",
        params![path.as_bytes(), reason],
    )?;
    Ok(())
}

/// Side: 0 = merge base, 1 = ours, 2 = theirs.
pub fn insert_merge_entry(
    conn: &Connection,
    path: &RawPath,
    side: u8,
    entry: &EntryRow,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO merge_entries(
             path, side, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            path.as_bytes(),
            side as i64,
            entry.file_id.as_deref(),
            entry.kind,
            entry.mode as i64,
            entry.uid,
            entry.gid,
            entry.mtime_ns,
            entry.size as i64,
            entry.symlink_target.as_deref(),
            entry.xattrs.as_deref(),
            entry.gitlink_sha.as_ref().map(|sha| sha.as_slice())
        ],
    )?;
    Ok(())
}

pub fn delete_merge_conflict(conn: &Connection, path: &RawPath) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM merge_conflicts WHERE path = ?1",
        params![path.as_bytes()],
    )?)
}

pub fn delete_merge_entries(conn: &Connection, path: &RawPath) -> Result<()> {
    conn.execute(
        "DELETE FROM merge_entries WHERE path = ?1",
        params![path.as_bytes()],
    )?;
    Ok(())
}

pub fn clear_merge(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM merge_entries", [])?;
    conn.execute("DELETE FROM merge_conflicts", [])?;
    conn.execute("DELETE FROM merge_state", [])?;
    Ok(())
}

/// Restore a committed row verbatim, including fields not present in live `FileMeta`.
pub fn upsert_entry_row(conn: &Connection, entry: &EntryRow) -> Result<()> {
    conn.execute(
        "INSERT INTO entries(
             path, file_id, kind, mode, uid, gid, mtime_ns, size, symlink_target, xattrs, gitlink_sha, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(path) DO UPDATE SET
             file_id = excluded.file_id,
             kind = excluded.kind,
             mode = excluded.mode,
             uid = excluded.uid,
             gid = excluded.gid,
             mtime_ns = excluded.mtime_ns,
             size = excluded.size,
             symlink_target = excluded.symlink_target,
             xattrs = excluded.xattrs,
             gitlink_sha = excluded.gitlink_sha,
             updated_at = excluded.updated_at",
        params![
            entry.path.as_bytes(),
            entry.file_id.as_deref(),
            entry.kind,
            entry.mode as i64,
            entry.uid,
            entry.gid,
            entry.mtime_ns,
            entry.size as i64,
            entry.symlink_target.as_deref(),
            entry.xattrs.as_deref(),
            entry.gitlink_sha.as_ref().map(|sha| sha.as_slice()),
            now_secs()
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::metadata::Kind;

    fn file_meta() -> FileMeta {
        FileMeta {
            kind: Kind::File,
            mode: 0o100644,
            uid: None,
            gid: None,
            mtime_ns: 0,
            size: 0,
            symlink_target: None,
            xattrs: None,
        }
    }

    #[test]
    fn migrates_legacy_text_paths_to_blob() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta.sqlite3");
        {
            let db = Db::open(&path).unwrap();
            db.conn
                .execute_batch(
                    "DROP INDEX IF EXISTS entries_by_file;
                     ALTER TABLE entries RENAME TO entries_blob;
                     CREATE TABLE entries (
                         path TEXT PRIMARY KEY,
                         file_id BLOB REFERENCES files(id),
                         kind TEXT NOT NULL,
                         mode INTEGER NOT NULL,
                         uid INTEGER,
                         gid INTEGER,
                         mtime_ns INTEGER NOT NULL,
                         size INTEGER NOT NULL,
                         symlink_target TEXT,
                         xattrs BLOB,
                         gitlink_sha BLOB,
                         updated_at INTEGER NOT NULL
                     );
                     INSERT INTO entries SELECT * FROM entries_blob;
                     DROP TABLE entries_blob;
                     CREATE INDEX IF NOT EXISTS entries_by_file ON entries(file_id);
                     INSERT INTO entries(
                         path, file_id, kind, mode, uid, gid, mtime_ns, size,
                         symlink_target, xattrs, gitlink_sha, updated_at
                     ) VALUES ('caf\u{00e9}.txt', NULL, 'file', 33188, NULL, NULL, 0, 3, NULL, NULL, NULL, 0);",
                )
                .unwrap();
        }

        let db = Db::open(&path).unwrap();
        let declaration: String = db
            .conn
            .query_row(
                "SELECT type FROM pragma_table_info('entries') WHERE name = 'path'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(declaration, "BLOB");

        let entries = db.list_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "café.txt");
        assert_eq!(entries[0].path.as_bytes(), "café.txt".as_bytes());
    }

    #[test]
    fn blob_paths_keep_non_utf8_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open(&dir.path().join("meta.sqlite3")).unwrap();
        let path = RawPath::from_bytes(b"caf\xe9.txt".to_vec()).unwrap();
        db.transaction(|conn| upsert_entry(conn, &path, None, &file_meta()))
            .unwrap();

        let entries = db.list_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path.as_bytes(), b"caf\xe9.txt");
    }
}
