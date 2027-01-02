-- Smart memberships were already evaluated for the list counts.
WITH members AS (
    SELECT p.id AS playlist, pt.track_id, pt.position AS pos
    FROM playlists p JOIN playlist_tracks pt ON pt.playlist_id=p.id
    WHERE p.user_id=$1 AND p.smart_rules IS NULL
    UNION ALL
    SELECT smart.key, member.track_id, member.pos
    FROM jsonb_each($2::jsonb) smart
    CROSS JOIN LATERAL jsonb_array_elements_text(smart.value)
        WITH ORDINALITY AS member(track_id,pos)
), distinct_covers AS (
    SELECT DISTINCT ON (m.playlist, coalesce(nullif(t.release_id,''),nullif(t.cover_url,''),t.id))
        m.playlist, m.pos, t.id, t.release_id, t.cover_url
    FROM members m JOIN tracks t ON t.id=m.track_id
    ORDER BY m.playlist, coalesce(nullif(t.release_id,''),nullif(t.cover_url,''),t.id), m.pos
), ranked AS (
    SELECT *, row_number() OVER (PARTITION BY playlist ORDER BY pos) AS n
    FROM distinct_covers
)
SELECT r.playlist, jsonb_agg(jsonb_strip_nulls(jsonb_build_object(
    'id',r.id,'release_id',nullif(r.release_id,''),'cover_url',nullif(r.cover_url,''),'cover_hash',c.hash
)) ORDER BY r.pos)::text
FROM ranked r LEFT JOIN library_covers c ON c.entity_id=r.release_id AND c.kind='releases'
WHERE r.n<=4 GROUP BY r.playlist
