package repository

import (
	"context"
	"encoding/json"
	"time"

	"github.com/jackc/pgx/v5"
	"ytdm/backend/internal/jobs"
)

// ListenControls uses a dedicated connection. A transaction can observe readiness
// only after LISTEN is active. The advisory lock goes away with this session.
func (r *Jobs) ListenControls(ctx context.Context, reconnect bool, changed func(jobs.ControlChange), forgetReport func(string), reload func(context.Context) error) error {
	conn, err := pgx.ConnectConfig(ctx, r.db.Pool().Config().ConnConfig.Copy())
	if err != nil {
		return err
	}
	defer func() {
		closeCtx, cancel := context.WithTimeout(context.Background(), time.Second)
		defer cancel()
		_ = conn.Close(closeCtx)
	}()
	if _, err = conn.Exec(ctx, "LISTEN ytmdl_job_controls"); err != nil {
		return err
	}
	if _, err = conn.Exec(ctx, "LISTEN ytmdl_subscription_deleted"); err != nil {
		return err
	}
	if _, err = conn.Exec(ctx, "LISTEN ytmdl_settings_changed"); err != nil {
		return err
	}
	// Always read current committed state, including on reconnect. A stale
	// notification must not undo a later administrator action.
	if err = reload(ctx); err != nil {
		return err
	}
	if _, err = conn.Exec(ctx, "SELECT pg_advisory_lock_shared(192701, 1)"); err != nil {
		return err
	}
	// A connection can drop between the readiness check and COMMIT. Recheck
	// work that still needs discovery after re-establishing LISTEN.
	if reconnect {
		rows, err := conn.Query(ctx, `SELECT j.id FROM jobs j WHERE NOT paused
            AND j.status NOT IN ('completed','failed','cancelled') AND j.total=0
            AND NOT EXISTS(SELECT 1 FROM job_items i WHERE i.job_id=j.id)`)
		if err != nil {
			return err
		}
		ids, err := pgx.CollectRows(rows, pgx.RowTo[string])
		if err != nil {
			return err
		}
		for _, id := range ids {
			changed(jobs.ControlChange{ID: id, Pause: true})
		}
	}
	for {
		n, err := conn.WaitForNotification(ctx)
		if err != nil {
			return err
		}
		if n.Channel == "ytmdl_settings_changed" {
			if err = reload(ctx); err != nil {
				return err
			}
			continue
		}
		if n.Channel == "ytmdl_subscription_deleted" {
			forgetReport(n.Payload)
			continue
		}
		var message jobs.ControlChange
		if json.Unmarshal([]byte(n.Payload), &message) == nil && (message.Wake || (message.ID != "" && (message.Created || message.Priority || message.Pause || message.Cancel || message.Retry))) {
			changed(message)
		}
	}
}
