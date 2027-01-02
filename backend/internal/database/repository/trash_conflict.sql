WITH snapshot AS (SELECT $2::text::jsonb AS doc),
     saved_files AS (SELECT jsonb_array_elements(doc->'files') AS item FROM snapshot),
     saved_placements AS (SELECT jsonb_array_elements(doc->'placements') AS item FROM snapshot),
     saved_paths AS (
       SELECT item->>'path' AS path FROM saved_files
       UNION ALL SELECT item->>'path' FROM saved_placements
     )
SELECT EXISTS (SELECT 1 FROM tracks WHERE id=$1)
    OR EXISTS (SELECT 1 FROM files JOIN saved_files ON files.id=item->>'id')
    OR EXISTS (SELECT 1 FROM track_placements JOIN saved_placements ON track_placements.id=item->>'id')
    OR EXISTS (SELECT 1 FROM saved_paths JOIN files USING (path))
    OR EXISTS (SELECT 1 FROM saved_paths JOIN track_placements USING (path))
    OR EXISTS (SELECT 1 FROM saved_paths GROUP BY path HAVING count(*)>1)
    OR EXISTS (SELECT 1 FROM saved_placements WHERE NOT EXISTS (
         SELECT 1 FROM releases WHERE id=item->>'release_id'))
    OR EXISTS (SELECT 1 FROM tracks WHERE isrc<>'' AND isrc=doc->'track'->>'isrc')
    OR (doc->'track'->>'release_id' IS NOT NULL AND NOT EXISTS (
         SELECT 1 FROM releases WHERE id=doc->'track'->>'release_id'))
    OR (doc->'track'->>'artist_id' IS NOT NULL AND NOT EXISTS (
         SELECT 1 FROM artists WHERE id=doc->'track'->>'artist_id'))
FROM snapshot
