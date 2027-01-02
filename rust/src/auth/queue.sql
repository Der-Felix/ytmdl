WITH job_counts AS (
 SELECT count(*) AS total_jobs,
        count(*) FILTER(WHERE status NOT IN('completed','cancelled','failed','queued')) AS active_jobs,
        count(*) FILTER(WHERE status='queued') AS queued_jobs,
        count(*) FILTER(WHERE status IN('completed','cancelled')) AS done_jobs,
        count(*) FILTER(WHERE status='failed') AS failed_jobs,
        count(*) FILTER(WHERE paused AND status NOT IN('completed','failed','cancelled')) AS paused_jobs
 FROM jobs
), item_counts AS (
 SELECT count(*) FILTER(WHERE i.status IN('pending','matching','downloading','tagging','finalizing','retry_wait')) AS remaining_items,
        count(*) FILTER(WHERE i.status IN('matching','downloading','tagging','finalizing')) AS active_items,
        count(*) FILTER(WHERE i.status='retry_wait') AS retry_wait_items,
        count(*) AS total_relevant,
        count(*) FILTER(WHERE i.status='completed') AS completed_relevant
 FROM jobs j JOIN job_items i ON i.job_id=j.id
 WHERE NOT j.paused AND j.status NOT IN('completed','failed','cancelled')
), history AS (
 SELECT count(*) FILTER(WHERE finished_at>=now()-interval '1 hour') AS completed_last_hour,
        count(*) AS completed_six,
        (SELECT count(*) FROM job_items WHERE status='failed' AND error_code=ANY($1::text[])) AS blocked_failed_items
 FROM job_items WHERE status='completed' AND finished_at>=now()-interval '6 hours'
), upcoming AS (
 SELECT j.id AS job_id,j.label AS release,
    coalesce((SELECT coalesce(track_json->'artists'->>0,track_json->>'album_artist') FROM job_items
       WHERE job_id=j.id AND (track_json->'artists'->>0 IS NOT NULL OR track_json->>'album_artist' IS NOT NULL) LIMIT 1),'') AS artist,
    c.open_tracks,c.total_tracks,
    (SELECT track_json->>'cover_url' FROM job_items WHERE job_id=j.id AND track_json->>'cover_url'<>'' LIMIT 1) AS cover_url
 FROM jobs j CROSS JOIN LATERAL (
    SELECT count(*) FILTER(WHERE status IN('pending','retry_wait','waiting_for_storage','waiting_for_space')) AS open_tracks,
           count(*) AS total_tracks
    FROM job_items WHERE job_id=j.id
 ) c
 WHERE NOT j.paused AND j.status NOT IN('completed','failed','cancelled') AND c.open_tracks>0
 ORDER BY j.priority DESC,j.created_at,j.id LIMIT 5
)
SELECT (to_jsonb(j)||to_jsonb(i)||to_jsonb(h)||jsonb_build_object('next',coalesce(
 (SELECT jsonb_agg(jsonb_strip_nulls(to_jsonb(u))) FROM upcoming u),'[]')))::text
FROM job_counts j CROSS JOIN item_counts i CROSS JOIN history h
