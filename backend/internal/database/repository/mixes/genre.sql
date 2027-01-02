genre_artists AS (SELECT a.id FROM artists a WHERE EXISTS(SELECT 1 FROM jsonb_array_elements_text(a.genres_json) g WHERE lower(btrim(g) COLLATE "pg_c_utf8")=lower(btrim($3) COLLATE "pg_c_utf8"))),
 mine AS (SELECT track_id,sum(w) AS w FROM (SELECT track_id,play_count::float8 AS w FROM listening_history WHERE user_id=$1 UNION ALL SELECT track_id,1000 FROM favorite_tracks WHERE user_id=$1) x GROUP BY track_id),
 cand AS ((SELECT t.id,0::float8 AS weight FROM mine JOIN tracks t ON t.id=mine.track_id WHERE t.artist_id IN(SELECT id FROM genre_artists) ORDER BY mine.w DESC,t.id LIMIT 2000)
 UNION ALL (SELECT ranked.id,0::float8 FROM (
  -- Probe files in daily order and stop after 400 playable tracks.
  SELECT t.id,encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex') AS daily_rank
  FROM tracks t LEFT JOIN listening_history h ON h.user_id=$1 AND h.track_id=t.id
  WHERE t.artist_id IN(SELECT id FROM genre_artists) AND COALESCE(h.play_count,0)<=1
  ORDER BY daily_rank
 ) ranked
 CROSS JOIN LATERAL (SELECT 1 FROM files f WHERE f.track_id=ranked.id LIMIT 1) available
 ORDER BY ranked.daily_rank LIMIT 400))
