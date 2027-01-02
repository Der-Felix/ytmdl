WITH incoming AS (
    SELECT *, CASE download_priority WHEN 'normal' THEN 1 WHEN 'high' THEN 2
             WHEN 'very_high' THEN 3 ELSE 0 END AS rank
    FROM jsonb_to_recordset($1::text::jsonb) AS x(
        id text, existing_id text, status text, provider text, artist_source_id text,
        artist_name text, artist_image_url text, enabled boolean, auto_download boolean,
        release_filter jsonb, download_priority text, include_appearances boolean)
), created AS (
    INSERT INTO artist_subscriptions
        (id,provider,artist_source_id,artist_name,artist_image_url,enabled,auto_download,
         next_sync_at,last_sync_status,created_at,updated_at,release_filter,download_priority,include_appearances)
    SELECT id,provider,artist_source_id,artist_name,coalesce(artist_image_url,''),enabled,auto_download,
           now(),'pending',now(),now(),release_filter,rank,include_appearances
    FROM incoming WHERE status='new' RETURNING id
), updated AS (
    UPDATE artist_subscriptions s SET
        enabled=i.enabled, auto_download=i.auto_download, release_filter=i.release_filter,
        download_priority=i.rank, include_appearances=i.include_appearances,
        artist_name=coalesce(nullif(i.artist_name,'Unknown Artist'),s.artist_name),
        artist_image_url=coalesce(i.artist_image_url,s.artist_image_url), updated_at=now()
    FROM incoming i WHERE i.status='would_update' AND s.id=i.existing_id RETURNING s.id
)
SELECT (SELECT count(*) FROM created)+(SELECT count(*) FROM updated)
