package auth

import (
	"fmt"
	"strings"
	"sync"
	"testing"
	"time"
	"ytdm/backend/internal/apperr"
)

func TestDeviceGrantExpiryAndAdmission(t *testing.T) {
	svc := &Service{}
	first, err := svc.StartDevice("Apple TV", "fixture")
	if err != nil {
		t.Fatal(err)
	}
	if len(first.DeviceCode) != 64 || len(first.UserCode) != 9 || first.Interval != 5 || first.ExpiresIn != 300 {
		t.Fatal("invalid code contract")
	}
	preview, err := svc.PreviewDevice(strings.ToLower(first.UserCode), "u")
	if err != nil || preview.DeviceName != "Apple TV" {
		t.Fatal("preview missing")
	}
	svc.devices.grants[HashToken(first.DeviceCode)].expires = time.Now().Add(-time.Second)
	if _, err := svc.PreviewDevice(first.UserCode, "u"); err == nil {
		t.Fatal("expired code accepted")
	}
	// Each start is finished before the next, so only the start quota
	// (not the pending limit per source) can refuse the eleventh.
	for i := 1; i < 10; i++ {
		started, err := svc.StartDevice("Apple TV", "fixture")
		if err != nil {
			t.Fatal(err)
		}
		delete(svc.devices.grants, HashToken(started.DeviceCode))
	}
	_, err = svc.StartDevice("Apple TV", "fixture")
	if apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatal("start rate limit missing")
	}
	if wait, ok := apperr.RetryAfter(err); !ok || wait <= 4*time.Minute || wait > deviceTTL {
		t.Fatalf("start limit wait hint: %v", wait)
	}
}

func TestDeviceConfirmationCannotBeReassigned(t *testing.T) {
	svc := &Service{}
	start, err := svc.StartDevice("Apple TV", "ip")
	if err != nil {
		t.Fatal(err)
	}
	if err := svc.ConfirmDevice(start.UserCode, nil, nil); apperr.CodeOf(err) != apperr.CodeUnauthenticated {
		t.Fatal("anonymous confirmation accepted")
	}
	user := &User{ID: "u", Enabled: true}
	session := &Session{ID: "s", UserID: "u"}
	var wg sync.WaitGroup
	var mu sync.Mutex
	winners := 0
	for i := 0; i < 8; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if svc.ConfirmDevice(start.UserCode, user, session) == nil {
				mu.Lock()
				winners++
				mu.Unlock()
			}
		}()
	}
	wg.Wait()
	if winners != 1 {
		t.Fatalf("confirmed %d times", winners)
	}
	if _, err := svc.PreviewDevice(start.UserCode, "other"); err == nil {
		t.Fatal("already-approved code disclosed")
	}
}

func TestDeviceSecretSeparatedAndPollingBackoff(t *testing.T) {
	svc := &Service{}
	start, err := svc.StartDevice("Apple TV", "ip")
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := svc.PollDevice(t.Context(), start.UserCode, "ip"); err == nil {
		t.Fatal("short code can exchange a session")
	}
	_, state, err := svc.PollDevice(t.Context(), start.DeviceCode, "ip")
	if err != nil || state != "authorization_pending" {
		t.Fatal("pending state missing")
	}
	_, state, err = svc.PollDevice(t.Context(), start.DeviceCode, "ip")
	if err != nil || state != "slow_down" {
		t.Fatal("poll backoff missing")
	}
	for i := 0; i < 10; i++ {
		_, _ = svc.PreviewDevice("WRONG-CODE", "user")
	}
	if _, err := svc.PreviewDevice(start.UserCode, "user"); apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatal("guess limit missing")
	}
}

func TestDeviceStartRefusedAtCapacityKeepsCallerQuota(t *testing.T) {
	svc := &Service{}
	svc.devices.grants = make(map[string]*deviceGrant)
	for i := 0; i < maxDeviceGrants; i++ {
		svc.devices.grants[fmt.Sprint(i)] = &deviceGrant{expires: time.Now().Add(time.Minute)}
	}
	for i := 0; i < 15; i++ {
		if _, err := svc.StartDevice("Apple TV", "ip"); apperr.CodeOf(err) != apperr.CodeRateLimited {
			t.Fatal("start accepted while the grant table is full")
		}
	}
	svc.devices.grants = make(map[string]*deviceGrant)
	for i := 0; i < 10; i++ {
		started, err := svc.StartDevice("Apple TV", "ip")
		if err != nil {
			t.Fatalf("refused starts consumed the caller's quota: %v", err)
		}
		// Finished at once, so the pending limit per source stays out of the way.
		delete(svc.devices.grants, HashToken(started.DeviceCode))
	}
}

func TestDeviceAdmissionKeyCapEvictsInsteadOfRefusingNewKeys(t *testing.T) {
	records := make(map[string][]time.Time)
	now := time.Now()
	for i := 0; i < 1024; i++ {
		records[fmt.Sprint(i)] = []time.Time{now}
	}
	if !deviceAdmit(records, "new-client", now, 10) {
		t.Fatal("a full key table locked out a new client")
	}
	if len(records) != 1024 || len(records["new-client"]) != 1 {
		t.Fatalf("key table not bounded: %d keys", len(records))
	}
}

func TestDeviceSourceGroupsIPv6ByPrefixAndUnmapsIPv4(t *testing.T) {
	for _, tc := range []struct{ a, b string }{
		{"2001:db8:1:2::1", "2001:db8:1:2:ffff::9"},
		{"::ffff:192.0.2.7", "192.0.2.7"},
		{"fe80::1%eth0", "fe80::2"},
	} {
		if deviceSource(tc.a) != deviceSource(tc.b) {
			t.Fatalf("%s and %s are different sources", tc.a, tc.b)
		}
	}
	for _, tc := range []struct{ a, b string }{
		{"2001:db8:1:2::1", "2001:db8:1:3::1"},
		{"192.0.2.7", "192.0.2.8"},
	} {
		if deviceSource(tc.a) == deviceSource(tc.b) {
			t.Fatalf("%s and %s share a source", tc.a, tc.b)
		}
	}
}

func TestDevicePendingLimitPerSource(t *testing.T) {
	svc := &Service{}
	for i := 0; i < maxDeviceGrantsPerSource; i++ {
		if _, err := svc.StartDevice("Apple TV", "203.0.113.5"); err != nil {
			t.Fatal(err)
		}
	}
	_, err := svc.StartDevice("Apple TV", "203.0.113.5")
	if apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatal("sixth pending sign-in from one source accepted")
	}
	if wait, ok := apperr.RetryAfter(err); !ok || wait <= 4*time.Minute || wait > deviceTTL {
		t.Fatalf("wait hint not derived from the expiry: %v", wait)
	}
	if _, err := svc.StartDevice("Apple TV", "::ffff:203.0.113.5"); apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatal("IPv4-mapped address escaped the limit")
	}
	if _, err := svc.StartDevice("Apple TV", "203.0.113.6"); err != nil {
		t.Fatalf("one source blocked another: %v", err)
	}
	if len(svc.devices.grants) != maxDeviceGrantsPerSource+1 {
		t.Fatalf("pending grants: %d", len(svc.devices.grants))
	}
}

func TestDevicePendingLimitSharedWithinIPv6Prefix(t *testing.T) {
	svc := &Service{}
	for i := 0; i < maxDeviceGrantsPerSource; i++ {
		if _, err := svc.StartDevice("Apple TV", fmt.Sprintf("2001:db8:5:6::%x", i+1)); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := svc.StartDevice("Apple TV", "2001:db8:5:6:abcd::1"); apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatal("another address of the same /64 escaped the limit")
	}
	if _, err := svc.StartDevice("Apple TV", "2001:db8:5:7::1"); err != nil {
		t.Fatalf("a neighbouring /64 was blocked: %v", err)
	}
}

func TestDeviceSlotFreedByDenialAndExpiry(t *testing.T) {
	svc := &Service{}
	starts := make([]*DeviceStart, 0, maxDeviceGrantsPerSource)
	for i := 0; i < maxDeviceGrantsPerSource; i++ {
		started, err := svc.StartDevice("Apple TV", "198.51.100.1")
		if err != nil {
			t.Fatal(err)
		}
		starts = append(starts, started)
	}
	user := &User{ID: "u", Enabled: true}
	full := func() {
		t.Helper()
		if _, err := svc.StartDevice("Apple TV", "198.51.100.1"); apperr.CodeOf(err) != apperr.CodeRateLimited {
			t.Fatal("source not full")
		}
	}
	full()
	if err := svc.DenyDevice(starts[0].UserCode, user); err != nil {
		t.Fatal(err)
	}
	if _, _, err := svc.PollDevice(t.Context(), starts[0].DeviceCode, "198.51.100.1"); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Fatal("denied device not told the sign-in ended")
	}
	if _, err := svc.StartDevice("Apple TV", "198.51.100.1"); err != nil {
		t.Fatalf("denial did not free the slot: %v", err)
	}
	full()
	svc.devices.grants[HashToken(starts[1].DeviceCode)].expires = time.Now().Add(-time.Second)
	if _, err := svc.StartDevice("Apple TV", "198.51.100.1"); err != nil {
		t.Fatalf("expiry did not free the slot: %v", err)
	}
	full()
	if err := svc.DenyDevice(starts[2].UserCode, user); err != nil {
		t.Fatal(err)
	}
	if err := svc.DenyDevice(starts[2].UserCode, user); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Fatal("denied twice")
	}
	if err := svc.ConfirmDevice(starts[3].UserCode, user, &Session{ID: "s", UserID: "u"}); err != nil {
		t.Fatal(err)
	}
	if err := svc.DenyDevice(starts[3].UserCode, user); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Fatal("an approved sign-in can be denied afterwards")
	}
	if err := svc.DenyDevice(starts[4].UserCode, nil); apperr.CodeOf(err) != apperr.CodeUnauthenticated {
		t.Fatal("anonymous denial accepted")
	}
}

func TestDevicePoolFullRefusesWithoutEvicting(t *testing.T) {
	svc := &Service{}
	svc.devices.grants = make(map[string]*deviceGrant)
	soonest := time.Now().Add(90 * time.Second)
	for i := 0; i < maxDeviceGrants; i++ {
		svc.devices.grants[fmt.Sprint(i)] = &deviceGrant{source: fmt.Sprint("other", i), expires: soonest.Add(time.Duration(i) * time.Second)}
	}
	_, err := svc.StartDevice("Apple TV", "192.0.2.50")
	if apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatal("start accepted while the pool is full")
	}
	if wait, ok := apperr.RetryAfter(err); !ok || wait > 90*time.Second || wait < 80*time.Second {
		t.Fatalf("wait hint not derived from the soonest expiry: %v", wait)
	}
	if len(svc.devices.grants) != maxDeviceGrants {
		t.Fatal("a pending grant was evicted")
	}
}

func TestDevicePendingLimitSurvivesRecordEviction(t *testing.T) {
	svc := &Service{}
	for i := 0; i < maxDeviceGrantsPerSource; i++ {
		if _, err := svc.StartDevice("Apple TV", "192.0.2.80"); err != nil {
			t.Fatal(err)
		}
	}
	// Fill the start records with other sources, which evicts this one's.
	later := time.Now().UTC().Add(time.Second)
	for i := 0; i < maxDeviceRecordKeys; i++ {
		deviceAdmit(svc.devices.starts, fmt.Sprint("flood", i), later, maxDeviceStartsPerSource)
	}
	if _, ok := svc.devices.starts[deviceSource("192.0.2.80")]; ok {
		t.Fatal("fixture did not evict the record")
	}
	if _, err := svc.StartDevice("Apple TV", "192.0.2.80"); apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatal("evicting the start record reset the pending limit")
	}
}

func TestDeviceRecordEvictionDropsExpiredThenOldest(t *testing.T) {
	now := time.Now()
	records := make(map[string][]time.Time)
	for i := 0; i < maxDeviceRecordKeys; i++ {
		records[fmt.Sprint(i)] = []time.Time{now.Add(-time.Duration(i) * time.Millisecond)}
	}
	records["expired-a"] = []time.Time{now.Add(-deviceTTL - time.Second)}
	delete(records, "0")
	records["expired-b"] = []time.Time{now.Add(-deviceTTL)}
	delete(records, "1")
	deviceAdmit(records, "new", now, 10)
	if _, ok := records["expired-a"]; ok {
		t.Fatal("expired record kept")
	}
	if _, ok := records["expired-b"]; ok {
		t.Fatal("expired record kept")
	}
	if len(records) != maxDeviceRecordKeys-1 {
		t.Fatalf("live record evicted although expired ones made room: %d", len(records))
	}
	for i := len(records); len(records) < maxDeviceRecordKeys; i++ {
		records[fmt.Sprint("fill", i)] = []time.Time{now}
	}
	oldest := fmt.Sprint(maxDeviceRecordKeys - 1)
	deviceAdmit(records, "newer", now, 10)
	if _, ok := records[oldest]; ok || len(records) != maxDeviceRecordKeys || records["newer"] == nil {
		t.Fatal("the oldest record was not the one evicted")
	}
}

func TestDevicePreviewAndConfirmBudgetsAreSeparate(t *testing.T) {
	svc := &Service{}
	start, err := svc.StartDevice("Wohnzimmer", "192.0.2.90")
	if err != nil {
		t.Fatal(err)
	}
	for i := 0; i < maxDeviceAttemptsPerUser; i++ {
		preview, err := svc.PreviewDevice(start.UserCode, "u")
		if err != nil {
			t.Fatal(err)
		}
		if preview.SourceAddress != "192.0.2.90" || preview.RequestedAt.IsZero() || !preview.ExpiresAt.Equal(preview.RequestedAt.Add(deviceTTL)) {
			t.Fatalf("preview details: %+v", preview)
		}
	}
	if _, err := svc.PreviewDevice(start.UserCode, "u"); apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatal("preview budget missing")
	}
	if err := svc.ConfirmDevice(start.UserCode, &User{ID: "u", Enabled: true}, &Session{ID: "s", UserID: "u"}); err != nil {
		t.Fatalf("previews used up the approval budget: %v", err)
	}
}

func TestDevicePendingLimitPerIPv6Network(t *testing.T) {
	svc := &Service{}
	accepted := 0
	for i := 0; i < 26; i++ {
		for j := 0; j < maxDeviceGrantsPerSource; j++ {
			_, err := svc.StartDevice("Apple TV", fmt.Sprintf("2001:db8:7:%x::%x", i, j+1))
			if err == nil {
				accepted++
				continue
			}
			if apperr.CodeOf(err) != apperr.CodeRateLimited {
				t.Fatal(err)
			}
			if wait, ok := apperr.RetryAfter(err); !ok || wait <= 4*time.Minute || wait > deviceTTL {
				t.Fatalf("wait hint not derived from the expiry: %v", wait)
			}
		}
	}
	if accepted != maxDeviceGrantsPerNetwork || len(svc.devices.grants) != maxDeviceGrantsPerNetwork {
		t.Fatalf("one /48 holds %d pending sign-ins", len(svc.devices.grants))
	}
	if _, err := svc.StartDevice("Apple TV", "192.0.2.10"); err != nil {
		t.Fatalf("an IPv4 device was blocked: %v", err)
	}
	if _, err := svc.StartDevice("Apple TV", "2001:db8:8::1"); err != nil {
		t.Fatalf("a device from another /48 was blocked: %v", err)
	}
}
