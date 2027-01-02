-- What the user likes and barely knows by the artists they hear most.
-- $3 genres or NULL for all, $4 genres to avoid, $5..$6 loudness in LUFS where
-- measured, $7 language of the lyrics or NULL, told by the words
-- $9 of each language $8 as in playlist_members.sql.
WITH words AS MATERIALIZED (SELECT * FROM unnest($8::text[],$9::text[]) AS w(code,word)),
 mine AS (SELECT track_id,sum(w) AS w FROM (SELECT track_id,play_count::float8 AS w FROM listening_history WHERE user_id=$1 UNION ALL SELECT track_id,1000 FROM favorite_tracks WHERE user_id=$1) x GROUP BY track_id),
 mine_artists AS (SELECT a.id FROM mine JOIN tracks t ON t.id=mine.track_id JOIN artists a ON a.id=t.artist_id
  WHERE ($3::text[] IS NULL OR EXISTS(SELECT 1 FROM jsonb_array_elements_text(a.genres_json) g WHERE lower(btrim(g) COLLATE "pg_c_utf8")=ANY($3)))
   AND NOT EXISTS(SELECT 1 FROM jsonb_array_elements_text(a.genres_json) g WHERE lower(btrim(g) COLLATE "pg_c_utf8")=ANY($4::text[]))
  GROUP BY a.id ORDER BY sum(LEAST(mine.w,20)) DESC,a.id LIMIT 100),
 picked AS ((SELECT t.id FROM mine JOIN tracks t ON t.id=mine.track_id WHERE t.artist_id IN(SELECT id FROM mine_artists) ORDER BY mine.w DESC,t.id LIMIT 2000)
 UNION (SELECT ranked.id FROM (
  SELECT t.id,encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex') AS daily_rank
  FROM tracks t LEFT JOIN listening_history h ON h.user_id=$1 AND h.track_id=t.id
  WHERE t.artist_id IN(SELECT id FROM mine_artists) AND COALESCE(h.play_count,0)<=1
  ORDER BY daily_rank
 ) ranked
 CROSS JOIN LATERAL (SELECT 1 FROM files f WHERE f.track_id=ranked.id LIMIT 1) available
 ORDER BY ranked.daily_rank LIMIT 600))
SELECT p.id,0::float8 FROM picked p LEFT JOIN track_loudness d ON d.track_id=p.id
WHERE COALESCE(d.integrated_lufs BETWEEN $5 AND $6,true) AND ($7::text IS NULL OR EXISTS(SELECT 1 FROM (
  SELECT w.code,count(*) AS hits,max(count(*)) OVER() AS top
  FROM track_lyrics_search l,unnest(tsvector_to_array(l.document)) AS found(word) JOIN words w USING(word)
  WHERE l.track_id=p.id GROUP BY w.code) score WHERE hits>=4 AND hits=top AND code=$7))
