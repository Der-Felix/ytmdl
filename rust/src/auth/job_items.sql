SELECT id,job_id,position,status,track_id,track_json::text AS track,label,media_provider,media_id,
            media_url,match_score,file_id,attempts,max_attempts,next_retry_at,staging_relpath,staged_size,staged_sha256,
            error_code,error_message,created_at,updated_at,started_at,finished_at FROM job_items WHERE job_id=$1
