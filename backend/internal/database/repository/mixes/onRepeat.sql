cand AS (SELECT track_id AS id,count(*)::float8 AS weight FROM playback_events WHERE user_id=$1 AND played_at>now()-interval '30 days' GROUP BY track_id HAVING count(*)>=2)
