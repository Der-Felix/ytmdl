SELECT t.artist_id,lower(btrim(t.title)) AS title_key,
  COALESCE(NULLIF(t.year,0),r.year,0) AS year,
  COALESCE(a.genres_json,'[]'::jsonb) AS genres,
  lower(btrim(COALESCE(a.genres_json->>0,''))) AS primary_genre
 FROM tracks t LEFT JOIN releases r ON r.id=t.release_id LEFT JOIN artists a ON a.id=t.artist_id WHERE t.id=$2
