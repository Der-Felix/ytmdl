WITH members AS (
 SELECT t.id,t.created_at,lower(btrim(t.title)) AS title_key,
 lower(btrim(CASE WHEN COALESCE(o.album_artist,t.album_artist)<>''
 THEN COALESCE(o.album_artist,t.album_artist) ELSE COALESCE(o.artists_json,t.artists_json)::text END)) AS artist_key,
 jsonb_build_array(t.id,t.updated_at,t.duration_ms,COALESCE(o.album,t.album),COALESCE(o.year,t.year),
  (SELECT jsonb_agg(jsonb_build_array(f.id,f.path,f.updated_at,f.size_bytes,f.codec,f.bitrate_kbps) ORDER BY f.id) FROM files f WHERE f.track_id=t.id)) AS snapshot
 FROM tracks t LEFT JOIN track_overrides o ON o.track_id=t.id
 WHERE EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id)
), metadata_groups AS (
 SELECT encode(sha256(convert_to(jsonb_build_array(title_key,artist_key)::text,'UTF8')),'hex') AS key,
 count(*) AS count,array_agg(id ORDER BY created_at,id) AS ids,
 encode(sha256(convert_to(jsonb_agg(snapshot ORDER BY id)::text,'UTF8')),'hex') AS fingerprint,'metadata'::text AS source
 FROM members GROUP BY title_key,artist_key HAVING count(*)>1
), audio_groups AS (
 SELECT encode(sha256(convert_to(jsonb_build_array('audio',p.first_id,p.second_id)::text,'UTF8')),'hex') AS key,
 2::bigint AS count,ARRAY[p.first_id,p.second_id] AS ids,
 encode(sha256(convert_to(jsonb_build_array(a.snapshot,b.snapshot,p.first_generation,p.second_generation)::text,'UTF8')),'hex') AS fingerprint,'audio'::text AS source
 FROM audio_duplicate_pairs p JOIN members a ON a.id=p.first_id JOIN members b ON b.id=p.second_id
 JOIN audio_fingerprints fa ON fa.track_id=p.first_id AND fa.generation=p.first_generation
 JOIN audio_fingerprints fb ON fb.track_id=p.second_id AND fb.generation=p.second_generation
 JOIN files af ON af.id=fa.file_id AND af.updated_at=fa.file_updated_at
 JOIN files bf ON bf.id=fb.file_id AND bf.updated_at=fb.file_updated_at
 WHERE NOT (a.title_key=b.title_key AND a.artist_key=b.artist_key)
), grouped AS (SELECT * FROM metadata_groups UNION ALL SELECT * FROM audio_groups)
