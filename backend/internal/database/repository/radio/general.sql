WITH {{exclusions}}, favorite_artists AS (SELECT DISTINCT t.artist_id FROM favorite_tracks f JOIN tracks t ON t.id=f.track_id WHERE f.user_id=$1), heard_artists AS (SELECT DISTINCT t.artist_id FROM listening_history h JOIN tracks t ON t.id=h.track_id WHERE h.user_id=$1), seed AS (SELECT t.artist_id,a.genres_json FROM tracks t LEFT JOIN artists a ON a.id=t.artist_id WHERE t.id=$2), scored AS (
 SELECT t.id,COALESCE(t.artist_id,'') AS artist_id,lower(btrim(t.title)) AS title_key,
 (CASE WHEN t.artist_id IN(SELECT artist_id FROM seed) THEN 8 ELSE 0 END+
 CASE WHEN EXISTS(SELECT 1 FROM jsonb_array_elements_text(COALESCE(a.genres_json,'[]')) g JOIN seed s ON EXISTS(SELECT 1 FROM jsonb_array_elements_text(COALESCE(s.genres_json,'[]')) sg WHERE lower(sg)=lower(g))) THEN 6 ELSE 0 END+
 CASE WHEN t.artist_id IN(SELECT artist_id FROM favorite_artists) THEN 4 ELSE 0 END+
 CASE WHEN t.artist_id IN(SELECT artist_id FROM heard_artists) THEN 2 ELSE 0 END+
 CASE WHEN EXISTS(SELECT 1 FROM favorite_tracks f WHERE f.user_id=$1 AND f.track_id=t.id) THEN 2 ELSE 0 END-
 CASE WHEN h.last_played_at>now()-interval '1 day' THEN 5 ELSE 0 END-
 {{penalty}}) AS score,
 encode(sha256(convert_to(jsonb_build_array($4::text,t.id)::text,'UTF8')),'hex') AS shuffle
 FROM tracks t LEFT JOIN artists a ON a.id=t.artist_id LEFT JOIN listening_history h ON h.track_id=t.id AND h.user_id=$1 LEFT JOIN track_skips s ON s.track_id=t.id AND s.user_id=$1
 WHERE t.id<>$2 AND t.id<>ALL($5::text[]) AND EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id) AND($3='' OR EXISTS(SELECT 1 FROM jsonb_array_elements_text(COALESCE(a.genres_json,'[]')) g WHERE lower(g COLLATE "pg_c_utf8")=lower($3 COLLATE "pg_c_utf8")))
 AND {{filter}}
 ), unique_recordings AS(SELECT *,row_number() OVER(PARTITION BY artist_id,title_key ORDER BY score DESC,shuffle) recording FROM scored), varied AS(SELECT *,row_number() OVER(PARTITION BY artist_id ORDER BY score DESC,shuffle) artist_rank FROM unique_recordings WHERE recording=1)
 SELECT id FROM varied ORDER BY CASE WHEN artist_rank<=3 THEN 0 ELSE 1 END,score DESC,shuffle LIMIT $6
