-- Tracks the user had not heard when the week began ($3), artists new to them
-- first. Plays of this week do not count, so the mix stays until Monday.
-- The highest weight comes first.
WITH week AS (SELECT track_id,count(*) AS n FROM playback_events WHERE user_id=$1 AND played_at>=$3 GROUP BY track_id),
 heard AS (SELECT h.track_id,LEAST(h.play_count-COALESCE(w.n,0),20)::float8 AS w FROM listening_history h LEFT JOIN week w ON w.track_id=h.track_id
   WHERE h.user_id=$1 AND h.play_count>COALESCE(w.n,0)
  UNION ALL SELECT track_id,5 FROM favorite_tracks WHERE user_id=$1 AND created_at<$3),
 known AS (SELECT t.artist_id,sum(heard.w) AS w FROM heard JOIN tracks t ON t.id=heard.track_id WHERE t.artist_id IS NOT NULL GROUP BY t.artist_id),
 taste AS (SELECT lower(btrim(g) COLLATE "pg_c_utf8") AS genre FROM known JOIN artists a ON a.id=known.artist_id CROSS JOIN LATERAL jsonb_array_elements_text(a.genres_json) g
  WHERE btrim(g)<>'' AND NOT EXISTS(SELECT 1 FROM listening_exclusions x WHERE x.user_id=$1 AND x.kind='genre' AND lower(btrim(x.genre) COLLATE "pg_c_utf8")=lower(btrim(g) COLLATE "pg_c_utf8"))
  GROUP BY 1 ORDER BY sum(known.w) DESC,1 LIMIT 5),
 chosen AS (SELECT a.id,a.id IN(SELECT artist_id FROM known) AS known FROM artists a
  WHERE EXISTS(SELECT 1 FROM jsonb_array_elements_text(a.genres_json) g WHERE lower(btrim(g) COLLATE "pg_c_utf8") IN(SELECT genre FROM taste))
   AND EXISTS(SELECT 1 FROM tracks t JOIN files f ON f.track_id=t.id WHERE t.artist_id=a.id)
  ORDER BY 2,encode(sha256(convert_to(jsonb_build_array($2::text,a.id)::text,'UTF8')),'hex') LIMIT 100)
SELECT t.id,-row_number() OVER(ORDER BY chosen.known,t.n,t.weekly_rank)::float8
FROM chosen CROSS JOIN LATERAL (
 SELECT r.id,r.weekly_rank,row_number() OVER(ORDER BY r.weekly_rank) AS n
 FROM (SELECT t.id,encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex') AS weekly_rank FROM tracks t WHERE t.artist_id=chosen.id) r
 WHERE EXISTS(SELECT 1 FROM files f WHERE f.track_id=r.id) AND NOT EXISTS(SELECT 1 FROM heard WHERE heard.track_id=r.id)
 ORDER BY r.weekly_rank LIMIT 5) t
