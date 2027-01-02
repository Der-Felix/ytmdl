-- The rules of auth/catalogue.sql. A download must settle on one row even when
-- several match, so the closest known runtime wins, then the lowest id.
WITH candidates AS (
 SELECT t.id,t.identity_key,t.identity_scheme,t.duration_ms,r.provider,r.source_id,
   (coalesce(r.release_type,'')='live' OR
    (coalesce(r.release_type,'')='album' AND EXISTS (
       SELECT 1 FROM tracks o WHERE o.release_id=t.release_id
       HAVING count(*) FILTER (WHERE split_part(o.identity_key,chr(31),3) LIKE 'live%')>=3
          AND 4*count(*) FILTER (WHERE split_part(o.identity_key,chr(31),3) LIKE 'live%')>=3*count(*)
    ))) AS live
 FROM tracks t LEFT JOIN releases r ON r.id=t.release_id
 WHERE t.identity_key=ANY($1::text[]||$2::text[]||$3::text[]||$4::text[])
   AND ($8::bigint<=0 OR t.duration_ms<=0 OR abs(t.duration_ms::bigint-$8)<=$9::int)
)
SELECT id FROM candidates
 WHERE ((identity_key=ANY($1) OR (identity_scheme<2 AND identity_key=ANY($3)))
    AND ($5 OR NOT live OR split_part(identity_key,chr(31),3) LIKE 'live%'))
 OR ((identity_key=ANY($2) OR (identity_scheme<2 AND identity_key=ANY($4)))
    AND (live OR ($7::text<>'' AND provider=$6 AND source_id=$7)))
ORDER BY CASE WHEN $8<=0 THEN 0 WHEN duration_ms<=0 THEN 2147483647 ELSE abs(duration_ms::bigint-$8) END,id
LIMIT 1
