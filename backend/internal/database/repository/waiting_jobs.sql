SELECT count(*) FROM jobs j
	WHERE j.created_by = $1
	  AND j.status NOT IN ('completed', 'failed', 'cancelled')
	  AND (j.paused OR NOT EXISTS (
		SELECT 1 FROM job_items i
		WHERE i.job_id = j.id
		  AND i.status IN ('matching', 'downloading', 'tagging', 'finalizing')))
