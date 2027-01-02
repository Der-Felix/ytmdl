SELECT t.artist_id, sum(x.w) AS affinity
FROM (
    SELECT track_id, play_count::float8 AS w FROM listening_history WHERE user_id=$1
    UNION ALL
    SELECT track_id, 3 FROM favorite_tracks WHERE user_id=$1
) x
JOIN tracks t ON t.id=x.track_id
WHERE t.artist_id IS NOT NULL
GROUP BY t.artist_id
