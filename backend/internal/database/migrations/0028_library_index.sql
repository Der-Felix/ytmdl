-- A narrow copy of what library lists and searches filter and sort by: one row
-- per artist, release and track, with the corrections of track_overrides
-- applied, names folded for searching and keys for sorting. Searches read only
-- these rows and fetch the complete ones for the hits they show.
--
-- Triggers keep the copy, so every writer is covered: the server, the trash,
-- and the SQL of ytmdlctl.

-- library_fold makes texts comparable for people: case, accents, typographic
-- quotes and runs of white space do not matter. Other scripts are kept.
CREATE FUNCTION library_fold(value TEXT) RETURNS TEXT AS $$
DECLARE
    -- First, because NFKD would make a blank of the acute accent.
    folded TEXT := translate(value, '`´', '''''');
BEGIN
    IF octet_length(folded) <> char_length(folded) THEN
        folded := normalize(folded, NFKD);
        folded := regexp_replace(folded, '[̀-ͯ]', '', 'g');
        folded := lower(folded COLLATE "pg_c_utf8");
        folded := translate(folded, 'øłđðı’‘ʼ‐‑‒–—−“”„«»', 'olddi''''''------"""""');
        folded := replace(replace(replace(replace(folded, 'ß', 'ss'), 'æ', 'ae'), 'œ', 'oe'), 'þ', 'th');
        folded := normalize(folded, NFC);
    ELSE
        folded := lower(folded COLLATE "C");
    END IF;
    RETURN btrim(regexp_replace(folded, '\s+', ' ', 'g'), ' ');
END;
$$ LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE;

-- library_sort_key makes the sort key of a folded name, which is compared byte
-- by byte. It drops leading punctuation and
-- one leading article, and pads numbers so that "Vol. 2" comes before
-- "Vol. 10". Digits sort before A to Z, other scripts after it. A name of
-- nothing but symbols starts with a blank and comes first.
CREATE FUNCTION library_sort_key(folded TEXT, articles TEXT) RETURNS TEXT AS $$
DECLARE
    sort_key TEXT := regexp_replace(folded COLLATE "pg_c_utf8", '^[^[:alnum:]]+', '');
BEGIN
    sort_key := regexp_replace(sort_key COLLATE "pg_c_utf8", '^(' || articles || ') [^[:alnum:]]*([[:alnum:]])', '\2');
    IF sort_key = '' THEN
        RETURN left(' ' || folded, 200);
    END IF;
    IF sort_key ~ '[0-9]' THEN
        sort_key := regexp_replace(sort_key, '([0-9]+)', '0000000000\1', 'g');
        sort_key := regexp_replace(sort_key, '0*([0-9]{10,})', '\1', 'g');
    END IF;
    RETURN left(sort_key, 200);
END;
$$ LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE;

-- The articles of the languages an artist name often begins with; titles only
-- lose the English one, because "Die" and "La" begin whole sentences.
CREATE FUNCTION library_artist_key(folded TEXT) RETURNS TEXT AS
$$ SELECT library_sort_key(folded, 'the|die|der|das|les|la|le|el') $$ LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE;

CREATE FUNCTION library_title_key(folded TEXT) RETURNS TEXT AS
$$ SELECT library_sort_key(folded, 'the') $$ LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE;

-- The search columns hold the folded names, each between a mark of its own and
-- a line break. Folded text contains neither, so one column answers "contains",
-- "starts with" and "is" for every name: tab for the title or artist name,
-- vertical tab for the album artist, form feed for the album. COLLATE "C"
-- compares bytes, whatever the locale of the database.
CREATE TABLE artist_index (
    artist_id  TEXT        PRIMARY KEY,
    sort_key   TEXT COLLATE "C" NOT NULL,
    search     TEXT COLLATE "C" NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE release_index (
    release_id   TEXT        PRIMARY KEY,
    artist_id    TEXT,
    release_type TEXT        NOT NULL,
    year         INTEGER     NOT NULL,
    title_key    TEXT COLLATE "C" NOT NULL,
    artist_key   TEXT COLLATE "C" NOT NULL,
    search       TEXT COLLATE "C" NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL
);

CREATE TABLE track_index (
    track_id     TEXT        PRIMARY KEY,
    release_id   TEXT,
    artist_id    TEXT,
    year         INTEGER     NOT NULL,
    duration_ms  BIGINT      NOT NULL,
    disc_number  INTEGER     NOT NULL,
    track_number INTEGER     NOT NULL,
    lyrics_state TEXT        NOT NULL,
    isrc         TEXT        NOT NULL,
    title_key    TEXT COLLATE "C" NOT NULL,
    artist_key   TEXT COLLATE "C" NOT NULL,
    album_key    TEXT COLLATE "C" NOT NULL,
    search       TEXT COLLATE "C" NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL
);

-- What the rows have to be. OFFSET 0 keeps PostgreSQL from folding a name again
-- for each place it is used in.
CREATE VIEW artist_index_source AS
SELECT a.id AS artist_id, library_artist_key(f.name) AS sort_key,
       E'\t' || f.name || E'\n' AS search, a.created_at
FROM artists a CROSS JOIN LATERAL (SELECT library_fold(a.name) AS name OFFSET 0) f;

CREATE VIEW release_index_source AS
SELECT r.id AS release_id, r.artist_id, r.release_type, r.year,
       library_title_key(f.title) AS title_key, library_artist_key(f.artist) AS artist_key,
       E'\t' || f.title || E'\n\v' || f.artist || E'\n' AS search, r.created_at
FROM releases r CROSS JOIN LATERAL (
    SELECT library_fold(r.title) AS title, library_fold(r.album_artist) AS artist OFFSET 0) f;

CREATE VIEW track_index_source AS
SELECT t.id AS track_id, t.release_id, t.artist_id, COALESCE(o.year, t.year) AS year, t.duration_ms,
       t.disc_number, t.track_number, t.lyrics_state, lower(t.isrc) AS isrc,
       library_title_key(f.title) AS title_key, library_artist_key(f.artist) AS artist_key,
       library_title_key(f.album) AS album_key,
       E'\t' || f.title || E'\n\v' || f.artist || E'\n\f' || f.album || E'\n' AS search,
       t.created_at
FROM tracks t LEFT JOIN track_overrides o ON o.track_id = t.id CROSS JOIN LATERAL (
    SELECT library_fold(t.title) AS title, library_fold(COALESCE(o.album_artist, t.album_artist)) AS artist,
           library_fold(COALESCE(o.album, t.album)) AS album OFFSET 0) f;

CREATE FUNCTION write_artist_index() RETURNS trigger AS $$
BEGIN
    INSERT INTO artist_index (artist_id, sort_key, search, created_at)
    SELECT artist_id, sort_key, search, created_at FROM artist_index_source WHERE artist_id = NEW.id
    ON CONFLICT (artist_id) DO UPDATE SET
        sort_key = excluded.sort_key, search = excluded.search, created_at = excluded.created_at;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE FUNCTION write_release_index() RETURNS trigger AS $$
BEGIN
    INSERT INTO release_index (release_id, artist_id, release_type, year, title_key, artist_key, search, created_at)
    SELECT release_id, artist_id, release_type, year, title_key, artist_key, search, created_at
    FROM release_index_source WHERE release_id = NEW.id
    ON CONFLICT (release_id) DO UPDATE SET
        artist_id = excluded.artist_id, release_type = excluded.release_type, year = excluded.year,
        title_key = excluded.title_key, artist_key = excluded.artist_key, search = excluded.search,
        created_at = excluded.created_at;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

-- For changes of a track and of its corrections. A correction locks the track,
-- so that of two changes at the same moment the later one sees both. Writers of
-- corrections lock the track before the correction, as deleting a track does.
CREATE FUNCTION write_track_index() RETURNS trigger AS $$
DECLARE
    changed TEXT;
BEGIN
    IF TG_TABLE_NAME = 'tracks' THEN
        changed := NEW.id;
    ELSE
        changed := CASE TG_OP WHEN 'DELETE' THEN OLD.track_id ELSE NEW.track_id END;
        PERFORM 1 FROM tracks WHERE id = changed FOR NO KEY UPDATE;
    END IF;
    INSERT INTO track_index (track_id, release_id, artist_id, year, duration_ms, disc_number, track_number,
        lyrics_state, isrc, title_key, artist_key, album_key, search, created_at)
    SELECT track_id, release_id, artist_id, year, duration_ms, disc_number, track_number,
        lyrics_state, isrc, title_key, artist_key, album_key, search, created_at
    FROM track_index_source WHERE track_id = changed
    ON CONFLICT (track_id) DO UPDATE SET
        release_id = excluded.release_id, artist_id = excluded.artist_id, year = excluded.year,
        duration_ms = excluded.duration_ms, disc_number = excluded.disc_number,
        track_number = excluded.track_number, lyrics_state = excluded.lyrics_state, isrc = excluded.isrc,
        title_key = excluded.title_key, artist_key = excluded.artist_key, album_key = excluded.album_key,
        search = excluded.search, created_at = excluded.created_at;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

INSERT INTO artist_index SELECT artist_id, sort_key, search, created_at FROM artist_index_source;
INSERT INTO release_index SELECT release_id, artist_id, release_type, year, title_key, artist_key, search, created_at
FROM release_index_source;
-- The same rows as track_index_source has, but albums and artists repeat from
-- track to track, so every name is folded only once.
WITH names AS MATERIALIZED (
    SELECT name, folded, library_artist_key(folded) AS artist_key, library_title_key(folded) AS title_key
    FROM (
        SELECT name, library_fold(name) AS folded FROM (
            SELECT album AS name FROM tracks UNION SELECT album_artist FROM tracks
            UNION SELECT album FROM track_overrides WHERE album IS NOT NULL
            UNION SELECT album_artist FROM track_overrides WHERE album_artist IS NOT NULL) n
        OFFSET 0) f
)
INSERT INTO track_index SELECT t.id, t.release_id, t.artist_id, COALESCE(o.year, t.year), t.duration_ms,
    t.disc_number, t.track_number, t.lyrics_state, lower(t.isrc),
    library_title_key(f.title), artist.artist_key, album.title_key,
    E'\t' || f.title || E'\n\v' || artist.folded || E'\n\f' || album.folded || E'\n', t.created_at
FROM tracks t LEFT JOIN track_overrides o ON o.track_id = t.id
JOIN names artist ON artist.name = COALESCE(o.album_artist, t.album_artist)
JOIN names album ON album.name = COALESCE(o.album, t.album)
CROSS JOIN LATERAL (SELECT library_fold(t.title) AS title OFFSET 0) f;

-- Added after the rows, because checking them one by one takes longer.
ALTER TABLE artist_index ADD FOREIGN KEY (artist_id) REFERENCES artists(id) ON DELETE CASCADE;
ALTER TABLE release_index ADD FOREIGN KEY (release_id) REFERENCES releases(id) ON DELETE CASCADE;
ALTER TABLE track_index ADD FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE;

CREATE TRIGGER index_new_artist AFTER INSERT ON artists FOR EACH ROW EXECUTE FUNCTION write_artist_index();
CREATE TRIGGER index_changed_artist AFTER UPDATE ON artists FOR EACH ROW
    WHEN ((OLD.name, OLD.created_at) IS DISTINCT FROM (NEW.name, NEW.created_at))
    EXECUTE FUNCTION write_artist_index();
CREATE TRIGGER index_new_release AFTER INSERT ON releases FOR EACH ROW EXECUTE FUNCTION write_release_index();
CREATE TRIGGER index_changed_release AFTER UPDATE ON releases FOR EACH ROW
    WHEN ((OLD.title, OLD.album_artist, OLD.artist_id, OLD.release_type, OLD.year, OLD.created_at)
        IS DISTINCT FROM (NEW.title, NEW.album_artist, NEW.artist_id, NEW.release_type, NEW.year, NEW.created_at))
    EXECUTE FUNCTION write_release_index();
CREATE TRIGGER index_new_track AFTER INSERT ON tracks FOR EACH ROW EXECUTE FUNCTION write_track_index();
CREATE TRIGGER index_changed_track AFTER UPDATE ON tracks FOR EACH ROW
    WHEN ((OLD.title, OLD.album, OLD.album_artist, OLD.release_id, OLD.artist_id, OLD.year, OLD.duration_ms,
           OLD.disc_number, OLD.track_number, OLD.lyrics_state, OLD.isrc, OLD.created_at)
        IS DISTINCT FROM (NEW.title, NEW.album, NEW.album_artist, NEW.release_id, NEW.artist_id, NEW.year, NEW.duration_ms,
           NEW.disc_number, NEW.track_number, NEW.lyrics_state, NEW.isrc, NEW.created_at))
    EXECUTE FUNCTION write_track_index();
CREATE TRIGGER index_corrected_track AFTER INSERT OR DELETE ON track_overrides FOR EACH ROW
    EXECUTE FUNCTION write_track_index();
CREATE TRIGGER index_changed_correction AFTER UPDATE ON track_overrides FOR EACH ROW
    WHEN ((OLD.track_id, OLD.album, OLD.album_artist, OLD.year) IS DISTINCT FROM (NEW.track_id, NEW.album, NEW.album_artist, NEW.year))
    EXECUTE FUNCTION write_track_index();

CREATE INDEX idx_artist_index_name ON artist_index (sort_key, artist_id);
CREATE INDEX idx_artist_index_recent ON artist_index (created_at, artist_id);
CREATE INDEX idx_release_index_title ON release_index (title_key, release_id);
CREATE INDEX idx_release_index_artist_key ON release_index (artist_key, title_key, release_id);
CREATE INDEX idx_release_index_year ON release_index (year, title_key, release_id);
CREATE INDEX idx_release_index_recent ON release_index (created_at, release_id);
CREATE INDEX idx_release_index_artist ON release_index (artist_id);
CREATE INDEX idx_track_index_title ON track_index (title_key, track_id);
CREATE INDEX idx_track_index_artist_key ON track_index (artist_key, title_key, track_id);
CREATE INDEX idx_track_index_album ON track_index (album_key, artist_key, disc_number, track_number, track_id);
CREATE INDEX idx_track_index_year ON track_index (year, title_key, track_id);
CREATE INDEX idx_track_index_duration ON track_index (duration_ms, title_key, track_id);
CREATE INDEX idx_track_index_recent ON track_index (created_at, track_id);
CREATE INDEX idx_track_index_artist ON track_index (artist_id);
CREATE INDEX idx_track_index_release ON track_index (release_id);
CREATE INDEX idx_track_index_isrc ON track_index (isrc) WHERE isrc <> '';

-- Trigram indexes make "contains" fast. pg_trgm belongs to every PostgreSQL
-- distribution, but a foreign server may lack it or refuse it. Then searches
-- read the narrow tables instead: slower, with the same result.
DO $$
DECLARE
    place TEXT;
BEGIN
    BEGIN
        PERFORM pg_advisory_xact_lock(hashtext('ytmdl pg_trgm'));
        CREATE EXTENSION IF NOT EXISTS pg_trgm SCHEMA public;
    EXCEPTION WHEN OTHERS THEN
        RAISE NOTICE 'pg_trgm is not available: %', SQLERRM;
    END;
    SELECT n.nspname INTO place FROM pg_extension e JOIN pg_namespace n ON n.oid = e.extnamespace WHERE e.extname = 'pg_trgm';
    IF place IS NOT NULL THEN
        BEGIN
            EXECUTE format('CREATE INDEX idx_release_index_search ON release_index USING gin (search %I.gin_trgm_ops)', place);
            EXECUTE format('CREATE INDEX idx_track_index_search ON track_index USING gin (search %I.gin_trgm_ops)', place);
        EXCEPTION WHEN insufficient_privilege OR undefined_object THEN
            RAISE NOTICE 'pg_trgm cannot be used: %', SQLERRM;
        END;
    END IF;
END;
$$;

ANALYZE artist_index;
ANALYZE release_index;
ANALYZE track_index;
