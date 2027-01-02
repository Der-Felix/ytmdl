-- Language comes from the indexed lyrics: at least four different typical words, and no other
-- language with more. Candidates are ordered first, so scoring stops at the playlist limit.
WITH words AS MATERIALIZED (SELECT * FROM unnest($12::text[],$13::text[]) AS w(code,word))
SELECT c.id,c.duration_ms FROM (
    SELECT t.id,t.duration_ms FROM tracks t
    LEFT JOIN listening_history h ON h.track_id=t.id AND h.user_id=$1
    LEFT JOIN track_overrides o ON o.track_id=t.id
    LEFT JOIN releases r ON r.id=t.release_id
    WHERE EXISTS(SELECT 1 FROM files WHERE track_id=t.id)
    AND (cardinality($2::text[])=0 OR t.artist_id=ANY($2))
    AND (cardinality($3::text[])=0 OR t.artist_id IN (
        SELECT a.id FROM artists a,jsonb_array_elements_text(a.genres_json) g
        WHERE lower(g COLLATE "pg_c_utf8") IN (SELECT lower(x COLLATE "pg_c_utf8") FROM unnest($3) x)))
    AND (NOT $4 OR EXISTS (SELECT 1 FROM favorite_tracks WHERE track_id=t.id AND user_id=$1))
    AND ($5::int=0 OR t.created_at>=now()-$5::int*interval '1 day')
    AND ($8::int=0 AND $9::int=0 OR COALESCE(o.year,NULLIF(t.year,0),r.year,0)
        BETWEEN greatest($8,1) AND COALESCE(NULLIF($9,0),9999))
    AND (cardinality($10::text[])=0 OR t.id IN (
        SELECT track_id FROM track_lyrics_search WHERE document @@ $11::text::tsquery))
    ORDER BY CASE WHEN $6='title' THEN lower(t.title) END,
    CASE WHEN $6='recent' THEN t.created_at END DESC,
    CASE WHEN $6='frequent' THEN COALESCE(h.play_count,0) END DESC,
    CASE WHEN $6='last_played' THEN h.last_played_at END DESC NULLS LAST,t.id
    LIMIT CASE WHEN cardinality($10)=0 THEN $7::int END
) c
WHERE cardinality($10)=0 OR EXISTS (
    SELECT 1 FROM (
        SELECT w.code,count(*) AS hits,max(count(*)) OVER () AS top
        FROM track_lyrics_search l,unnest(tsvector_to_array(l.document)) AS found(word)
        JOIN words w USING(word)
        WHERE l.track_id=c.id GROUP BY w.code
    ) score WHERE hits>=4 AND hits=top AND code=ANY($10)
)
LIMIT $7
