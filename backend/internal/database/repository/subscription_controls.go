package repository

import (
	"context"
	"time"

	"github.com/jackc/pgx/v5"
	"ytdm/backend/internal/apperr"
)

// FollowDue gives one Go worker the scheduled syncs selected by Rust. Recheck
// eligibility after every wait. Duplicates, stale notifications and deleted
// IDs must not trigger additional provider calls.
func (r *Subscriptions) FollowDue(ctx context.Context, sync func(string)) error {
	conn, err := pgx.ConnectConfig(ctx, r.db.Pool().Config().ConnConfig.Copy())
	if err != nil {
		return err
	}
	defer func() {
		timeout, cancel := context.WithTimeout(context.Background(), time.Second)
		defer cancel()
		_ = conn.Close(timeout)
	}()
	if _, err = conn.Exec(ctx, "LISTEN ytmdl_subscription_due"); err != nil {
		return err
	}
	var leader bool
	if err = conn.QueryRow(ctx, "SELECT pg_try_advisory_lock(192701,4)").Scan(&leader); err != nil {
		return err
	}
	if !leader {
		return apperr.New(apperr.CodeAlreadyExists, "Scheduled subscription worker is already running.")
	}
	for {
		n, err := conn.WaitForNotification(ctx)
		if err != nil {
			return err
		}
		var due bool
		if err = conn.QueryRow(ctx, "SELECT EXISTS(SELECT 1 FROM artist_subscriptions WHERE enabled AND id=$1 AND next_sync_at<=now())", n.Payload).Scan(&due); err != nil {
			return err
		}
		if due && ctx.Err() == nil {
			sync(n.Payload)
		}
	}
}
