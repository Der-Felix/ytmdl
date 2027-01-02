-- Languages with at least ten lyrics among the 500 tracks the user hears most,
-- told by the words $3 of each language $2 as in playlist_members.sql.
-- One language alone would only repeat the other mixes.
WITH words AS MATERIALIZED (SELECT * FROM unnest($2::text[],$3::text[]) AS w(code,word)),
 mine AS (SELECT track_id FROM (SELECT track_id,play_count::float8 AS w FROM listening_history WHERE user_id=$1 UNION ALL SELECT track_id,5 FROM favorite_tracks WHERE user_id=$1) x
  GROUP BY track_id ORDER BY sum(w) DESC,track_id LIMIT 500),
 score AS (SELECT l.track_id,w.code,count(*) AS hits,max(count(*)) OVER(PARTITION BY l.track_id) AS top
  FROM mine JOIN track_lyrics_search l ON l.track_id=mine.track_id CROSS JOIN LATERAL unnest(tsvector_to_array(l.document)) AS found(word)
  JOIN words w USING(word) GROUP BY l.track_id,w.code),
 spoken AS (SELECT code,count(*) AS n FROM score WHERE hits>=4 AND hits=top GROUP BY code HAVING count(*)>=10)
SELECT code FROM spoken WHERE (SELECT count(*) FROM spoken)>1 ORDER BY n DESC,code LIMIT 3
