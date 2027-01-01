mine AS (SELECT track_id,sum(w) AS w FROM (SELECT track_id,play_count::float8 AS w FROM listening_history WHERE user_id=$1 UNION ALL SELECT track_id,1000 FROM favorite_tracks WHERE user_id=$1) x GROUP BY track_id),
 mine_artists AS (SELECT t.artist_id FROM mine JOIN tracks t ON t.id=mine.track_id WHERE t.artist_id IS NOT NULL GROUP BY t.artist_id ORDER BY sum(mine.w) DESC,t.artist_id LIMIT 200),
 cand AS ((SELECT t.id,0::float8 AS weight FROM mine JOIN tracks t ON t.id=mine.track_id LEFT JOIN releases r ON r.id=t.release_id
   WHERE COALESCE(NULLIF(t.year,0),r.year,0) BETWEEN $3::int AND $3::int+9 ORDER BY mine.w DESC,t.id LIMIT 2000)
 UNION ALL (SELECT t.id,0::float8 FROM tracks t LEFT JOIN releases r ON r.id=t.release_id LEFT JOIN listening_history h ON h.user_id=$1 AND h.track_id=t.id
  WHERE t.artist_id IN(SELECT artist_id FROM mine_artists) AND COALESCE(NULLIF(t.year,0),r.year,0) BETWEEN $3::int AND $3::int+9
   AND COALESCE(h.play_count,0)<=1 AND EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id)
  ORDER BY encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex') LIMIT 400))
