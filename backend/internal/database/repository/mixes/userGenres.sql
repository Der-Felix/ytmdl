WITH sig AS (
 SELECT track_id,LEAST(play_count,20)::float8 AS w FROM listening_history WHERE user_id=$1
 UNION ALL SELECT track_id,5 FROM favorite_tracks WHERE user_id=$1
 UNION ALL SELECT track_id,-(3*LEAST(skip_count,4))::float8 FROM track_skips WHERE user_id=$1 AND last_skipped_at>now()-interval '90 days')
 SELECT min(btrim(g.name)),sum(sig.w)::float8 FROM sig JOIN tracks t ON t.id=sig.track_id JOIN artists a ON a.id=t.artist_id
 CROSS JOIN LATERAL jsonb_array_elements_text(a.genres_json) AS g(name)
 WHERE btrim(g.name)<>'' GROUP BY lower(btrim(g.name) COLLATE "pg_c_utf8") HAVING sum(sig.w)<>0 ORDER BY 2 DESC,1
