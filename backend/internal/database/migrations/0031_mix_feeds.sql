-- The personal mixes of GET /api/v1/library/mixes, computed ahead of the visit.
-- Only a cache: rows can be deleted at any time. One row per account and time
-- zone, since the mixes change with the local day and time of day.
CREATE TABLE mix_feeds (
    user_id      TEXT        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    time_zone    TEXT        NOT NULL,
    feed         TEXT,       -- JSON, NULL while the first one is requested
    slot         TEXT        NOT NULL DEFAULT '', -- local day and time of day
    -- What the feed was made from. See rust/src/auth/mixes/cache.rs.
    privacy      BIGINT      NOT NULL DEFAULT 0,
    taste        BIGINT      NOT NULL DEFAULT 0,
    library      BIGINT      NOT NULL DEFAULT 0,
    computed_at  TIMESTAMPTZ,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, time_zone)
);

-- A new play after clearing history would otherwise restore the same privacy
-- marker. Keep a timestamp so an older in-flight refresh cannot undo the reset.
CREATE FUNCTION invalidate_history_mixes() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE mix_feeds SET feed = NULL, slot = '', computed_at = clock_timestamp()
    WHERE user_id IN (SELECT user_id FROM removed_plays);
    RETURN NULL;
END;
$$;

CREATE TRIGGER invalidate_history_mixes AFTER DELETE ON listening_history
    REFERENCING OLD TABLE AS removed_plays
    FOR EACH STATEMENT EXECUTE FUNCTION invalidate_history_mixes();
