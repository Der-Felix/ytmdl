-- Releases of subscribed artists from the last 60 days, the newest day first.
-- Dates without a day are left out: their age is unknown.
SELECT t.id,dense_rank() OVER(ORDER BY r.release_date COLLATE "C" DESC)::float8
FROM (SELECT DISTINCT src.artist_id FROM artist_subscriptions s JOIN artist_sources src ON src.provider=s.provider AND src.source_id=s.artist_source_id WHERE s.enabled) followed
JOIN releases r ON r.artist_id=followed.artist_id JOIN tracks t ON t.release_id=r.id
WHERE length(r.release_date)>=10 AND r.release_date COLLATE "C">=to_char(now()-interval '60 days','YYYY-MM-DD')
 AND EXISTS(SELECT 1 FROM files f WHERE f.track_id=t.id)
ORDER BY r.release_date COLLATE "C" DESC,t.id LIMIT 600
