seed_artist AS (SELECT a.id,lower(btrim(COALESCE(a.genres_json->>0,''))) AS primary_genre FROM artists a WHERE a.id=$3),
 played_artists AS (SELECT t.artist_id,sum(h.play_count) AS w FROM listening_history h JOIN tracks t ON t.id=h.track_id WHERE h.user_id=$1 AND t.artist_id IS NOT NULL GROUP BY t.artist_id),
 related AS (SELECT a.id FROM artists a CROSS JOIN seed_artist s LEFT JOIN played_artists p ON p.artist_id=a.id
  WHERE a.id<>s.id AND s.primary_genre<>'' AND EXISTS(SELECT 1 FROM jsonb_array_elements_text(a.genres_json) g WHERE lower(btrim(g))=s.primary_genre)
  ORDER BY (lower(btrim(COALESCE(a.genres_json->>0,'')))=s.primary_genre) DESC,COALESCE(p.w,0) DESC,encode(sha256(convert_to(jsonb_build_array($2::text,a.id)::text,'UTF8')),'hex') LIMIT 30),
 cand AS ((SELECT t.id,1::float8 AS weight FROM tracks t WHERE t.artist_id=$3 AND EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id) ORDER BY encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex') LIMIT 300)
 UNION ALL (SELECT t.id,0::float8 FROM tracks t WHERE t.artist_id IN(SELECT id FROM related) AND EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id) ORDER BY encode(sha256(convert_to(jsonb_build_array($2::text,t.id)::text,'UTF8')),'hex') LIMIT 600))
