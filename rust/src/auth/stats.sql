-- All aggregates share one snapshot and one materialized set of play counts.
WITH plays AS MATERIALIZED (
 SELECT track_id,play_count AS n FROM listening_history WHERE user_id=$1 AND $2::timestamptz IS NULL
 UNION ALL
 SELECT track_id,count(*) AS n FROM playback_events
 WHERE user_id=$1 AND played_at BETWEEN $2 AND $3 GROUP BY track_id
), items AS MATERIALIZED (
 SELECT t.id,t.artist_id,t.release_id,t.duration_ms,p.n FROM plays p JOIN tracks t ON t.id=p.track_id
), top_tracks AS (
 SELECT id,n AS plays FROM items ORDER BY n DESC,id LIMIT $4
), top_artists AS (
 SELECT a.id,a.name,sum(i.n) AS plays,count(*) AS distinct_tracks FROM items i JOIN artists a ON a.id=i.artist_id
 GROUP BY a.id ORDER BY plays DESC,a.id LIMIT $4
), top_releases AS (
 SELECT r.id,r.title,NULLIF(r.artist_id,'') AS artist_id,COALESCE(a.name,'') AS artist_name,sum(i.n) AS plays
 FROM items i JOIN releases r ON r.id=i.release_id LEFT JOIN artists a ON a.id=r.artist_id
 GROUP BY r.id,a.name ORDER BY plays DESC,r.id LIMIT $4
), top_genres AS (
 SELECT min(btrim(g.name)) AS name,sum(i.n) AS plays FROM items i JOIN artists a ON a.id=i.artist_id
 CROSS JOIN LATERAL jsonb_array_elements_text(a.genres_json) g(name)
 WHERE btrim(g.name)<>'' GROUP BY lower(btrim(g.name) COLLATE "pg_c_utf8")
 ORDER BY 2 DESC,1 LIMIT $4
), activity AS (
 SELECT date_trunc($5,played_at AT TIME ZONE $6) AS local_time,count(*) AS plays,sum(t.duration_ms) AS ms
 FROM playback_events e JOIN tracks t ON t.id=e.track_id
 WHERE e.user_id=$1 AND played_at BETWEEN $7 AND $3 GROUP BY 1
), series AS (
 SELECT tick FROM generate_series(date_trunc($5,$7::timestamptz AT TIME ZONE $6),
 date_trunc($5,$3::timestamptz AT TIME ZONE $6),
 CASE WHEN $5='day' THEN interval '1 day' ELSE interval '1 month' END) tick LIMIT 1000
), points AS (
 SELECT to_char(tick,'YYYY-MM-DD') AS start,COALESCE(a.plays,0) AS plays,COALESCE(a.ms,0) AS listening_ms
 FROM series LEFT JOIN activity a ON a.local_time=tick ORDER BY tick
)
SELECT jsonb_build_object(
 'totals',jsonb_build_object('plays',COALESCE(sum(n),0),'distinct_tracks',count(*),
 'distinct_artists',count(DISTINCT artist_id),'listening_ms',COALESCE(sum(n*duration_ms),0),
 'untimed_plays',CASE WHEN $2 IS NULL THEN greatest(0,sum(n)-$8::bigint) ELSE 0 END),
 'top_tracks',COALESCE((SELECT jsonb_agg(t) FROM top_tracks t),'[]'),
 'top_artists',COALESCE((SELECT jsonb_agg(a) FROM top_artists a),'[]'),
 'top_releases',COALESCE((SELECT jsonb_agg(jsonb_strip_nulls(to_jsonb(r))) FROM top_releases r),'[]'),
 'top_genres',COALESCE((SELECT jsonb_agg(g) FROM top_genres g),'[]'),
 'activity',jsonb_build_object('bucket',$5,'points',COALESCE((SELECT jsonb_agg(p) FROM points p),'[]'))
)::text FROM items
