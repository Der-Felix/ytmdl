SELECT y.decade FROM (
 SELECT (COALESCE(NULLIF(t.year,0),r.year,0)/10)*10 AS decade,LEAST(h.play_count,20) AS w
 FROM listening_history h JOIN tracks t ON t.id=h.track_id LEFT JOIN releases r ON r.id=t.release_id WHERE h.user_id=$1) y
 WHERE y.decade BETWEEN 1900 AND 2100 GROUP BY y.decade HAVING count(*)>=5 ORDER BY sum(y.w) DESC,y.decade DESC LIMIT 4
