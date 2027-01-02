SELECT a.id AS artist_id,''::text AS title_key,0 AS year,
  COALESCE(a.genres_json,'[]'::jsonb) AS genres,
  lower(btrim(COALESCE(a.genres_json->>0,''))) AS primary_genre
 FROM artists a WHERE a.id=$2
