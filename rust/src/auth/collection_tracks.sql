WITH members AS (
 SELECT ft.track_id, ft.created_at AS added_at, 0::bigint AS pos
 FROM favorite_tracks ft WHERE $2='' AND $3::text[] IS NULL AND ft.user_id=$1
 UNION ALL
 SELECT pt.track_id,pt.added_at,pt.position FROM playlist_tracks pt
 JOIN playlists p ON p.id=pt.playlist_id
 WHERE p.user_id=$1 AND p.id=$2 AND $3::text[] IS NULL
 UNION ALL
 SELECT track_id,NULL,pos FROM unnest($3::text[]) WITH ORDINALITY AS smart(track_id,pos)
)
SELECT jsonb_strip_nulls(jsonb_build_object(
 'id',t.id,'title',t.title,'artists',COALESCE(o.artists_json,t.artists_json),
 'album',COALESCE(o.album,t.album),'album_artist',COALESCE(o.album_artist,t.album_artist),
 'track_number',t.track_number,'track_total',t.track_total,'disc_number',t.disc_number,
 'disc_total',t.disc_total,'duration_ms',t.duration_ms,'year',COALESCE(o.year,t.year),
 'isrc',NULLIF(t.isrc,''),'compilation',NULLIF(t.compilation,false),
 'lyrics_state',NULLIF(t.lyrics_state,''),'lyrics_provider',NULLIF(t.lyrics_provider,''),
 'release_id',NULLIF(t.release_id,''),'artist_id',NULLIF(t.artist_id,''),
 'cover_url',NULLIF(t.cover_url,''),'cover_hash',c.hash,
 'source_provider','','source_id','','source_url','',
 'file_path',NULLIF(f.path,''),'file_size_bytes',NULLIF(f.size_bytes,0),
 'codec',NULLIF(f.codec,''),'bitrate_kbps',NULLIF(f.bitrate_kbps,0)
))::text,t.created_at,t.lyrics_checked_at,COALESCE(m.added_at,t.created_at)
FROM members m JOIN tracks t ON t.id=m.track_id
LEFT JOIN track_overrides o ON o.track_id=t.id
LEFT JOIN library_covers c ON c.entity_id=t.release_id AND c.kind='releases'
LEFT JOIN LATERAL (
 SELECT path,size_bytes,codec,bitrate_kbps FROM files candidate WHERE candidate.track_id=t.id
 ORDER BY CASE WHEN t.duration_ms<=0 THEN 0 WHEN candidate.duration_ms<=0 THEN 1
 WHEN abs(candidate.duration_ms::bigint-t.duration_ms::bigint)<=15000 THEN 0 ELSE 2 END,candidate.path
 LIMIT 1
) f ON true
ORDER BY m.pos,m.added_at DESC,t.id
