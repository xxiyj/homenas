CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
  );
CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK(role IN ('owner','member')),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
  );
CREATE TABLE roots (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
  );
CREATE TABLE root_permissions (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    can_write INTEGER NOT NULL DEFAULT 0,
    can_delete INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(user_id, root_id)
  );
CREATE TABLE sessions (
    token_hash TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
  );
CREATE TABLE photos (
    root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    relative_path TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime_ms INTEGER NOT NULL,
    width INTEGER,
    height INTEGER,
    taken_at TEXT,
    time_version INTEGER NOT NULL DEFAULT 0, time_source TEXT,
    PRIMARY KEY(root_id, relative_path)
  );
CREATE TABLE favorites (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    root_id INTEGER NOT NULL,
    relative_path TEXT NOT NULL,
    PRIMARY KEY(user_id, root_id, relative_path),
    FOREIGN KEY(root_id, relative_path) REFERENCES photos(root_id, relative_path) ON DELETE CASCADE
  );
CREATE TABLE albums (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
  );
CREATE TABLE album_photos (
    album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    root_id INTEGER NOT NULL,
    relative_path TEXT NOT NULL,
    PRIMARY KEY(album_id, root_id, relative_path),
    FOREIGN KEY(root_id, relative_path) REFERENCES photos(root_id, relative_path) ON DELETE CASCADE
  );
CREATE TABLE shares (
    token_hash TEXT PRIMARY KEY,
    root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    relative_path TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    created_by INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
  );
CREATE TABLE file_names(root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE, relative_path TEXT NOT NULL, name TEXT NOT NULL, name_fold TEXT NOT NULL, type TEXT NOT NULL, size INTEGER, generation TEXT, PRIMARY KEY(root_id,relative_path));
CREATE TABLE data_revision(id INTEGER PRIMARY KEY,version INTEGER NOT NULL);
CREATE TABLE photo_locations (
        root_id INTEGER NOT NULL,
        relative_path TEXT NOT NULL,
        latitude REAL NOT NULL,
        longitude REAL NOT NULL,
        altitude REAL,
        source TEXT NOT NULL DEFAULT 'exif',
        PRIMARY KEY(root_id, relative_path),
        FOREIGN KEY(root_id, relative_path) REFERENCES photos(root_id, relative_path) ON DELETE CASCADE
      );
CREATE TABLE photo_ai_runs (
        root_id INTEGER NOT NULL,
        relative_path TEXT NOT NULL,
        model_version TEXT NOT NULL,
        status TEXT NOT NULL CHECK(status IN ('queued','running','complete','failed','disabled')),
        error TEXT,
        started_at TEXT,
        finished_at TEXT,
        updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
        PRIMARY KEY(root_id, relative_path),
        FOREIGN KEY(root_id, relative_path) REFERENCES photos(root_id, relative_path) ON DELETE CASCADE
      );
CREATE TABLE ai_people (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        cover_root_id INTEGER,
        cover_relative_path TEXT,
        created_by INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
      );
CREATE TABLE photo_faces (
        id INTEGER PRIMARY KEY,
        root_id INTEGER NOT NULL,
        relative_path TEXT NOT NULL,
        person_id INTEGER REFERENCES ai_people(id) ON DELETE SET NULL,
        left REAL NOT NULL,
        top REAL NOT NULL,
        width REAL NOT NULL,
        height REAL NOT NULL,
        confidence REAL NOT NULL,
        embedding BLOB,
        quality REAL NOT NULL DEFAULT 1,
        assignment_source TEXT NOT NULL DEFAULT 'ai',
        FOREIGN KEY(root_id, relative_path) REFERENCES photos(root_id, relative_path) ON DELETE CASCADE
      );
CREATE TABLE photo_labels (
        root_id INTEGER NOT NULL,
        relative_path TEXT NOT NULL,
        label TEXT NOT NULL,
        confidence REAL,
        source TEXT NOT NULL DEFAULT 'ai',
        PRIMARY KEY(root_id, relative_path, label, source),
        FOREIGN KEY(root_id, relative_path) REFERENCES photos(root_id, relative_path) ON DELETE CASCADE
      );
CREATE TABLE photo_text (
        root_id INTEGER NOT NULL,
        relative_path TEXT NOT NULL,
        text TEXT NOT NULL DEFAULT '',
        blocks_json TEXT NOT NULL DEFAULT '[]',
        PRIMARY KEY(root_id, relative_path),
        FOREIGN KEY(root_id, relative_path) REFERENCES photos(root_id, relative_path) ON DELETE CASCADE
      );
CREATE VIRTUAL TABLE photo_text_fts USING fts5(
        text, root_id UNINDEXED, relative_path UNINDEXED,
        tokenize='unicode61'
      );
CREATE TABLE smart_albums (
        id INTEGER PRIMARY KEY,
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        query_json TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
        updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
      );
CREATE TABLE account_identities (
      user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
      uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16))))
    );
CREATE INDEX photos_taken_idx ON photos(taken_at DESC);
CREATE INDEX photos_root_time_path ON photos(root_id,taken_at DESC,relative_path);
CREATE INDEX photos_time_path_root ON photos(taken_at DESC,relative_path,root_id);
CREATE INDEX file_names_root ON file_names(root_id);
CREATE INDEX photo_locations_lat_lng ON photo_locations(latitude, longitude);
CREATE INDEX photo_faces_photo ON photo_faces(root_id, relative_path);
CREATE INDEX photo_faces_person ON photo_faces(person_id);
CREATE INDEX photo_labels_label ON photo_labels(label);
CREATE INDEX smart_albums_user ON smart_albums(user_id, name);
CREATE INDEX favorites_photo ON favorites(root_id,relative_path);
CREATE INDEX album_photos_photo ON album_photos(root_id,relative_path);
CREATE TRIGGER revision_photos_INSERT AFTER INSERT ON photos BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photos_UPDATE AFTER UPDATE ON photos BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photos_DELETE AFTER DELETE ON photos BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_favorites_INSERT AFTER INSERT ON favorites BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_favorites_UPDATE AFTER UPDATE ON favorites BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_favorites_DELETE AFTER DELETE ON favorites BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_albums_INSERT AFTER INSERT ON albums BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_albums_UPDATE AFTER UPDATE ON albums BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_albums_DELETE AFTER DELETE ON albums BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_album_photos_INSERT AFTER INSERT ON album_photos BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_album_photos_UPDATE AFTER UPDATE ON album_photos BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_album_photos_DELETE AFTER DELETE ON album_photos BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_roots_INSERT AFTER INSERT ON roots BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_roots_UPDATE AFTER UPDATE ON roots BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_roots_DELETE AFTER DELETE ON roots BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_root_permissions_INSERT AFTER INSERT ON root_permissions BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_root_permissions_UPDATE AFTER UPDATE ON root_permissions BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_root_permissions_DELETE AFTER DELETE ON root_permissions BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_users_INSERT AFTER INSERT ON users BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_users_UPDATE AFTER UPDATE ON users BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_users_DELETE AFTER DELETE ON users BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_locations_INSERT AFTER INSERT ON photo_locations BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_locations_UPDATE AFTER UPDATE ON photo_locations BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_locations_DELETE AFTER DELETE ON photo_locations BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_ai_runs_INSERT AFTER INSERT ON photo_ai_runs BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_ai_runs_UPDATE AFTER UPDATE ON photo_ai_runs BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_ai_runs_DELETE AFTER DELETE ON photo_ai_runs BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_ai_people_INSERT AFTER INSERT ON ai_people BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_ai_people_UPDATE AFTER UPDATE ON ai_people BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_ai_people_DELETE AFTER DELETE ON ai_people BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_faces_INSERT AFTER INSERT ON photo_faces BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_faces_UPDATE AFTER UPDATE ON photo_faces BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_faces_DELETE AFTER DELETE ON photo_faces BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_labels_INSERT AFTER INSERT ON photo_labels BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_labels_UPDATE AFTER UPDATE ON photo_labels BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_labels_DELETE AFTER DELETE ON photo_labels BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_text_INSERT AFTER INSERT ON photo_text BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_text_UPDATE AFTER UPDATE ON photo_text BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_photo_text_DELETE AFTER DELETE ON photo_text BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_smart_albums_INSERT AFTER INSERT ON smart_albums BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_smart_albums_UPDATE AFTER UPDATE ON smart_albums BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER revision_smart_albums_DELETE AFTER DELETE ON smart_albums BEGIN UPDATE data_revision SET version=version+1 WHERE id=1; END;
CREATE TRIGGER users_identity AFTER INSERT ON users BEGIN
      INSERT INTO account_identities(user_id) VALUES(NEW.id);
    END;
