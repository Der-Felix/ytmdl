-- What is known about the cover of an artist or a release: the hash of the
-- image, which is part of its address, and where the image comes from. A row is
-- written when a cover is asked for the first time and removed when the cover
-- changes, so the table can always be emptied without losing anything.
CREATE TABLE library_covers (
 kind text NOT NULL CHECK (kind IN ('artists','releases')),
 entity_id text NOT NULL,
 -- The first 32 hexadecimal digits of the SHA-256 of the original image.
 hash text NOT NULL CHECK (hash ~ '^[0-9a-f]{32}$'),
 -- The image file relative to the library root; empty for an image stored in
 -- library_artwork.
 source text NOT NULL DEFAULT '',
 size_bytes bigint NOT NULL DEFAULT 0,
 mtime_ns bigint NOT NULL DEFAULT 0,
 PRIMARY KEY (kind, entity_id)
);
CREATE INDEX idx_library_covers_hash ON library_covers (hash);

-- Same clean-up as before for a deleted artist or release, now for both tables.
CREATE OR REPLACE FUNCTION remove_library_artwork() RETURNS trigger AS $$
BEGIN
 DELETE FROM library_artwork WHERE kind=TG_TABLE_NAME AND entity_id=OLD.id;
 DELETE FROM library_covers WHERE kind=TG_TABLE_NAME AND entity_id=OLD.id;
 RETURN OLD;
END;
$$ LANGUAGE plpgsql;

-- An uploaded image replaces the cover, removing it brings the old one back.
CREATE FUNCTION forget_library_cover() RETURNS trigger AS $$
BEGIN
 IF TG_OP <> 'INSERT' THEN
  DELETE FROM library_covers WHERE kind=OLD.kind AND entity_id=OLD.entity_id;
 ELSE
  DELETE FROM library_covers WHERE kind=NEW.kind AND entity_id=NEW.entity_id;
 END IF;
 RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER forget_replaced_cover AFTER INSERT OR UPDATE OR DELETE ON library_artwork FOR EACH ROW EXECUTE FUNCTION forget_library_cover();
