package orchestrator

import (
	"errors"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/ytdlp"
)

// candidateFailures summarises one attempt without changing fanout, session
// rotation or protection-error precedence. A specific cause is reported only
// when every failed candidate agrees; mixed or unknown causes stay generic.
type candidateFailures struct {
	formatErr error
	reason    apperr.Code
	recorded  bool
	mixed     bool
	// noAudio stays true while every recorded failure was yt-dlp's "no
	// usable format" answer.
	noAudio bool
}

func (f *candidateFailures) record(err error) {
	if err == nil {
		return
	}
	code := apperr.CodeOf(err)
	if f.formatErr == nil && code == apperr.CodeUnsupportedMediaFormat {
		f.formatErr = err
	}
	if f.recorded && f.reason != code {
		f.mixed = true
	}
	noAudio := errors.Is(err, ytdlp.ErrNoUsableFormat)
	if !f.recorded {
		f.reason = code
		f.recorded = true
		f.noAudio = noAudio
	} else if !noAudio {
		f.noAudio = false
	}
}

// NoAudioMessage is the stored message of a TRACK_NOT_FOUND whose candidates
// all ended with yt-dlp's "no usable format" answer. The requeue filter of
// jobs selects it on request (see jobs.FailedItemFilter).
const NoAudioMessage = "Keine der %d passenden Quellen bot eine nutzbare Tonspur."

func (f *candidateFailures) exhausted(attempted int, lastErr error) error {
	if f.formatErr != nil {
		return apperr.Wrapf(apperr.CodeUnsupportedMediaFormat, f.formatErr,
			"Keine der %d passenden Quellen bot ein unterstütztes Audioformat.", attempted)
	}
	code := apperr.CodeTrackNotFound
	if !f.mixed {
		switch f.reason {
		case apperr.CodeMediaAgeRestricted, apperr.CodeMediaPremiumRequired, apperr.CodeMediaUnavailable:
			code = f.reason
		}
	}
	if code == apperr.CodeTrackNotFound && f.noAudio {
		return apperr.Wrapf(code, lastErr, NoAudioMessage, attempted)
	}
	return apperr.Wrapf(code, lastErr,
		"Keine der %d passenden Quellen konnte aufgelöst werden.", attempted)
}
