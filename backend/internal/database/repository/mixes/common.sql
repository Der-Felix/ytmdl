WITH {{candidates}},
 {{exclusions}}
 SELECT t.id,COALESCE(t.artist_id,''),lower(btrim(t.title)),COALESCE(t.release_id,''),COALESCE(h.play_count,0),h.last_played_at,fav.track_id IS NOT NULL,
 COALESCE(s.skip_count,0),s.last_skipped_at,{{affinity_column}}c.weight,encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex')
 FROM (SELECT id,max(weight) AS weight FROM cand GROUP BY id) c JOIN tracks t ON t.id=c.id
 LEFT JOIN listening_history h ON h.user_id=$1 AND h.track_id=t.id
 LEFT JOIN favorite_tracks fav ON fav.user_id=$1 AND fav.track_id=t.id
 LEFT JOIN track_skips s ON s.user_id=$1 AND s.track_id=t.id
 {{affinity_join}}
 WHERE EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id) AND {{filter}}
