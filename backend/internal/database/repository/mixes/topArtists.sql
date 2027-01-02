WITH {{exclusions}}, sig AS (
 SELECT track_id,LEAST(play_count,20)::float8 AS w FROM listening_history WHERE user_id=$1
 UNION ALL SELECT track_id,5 FROM favorite_tracks WHERE user_id=$1)
 SELECT t.artist_id,min(a.name) FROM sig JOIN tracks t ON t.id=sig.track_id JOIN artists a ON a.id=t.artist_id
 WHERE NOT EXISTS(SELECT 1 FROM excluded_artists xa WHERE xa.artist_id=t.artist_id)
 GROUP BY t.artist_id HAVING sum(sig.w)>=6 ORDER BY sum(sig.w) DESC,t.artist_id LIMIT 6
