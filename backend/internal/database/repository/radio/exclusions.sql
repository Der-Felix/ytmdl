excluded_artists AS (
 SELECT artist_id FROM listening_exclusions WHERE user_id=$1 AND kind='artist'
 UNION
 SELECT xa.id FROM artists xa WHERE EXISTS(SELECT 1 FROM listening_exclusions WHERE user_id=$1 AND kind='genre')
  AND EXISTS(SELECT 1 FROM jsonb_array_elements_text(xa.genres_json) xg JOIN listening_exclusions xe ON xe.user_id=$1 AND xe.kind='genre'
   AND lower(btrim(xe.genre) COLLATE "pg_c_utf8")=lower(btrim(xg) COLLATE "pg_c_utf8"))
), excluded_recordings AS (
 SELECT DISTINCT COALESCE(xt.artist_id,'') AS artist_id,lower(btrim(xt.title)) AS title_key
 FROM listening_exclusions xe JOIN tracks xt ON xt.id=xe.track_id WHERE xe.user_id=$1 AND xe.kind='track'
)
