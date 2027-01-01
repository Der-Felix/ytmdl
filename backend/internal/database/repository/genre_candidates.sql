SELECT id,name,artist_source,album_source FROM (
 SELECT a.id,a.name,
  COALESCE(
   (SELECT s.source_id FROM artist_sources s WHERE s.artist_id=a.id AND s.provider=$1 AND s.source_id ~ '^[0-9]{1,20}$' ORDER BY s.is_primary DESC,s.source_id LIMIT 1),
   CASE WHEN a.provider=$1 AND a.source_id ~ '^[0-9]{1,20}$' THEN a.source_id END,
   (SELECT sub.artist_source_id FROM artist_subscriptions sub WHERE sub.provider=$1 AND lower(sub.artist_name)=lower(a.name) AND sub.artist_source_id ~ '^[0-9]{1,20}$' ORDER BY sub.artist_source_id LIMIT 1),
   '') AS artist_source,
  COALESCE((SELECT r.source_id FROM releases r WHERE r.artist_id=a.id AND r.provider=$1 AND r.source_id ~ '^[0-9]{1,20}$' ORDER BY r.created_at,r.id LIMIT 1),'') AS album_source
 FROM artists a LEFT JOIN artist_genre_lookups l ON l.artist_id=a.id
 WHERE a.genres_json='[]'::jsonb AND NOT a.genres_manual
  AND (l.artist_id IS NULL OR (NOT l.failed AND l.checked_at < now()-make_interval(secs => $2)) OR (l.failed AND l.checked_at < now()-make_interval(secs => $4)))
  AND EXISTS(SELECT 1 FROM tracks t WHERE t.artist_id=a.id)
 ) x WHERE artist_source<>'' OR album_source<>'' ORDER BY id LIMIT $3
