-- Creator of a download job.
--
-- Plain users may change only the jobs they started; everything else in the
-- queue is for administrators. created_by records the account that queued a
-- job through the API. Jobs that existed before this migration, subscription
-- jobs and the copies-only backfill have no owner (NULL), and only
-- administrators may change them. Deleting an account keeps its jobs and
-- turns them ownerless, like the audit runs of migration 0008.
--
-- Adding a nullable column without a default rewrites no row.
ALTER TABLE jobs
 ADD COLUMN created_by text REFERENCES users(id) ON DELETE SET NULL;

-- Serves the per-user limit of waiting jobs, which counts a user's unfinished
-- jobs on every enqueue. Finished jobs, the bulk of the table, stay out of it.
CREATE INDEX IF NOT EXISTS idx_jobs_created_by_unfinished
 ON jobs (created_by)
 WHERE created_by IS NOT NULL AND status NOT IN ('completed', 'failed', 'cancelled');
