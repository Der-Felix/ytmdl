WITH artist_tracks AS (SELECT t.artist_id,count(*) AS n FROM tracks t WHERE t.artist_id IS NOT NULL AND EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id) GROUP BY t.artist_id)
 SELECT min(btrim(g.name)),sum(art.n)::float8 FROM artist_tracks art JOIN artists a ON a.id=art.artist_id
 CROSS JOIN LATERAL jsonb_array_elements_text(a.genres_json) AS g(name)
 WHERE btrim(g.name)<>'' GROUP BY lower(btrim(g.name) COLLATE "pg_c_utf8") ORDER BY 2 DESC,1 LIMIT 10
