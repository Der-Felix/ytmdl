SELECT j.id,j.type,j.label,j.status,j.metadata_provider,j.media_provider,j.target_id,j.options_json::text AS options,
        j.error_message,j.error_code,j.priority,j.paused,j.created_by,j.created_at,j.updated_at,j.started_at,j.finished_at,
        COALESCE(NULLIF(u.display_name,''),u.username) AS creator,
        COALESCE(c.total,j.total) AS total,COALESCE(c.completed,j.completed) AS completed,
        COALESCE(c.failed,j.failed) AS failed,COALESCE(c.skipped,j.skipped) AS skipped
        FROM page j LEFT JOIN users u ON u.id=j.created_by LEFT JOIN LATERAL
        (SELECT count(*) total,count(*) FILTER(WHERE status='completed') completed,
        count(*) FILTER(WHERE status='failed') failed,count(*) FILTER(WHERE status='skipped') skipped
        FROM job_items WHERE job_id=j.id GROUP BY job_id) c ON true ORDER BY j.created_at DESC,j.id DESC
