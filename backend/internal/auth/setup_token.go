package auth

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"

	"ytdm/backend/internal/apperr"
)

// SetupTokenBytes is the amount of randomness in a setup token: 160 bits,
// written as 40 lowercase hex characters so that it can be selected and copied
// from a log line in one piece.
const SetupTokenBytes = 20

// SetupTokenLogKey is the log attribute that carries the setup token. ytmdlctl
// and the qualification scripts look for it, so it must not change.
const SetupTokenLogKey = "setup_token"

// PrepareSetupToken creates the setup token for this process when no account
// exists yet and returns it so that the caller can write it to the server log.
// It returns an empty string, and keeps no token, once an account exists. Only
// a hash of the token is kept; a new call replaces an earlier token.
func (s *Service) PrepareSetupToken(ctx context.Context) (string, error) {
	count, err := s.users.Count(ctx)
	if err != nil {
		return "", err
	}
	s.setupTokenMu.Lock()
	defer s.setupTokenMu.Unlock()
	if count > 0 {
		s.setupTokenHash = nil
		return "", nil
	}
	var buf [SetupTokenBytes]byte
	if _, err := rand.Read(buf[:]); err != nil {
		return "", err
	}
	token := hex.EncodeToString(buf[:])
	sum := sha256.Sum256([]byte(token))
	s.setupTokenHash = sum[:]
	return token, nil
}

// checkSetupToken compares a submitted setup token with the one of this
// process. Both sides are hashed to a fixed length first, so the comparison
// takes the same time whatever was submitted.
func (s *Service) checkSetupToken(submitted string) error {
	s.setupTokenMu.Lock()
	stored := s.setupTokenHash
	s.setupTokenMu.Unlock()
	if stored == nil {
		return apperr.New(apperr.CodeSetupTokenUnavailable,
			"Für diesen Serverstart gibt es kein Setup-Token. Starte den Server neu; er schreibt dann ein neues Setup-Token in sein Log.")
	}
	sum := sha256.Sum256([]byte(submitted))
	if submitted == "" || subtle.ConstantTimeCompare(sum[:], stored) != 1 {
		return apperr.New(apperr.CodeSetupTokenInvalid,
			"Das Setup-Token fehlt oder ist falsch. Du findest es im Log des Servers (Container-Log), in der Zeile mit „setup_token“.")
	}
	return nil
}

// dropSetupToken forgets the setup token once an account exists.
func (s *Service) dropSetupToken() {
	s.setupTokenMu.Lock()
	s.setupTokenHash = nil
	s.setupTokenMu.Unlock()
}
