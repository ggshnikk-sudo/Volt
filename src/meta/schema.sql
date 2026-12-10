-- Volt metadata schema. Paths are raw bytes relative to the worktree root and
-- use '/' as the separator. BLOB storage keeps non-UTF-8 Git tree names intact.
CREATE TABLE IF NOT EXISTS state (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS chunks (
    hash       BLOB PRIMARY KEY,
    raw_len    INTEGER NOT NULL,
    stored_len INTEGER NOT NULL,
    codec      TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS files (
    id          BLOB PRIMARY KEY,
    size        INTEGER NOT NULL,
    chunk_count INTEGER NOT NULL,
    created_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS file_chunks (
    file_id    BLOB    NOT NULL REFERENCES files(id),
    ordinal    INTEGER NOT NULL,
    chunk_hash BLOB    NOT NULL REFERENCES chunks(hash),
    PRIMARY KEY (file_id, ordinal)
);

CREATE INDEX IF NOT EXISTS file_chunks_by_chunk ON file_chunks(chunk_hash);

-- VCDIFF cache: base and target are file IDs. Chunks remain the source of truth.
CREATE TABLE IF NOT EXISTS deltas (
    base_id    BLOB NOT NULL REFERENCES files(id),
    target_id  BLOB NOT NULL REFERENCES files(id),
    raw_len    INTEGER NOT NULL,
    stored_len INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (base_id, target_id)
);

CREATE TABLE IF NOT EXISTS entries (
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
    -- Git submodule (gitlink) commit SHA; set only for `kind = 'gitlink'`.
    gitlink_sha    BLOB,
    updated_at     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS entries_by_file ON entries(file_id);

-- Optional lossy Git bridge. Native Volt IDs stay the source of truth; these
-- rows only remember the SHA-1 of exported/imported Git objects. `context`
-- distinguishes subtree paths and the branch a commit was exported on.
CREATE TABLE IF NOT EXISTS git_sha_map (
    kind       TEXT NOT NULL,
    volt_id    BLOB NOT NULL,
    git_sha    BLOB NOT NULL,
    context    TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    PRIMARY KEY (kind, volt_id, context)
);

CREATE INDEX IF NOT EXISTS git_sha_map_by_git ON git_sha_map(git_sha);

-- Pack layer: one pack file holds many compressed frames; SQL is the index.
CREATE TABLE IF NOT EXISTS packs (
    id          BLOB PRIMARY KEY,
    path        TEXT NOT NULL,
    chunk_count INTEGER NOT NULL,
    total_bytes INTEGER NOT NULL,
    created_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pack_chunks (
    chunk_hash BLOB PRIMARY KEY REFERENCES chunks(hash),
    pack_id    BLOB NOT NULL REFERENCES packs(id),
    offset     INTEGER NOT NULL,
    length     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS pack_chunks_by_pack ON pack_chunks(pack_id);

-- Immutable snapshots. `entries` is the mutable index; tree_entries are commit data.
CREATE TABLE IF NOT EXISTS trees (
    id         BLOB PRIMARY KEY,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tree_entries (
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

CREATE TABLE IF NOT EXISTS commits (
    id         BLOB PRIMARY KEY,
    parent     BLOB,
    tree_id    BLOB NOT NULL REFERENCES trees(id),
    message    TEXT NOT NULL,
    author     TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

-- Extra parents for merge commits. commits.parent stays the first parent so
-- every pre-merge commit ID and reader keeps working unchanged.
CREATE TABLE IF NOT EXISTS commit_parents (
    commit_id BLOB    NOT NULL REFERENCES commits(id),
    ordinal   INTEGER NOT NULL,
    parent    BLOB    NOT NULL,
    PRIMARY KEY (commit_id, ordinal)
);

CREATE TABLE IF NOT EXISTS refs (
    name      TEXT PRIMARY KEY,
    commit_id BLOB
);

-- Annotated tag metadata imported from Git. Lightweight tags have a refs/tags
-- row but no row here; nested tags are flattened to their commit target.
CREATE TABLE IF NOT EXISTS git_tags (
    name         TEXT PRIMARY KEY,
    annotated    INTEGER NOT NULL,
    tagger_name  TEXT,
    tagger_email TEXT,
    tagger_time  INTEGER,
    message      TEXT
);

-- Merge state. SQL is the only source of truth for an in-progress merge.
CREATE TABLE IF NOT EXISTS merge_state (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    ours       BLOB NOT NULL,
    theirs     BLOB NOT NULL,
    base       BLOB NOT NULL,
    message    TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS merge_conflicts (
    path   BLOB PRIMARY KEY,
    reason TEXT NOT NULL
);

-- base=0, ours=1, theirs=2. A missing row means the path was absent on that side.
CREATE TABLE IF NOT EXISTS merge_entries (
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
