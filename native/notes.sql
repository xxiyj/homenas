CREATE TABLE vault_meta(key TEXT PRIMARY KEY,value BLOB NOT NULL);
CREATE TABLE notes(id TEXT PRIMARY KEY,owner_uuid TEXT NOT NULL,payload BLOB NOT NULL,
        version INTEGER NOT NULL DEFAULT 1,created_at TEXT NOT NULL,updated_at TEXT NOT NULL);
CREATE TABLE images(id TEXT PRIMARY KEY,note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
        payload BLOB NOT NULL,created_at INTEGER NOT NULL);
CREATE INDEX notes_owner_time ON notes(owner_uuid,updated_at DESC,id);
CREATE INDEX images_note ON images(note_id);
CREATE TABLE attachments(id TEXT PRIMARY KEY,note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
        name TEXT NOT NULL,mime TEXT NOT NULL,payload BLOB NOT NULL,created_at INTEGER NOT NULL);
CREATE INDEX attachments_note ON attachments(note_id);
CREATE TABLE note_categories(id TEXT PRIMARY KEY,owner_uuid TEXT NOT NULL,payload BLOB NOT NULL,created_at TEXT NOT NULL,UNIQUE(owner_uuid,id));
CREATE INDEX note_categories_owner ON note_categories(owner_uuid);
PRAGMA user_version=3;
