package ffmpeg

import (
	"context"
	"os/exec"
	"path/filepath"
	"strconv"
	"ytdm/backend/internal/apperr"
)

// ConvertStaged leaves the original attempt timeout and cancellation under
// the worker's control. The helper receives no environment or remote URL.
func (r *Runner) ConvertStaged(ctx context.Context, helper, source, target, mode string, rate float64) error {
	if !filepath.IsAbs(helper) || filepath.Dir(source) != filepath.Dir(target) {
		return apperr.New(apperr.CodeDownloadFailed, "Invalid conversion configuration.")
	}
	binary, err := exec.LookPath(r.binary)
	if err != nil {
		return apperr.New(apperr.CodeToolUnavailable, "FFmpeg unavailable.")
	}
	binary, err = filepath.Abs(binary)
	if err != nil {
		return apperr.New(apperr.CodeToolUnavailable, "Invalid FFmpeg executable.")
	}
	ctx, cancel := context.WithTimeout(ctx, r.timeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, helper, "convert-staged", binary, filepath.Base(source), filepath.Base(target), mode, strconv.FormatFloat(rate, 'f', -1, 64))
	cmd.Dir = filepath.Dir(source)
	cmd.Env = []string{}
	if err := cmd.Run(); err != nil {
		if ctx.Err() != nil {
			return apperr.Wrap(apperr.CodeDownloadFailed, "Conversion interrupted.", ctx.Err())
		}
		return apperr.Wrap(apperr.CodeDownloadFailed, "Staged conversion failed.", err)
	}
	return nil
}
