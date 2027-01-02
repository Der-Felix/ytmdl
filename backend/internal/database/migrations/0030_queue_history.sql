-- Keep summary reads independent of the size of completed download history.
CREATE INDEX idx_job_items_completed_at ON job_items (finished_at)
    WHERE status = 'completed' AND finished_at IS NOT NULL;
CREATE INDEX idx_job_items_failed_code ON job_items (error_code)
    WHERE status = 'failed';
