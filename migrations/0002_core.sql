CREATE TABLE sessions (
    token_hash BLOB    PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
);

CREATE TABLE files (
    id          INTEGER PRIMARY KEY,
    owner_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    parent_id   INTEGER REFERENCES files(id) ON DELETE CASCADE,
    name        TEXT    NOT NULL,
    is_dir      INTEGER NOT NULL,
    size        INTEGER NOT NULL DEFAULT 0,
    mime        TEXT    NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL DEFAULT (unixepoch()),
    modified_at INTEGER NOT NULL DEFAULT (unixepoch()),
    -- Set on the trashed item and all its descendants (same value), NULL otherwise.
    trashed_at  INTEGER
);
CREATE UNIQUE INDEX files_unique_name
    ON files (owner_id, ifnull(parent_id, 0), name COLLATE NOCASE) WHERE trashed_at IS NULL;
CREATE INDEX files_parent ON files (parent_id);
CREATE INDEX files_owner ON files (owner_id, trashed_at);

CREATE TABLE uploads (
    id         TEXT    PRIMARY KEY,
    owner_id   INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    parent_id  INTEGER REFERENCES files(id) ON DELETE CASCADE,
    name       TEXT    NOT NULL,
    size       INTEGER NOT NULL,
    received   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE share_links (
    id            INTEGER PRIMARY KEY,
    token         TEXT    NOT NULL UNIQUE,
    file_id       INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    password_hash TEXT,
    expires_at    INTEGER,
    created_at    INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE user_shares (
    file_id    INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (file_id, user_id)
);
CREATE INDEX user_shares_user ON user_shares (user_id);
