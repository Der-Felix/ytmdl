mine_artists AS (SELECT DISTINCT t.artist_id FROM (SELECT track_id FROM listening_history WHERE user_id=$1 UNION SELECT track_id FROM favorite_tracks WHERE user_id=$1) m JOIN tracks t ON t.id=m.track_id WHERE t.artist_id IS NOT NULL),
 cand AS (SELECT t.id,0::float8 AS weight FROM tracks t WHERE t.artist_id IN(SELECT artist_id FROM mine_artists)
  AND NOT EXISTS(SELECT 1 FROM listening_history h WHERE h.user_id=$1 AND h.track_id=t.id) AND EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id)
  ORDER BY encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex') LIMIT 600)
