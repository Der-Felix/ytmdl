package subscriptions

import (
	"context"
	"errors"
	"sort"
	"strings"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/matcher"
	"ytdm/backend/internal/music"
)

// MaxMatchNames is how many names one MatchNames call accepts. Every name
// costs one provider search, and Deezer paces those, so a long list is sent
// in several requests and the web app can show its progress between them.
const MaxMatchNames = 50

// maxMatchCandidates is how many search results a name keeps for the choice
// in the preview.
const maxMatchCandidates = 5

// MatchStatus says how a name was matched to a provider artist.
type MatchStatus string

const (
	// MatchMatched means exactly one artist carries the name, or one of them
	// clearly has more fans than the others.
	MatchMatched MatchStatus = "matched"
	// MatchSubscribed means the matched artist is already subscribed.
	MatchSubscribed MatchStatus = "subscribed"
	// MatchAmbiguous means the search found artists, but none of them carries
	// exactly that name, or several do and none stands out. The candidates
	// are offered for a choice.
	MatchAmbiguous MatchStatus = "ambiguous"
	// MatchNotFound means the search found nothing.
	MatchNotFound MatchStatus = "not_found"
	// MatchFailed means the search itself failed, for example because the
	// provider was not reachable. Asking again may succeed.
	MatchFailed MatchStatus = "failed"
)

// MatchCandidate is one provider artist offered for a name.
type MatchCandidate struct {
	SourceID  string `json:"source_id"`
	Name      string `json:"name"`
	ImageURL  string `json:"image_url,omitempty"`
	SourceURL string `json:"source_url,omitempty"`
	Fans      int    `json:"fans,omitempty"`
	// Exact says whether the artist's name is the searched name, ignoring
	// case, accents, punctuation and a leading article.
	Exact bool `json:"exact"`
	// SubscriptionID is set when the artist is already subscribed.
	SubscriptionID string `json:"subscription_id,omitempty"`
}

// NameMatch is the outcome for one name.
type NameMatch struct {
	// Name is the name as it was sent, trimmed.
	Name   string      `json:"name"`
	Status MatchStatus `json:"status"`
	// Candidates are the artists to choose from, best first. Selected is the
	// index of the one the preview should offer first, or -1 when there is
	// none.
	Candidates []MatchCandidate `json:"candidates"`
	Selected   int              `json:"selected"`
	// Error explains a failed search.
	Error string `json:"error,omitempty"`
}

// MatchResult answers one MatchNames call.
type MatchResult struct {
	Provider string      `json:"provider"`
	Matches  []NameMatch `json:"matches"`
	// Duplicates counts the names that were dropped because an earlier name
	// in the same request normalises to the same key.
	Duplicates int `json:"duplicates"`
}

// MatchNames looks up a list of artist names on a metadata provider, for
// example a list an AI assistant suggested, and says for each which artist it
// most likely means and whether that artist is already subscribed.
//
// Nothing is subscribed here: the caller shows the result for review and then
// subscribes the chosen artists one by one.
func (s *Service) MatchNames(ctx context.Context, providerName string, names []string) (*MatchResult, error) {
	if s.discography == nil {
		return nil, apperr.New(apperr.CodeInternal, "Artist search is not available.")
	}
	resolved, err := s.providerName(providerName)
	if err != nil {
		return nil, err
	}

	cleaned := make([]string, 0, len(names))
	for _, name := range names {
		if name = strings.TrimSpace(name); name != "" {
			cleaned = append(cleaned, name)
		}
	}
	if len(cleaned) == 0 {
		return nil, apperr.New(apperr.CodeInvalidRequest, "Send at least one artist name.")
	}
	if len(cleaned) > MaxMatchNames {
		return nil, apperr.Newf(apperr.CodeInvalidRequest,
			"Send at most %d names per request.", MaxMatchNames)
	}

	result := &MatchResult{Provider: resolved, Matches: make([]NameMatch, 0, len(cleaned))}
	seen := make(map[string]bool, len(cleaned))
	for _, name := range cleaned {
		key := matchKey(name)
		if seen[key] {
			result.Duplicates++
			continue
		}
		seen[key] = true

		match, err := s.matchName(ctx, resolved, name, key)
		if err != nil {
			return nil, err
		}
		result.Matches = append(result.Matches, match)
	}
	return result, nil
}

// matchName searches one name. Only a cancelled request or a failing
// database ends the whole call; a failed search is reported for that name.
func (s *Service) matchName(ctx context.Context, providerName, name, key string) (NameMatch, error) {
	match := NameMatch{Name: name, Candidates: []MatchCandidate{}, Selected: -1}

	artists, err := s.discography.SearchArtists(ctx, providerName, name)
	if err != nil {
		if ctxErr := ctx.Err(); ctxErr != nil {
			return match, ctxErr
		}
		if errors.Is(err, context.Canceled) || errors.Is(err, context.DeadlineExceeded) {
			return match, err
		}
		match.Status = MatchFailed
		match.Error = apperr.MessageOf(err)
		return match, nil
	}

	candidates := rankCandidates(artists, key)
	for i := range candidates {
		sub, err := s.FindBySource(ctx, providerName, candidates[i].SourceID)
		if err != nil {
			return match, err
		}
		if sub != nil {
			candidates[i].SubscriptionID = sub.ID
		}
	}
	match.Candidates = candidates
	match.Status, match.Selected = classifyCandidates(candidates)
	return match, nil
}

// rankCandidates keeps the artists that could be meant, exact name matches
// first and, among those, the one with the most fans first. Otherwise the
// provider's own order is kept: it is its relevance ranking.
func rankCandidates(artists []music.Artist, key string) []MatchCandidate {
	out := make([]MatchCandidate, 0, len(artists))
	seen := make(map[string]bool, len(artists))
	for _, a := range artists {
		id := strings.TrimSpace(a.SourceID)
		if id == "" {
			id = strings.TrimSpace(a.ID)
		}
		if id == "" || seen[id] {
			continue
		}
		seen[id] = true
		out = append(out, MatchCandidate{
			SourceID:  id,
			Name:      a.Name,
			ImageURL:  a.ImageURL,
			SourceURL: a.SourceURL,
			Fans:      a.Fans,
			Exact:     key != "" && matchKey(a.Name) == key,
		})
	}
	sort.SliceStable(out, func(i, j int) bool {
		if out[i].Exact != out[j].Exact {
			return out[i].Exact
		}
		if out[i].Exact {
			return out[i].Fans > out[j].Fans
		}
		return false
	})
	if len(out) > maxMatchCandidates {
		out = out[:maxMatchCandidates]
	}
	return out
}

// classifyCandidates decides the status from ranked candidates. Two artists
// of the same name are told apart by their fans: the first is taken when it
// has at least five times as many as the next one. That keeps a well-known
// artist from becoming a question because a small one shares the name, and
// still asks when two of them are similarly known.
func classifyCandidates(candidates []MatchCandidate) (MatchStatus, int) {
	if len(candidates) == 0 {
		return MatchNotFound, -1
	}
	first := candidates[0]
	if !first.Exact {
		return MatchAmbiguous, 0
	}
	if len(candidates) > 1 && candidates[1].Exact &&
		(first.Fans == 0 || first.Fans < 5*candidates[1].Fans) {
		return MatchAmbiguous, 0
	}
	if first.SubscriptionID != "" {
		return MatchSubscribed, 0
	}
	return MatchMatched, 0
}

var ampersandReplacer = strings.NewReplacer("&", " and ", "+", " and ")

// matchKey is the comparable form of an artist name: case, accents,
// punctuation and a leading article do not count, and "&" and "and" are the
// same.
func matchKey(name string) string {
	key := matcher.NormalizeArtist(ampersandReplacer.Replace(name))
	if key == "" {
		key = strings.ToLower(strings.TrimSpace(name))
	}
	return key
}
