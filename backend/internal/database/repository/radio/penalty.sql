CASE WHEN s.last_skipped_at>now()-interval '90 days' THEN 3*LEAST(s.skip_count,4)+CASE WHEN s.last_skipped_at>now()-interval '7 days' THEN 4 ELSE 0 END ELSE 0 END
