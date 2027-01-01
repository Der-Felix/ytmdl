cand AS (SELECT track_id AS id,0::float8 AS weight FROM listening_history WHERE user_id=$1 AND play_count>=3 AND last_played_at<now()-interval '60 days')
