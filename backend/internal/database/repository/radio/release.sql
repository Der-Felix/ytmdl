SELECT r.artist_id,''::text AS title_key,COALESCE(r.year,0) AS year,
  COALESCE(a.genres_json,'[]'::jsonb) AS genres,
  lower(btrim(COALESCE(a.genres_json->>0,''))) AS primary_genre
 FROM releases r LEFT JOIN artists a ON a.id=r.artist_id WHERE r.id=$2
