WITH {{candidates}},
 {{exclusions}},
 artist_affinity AS (SELECT t.artist_id,sum(x.w) AS affinity FROM (SELECT track_id,play_count::float8 AS w FROM listening_history WHERE user_id=$1 UNION ALL SELECT track_id,3 FROM favorite_tracks WHERE user_id=$1) x JOIN tracks t ON t.id=x.track_id WHERE t.artist_id IS NOT NULL GROUP BY t.artist_id)
 SELECT t.id,COALESCE(t.artist_id,''),lower(btrim(t.title)),COALESCE(t.release_id,''),COALESCE(h.play_count,0),h.last_played_at,fav.track_id IS NOT NULL,
 COALESCE(s.skip_count,0),s.last_skipped_at,COALESCE(aa.affinity,0),c.weight,encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex')
 FROM (SELECT id,max(weight) AS weight FROM cand GROUP BY id) c JOIN tracks t ON t.id=c.id
 LEFT JOIN listening_history h ON h.user_id=$1 AND h.track_id=t.id
 LEFT JOIN favorite_tracks fav ON fav.user_id=$1 AND fav.track_id=t.id
 LEFT JOIN track_skips s ON s.user_id=$1 AND s.track_id=t.id
 LEFT JOIN artist_affinity aa ON aa.artist_id=t.artist_id
 WHERE EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id) AND {{filter}}
