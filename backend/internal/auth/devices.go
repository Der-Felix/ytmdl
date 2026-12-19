package auth

import (
	"context"
	"crypto/rand"
	"encoding/base32"
	"net/netip"
	"strings"
	"sync"
	"time"

	"ytdm/backend/internal/apperr"
)

const deviceTTL = 5 * time.Minute
const deviceInterval = 5 * time.Second

// maxDeviceGrants bounds the whole pool of pending sign-ins,
// maxDeviceGrantsPerSource the share one source may hold of it.
const maxDeviceGrants = 128
const maxDeviceGrantsPerSource = 5

// maxDeviceGrantsPerNetwork caps an IPv6 /48 as a whole: a connection with a
// delegated /56 or /48 holds many /64 sources and could otherwise fill the pool.
const maxDeviceGrantsPerNetwork = 16

// maxDeviceStartsPerSource limits starts per source within deviceTTL;
// maxDeviceAttemptsPerUser limits each of preview, confirm and deny per user.
const maxDeviceStartsPerSource = 10
const maxDeviceAttemptsPerUser = 10

// maxDeviceRecordKeys bounds every attempt map. It only guards rate budgets:
// the pending limit per source is counted from the pool itself, so evicting a
// record can never reset it.
const maxDeviceRecordKeys = 1024

// Pending device grants deliberately live only in this process. Restarting the
// server invalidates pending codes; established sessions use normal persistence.
// Neither raw device secrets nor short codes are retained or logged.
type deviceGrants struct {
	mu            sync.Mutex
	grants        map[string]*deviceGrant
	starts        map[string][]time.Time
	previews      map[string][]time.Time
	confirmations map[string][]time.Time
	denials       map[string][]time.Time
}

type deviceGrant struct {
	codeHash, name, userID, sessionID string
	// source is the grouped address the pending limit counts against,
	// network its IPv6 /48 (empty for IPv4), clientIP the address shown to
	// the approving user.
	source, network, clientIP    string
	requested, expires, nextPoll time.Time
}

type DeviceStart struct {
	DeviceCode string `json:"device_code"`
	UserCode   string `json:"user_code"`
	ExpiresIn  int    `json:"expires_in"`
	Interval   int    `json:"interval"`
}

// DevicePreview tells the approving user what is asking for access. The name
// is chosen by the device itself; the address is the one the server resolved
// for the request that started the sign-in.
type DevicePreview struct {
	DeviceName    string    `json:"device_name"`
	ExpiresAt     time.Time `json:"expires_at"`
	RequestedAt   time.Time `json:"requested_at"`
	SourceAddress string    `json:"source_address"`
}

func normalizeDeviceCode(code string) string {
	return strings.ToUpper(strings.ReplaceAll(strings.TrimSpace(code), "-", ""))
}

// deviceSource groups a client address into the unit the per-source limits
// count against. An IPv6 client usually controls a whole /64, so every address
// in it is one source; an IPv4-mapped IPv6 address is the IPv4 address it
// carries. A value that is not an address is used as it is.
func deviceSource(ip string) string {
	source, _ := deviceSourceAndNetwork(ip)
	return source
}

// deviceSourceAndNetwork also returns the IPv6 /48 the source belongs to, or
// "" for IPv4 and values that are not addresses.
func deviceSourceAndNetwork(ip string) (string, string) {
	addr, err := netip.ParseAddr(strings.TrimSpace(ip))
	if err != nil {
		return ip, ""
	}
	addr = addr.Unmap().WithZone("")
	if addr.Is6() {
		source, err := addr.Prefix(64)
		network, err48 := addr.Prefix(48)
		if err == nil && err48 == nil {
			return source.String(), network.String()
		}
	}
	return addr.String(), ""
}

func (d *deviceGrants) prune(now time.Time) {
	if d.grants == nil {
		d.grants = make(map[string]*deviceGrant)
	}
	for _, records := range []*map[string][]time.Time{&d.starts, &d.previews, &d.confirmations, &d.denials} {
		if *records == nil {
			*records = make(map[string][]time.Time)
		}
	}
	for key, grant := range d.grants {
		if !now.Before(grant.expires) {
			delete(d.grants, key)
		}
	}
	for _, records := range []map[string][]time.Time{d.starts, d.previews, d.confirmations, d.denials} {
		for key, attempts := range records {
			valid := attempts[:0]
			for _, attempt := range attempts {
				if now.Sub(attempt) < deviceTTL {
					valid = append(valid, attempt)
				}
			}
			if len(valid) == 0 {
				delete(records, key)
			} else {
				records[key] = valid
			}
		}
	}
}

// deviceAdmit records an attempt if the key still has budget. Unknown codes get
// the same answer as expired or already-used codes. The key set is bounded by
// dropping records, not by refusing new keys: keys derive from a forwarded
// client address, so refusing them would let a flood of forged addresses lock
// every genuine client out for the whole expiry window. Expired records go
// first, then the one whose last attempt is oldest.
func deviceAdmit(records map[string][]time.Time, key string, now time.Time, maximum int) bool {
	if len(records[key]) >= maximum {
		return false
	}
	if records[key] == nil && len(records) >= maxDeviceRecordKeys {
		deviceEvict(records, now)
	}
	records[key] = append(records[key], now)
	return true
}

func deviceEvict(records map[string][]time.Time, now time.Time) {
	oldestKey, oldest := "", time.Time{}
	for key, attempts := range records {
		if len(attempts) == 0 || now.Sub(attempts[len(attempts)-1]) >= deviceTTL {
			delete(records, key)
			continue
		}
		if last := attempts[len(attempts)-1]; oldestKey == "" || last.Before(oldest) {
			oldestKey, oldest = key, last
		}
	}
	if len(records) >= maxDeviceRecordKeys && oldestKey != "" {
		delete(records, oldestKey)
	}
}

// deviceRetryAfter is how long until the oldest attempt of a key leaves the window.
func deviceRetryAfter(attempts []time.Time, now time.Time) time.Duration {
	if len(attempts) == 0 {
		return time.Second
	}
	return attempts[0].Add(deviceTTL).Sub(now)
}

func deviceInvalid() error {
	return apperr.New(apperr.CodeInvalidRequest, "Der Gerätecode ist ungültig, abgelaufen oder bereits verwendet. Bitte einen neuen Code anfordern.")
}

// deviceLimited carries a wait hint that the handler sends as Retry-After.
func deviceLimited(wait time.Duration) error {
	if wait < time.Second {
		wait = time.Second
	}
	return apperr.NewRetryAfter(apperr.CodeRateLimited, "Bitte kurz warten und erneut versuchen.", wait)
}

func (s *Service) StartDevice(name, ip string) (*DeviceStart, error) {
	name = strings.TrimSpace(name)
	if name == "" || len(name) > 64 || strings.ContainsAny(name, "\r\n\t") {
		return nil, apperr.New(apperr.CodeInvalidRequest, "Bitte einen Gerätenamen mit höchstens 64 Zeichen angeben.")
	}
	d := &s.devices
	d.mu.Lock()
	defer d.mu.Unlock()
	now := time.Now().UTC()
	d.prune(now)
	source, network := deviceSourceAndNetwork(ip)
	// Pending grants are never evicted to make room. The pool and the
	// source's share of it are checked first, so a refused start does not use
	// up the caller's start quota; the answer says when the first slot frees.
	var poolFree, sourceFree, networkFree time.Time
	sourcePending, networkPending := 0, 0
	for _, grant := range d.grants {
		if poolFree.IsZero() || grant.expires.Before(poolFree) {
			poolFree = grant.expires
		}
		if grant.source == source {
			sourcePending++
			if sourceFree.IsZero() || grant.expires.Before(sourceFree) {
				sourceFree = grant.expires
			}
		}
		if network != "" && grant.network == network {
			networkPending++
			if networkFree.IsZero() || grant.expires.Before(networkFree) {
				networkFree = grant.expires
			}
		}
	}
	if sourcePending >= maxDeviceGrantsPerSource {
		return nil, deviceLimited(sourceFree.Sub(now))
	}
	if networkPending >= maxDeviceGrantsPerNetwork {
		return nil, deviceLimited(networkFree.Sub(now))
	}
	if len(d.grants) >= maxDeviceGrants {
		return nil, deviceLimited(poolFree.Sub(now))
	}
	if !deviceAdmit(d.starts, source, now, maxDeviceStartsPerSource) {
		return nil, deviceLimited(deviceRetryAfter(d.starts[source], now))
	}
	raw, hash, err := GenerateSessionToken()
	if err != nil {
		return nil, err
	}
	for attempts := 0; attempts < 8; attempts++ {
		var bytes [5]byte
		if _, err := rand.Read(bytes[:]); err != nil {
			return nil, apperr.Wrap(apperr.CodeInternal, "Gerätecode konnte nicht erstellt werden.", err)
		}
		code := base32.StdEncoding.WithPadding(base32.NoPadding).EncodeToString(bytes[:])
		codeHash := HashToken(code)
		collision := false
		for _, grant := range d.grants {
			if grant.codeHash == codeHash {
				collision = true
			}
		}
		if collision {
			continue
		}
		d.grants[hash] = &deviceGrant{codeHash: codeHash, name: name, source: source, network: network, clientIP: ip, requested: now, expires: now.Add(deviceTTL)}
		return &DeviceStart{DeviceCode: raw, UserCode: code[:4] + "-" + code[4:], ExpiresIn: int(deviceTTL.Seconds()), Interval: int(deviceInterval.Seconds())}, nil
	}
	return nil, apperr.New(apperr.CodeInternal, "Gerätecode konnte nicht erstellt werden.")
}

// pendingDevice finds a grant that still waits for a decision.
func (d *deviceGrants) pendingDevice(code string) (string, *deviceGrant) {
	hash := HashToken(normalizeDeviceCode(code))
	for key, g := range d.grants {
		if g.codeHash == hash && g.userID == "" {
			return key, g
		}
	}
	return "", nil
}

// PreviewDevice doesn't approve anything. The user sees the requesting device
// before explicitly granting it a normal account session. It has its own
// budget, so checking a code does not use up approvals.
func (s *Service) PreviewDevice(code, userID string) (*DevicePreview, error) {
	d := &s.devices
	d.mu.Lock()
	defer d.mu.Unlock()
	now := time.Now().UTC()
	d.prune(now)
	if !deviceAdmit(d.previews, userID, now, maxDeviceAttemptsPerUser) {
		return nil, deviceLimited(deviceRetryAfter(d.previews[userID], now))
	}
	if _, g := d.pendingDevice(code); g != nil {
		return &DevicePreview{DeviceName: g.name, ExpiresAt: g.expires, RequestedAt: g.requested, SourceAddress: g.clientIP}, nil
	}
	return nil, deviceInvalid()
}

func (s *Service) ConfirmDevice(code string, user *User, session *Session) error {
	if user == nil || session == nil || !user.Enabled || session.UserID != user.ID {
		return apperr.New(apperr.CodeUnauthenticated, "Bitte zuerst anmelden.")
	}
	d := &s.devices
	d.mu.Lock()
	defer d.mu.Unlock()
	now := time.Now().UTC()
	d.prune(now)
	if !deviceAdmit(d.confirmations, user.ID, now, maxDeviceAttemptsPerUser) {
		return deviceLimited(deviceRetryAfter(d.confirmations[user.ID], now))
	}
	if _, g := d.pendingDevice(code); g != nil {
		g.userID = user.ID
		g.sessionID = session.ID
		return nil
	}
	return deviceInvalid()
}

// DenyDevice removes a pending grant the user did not start. Its slot is free
// at once, and the waiting device gets the same answer as for an expired or
// used code, which it already treats as the end of the sign-in.
func (s *Service) DenyDevice(code string, user *User) error {
	if user == nil || !user.Enabled {
		return apperr.New(apperr.CodeUnauthenticated, "Bitte zuerst anmelden.")
	}
	d := &s.devices
	d.mu.Lock()
	defer d.mu.Unlock()
	now := time.Now().UTC()
	d.prune(now)
	if !deviceAdmit(d.denials, user.ID, now, maxDeviceAttemptsPerUser) {
		return deviceLimited(deviceRetryAfter(d.denials[user.ID], now))
	}
	if key, g := d.pendingDevice(code); g != nil {
		delete(d.grants, key)
		return nil
	}
	return deviceInvalid()
}

// PollDevice consumes a grant exactly once: an approved grant is removed under
// the lock before any database work, so concurrent polls cannot both exchange it
// and the lock is not held across database round trips. The granting session must
// still exist and be valid at exchange.
func (s *Service) PollDevice(ctx context.Context, raw, ip string) (*AuthResult, string, error) {
	if len(raw) != 64 {
		return nil, "", deviceInvalid()
	}
	d := &s.devices
	d.mu.Lock()
	now := time.Now().UTC()
	d.prune(now)
	key := HashToken(raw)
	g := d.grants[key]
	if g == nil {
		d.mu.Unlock()
		return nil, "", deviceInvalid()
	}
	if now.Before(g.nextPoll) {
		g.nextPoll = now.Add(2 * deviceInterval)
		d.mu.Unlock()
		return nil, "slow_down", nil
	}
	g.nextPoll = now.Add(deviceInterval)
	if g.userID == "" {
		d.mu.Unlock()
		return nil, "authorization_pending", nil
	}
	delete(d.grants, key)
	userID, sessionID, name := g.userID, g.sessionID, g.name
	d.mu.Unlock()

	session, err := s.sessions.GetByID(ctx, sessionID)
	if err != nil || session == nil || session.UserID != userID || !now.Before(session.ExpiresAt) || now.Sub(session.LastSeenAt) > s.inactivityPeriod {
		return nil, "", deviceInvalid()
	}
	user, err := s.users.GetByID(ctx, userID)
	if err != nil || user == nil || !user.Enabled {
		return nil, "", deviceInvalid()
	}
	result, err := s.createSession(ctx, *user, ip, "YTMDL Apple · "+name)
	if err != nil {
		// Nothing was issued: put the grant back so the device can retry.
		d.mu.Lock()
		if time.Now().Before(g.expires) {
			d.grants[key] = g
		}
		d.mu.Unlock()
		return nil, "", err
	}
	return result, "authorized", nil
}
