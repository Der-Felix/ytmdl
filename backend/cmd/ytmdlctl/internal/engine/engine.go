// Package engine defines the container engine abstraction and detection logic.
package engine

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"time"

	"ytdm/backend/cmd/ytmdlctl/internal/manifest"
	"ytdm/backend/cmd/ytmdlctl/internal/runner"
)

const (
	// ComposeFileGHCR is the canonical GHCR compose filename.
	ComposeFileGHCR = "compose.ghcr.yaml"
	// ComposeFileOverride is the optional host-specific override filename.
	ComposeFileOverride = "compose.ghcr.override.yaml"
	// ComposeFilePodman supplies rootless Podman user mapping, before host overrides.
	ComposeFilePodman = "compose.ghcr.podman.yaml"
)

// ComposeArgs builds the base compose CLI arguments for the given compose file.
// When targeting compose.ghcr.yaml, it automatically appends -f compose.ghcr.override.yaml
// if that override file exists in the project directory.
func ComposeArgs(projectDir, composeFile string) []string {
	return ComposeArgsForEngine("docker", projectDir, composeFile)
}

// ComposeArgsForEngine selects engine-specific settings and then host overrides.
func ComposeArgsForEngine(binary, projectDir, composeFile string) []string {
	args := []string{"compose", "-f", composeFile}
	if filepath.Base(composeFile) == ComposeFileGHCR {
		files := []string{ComposeFileOverride}
		if binary == "podman" {
			files = append([]string{ComposeFilePodman}, files...)
		}
		for _, file := range files {
			overridePath := file
			checkPath := file
			if projectDir != "" {
				checkPath = filepath.Join(projectDir, file)
			} else if filepath.IsAbs(composeFile) {
				checkPath = filepath.Join(filepath.Dir(composeFile), file)
			}
			if filepath.IsAbs(composeFile) {
				overridePath = checkPath
			}
			if fi, err := os.Stat(checkPath); err == nil && !fi.IsDir() {
				args = append(args, "-f", overridePath)
			}
		}
	}
	res := make([]string, len(args))
	copy(res, args)
	return res
}

var (
	// ErrNoEngineFound is returned when neither Docker nor Podman Compose is available.
	ErrNoEngineFound = errors.New("neither docker compose nor podman compose is available in PATH")
	// ErrAmbiguousEngine is returned when both engines are present and neither unambiguously owns the project.
	ErrAmbiguousEngine = errors.New("both docker compose and podman compose are installed; explicit --engine is required")
)

var digestRegex = regexp.MustCompile(`^sha256:[0-9a-f]{64}$`)

// Engine abstracts container engine operations without Go SDKs.
type Engine interface {
	Name() string
	ComposeVersion(ctx context.Context) (string, error)
	IsServiceRunning(ctx context.Context, projectDir, composeFile, service string) (bool, error)
	Port(ctx context.Context, projectDir, composeFile, service string, containerPort int) (string, error)
	InspectImageDigest(ctx context.Context, imageRef string) (string, error)
	PS(ctx context.Context, projectDir, composeFile string, args ...string) (*runner.RunResult, error)
	Exec(ctx context.Context, projectDir, composeFile, service string, stdin io.Reader, command ...string) (*runner.RunResult, error)
	ExecStream(ctx context.Context, projectDir, composeFile, service string, stdin io.Reader, stdout io.Writer, command ...string) (*runner.RunResult, error)
	Config(ctx context.Context, projectDir, composeFile string, envOverrides map[string]string) (*runner.RunResult, error)
	Pull(ctx context.Context, projectDir, composeFile string, envOverrides map[string]string, services ...string) (*runner.RunResult, error)
	UpServices(ctx context.Context, projectDir, composeFile string, envOverrides map[string]string, services ...string) (*runner.RunResult, error)
	StopServices(ctx context.Context, projectDir, composeFile string, services ...string) (*runner.RunResult, error)
	GetServiceContainerID(ctx context.Context, projectDir, composeFile, service string) (string, error)
	InspectContainerImage(ctx context.Context, containerID string) (imageRef, imageID string, err error)
	ContainerStartedAt(ctx context.Context, containerID string) (time.Time, error)
	ContainerLogs(ctx context.Context, containerID string, since time.Time) (*runner.RunResult, error)
	VerifyImageDigest(ctx context.Context, imageRef, expectedDigest string) error
	VerifyImageAnyDigest(ctx context.Context, imageRef string, expectedDigests []string) error
	VerifyImageDualDigests(ctx context.Context, imageRef, expectedIndexDigest, expectedPlatformDigest string) error
	InspectImageRepoDigests(ctx context.Context, imageRef string) ([]string, error)
	InspectImageID(ctx context.Context, imageRef string) (string, error)
	TargetPlatform(ctx context.Context) (string, error)
	InspectImagePlatform(ctx context.Context, imageRef string) (string, error)
}

// BaseEngine implements Engine using a ProcessRunner.
type BaseEngine struct {
	binary string
	runner runner.ProcessRunner
}

// Name returns the engine binary name ("docker" or "podman").
func (e *BaseEngine) Name() string {
	return e.binary
}

// ComposeVersion queries the engine's compose version.
func (e *BaseEngine) ComposeVersion(ctx context.Context) (string, error) {
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"compose", "version"},
	})
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(res.Stdout)), nil
}

// IsServiceRunning inspects if a service is actively running for the given compose project.
func (e *BaseEngine) IsServiceRunning(ctx context.Context, projectDir, composeFile, service string) (bool, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "ps", "--format", "{{.Service}}")
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       cmdArgs,
		Dir:        projectDir,
	})
	if err != nil {
		return false, err
	}
	services := strings.Split(string(res.Stdout), "\n")
	for _, s := range services {
		if strings.TrimSpace(s) == service {
			return true, nil
		}
	}
	return false, nil
}

// Port queries the host-forwarded port for a service's container port.
func (e *BaseEngine) Port(ctx context.Context, projectDir, composeFile, service string, containerPort int) (string, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "port", service, strconv.Itoa(containerPort))
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       cmdArgs,
		Dir:        projectDir,
	})
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(res.Stdout)), nil
}

type imageInspectEntry struct {
	ID           string   `json:"Id"`
	Digest       string   `json:"Digest"`
	RepoDigests  []string `json:"RepoDigests"`
	Architecture string   `json:"Architecture"`
	Os           string   `json:"Os"`
	Descriptor   struct {
		Digest    string `json:"digest"`
		MediaType string `json:"mediaType"`
	} `json:"Descriptor"`
}

// VerifyImageDigest verifies that imageRef contains expectedDigest for its repository.
// This check is exact-digest driven and completely order-independent.
func (e *BaseEngine) VerifyImageDigest(ctx context.Context, imageRef, expectedDigest string) error {
	return e.VerifyImageAnyDigest(ctx, imageRef, []string{expectedDigest})
}

// VerifyImageAnyDigest verifies that imageRef contains at least one of expectedDigests in its repository digests.
func (e *BaseEngine) VerifyImageAnyDigest(ctx context.Context, imageRef string, expectedDigests []string) error {
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"image", "inspect", imageRef},
	})
	if err != nil {
		return err
	}
	if res.ExitCode != 0 {
		return fmt.Errorf("inspect image %s failed (exit %d): %s", imageRef, res.ExitCode, res.Stderr)
	}
	return VerifyAnyExpectedDigest(res.Stdout, imageRef, expectedDigests)
}

// VerifyImageDualDigests proves both release index membership and the actual
// platform image identity, including stores that retain only one RepoDigest.
func (e *BaseEngine) VerifyImageDualDigests(ctx context.Context, imageRef, expectedIndexDigest, expectedPlatformDigest string) error {
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"image", "inspect", imageRef},
	})
	if err != nil || res == nil || res.ExitCode != 0 {
		return errors.New("pulled image inspection unavailable")
	}
	if err := VerifyBothExpectedDigests(res.Stdout, imageRef, expectedIndexDigest, expectedPlatformDigest); err == nil {
		return nil
	}
	// Docker commonly retains only the index RepoDigest; Podman may retain only
	// the selected platform digest. Prove the complete chain through immutable
	// registry manifests instead of requiring two local aliases for one image.
	if !digestRegex.MatchString(expectedIndexDigest) || !digestRegex.MatchString(expectedPlatformDigest) {
		return errors.New("invalid expected release image digests")
	}
	if err := VerifyAnyExpectedDigest(res.Stdout, imageRef, []string{expectedIndexDigest, expectedPlatformDigest}); err != nil {
		return errors.New("pulled image is not associated with either expected release digest")
	}
	entries, err := parseInspectEntries(res.Stdout)
	if err != nil {
		return errors.New("pulled image configuration identity is unavailable")
	}
	// Podman reports the config ID as bare hex; Docker prefixes it with sha256.
	if len(entries[0].ID) == 64 {
		entries[0].ID = "sha256:" + entries[0].ID
	}
	if !digestRegex.MatchString(entries[0].ID) {
		return errors.New("pulled image configuration identity is unavailable")
	}
	repository := normalizeExpectedRepo(imageRef)
	inspectManifest := func(digest string) ([]byte, error) {
		manifestResult, manifestErr := e.runner.Run(ctx, runner.RunRequest{
			Executable: e.binary,
			Args:       []string{"manifest", "inspect", repository + "@" + digest},
		})
		if manifestErr != nil || manifestResult == nil || manifestResult.ExitCode != 0 {
			return nil, errors.New("immutable release manifest verification unavailable")
		}
		return manifestResult.Stdout, nil
	}
	indexData, err := inspectManifest(expectedIndexDigest)
	if err != nil {
		return err
	}
	var index struct {
		Manifests []struct {
			Digest   string `json:"digest"`
			Platform struct {
				OS           string `json:"os"`
				Architecture string `json:"architecture"`
			} `json:"platform"`
		} `json:"manifests"`
	}
	if err := json.Unmarshal(indexData, &index); err != nil {
		return errors.New("invalid immutable release index")
	}
	linked := false
	for _, descriptor := range index.Manifests {
		if descriptor.Digest == expectedPlatformDigest && descriptor.Platform.OS == entries[0].Os && descriptor.Platform.Architecture == entries[0].Architecture {
			linked = true
		}
	}
	if !linked {
		return errors.New("release index does not contain the expected image platform and digest")
	}
	platformData, err := inspectManifest(expectedPlatformDigest)
	if err != nil {
		return err
	}
	var platform struct {
		Config struct {
			Digest string `json:"digest"`
		} `json:"config"`
	}
	if err := json.Unmarshal(platformData, &platform); err != nil || !digestRegex.MatchString(platform.Config.Digest) {
		return errors.New("invalid immutable release platform configuration")
	}
	entry := entries[0]
	// Containerd image stores (Docker 29+) identify images by an index or
	// manifest descriptor instead of the config digest used by classic stores.
	descriptorIdentity := entry.ID == entry.Descriptor.Digest && ((entry.ID == expectedIndexDigest && (entry.Descriptor.MediaType == "application/vnd.oci.image.index.v1+json" || entry.Descriptor.MediaType == "application/vnd.docker.distribution.manifest.list.v2+json")) ||
		(entry.ID == expectedPlatformDigest && (entry.Descriptor.MediaType == "application/vnd.oci.image.manifest.v1+json" || entry.Descriptor.MediaType == "application/vnd.docker.distribution.manifest.v2+json")))
	if platform.Config.Digest != entry.ID && !descriptorIdentity {
		return errors.New("pulled image configuration does not match the verified release platform")
	}
	return nil
}

// TargetPlatform detects and returns the normalized container engine host platform (e.g. "linux/amd64" or "linux/arm64").
func (e *BaseEngine) TargetPlatform(ctx context.Context) (string, error) {
	// 1. Try version command
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"version", "--format", "{{json .}}"},
	})
	if err == nil && res.ExitCode == 0 {
		var verData struct {
			Server struct {
				OsArch string `json:"OsArch"`
				Os     string `json:"Os"`
				Arch   string `json:"Arch"`
			} `json:"Server"`
			Client struct {
				OsArch string `json:"OsArch"`
				Os     string `json:"Os"`
				Arch   string `json:"Arch"`
			} `json:"Client"`
		}
		if jsonErr := json.Unmarshal(res.Stdout, &verData); jsonErr == nil {
			if verData.Server.OsArch != "" {
				if norm, err := manifest.NormalizePlatform(verData.Server.OsArch); err == nil {
					return norm, nil
				}
			}
			if verData.Server.Arch != "" {
				osName := verData.Server.Os
				if osName == "" {
					osName = "linux"
				}
				if norm, err := manifest.NormalizePlatform(osName + "/" + verData.Server.Arch); err == nil {
					return norm, nil
				}
			}
			if verData.Client.OsArch != "" {
				if norm, err := manifest.NormalizePlatform(verData.Client.OsArch); err == nil {
					return norm, nil
				}
			}
			if verData.Client.Arch != "" {
				osName := verData.Client.Os
				if osName == "" {
					osName = "linux"
				}
				if norm, err := manifest.NormalizePlatform(osName + "/" + verData.Client.Arch); err == nil {
					return norm, nil
				}
			}
		}
	}

	// 2. Try info command
	infoRes, infoErr := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"info", "--format", "{{json .}}"},
	})
	if infoErr == nil && infoRes.ExitCode == 0 {
		var infoData struct {
			Architecture string `json:"Architecture"`
			OSType       string `json:"OSType"`
			Host         struct {
				Arch string `json:"Arch"`
				OS   string `json:"OS"`
			} `json:"Host"`
		}
		if jsonErr := json.Unmarshal(infoRes.Stdout, &infoData); jsonErr == nil {
			arch := infoData.Host.Arch
			if arch == "" {
				arch = infoData.Architecture
			}
			osName := infoData.Host.OS
			if osName == "" {
				osName = infoData.OSType
			}
			if arch != "" {
				if norm, err := manifest.NormalizePlatform(osName + "/" + arch); err == nil {
					return norm, nil
				}
			}
		}
	}

	// Fallback for mock environments / unit tests without mock version/info output
	fallbackArch := runtime.GOARCH
	return manifest.NormalizePlatform("linux/" + fallbackArch)
}

// InspectImagePlatform inspects and returns the normalized platform of imageRef (e.g. "linux/amd64" or "linux/arm64").
func (e *BaseEngine) InspectImagePlatform(ctx context.Context, imageRef string) (string, error) {
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"image", "inspect", imageRef},
	})
	if err != nil {
		return "", err
	}
	if res.ExitCode != 0 {
		return "", fmt.Errorf("inspect image %s failed (exit %d): %s", imageRef, res.ExitCode, res.Stderr)
	}
	entries, err := parseInspectEntries(res.Stdout)
	if err != nil {
		return "", err
	}
	entry := entries[0]
	if entry.Architecture == "" {
		return "linux/" + runtime.GOARCH, nil
	}
	osName := entry.Os
	if osName == "" {
		osName = "linux"
	}
	return manifest.NormalizePlatform(osName + "/" + entry.Architecture)
}

// InspectImageRepoDigests returns all valid repository digests for imageRef belonging to its repository.
func (e *BaseEngine) InspectImageRepoDigests(ctx context.Context, imageRef string) ([]string, error) {
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"image", "inspect", imageRef},
	})
	if err != nil {
		return nil, err
	}
	if res.ExitCode != 0 {
		return nil, fmt.Errorf("inspect image %s failed (exit %d): %s", imageRef, res.ExitCode, res.Stderr)
	}
	return RepoDigestsFromInspect(res.Stdout, imageRef)
}

// InspectImageID returns the local immutable image/config ID (e.g. sha256:abc...) of imageRef.
func (e *BaseEngine) InspectImageID(ctx context.Context, imageRef string) (string, error) {
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"image", "inspect", imageRef},
	})
	if err != nil {
		return "", err
	}
	if res.ExitCode != 0 {
		return "", fmt.Errorf("inspect image %s failed (exit %d): %s", imageRef, res.ExitCode, res.Stderr)
	}
	return ParseImageIDFromInspect(res.Stdout)
}

// InspectImageDigest queries the engine for the image's repository digest.
func (e *BaseEngine) InspectImageDigest(ctx context.Context, imageRef string) (string, error) {
	digests, err := e.InspectImageRepoDigests(ctx, imageRef)
	if err != nil {
		return "", err
	}
	if len(digests) == 0 {
		return "", fmt.Errorf("no valid repository digest found for image %q in RepoDigests", imageRef)
	}
	return digests[0], nil
}

func parseInspectEntries(data []byte) ([]imageInspectEntry, error) {
	var entries []imageInspectEntry
	if err := json.Unmarshal(data, &entries); err != nil {
		var single imageInspectEntry
		if sErr := json.Unmarshal(data, &single); sErr != nil {
			return nil, fmt.Errorf("failed parsing image inspect JSON: %w", err)
		}
		entries = []imageInspectEntry{single}
	}
	if len(entries) == 0 {
		return nil, errors.New("image inspect returned empty data")
	}
	return entries, nil
}

func normalizeExpectedRepo(imageRef string) string {
	repo := imageRef
	if idx := strings.Index(repo, ":"); idx != -1 {
		repo = repo[:idx]
	}
	if idx := strings.Index(repo, "@"); idx != -1 {
		repo = repo[:idx]
	}
	return strings.TrimSpace(repo)
}

// RepoDigestsFromInspect extracts all unique, valid sha256 repository digests
// belonging to expectedRepo from the image inspect JSON.
// Any digests under unrelated repositories are strictly excluded.
func RepoDigestsFromInspect(data []byte, expectedRepo string) ([]string, error) {
	entries, err := parseInspectEntries(data)
	if err != nil {
		return nil, err
	}

	normExpected := normalizeExpectedRepo(expectedRepo)
	entry := entries[0]

	var matchingDigests []string
	seen := make(map[string]bool)
	for _, rd := range entry.RepoDigests {
		rd = strings.TrimSpace(rd)
		repo, digest, ok := strings.Cut(rd, "@")
		if !ok {
			continue
		}
		repo = strings.TrimSpace(repo)
		if repo == normExpected || strings.HasSuffix(repo, "/"+normExpected) || strings.HasSuffix(normExpected, "/"+repo) {
			digest = strings.ToLower(strings.TrimSpace(digest))
			if digestRegex.MatchString(digest) && !seen[digest] {
				seen[digest] = true
				matchingDigests = append(matchingDigests, digest)
			}
		}
	}

	return matchingDigests, nil
}

// VerifyAnyExpectedDigest verifies that at least one of expectedDigests is present
// in the image's repository digests for expectedRepo.
// This verification is set-based and independent of array ordering in inspect output.
func VerifyAnyExpectedDigest(data []byte, expectedRepo string, expectedDigests []string) error {
	if len(expectedDigests) == 0 {
		return errors.New("expected digests list cannot be empty")
	}
	for _, exp := range expectedDigests {
		cleanExp := strings.ToLower(strings.TrimSpace(exp))
		if !digestRegex.MatchString(cleanExp) {
			return fmt.Errorf("invalid expected digest format %q", exp)
		}
	}

	digests, err := RepoDigestsFromInspect(data, expectedRepo)
	if err != nil {
		return err
	}
	if len(digests) == 0 {
		return fmt.Errorf("no repository digests found for repository %q in inspect data", expectedRepo)
	}

	for _, exp := range expectedDigests {
		cleanExp := strings.ToLower(strings.TrimSpace(exp))
		for _, d := range digests {
			if d == cleanExp {
				return nil
			}
		}
	}

	return fmt.Errorf("image digest mismatch for repository %q: expected one of %v, found %v", expectedRepo, expectedDigests, digests)
}

// VerifyExpectedDigest verifies that expectedDigest (from release manifest) is present
// in the image's repository digests for expectedRepo.
func VerifyExpectedDigest(data []byte, expectedRepo, expectedDigest string) error {
	return VerifyAnyExpectedDigest(data, expectedRepo, []string{expectedDigest})
}

// VerifyBothExpectedDigests verifies that BOTH expectedIndexDigest and expectedPlatformDigest
// are present in the image's repository digests for expectedRepo (order-independent set verification).
// If either digest is missing, or if no repository digests are present, it fails closed.
func VerifyBothExpectedDigests(data []byte, expectedRepo, expectedIndexDigest, expectedPlatformDigest string) error {
	cleanIndex := strings.ToLower(strings.TrimSpace(expectedIndexDigest))
	if !digestRegex.MatchString(cleanIndex) {
		return fmt.Errorf("invalid expected index digest format %q", expectedIndexDigest)
	}
	cleanPlat := strings.ToLower(strings.TrimSpace(expectedPlatformDigest))
	if !digestRegex.MatchString(cleanPlat) {
		return fmt.Errorf("invalid expected platform digest format %q", expectedPlatformDigest)
	}

	digests, err := RepoDigestsFromInspect(data, expectedRepo)
	if err != nil {
		return err
	}
	if len(digests) == 0 {
		return fmt.Errorf("no repository digests found for repository %q in inspect data", expectedRepo)
	}

	hasIndex := false
	hasPlat := false
	for _, d := range digests {
		if d == cleanIndex {
			hasIndex = true
		}
		if d == cleanPlat {
			hasPlat = true
		}
	}

	if !hasIndex || !hasPlat {
		return fmt.Errorf("dual digest verification failed for %q: requires BOTH index digest (%s: found=%t) and platform digest (%s: found=%t) in RepoDigests %v",
			expectedRepo, cleanIndex, hasIndex, cleanPlat, hasPlat, digests)
	}

	return nil
}

// ParseImageIDFromInspect extracts the local immutable image/config ID from inspect JSON.
func ParseImageIDFromInspect(data []byte) (string, error) {
	entries, err := parseInspectEntries(data)
	if err != nil {
		return "", err
	}
	id := strings.TrimSpace(entries[0].ID)
	if id == "" {
		return "", errors.New("image inspect returned empty image ID")
	}
	return id, nil
}

// ParseDigestFromInspect extracts a normalized sha256 digest from inspect JSON.
// Deprecated: For target images, use VerifyExpectedDigest. For snapshots, use RepoDigestsFromInspect.
func ParseDigestFromInspect(data []byte, imageRef string) (string, error) {
	digests, err := RepoDigestsFromInspect(data, imageRef)
	if err != nil {
		return "", err
	}
	if len(digests) == 0 {
		return "", fmt.Errorf("no valid repository digest found for image %q in RepoDigests", imageRef)
	}
	return digests[0], nil
}

// CheckPodmanProviderCompatibility verifies that if engine is Podman,
// the external Compose provider is compatible with YTMDL (Compose V2 provider).
// Known incompatible providers like Python podman-compose 1.x fail with an actionable error.
func CheckPodmanProviderCompatibility(ctx context.Context, eng Engine) error {
	if eng == nil || eng.Name() != "podman" {
		return nil
	}
	ver, err := eng.ComposeVersion(ctx)
	if err != nil {
		return fmt.Errorf("failed determining Podman Compose provider version: %w", err)
	}
	verLower := strings.ToLower(ver)
	if strings.Contains(verLower, "podman-compose") {
		return errors.New("the active Podman Compose provider (\"podman-compose\") is not compatible with YTMDL's user namespace configuration. Install a Compose V2 provider (e.g. docker-compose-v2 or docker-compose-plugin) and rerun ytmdlctl")
	}
	return nil
}

// PS executes compose ps with optional flags.
func (e *BaseEngine) PS(ctx context.Context, projectDir, composeFile string, args ...string) (*runner.RunResult, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "ps")
	cmdArgs = append(cmdArgs, args...)
	return e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       cmdArgs,
		Dir:        projectDir,
	})
}

// Exec executes a command inside a compose service container (using -T for non-interactive execution).
func (e *BaseEngine) Exec(ctx context.Context, projectDir, composeFile, service string, stdin io.Reader, command ...string) (*runner.RunResult, error) {
	return e.ExecStream(ctx, projectDir, composeFile, service, stdin, nil, command...)
}

// ExecStream executes a command inside a compose service container with optional streamed stdout and stdin.
func (e *BaseEngine) ExecStream(ctx context.Context, projectDir, composeFile, service string, stdin io.Reader, stdout io.Writer, command ...string) (*runner.RunResult, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "exec", "-T", service)
	cmdArgs = append(cmdArgs, command...)
	return e.runner.Run(ctx, runner.RunRequest{
		Executable:   e.binary,
		Args:         cmdArgs,
		Dir:          projectDir,
		Stdin:        stdin,
		StdoutWriter: stdout,
	})
}

// Config runs compose config with optional environment overrides.
func (e *BaseEngine) Config(ctx context.Context, projectDir, composeFile string, envOverrides map[string]string) (*runner.RunResult, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "config")
	var env []string
	for k, v := range envOverrides {
		env = append(env, k+"="+v)
	}
	return e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       cmdArgs,
		Dir:        projectDir,
		Env:        env,
	})
}

// Pull runs compose pull with optional environment overrides for specific services.
func (e *BaseEngine) Pull(ctx context.Context, projectDir, composeFile string, envOverrides map[string]string, services ...string) (*runner.RunResult, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "pull")
	cmdArgs = append(cmdArgs, services...)
	var env []string
	for k, v := range envOverrides {
		env = append(env, k+"="+v)
	}
	return e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       cmdArgs,
		Dir:        projectDir,
		Env:        env,
	})
}

// UpServices executes compose -f <file> up -d --no-deps <services...> with optional env overrides.
func (e *BaseEngine) UpServices(ctx context.Context, projectDir, composeFile string, envOverrides map[string]string, services ...string) (*runner.RunResult, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "up", "-d", "--no-deps")
	cmdArgs = append(cmdArgs, services...)
	var env []string
	for k, v := range envOverrides {
		env = append(env, k+"="+v)
	}
	return e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       cmdArgs,
		Dir:        projectDir,
		Env:        env,
	})
}

// StopServices executes compose -f <file> stop <services...>.
func (e *BaseEngine) StopServices(ctx context.Context, projectDir, composeFile string, services ...string) (*runner.RunResult, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "stop")
	cmdArgs = append(cmdArgs, services...)
	return e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       cmdArgs,
		Dir:        projectDir,
	})
}

// GetServiceContainerID queries the running container ID for a compose service.
func (e *BaseEngine) GetServiceContainerID(ctx context.Context, projectDir, composeFile, service string) (string, error) {
	cmdArgs := append(ComposeArgsForEngine(e.binary, projectDir, composeFile), "ps", "-q", service)
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       cmdArgs,
		Dir:        projectDir,
	})
	if err != nil {
		return "", err
	}
	if res.ExitCode != 0 {
		return "", fmt.Errorf("compose ps -q %s failed (exit %d): %s", service, res.ExitCode, res.Stderr)
	}
	lines := strings.Split(strings.TrimSpace(string(res.Stdout)), "\n")
	if len(lines) == 0 || strings.TrimSpace(lines[0]) == "" {
		return "", fmt.Errorf("no container found for service %q", service)
	}
	return strings.TrimSpace(lines[0]), nil
}

type containerInspectJSON struct {
	Image  string `json:"Image"`
	Config struct {
		Image string `json:"Image"`
	} `json:"Config"`
}

// InspectContainerImage extracts the image reference and image ID from a container inspect.
func (e *BaseEngine) InspectContainerImage(ctx context.Context, containerID string) (string, string, error) {
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"inspect", containerID},
	})
	if err != nil {
		return "", "", err
	}
	if res.ExitCode != 0 {
		return "", "", fmt.Errorf("inspect container %s failed (exit %d): %s", containerID, res.ExitCode, res.Stderr)
	}

	var entries []containerInspectJSON
	if err := json.Unmarshal(res.Stdout, &entries); err != nil {
		return "", "", fmt.Errorf("failed parsing container inspect JSON: %w", err)
	}
	if len(entries) == 0 {
		return "", "", fmt.Errorf("empty container inspect for %s", containerID)
	}

	return entries[0].Config.Image, entries[0].Image, nil
}

// ContainerStartedAt reports when the container's current run started.
func (e *BaseEngine) ContainerStartedAt(ctx context.Context, containerID string) (time.Time, error) {
	res, err := e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       []string{"inspect", "--format", "{{.State.StartedAt}}", containerID},
	})
	if err != nil {
		return time.Time{}, err
	}
	if res.ExitCode != 0 {
		return time.Time{}, fmt.Errorf("inspect container %s failed (exit %d)", containerID, res.ExitCode)
	}
	return ParseStartedAt(strings.TrimSpace(string(res.Stdout)))
}

// ParseStartedAt reads the start time as Docker (RFC 3339) and Podman (Go's
// time.Time format) print it.
func ParseStartedAt(raw string) (time.Time, error) {
	for _, layout := range []string{time.RFC3339Nano, "2006-01-02 15:04:05.999999999 -0700 MST"} {
		if t, err := time.Parse(layout, raw); err == nil {
			if t.Year() < 2000 {
				return time.Time{}, fmt.Errorf("container has not started (start time %q)", raw)
			}
			return t, nil
		}
	}
	return time.Time{}, fmt.Errorf("unrecognised container start time %q", raw)
}

// ContainerLogs returns the container's log since the given time. The
// container's standard output and error stay apart in the result.
func (e *BaseEngine) ContainerLogs(ctx context.Context, containerID string, since time.Time) (*runner.RunResult, error) {
	args := []string{"logs"}
	if !since.IsZero() {
		args = append(args, "--since", since.UTC().Format(time.RFC3339Nano))
	}
	args = append(args, containerID)
	return e.runner.Run(ctx, runner.RunRequest{
		Executable: e.binary,
		Args:       args,
	})
}

// NewDocker creates an Engine for Docker Compose.
func NewDocker(r runner.ProcessRunner) *BaseEngine {
	return &BaseEngine{binary: "docker", runner: r}
}

// NewPodman creates an Engine for Podman Compose.
func NewPodman(r runner.ProcessRunner) *BaseEngine {
	return &BaseEngine{binary: "podman", runner: r}
}

// ResolveOptions controls engine discovery.
type ResolveOptions struct {
	ProjectDir      string
	ComposeFile     string
	ExplicitEngine  string
	PersistedEngine string
	IsMutating      bool
}

// Resolve identifies the container engine to use following strict rules.
func Resolve(ctx context.Context, r runner.ProcessRunner, opts ResolveOptions) (Engine, error) {
	if opts.ExplicitEngine != "" {
		norm := strings.ToLower(strings.TrimSpace(opts.ExplicitEngine))
		switch norm {
		case "docker":
			return NewDocker(r), nil
		case "podman":
			return NewPodman(r), nil
		default:
			return nil, fmt.Errorf("unsupported container engine %q (expected docker or podman)", opts.ExplicitEngine)
		}
	}

	if opts.PersistedEngine != "" {
		norm := strings.ToLower(strings.TrimSpace(opts.PersistedEngine))
		switch norm {
		case "docker":
			return NewDocker(r), nil
		case "podman":
			return NewPodman(r), nil
		}
	}

	dockerAvail := isBinaryAvailable(ctx, r, "docker")
	podmanAvail := isBinaryAvailable(ctx, r, "podman")

	if !dockerAvail && !podmanAvail {
		return nil, ErrNoEngineFound
	}

	if dockerAvail && !podmanAvail {
		return NewDocker(r), nil
	}
	if podmanAvail && !dockerAvail {
		return NewPodman(r), nil
	}

	// Both available: probe project ownership
	if opts.ComposeFile != "" {
		dockerOwns := checkEngineOwnsProject(ctx, r, "docker", opts.ProjectDir, opts.ComposeFile)
		podmanOwns := checkEngineOwnsProject(ctx, r, "podman", opts.ProjectDir, opts.ComposeFile)

		if dockerOwns && !podmanOwns {
			return NewDocker(r), nil
		}
		if podmanOwns && !dockerOwns {
			return NewPodman(r), nil
		}
	}

	// Cannot determine unique ownership
	return nil, ErrAmbiguousEngine
}

func isBinaryAvailable(ctx context.Context, r runner.ProcessRunner, name string) bool {
	res, err := r.Run(ctx, runner.RunRequest{
		Executable: name,
		Args:       []string{"compose", "version"},
	})
	return err == nil && res != nil && res.ExitCode == 0
}

func checkEngineOwnsProject(ctx context.Context, r runner.ProcessRunner, binary, projectDir, composeFile string) bool {
	cmdArgs := append(ComposeArgsForEngine(binary, projectDir, composeFile), "ps", "-q")
	res, err := r.Run(ctx, runner.RunRequest{
		Executable: binary,
		Args:       cmdArgs,
		Dir:        projectDir,
	})
	if err != nil || res == nil || res.ExitCode != 0 {
		return false
	}
	return strings.TrimSpace(string(res.Stdout)) != ""
}
