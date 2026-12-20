// Package manifest provides deterministic generation and validation of release-manifest.json.
package manifest

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"
)

// GeneratorOptions contains all inputs needed to construct a release-manifest.json.
type GeneratorOptions struct {
	ManifestVersion        int
	ReleaseVersion         string
	ReleaseTag             string
	TargetSchema           int
	UpdateClassification   UpdateClassification
	RollbackClassification RollbackClassification
	SupportedSourceSchemas []int
	UpgradePaths           []UpgradePath
	MinUpgradeFrom         string
	BackendDigest          string
	BackendPlatforms       map[string]string // platform (e.g. linux/amd64) -> digest
	FrontendDigest         string
	FrontendPlatforms      map[string]string // platform (e.g. linux/amd64) -> digest
	RequiredEnv            []string
	// SourceCommit and Channel are written from manifest version 4 on.
	SourceCommit string
	Channel      string
}

// Generate produces formatted, validated JSON bytes for release-manifest.json.
func Generate(opts GeneratorOptions) ([]byte, error) {
	relVer := strings.TrimSpace(opts.ReleaseVersion)
	if relVer == "" {
		return nil, errors.New("release version is required")
	}

	relTag := strings.TrimSpace(opts.ReleaseTag)
	if relTag == "" {
		relTag = "v" + relVer
	}

	minUp := strings.TrimSpace(opts.MinUpgradeFrom)
	if minUp == "" {
		return nil, errors.New("min_upgrade_from is required")
	}

	if opts.TargetSchema <= 0 {
		return nil, errors.New("target_schema must be greater than 0")
	}

	mVer := opts.ManifestVersion
	if mVer == 0 {
		if len(opts.UpgradePaths) > 0 || len(opts.BackendPlatforms) > 0 {
			mVer = ManifestVersion3
		} else if opts.TargetSchema > 8 || opts.UpdateClassification == UpdateSchemaForward || opts.RollbackClassification == RollbackBackupRestoreRequired {
			mVer = ManifestVersion2
		} else {
			mVer = ManifestVersion1
		}
	}

	updateClass := opts.UpdateClassification
	if updateClass == "" && mVer < ManifestVersion3 {
		if opts.TargetSchema > 8 || mVer == ManifestVersion2 {
			updateClass = UpdateSchemaForward
		} else {
			updateClass = ""
		}
	}

	class := opts.RollbackClassification
	if class == "" && mVer < ManifestVersion3 {
		if updateClass == UpdateSchemaForward {
			class = RollbackBackupRestoreRequired
		} else {
			class = RollbackSchemaNeutral
		}
	}

	supportedSources := opts.SupportedSourceSchemas
	if len(supportedSources) == 0 && updateClass == UpdateSchemaForward && mVer == ManifestVersion2 {
		if opts.TargetSchema == 9 {
			supportedSources = []int{8}
		} else if opts.TargetSchema == 10 {
			supportedSources = []int{8, 9}
		} else if opts.TargetSchema == 11 {
			supportedSources = []int{8, 9, 10}
		} else if opts.TargetSchema == 12 {
			supportedSources = []int{8, 9, 10, 11}
		} else if opts.TargetSchema >= 26 {
			// From schema 26 on every version since 8 can be updated from.
			for source := 8; source < opts.TargetSchema; source++ {
				supportedSources = append(supportedSources, source)
			}
		} else if opts.TargetSchema == 25 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24}
		} else if opts.TargetSchema == 24 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23}
		} else if opts.TargetSchema == 22 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21}
		} else if opts.TargetSchema == 21 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20}
		} else if opts.TargetSchema == 20 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19}
		} else if opts.TargetSchema == 19 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18}
		} else if opts.TargetSchema == 18 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15, 16, 17}
		} else if opts.TargetSchema == 17 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15, 16}
		} else if opts.TargetSchema == 16 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14, 15}
		} else if opts.TargetSchema == 15 {
			supportedSources = []int{8, 9, 10, 11, 12, 13, 14}
		} else if opts.TargetSchema == 14 {
			supportedSources = []int{8, 9, 10, 11, 12, 13}
		} else if opts.TargetSchema == 13 {
			supportedSources = []int{8, 9, 10, 11, 12}
		}
	}

	upgradePaths := opts.UpgradePaths
	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 9 {
		upgradePaths = []UpgradePath{
			{
				SourceSchema:           8,
				TargetSchema:           9,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           9,
				TargetSchema:           9,
				UpdateClassification:   UpdateSchemaNeutral,
				RollbackClassification: RollbackSchemaNeutral,
			},
		}
	}
	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 10 {
		upgradePaths = []UpgradePath{
			{
				SourceSchema:           8,
				TargetSchema:           10,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           9,
				TargetSchema:           10,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           10,
				TargetSchema:           10,
				UpdateClassification:   UpdateSchemaNeutral,
				RollbackClassification: RollbackSchemaNeutral,
			},
		}
	}
	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 11 {
		upgradePaths = []UpgradePath{
			{
				SourceSchema:           8,
				TargetSchema:           11,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           9,
				TargetSchema:           11,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           10,
				TargetSchema:           11,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           11,
				TargetSchema:           11,
				UpdateClassification:   UpdateSchemaNeutral,
				RollbackClassification: RollbackSchemaNeutral,
			},
		}
	}
	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 12 {
		upgradePaths = []UpgradePath{
			{
				SourceSchema:           8,
				TargetSchema:           12,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           9,
				TargetSchema:           12,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           10,
				TargetSchema:           12,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           11,
				TargetSchema:           12,
				UpdateClassification:   UpdateSchemaForward,
				RollbackClassification: RollbackBackupRestoreRequired,
			},
			{
				SourceSchema:           12,
				TargetSchema:           12,
				UpdateClassification:   UpdateSchemaNeutral,
				RollbackClassification: RollbackSchemaNeutral,
			},
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 13 {
		for source := 8; source <= 13; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 13 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 13, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 14 {
		for source := 8; source <= 14; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 14 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 14, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 15 {
		for source := 8; source <= 15; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 15 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 15, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 16 {
		for source := 8; source <= 16; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 16 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 16, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 17 {
		for source := 8; source <= 17; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 17 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 17, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 18 {
		for source := 8; source <= 18; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 18 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 18, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 19 {
		for source := 8; source <= 19; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 19 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 19, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 20 {
		for source := 8; source <= 20; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 20 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 20, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 21 {
		for source := 8; source <= 21; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 21 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 21, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 22 {
		for source := 8; source <= 22; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 22 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 22, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 24 {
		for source := 8; source <= 24; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 24 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 24, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema == 25 {
		for source := 8; source <= 25; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == 25 {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: 25, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	if len(upgradePaths) == 0 && mVer >= ManifestVersion3 && opts.TargetSchema >= 26 {
		for source := 8; source <= opts.TargetSchema; source++ {
			update, rollback := UpdateSchemaForward, RollbackBackupRestoreRequired
			if source == opts.TargetSchema {
				update, rollback = UpdateSchemaNeutral, RollbackSchemaNeutral
			}
			upgradePaths = append(upgradePaths, UpgradePath{SourceSchema: source, TargetSchema: opts.TargetSchema, UpdateClassification: update, RollbackClassification: rollback})
		}
	}

	backendDigest := strings.TrimSpace(opts.BackendDigest)
	if backendDigest == "" {
		return nil, errors.New("backend digest is required")
	}

	frontendDigest := strings.TrimSpace(opts.FrontendDigest)
	if frontendDigest == "" {
		return nil, errors.New("frontend digest is required")
	}

	reqEnv := make([]string, 0, len(opts.RequiredEnv))
	for _, env := range opts.RequiredEnv {
		trimmed := strings.TrimSpace(env)
		if trimmed != "" {
			reqEnv = append(reqEnv, trimmed)
		}
	}

	m := Manifest{
		ManifestVersion:        mVer,
		ReleaseVersion:         relVer,
		ReleaseTag:             relTag,
		TargetSchema:           opts.TargetSchema,
		UpdateClassification:   updateClass,
		RollbackClassification: class,
		SupportedSourceSchemas: supportedSources,
		UpgradePaths:           upgradePaths,
		MinUpgradeFrom:         minUp,
		RequiredEnv:            reqEnv,
	}
	if mVer >= ManifestVersion4 {
		m.SourceCommit = strings.ToLower(strings.TrimSpace(opts.SourceCommit))
		m.Channel = strings.TrimSpace(opts.Channel)
	}

	var backendPlats map[string]PlatformSpec
	if len(opts.BackendPlatforms) > 0 {
		backendPlats = make(map[string]PlatformSpec, len(opts.BackendPlatforms))
		for k, v := range opts.BackendPlatforms {
			backendPlats[k] = PlatformSpec{Digest: strings.TrimSpace(v)}
		}
	}

	var frontendPlats map[string]PlatformSpec
	if len(opts.FrontendPlatforms) > 0 {
		frontendPlats = make(map[string]PlatformSpec, len(opts.FrontendPlatforms))
		for k, v := range opts.FrontendPlatforms {
			frontendPlats[k] = PlatformSpec{Digest: strings.TrimSpace(v)}
		}
	}

	m.Images.Backend = ImageSpec{
		Repository: ExpectedBackendRepo,
		Tag:        relVer,
		Digest:     backendDigest,
		Platforms:  backendPlats,
	}

	m.Images.Frontend = ImageSpec{
		Repository: ExpectedFrontendRepo,
		Tag:        relVer,
		Digest:     frontendDigest,
		Platforms:  frontendPlats,
	}

	// Validate using the strict manifest validator
	if err := m.Validate(relTag); err != nil {
		return nil, fmt.Errorf("generated manifest failed validation: %w", err)
	}

	data, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return nil, fmt.Errorf("failed marshaling manifest JSON: %w", err)
	}

	// Append trailing newline for POSIX file convention
	data = append(data, '\n')
	return data, nil
}
