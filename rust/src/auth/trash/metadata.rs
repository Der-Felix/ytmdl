//! Catalogue rows captured by the Go and Rust trash payload format.
use super::{Result, conflict};
use sqlx::PgConnection;
pub(super) async fn insert(conn: &mut PgConnection, data: &str, track: &str) -> Result<()> {
    for statement in [
        "INSERT INTO tracks SELECT * FROM jsonb_populate_record(NULL::tracks,jsonb_build_object('identity_scheme',1)||($1::text::jsonb->'track'))",
        "INSERT INTO files SELECT * FROM jsonb_populate_recordset(NULL::files,$1::text::jsonb->'files')",
        "INSERT INTO track_placements SELECT * FROM jsonb_populate_recordset(NULL::track_placements,COALESCE($1::text::jsonb->'placements','[]'::jsonb))",
        "INSERT INTO track_sources SELECT * FROM jsonb_populate_recordset(NULL::track_sources,$1::text::jsonb->'sources')",
        "INSERT INTO track_overrides SELECT * FROM jsonb_populate_recordset(NULL::track_overrides,$1::text::jsonb->'overrides')",
        "INSERT INTO favorite_tracks SELECT f.* FROM jsonb_populate_recordset(NULL::favorite_tracks,$1::text::jsonb->'favorites') f JOIN users u ON u.id=f.user_id ON CONFLICT DO NOTHING",
        "INSERT INTO listening_history SELECT h.* FROM jsonb_populate_recordset(NULL::listening_history,COALESCE($1::text::jsonb->'history','[]'::jsonb)) h JOIN users u ON u.id=h.user_id ON CONFLICT DO NOTHING",
        "INSERT INTO playback_events SELECT e.* FROM jsonb_populate_recordset(NULL::playback_events,COALESCE($1::text::jsonb->'events','[]'::jsonb)) e JOIN users u ON u.id=e.user_id ON CONFLICT DO NOTHING",
        "INSERT INTO track_skips SELECT s.* FROM jsonb_populate_recordset(NULL::track_skips,COALESCE($1::text::jsonb->'skips','[]'::jsonb)) s JOIN users u ON u.id=s.user_id ON CONFLICT DO NOTHING",
        "INSERT INTO skip_events SELECT e.* FROM jsonb_populate_recordset(NULL::skip_events,COALESCE($1::text::jsonb->'skip_events','[]'::jsonb)) e JOIN users u ON u.id=e.user_id ON CONFLICT DO NOTHING",
        "INSERT INTO listening_exclusions SELECT x.* FROM jsonb_populate_recordset(NULL::listening_exclusions,COALESCE($1::text::jsonb->'exclusions','[]'::jsonb)) x JOIN users u ON u.id=x.user_id ON CONFLICT DO NOTHING",
    ] {
        sqlx::query(statement)
            .bind(data)
            .execute(&mut *conn)
            .await?;
    }
    // Prefer the nearest surviving successor, then predecessor. The saved
    // position is only meaningful if all original neighbours disappeared.
    let rows=sqlx::query_as::<_,(String,String)>("SELECT l.id,p::text FROM jsonb_array_elements($1::text::jsonb->'playlists') p JOIN playlists l ON l.id=p->>'playlist_id' ORDER BY l.id FOR UPDATE OF l")
        .bind(data).fetch_all(&mut *conn).await?;
    for (id, membership) in rows {
        let position=sqlx::query_scalar::<_,i32>("WITH saved AS (SELECT $2::text::jsonb AS item), current_tracks AS (SELECT track_id,position FROM playlist_tracks WHERE playlist_id=$1)
            SELECT COALESCE(
                (SELECT position FROM saved,jsonb_array_elements_text(item->'next_ids') WITH ORDINALITY AS n(id,num) JOIN current_tracks t ON t.track_id=n.id ORDER BY n.num LIMIT 1),
                (SELECT position+1 FROM saved,jsonb_array_elements_text(item->'previous_ids') WITH ORDINALITY AS n(id,num) JOIN current_tracks t ON t.track_id=n.id ORDER BY n.num LIMIT 1),
                LEAST(GREATEST((item->>'position')::integer,1),(SELECT count(*)::integer+1 FROM current_tracks))) FROM saved")
            .bind(&id).bind(&membership).fetch_one(&mut *conn).await?;
        sqlx::query(
            "UPDATE playlist_tracks SET position=position+1 WHERE playlist_id=$1 AND position>=$2",
        )
        .bind(&id)
        .bind(position)
        .execute(&mut *conn)
        .await?;
        sqlx::query("INSERT INTO playlist_tracks(playlist_id,track_id,position,added_at) VALUES($1,$2,$3,($4::text::jsonb->>'added_at')::timestamptz)")
            .bind(id).bind(track).bind(position).bind(membership).execute(&mut *conn).await?;
    }
    Ok(())
}
pub(super) async fn check(conn: &mut PgConnection, data: &str, track: &str) -> Result<()> {
    let blocked = sqlx::query_scalar::<_, bool>(include_str!(
        "../../../../backend/internal/database/repository/trash_conflict.sql"
    ))
    .bind(track)
    .bind(data)
    .fetch_one(&mut *conn)
    .await?;
    if blocked {
        return Err(conflict());
    }
    Ok(())
}
