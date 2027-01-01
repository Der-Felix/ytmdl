cand AS (SELECT f.track_id AS id,(extract(epoch FROM now()-min(f.created_at))/86400)::float8 AS weight FROM files f
  WHERE f.created_at>now()-interval '30 days' AND f.track_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM files o WHERE o.track_id=f.track_id AND o.created_at<=now()-interval '30 days')
  GROUP BY f.track_id ORDER BY encode(sha256(convert_to(jsonb_build_array($2::text,f.track_id)::text,'UTF8')),'hex') LIMIT 600)
