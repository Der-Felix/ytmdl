-- What changed in the library, for clients that keep a copy of it
-- (GET /api/v1/library/changes).
--
-- An entry only says "look at this artist, release or track again". It has no
-- content, and a missing artist, release or track means it was deleted. Entries
-- are only ever added, never changed, so writers do not wait for each other.
-- The server reduces them to the last one of each kind and id, and drops what
-- is older than 90 days. The first copy is read from the tables themselves, so
-- the list starts empty.
--
-- Entries are numbered with the id of the transaction that wrote them. Readers
-- stop before the oldest transaction that is still running, so an entry can
-- never appear behind a place that has been read already.
CREATE TABLE library_changes (
    xid        BIGINT      NOT NULL,
    kind       SMALLINT    NOT NULL, -- 1 artist, 2 release, 3 track
    id         TEXT        NOT NULL,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (xid, kind, id)
);

CREATE TABLE library_sync_state (
    only_row      BOOLEAN PRIMARY KEY DEFAULT true CHECK (only_row),
    -- Added to every transaction id, so that the numbers keep growing after the
    -- database was restored into a new server, where the ids start over.
    xid_offset    BIGINT NOT NULL DEFAULT 0,
    -- The highest number a client was told.
    horizon       BIGINT NOT NULL DEFAULT 0,
    -- Entries below this number are gone.
    purged_before BIGINT NOT NULL DEFAULT 0,
    -- Counts the answers. See library_sync_starts.
    mark          BIGINT NOT NULL DEFAULT 0
);
INSERT INTO library_sync_state DEFAULT VALUES;

-- One row per start of the server, with the number of answers given before. A
-- client that got its place from an answer this database does not know has seen
-- changes that a restored backup has taken back, and must start over.
CREATE TABLE library_sync_starts (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    token      TEXT        NOT NULL UNIQUE DEFAULT replace(gen_random_uuid()::text, '-', ''),
    mark       BIGINT      NOT NULL DEFAULT 0,
    started_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO library_sync_starts DEFAULT VALUES;

CREATE FUNCTION note_library_change(changed_kind INTEGER, changed_id TEXT) RETURNS void AS $$
    INSERT INTO library_changes (xid, kind, id)
    SELECT pg_current_xact_id()::text::bigint + xid_offset, changed_kind, changed_id FROM library_sync_state
    WHERE changed_id IS NOT NULL
    ON CONFLICT DO NOTHING
$$ LANGUAGE sql;

CREATE FUNCTION note_artist_change() RETURNS trigger AS $$
BEGIN
    PERFORM note_library_change(1, COALESCE(NEW.id, OLD.id));
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE FUNCTION note_release_change() RETURNS trigger AS $$
BEGIN
    PERFORM note_library_change(2, COALESCE(NEW.id, OLD.id));
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE FUNCTION note_track_change() RETURNS trigger AS $$
BEGIN
    PERFORM note_library_change(3, COALESCE(NEW.id, OLD.id));
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

-- For track_overrides and files.
CREATE FUNCTION note_track_detail_change() RETURNS trigger AS $$
BEGIN
    IF TG_OP <> 'INSERT' THEN
        PERFORM note_library_change(3, OLD.track_id);
    END IF;
    IF TG_OP <> 'DELETE' THEN
        PERFORM note_library_change(3, NEW.track_id);
    END IF;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

-- For library_covers, whose hash is part of an artist and a release.
CREATE FUNCTION note_cover_change() RETURNS trigger AS $$
BEGIN
    PERFORM note_library_change(CASE COALESCE(NEW.kind, OLD.kind) WHEN 'artists' THEN 1 ELSE 2 END,
                                COALESCE(NEW.entity_id, OLD.entity_id));
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER note_artist AFTER INSERT OR DELETE ON artists FOR EACH ROW EXECUTE FUNCTION note_artist_change();
CREATE TRIGGER note_changed_artist AFTER UPDATE ON artists FOR EACH ROW
    WHEN ((OLD.name, OLD.genres_json, OLD.created_at) IS DISTINCT FROM (NEW.name, NEW.genres_json, NEW.created_at))
    EXECUTE FUNCTION note_artist_change();
CREATE TRIGGER note_release AFTER INSERT OR DELETE ON releases FOR EACH ROW EXECUTE FUNCTION note_release_change();
CREATE TRIGGER note_changed_release AFTER UPDATE ON releases FOR EACH ROW
    WHEN ((OLD.title, OLD.album_artist, OLD.artist_id, OLD.release_type, OLD.year, OLD.created_at)
        IS DISTINCT FROM (NEW.title, NEW.album_artist, NEW.artist_id, NEW.release_type, NEW.year, NEW.created_at))
    EXECUTE FUNCTION note_release_change();
CREATE TRIGGER note_track AFTER INSERT OR DELETE ON tracks FOR EACH ROW EXECUTE FUNCTION note_track_change();
CREATE TRIGGER note_changed_track AFTER UPDATE ON tracks FOR EACH ROW
    WHEN ((OLD.title, OLD.artists_json, OLD.album, OLD.album_artist, OLD.release_id, OLD.artist_id, OLD.year,
           OLD.duration_ms, OLD.disc_number, OLD.track_number, OLD.lyrics_state, OLD.created_at)
        IS DISTINCT FROM (NEW.title, NEW.artists_json, NEW.album, NEW.album_artist, NEW.release_id, NEW.artist_id, NEW.year,
           NEW.duration_ms, NEW.disc_number, NEW.track_number, NEW.lyrics_state, NEW.created_at))
    EXECUTE FUNCTION note_track_change();
CREATE TRIGGER note_track_override AFTER INSERT OR UPDATE OR DELETE ON track_overrides FOR EACH ROW
    EXECUTE FUNCTION note_track_detail_change();
CREATE TRIGGER note_file AFTER INSERT OR DELETE ON files FOR EACH ROW EXECUTE FUNCTION note_track_detail_change();
CREATE TRIGGER note_changed_file AFTER UPDATE ON files FOR EACH ROW
    WHEN ((OLD.track_id, OLD.path, OLD.codec, OLD.size_bytes, OLD.duration_ms)
        IS DISTINCT FROM (NEW.track_id, NEW.path, NEW.codec, NEW.size_bytes, NEW.duration_ms))
    EXECUTE FUNCTION note_track_detail_change();
CREATE TRIGGER note_cover AFTER INSERT OR DELETE ON library_covers FOR EACH ROW EXECUTE FUNCTION note_cover_change();
CREATE TRIGGER note_changed_cover AFTER UPDATE ON library_covers FOR EACH ROW
    WHEN (OLD.hash IS DISTINCT FROM NEW.hash) EXECUTE FUNCTION note_cover_change();

-- Two releases can have the same title and artist: their tracks stay apart.
-- release_id is included as it is, so that the index alone answers.
DROP INDEX idx_track_index_album;
CREATE INDEX idx_track_index_album ON track_index
    (album_key, artist_key, COALESCE(release_id, ''), disc_number, track_number, track_id) INCLUDE (release_id);

-- The first copy reads the tracks of a release together.
CREATE INDEX idx_track_index_release_tracks ON track_index (release_id, track_id);
DROP INDEX idx_track_index_release;

-- The size of everything by an artist, read for each row of the artist list:
-- with these two the indexes alone answer it.
CREATE INDEX idx_track_index_artist_tracks ON track_index (artist_id, track_id);
DROP INDEX idx_track_index_artist;
CREATE INDEX idx_files_track_size ON files (track_id) INCLUDE (size_bytes);
DROP INDEX IF EXISTS idx_files_track;
