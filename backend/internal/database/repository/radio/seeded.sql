WITH sd AS (
 {{seed}}
), {{exclusions}}, seed_genres AS (
 SELECT DISTINCT lower(btrim(g)) AS genre FROM sd CROSS JOIN jsonb_array_elements_text(sd.genres) g
), seed_releases AS (
 SELECT release_id FROM (
  SELECT t.release_id FROM tracks t JOIN sd ON t.artist_id=sd.artist_id WHERE t.release_id IS NOT NULL
  UNION
  SELECT p.release_id FROM tracks t JOIN sd ON t.artist_id=sd.artist_id JOIN track_placements p ON p.track_id=t.id
  UNION
  SELECT id FROM releases WHERE id=$2
 ) x LIMIT 300
), co_artists AS (
 SELECT t.artist_id FROM seed_releases sr JOIN tracks t ON t.release_id=sr.release_id WHERE t.artist_id IS NOT NULL
 UNION
 SELECT t.artist_id FROM seed_releases sr JOIN track_placements p ON p.release_id=sr.release_id JOIN tracks t ON t.id=p.track_id WHERE t.artist_id IS NOT NULL
), favorite_artists AS (
 SELECT DISTINCT t.artist_id FROM favorite_tracks f JOIN tracks t ON t.id=f.track_id WHERE f.user_id=$1
), heard_artists AS (
 SELECT DISTINCT t.artist_id FROM listening_history h JOIN tracks t ON t.id=h.track_id WHERE h.user_id=$1
), matched AS (
 SELECT a.id,
  COALESCE(a.id=sd.artist_id,false) AS same_artist,
  EXISTS(SELECT 1 FROM co_artists ca WHERE ca.artist_id=a.id) AS co_release,
  jsonb_array_length(a.genres_json)=0 AS no_genres,
  sd.primary_genre AS seed_primary,
  sd.primary_genre<>'' AND lower(btrim(COALESCE(a.genres_json->>0,'')))=sd.primary_genre AS same_primary,
  sd.primary_genre<>'' AND EXISTS(SELECT 1 FROM jsonb_array_elements_text(a.genres_json) g WHERE lower(btrim(g))=sd.primary_genre) AS has_primary,
  (SELECT count(*) FROM jsonb_array_elements_text(a.genres_json) g WHERE lower(btrim(g)) IN(SELECT genre FROM seed_genres)) AS shared
 FROM artists a CROSS JOIN sd
 WHERE $3='' OR EXISTS(SELECT 1 FROM jsonb_array_elements_text(a.genres_json) g WHERE lower(g COLLATE "pg_c_utf8")=lower($3 COLLATE "pg_c_utf8"))
), tiered AS (
 SELECT id,
  CASE WHEN same_artist OR same_primary OR (co_release AND (no_genres OR seed_primary='' OR has_primary)) THEN 1
   WHEN has_primary THEN 2 END AS tier,
  shared*2+CASE WHEN co_release THEN 3 ELSE 0 END+CASE WHEN same_artist THEN 2 ELSE 0 END+
  CASE WHEN id IN(SELECT artist_id FROM favorite_artists) THEN 2 ELSE 0 END+
  CASE WHEN id IN(SELECT artist_id FROM heard_artists) THEN 1 ELSE 0 END AS artist_score
 FROM matched
), candidates AS (
 SELECT id,tier,artist_score FROM tiered
 WHERE tier IS NOT NULL AND NOT EXISTS(SELECT 1 FROM excluded_artists xa WHERE xa.artist_id=tiered.id)
  AND EXISTS(SELECT 1 FROM tracks t JOIN files f ON f.track_id=t.id WHERE t.artist_id=tiered.id AND t.id<>$2)
 ORDER BY tier,artist_score DESC,encode(sha256(convert_to(jsonb_build_array($4::text,'artist',id)::text,'UTF8')),'hex')
 LIMIT 100
)
SELECT p.id FROM candidates c CROSS JOIN LATERAL (
 SELECT u.id,u.score,u.shuffle,row_number() OVER(ORDER BY u.score DESC,u.shuffle) AS artist_rank FROM (
  SELECT DISTINCT ON(k.title_key) k.id,k.score,k.shuffle FROM (
   SELECT t.id,lower(btrim(t.title)) AS title_key,
    (CASE WHEN sd.year>0 AND y.year>0 AND abs(y.year-sd.year)<=5 THEN 3 WHEN sd.year>0 AND y.year>0 AND abs(y.year-sd.year)<=10 THEN 1 ELSE 0 END+
    CASE WHEN EXISTS(SELECT 1 FROM favorite_tracks ft WHERE ft.user_id=$1 AND ft.track_id=t.id) THEN 1 ELSE 0 END-
    CASE WHEN h.last_played_at>now()-interval '1 day' THEN 5 ELSE 0 END-
    {{penalty}}) AS score,
    encode(sha256(convert_to(jsonb_build_array($4::text,t.id)::text,'UTF8')),'hex') AS shuffle
   FROM tracks t CROSS JOIN sd
   LEFT JOIN releases r ON r.id=t.release_id
   CROSS JOIN LATERAL (SELECT COALESCE(NULLIF(t.year,0),r.year,0) AS year) y
   LEFT JOIN listening_history h ON h.track_id=t.id AND h.user_id=$1
   LEFT JOIN track_skips s ON s.track_id=t.id AND s.user_id=$1
   WHERE t.artist_id=c.id AND t.id<>$2 AND t.id<>ALL($5::text[]) AND EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id)
    AND NOT (t.artist_id IS NOT DISTINCT FROM sd.artist_id AND lower(btrim(t.title))=sd.title_key)
    AND {{filter}}
  ) k ORDER BY k.title_key,k.score DESC,k.shuffle
 ) u ORDER BY u.score DESC,u.shuffle LIMIT 5
) p
ORDER BY c.tier,CASE WHEN p.artist_rank<=3 THEN 0 ELSE 1 END,c.artist_score+p.score DESC,p.shuffle LIMIT $6
