SELECT t.title,jsonb_build_object(
   'track',to_jsonb(t),
   'files',COALESCE((SELECT jsonb_agg(to_jsonb(f)) FROM files f WHERE f.track_id=t.id),'[]'),
   'sources',COALESCE((SELECT jsonb_agg(to_jsonb(s)) FROM track_sources s WHERE s.track_id=t.id),'[]'),
   'overrides',COALESCE((SELECT jsonb_agg(to_jsonb(o)) FROM track_overrides o WHERE o.track_id=t.id),'[]'),
   'favorites',COALESCE((SELECT jsonb_agg(to_jsonb(f)) FROM favorite_tracks f WHERE f.track_id=t.id),'[]'),
   'history',COALESCE((SELECT jsonb_agg(to_jsonb(h)) FROM listening_history h WHERE h.track_id=t.id),'[]'),
   'events',COALESCE((SELECT jsonb_agg(to_jsonb(e)) FROM playback_events e WHERE e.track_id=t.id),'[]'),
   'skips',COALESCE((SELECT jsonb_agg(to_jsonb(s)) FROM track_skips s WHERE s.track_id=t.id),'[]'),
   'skip_events',COALESCE((SELECT jsonb_agg(to_jsonb(e)) FROM skip_events e WHERE e.track_id=t.id),'[]'),
   'exclusions',COALESCE((SELECT jsonb_agg(to_jsonb(x)) FROM listening_exclusions x WHERE x.track_id=t.id),'[]'),
   'playlists',COALESCE((SELECT jsonb_agg(to_jsonb(p)||jsonb_build_object('next_ids',ARRAY(SELECT n.track_id FROM playlist_tracks n WHERE n.playlist_id=p.playlist_id AND n.position>p.position ORDER BY n.position),'previous_ids',ARRAY(SELECT n.track_id FROM playlist_tracks n WHERE n.playlist_id=p.playlist_id AND n.position<p.position ORDER BY n.position DESC))) FROM playlist_tracks p WHERE p.track_id=t.id),'[]'))
   FROM tracks t WHERE t.id=$1 FOR UPDATE
