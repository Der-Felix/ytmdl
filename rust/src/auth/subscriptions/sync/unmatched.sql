WITH recent AS (
 SELECT id,coalesce(finished_at,updated_at) AS ended FROM jobs
 WHERE type='release' AND metadata_provider=$2 AND target_id=$1 AND status IN ('completed','failed','cancelled')
 AND NOT coalesce((options_json->>'copies_only')::boolean,false)
 ORDER BY created_at DESC,id DESC LIMIT 1
), attempts AS (
 SELECT count(DISTINCT j.id) AS n FROM jobs j JOIN job_items i ON i.job_id=j.id
 WHERE j.type='release' AND j.metadata_provider=$2 AND j.target_id=$1 AND j.status IN ('completed','failed','cancelled')
 AND i.status='failed' AND i.error_code='MATCH_FAILED'
), failures AS (
 SELECT i.error_code,i.track_json->>'source_id' AS source FROM job_items i
 JOIN recent r ON i.job_id=r.id CROSS JOIN attempts a WHERE i.status='failed'
 AND now()<r.ended + (CASE a.n WHEN 0 THEN 0 WHEN 1 THEN 1 WHEN 2 THEN 2 WHEN 3 THEN 4 WHEN 4 THEN 8 ELSE 14 END)*interval '24 hours'-interval '6 hours'
)
SELECT source FROM failures WHERE NOT EXISTS(
 SELECT 1 FROM failures WHERE error_code IS DISTINCT FROM 'MATCH_FAILED' OR coalesce(source,'')=''
)
