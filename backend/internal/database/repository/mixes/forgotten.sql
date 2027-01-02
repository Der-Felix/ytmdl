cand AS (SELECT f.track_id AS id,0::float8 AS weight FROM favorite_tracks f LEFT JOIN listening_history h ON h.user_id=$1 AND h.track_id=f.track_id
  WHERE f.user_id=$1 AND f.created_at<now()-interval '30 days' AND (h.last_played_at IS NULL OR h.last_played_at<now()-interval '90 days'))
