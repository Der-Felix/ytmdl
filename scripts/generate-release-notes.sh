#!/usr/bin/env bash
#
# scripts/generate-release-notes.sh
# Canonical release note generator & validator for YTMDL releases.
#
# Usage:
#   scripts/generate-release-notes.sh [flags]
#   scripts/generate-release-notes.sh --validate <file>
#
# Flags:
#   -v, --version <ver>         Target version (e.g. 0.18.1, default: .release-version)
#   -c, --changelog <path>      Path to CHANGELOG.md (default: CHANGELOG.md)
#   -p, --prev-tag <tag>        Previous release git tag (e.g. v0.18.0, default: auto-detected)
#   -r, --repo <owner/repo>     GitHub repository (default: Der-Felix/ytmdl)
#   -m, --migration <text>      Custom migration note under Update section
#   -o, --output <path>         Output file path (default: stdout)
#   --validate <path>           Validate existing release notes file and exit
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"

validate_notes() {
  local file="$1"
  if [ ! -f "$file" ]; then
    echo "::error::Release notes file not found: $file" >&2
    return 1
  fi

  local content
  content="$(cat "$file")"

  if [ -z "$(echo "$content" | tr -d '[:space:]')" ]; then
    echo "::error::Release notes file is empty" >&2
    return 1
  fi

  # Must contain Highlights or Changes
  if ! grep -Eq "^## (Highlights|Changes|Queue improvements|Added|Fixed)" <<< "$content"; then
    echo "::error::Release notes must contain a ## Highlights or ## Changes section" >&2
    return 1
  fi

  # Must contain Full Changelog link
  if ! grep -Eq "(\*\*Full Changelog:\*\*|Full Changelog:)" <<< "$content"; then
    echo "::error::Release notes must contain a Full Changelog compare link" >&2
    return 1
  fi

  # Must not collapse to ONLY Full Changelog / compare link
  # Filter out title, headers, empty lines, and the compare link
  local body_lines
  body_lines="$(echo "$content" | grep -vE "^(#.*|\s*|\*\*Full Changelog.*|Full Changelog.*)$" | tr -d '[:space:]')"

  if [ ${#body_lines} -lt 40 ]; then
    echo "::error::Release notes collapsed to only compare link or insufficient content (${#body_lines} chars)" >&2
    return 1
  fi

  # Must contain at least one bullet point item
  if ! grep -Eq "^- " <<< "$content"; then
    echo "::error::Release notes must contain descriptive bullet points (- ...)" >&2
    return 1
  fi

  echo "Release notes validation PASSED for $file"
  return 0
}

VERSION=""
CHANGELOG="${ROOT_DIR}/CHANGELOG.md"
PREV_TAG=""
REPO="Der-Felix/ytmdl"
MIGRATION=""
OUTPUT=""

DO_VALIDATE=0

while [ $# -gt 0 ]; do
  case "$1" in
    --validate)
      if [ $# -ge 2 ] && [[ "$2" != -* ]] && [ -f "$2" ]; then
        validate_notes "$2"
        exit $?
      else
        DO_VALIDATE=1
        shift 1
      fi
      ;;
    -v|--version)
      VERSION="$2"
      shift 2
      ;;
    -c|--changelog)
      CHANGELOG="$2"
      shift 2
      ;;
    -p|--prev-tag)
      PREV_TAG="$2"
      shift 2
      ;;
    -r|--repo)
      REPO="$2"
      shift 2
      ;;
    -m|--migration)
      MIGRATION="$2"
      shift 2
      ;;
    --manifest)
      MANIFEST="$2"
      shift 2
      ;;
    -o|--output)
      OUTPUT="$2"
      shift 2
      ;;
    -h|--help)
      echo "Usage: scripts/generate-release-notes.sh [--version <ver>] [--changelog <path>] [--prev-tag <tag>] [--manifest <path>] [--migration <text>] [--output <file>] [--validate <file>]"
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

if [ -z "$VERSION" ]; then
  if [ -f "${ROOT_DIR}/.release-version" ]; then
    VERSION="$(tr -d '[:space:]' < "${ROOT_DIR}/.release-version" | sed 's/^v//')"
  else
    echo "Error: Version not specified and .release-version not found" >&2
    exit 1
  fi
fi

if [ -z "$PREV_TAG" ] && [ -f "$CHANGELOG" ]; then
  PREV_TAG="$(awk -v ver="${VERSION}" '
    /^## [0-9]/ {
      if (found && !prev && (ver ~ /-/ || ($2 !~ /-/ && $0 !~ /\(unreleased\)/))) {
        prev = $2
        exit
      }
      if ($2 == ver) { found=1 }
    }
    END { if (prev) print "v" prev }
  ' "${CHANGELOG}" 2>/dev/null || true)"
fi

if [ -z "$PREV_TAG" ]; then
  PREV_TAG="$(git -C "${ROOT_DIR}" tag -l "v*" --sort=-v:refname 2>/dev/null | grep -v "^v${VERSION}$" | head -n 1 || true)"
fi

if [ ! -f "$CHANGELOG" ]; then
  echo "Error: Changelog file not found: $CHANGELOG" >&2
  exit 1
fi

# Extract version section from CHANGELOG
RAW_BODY="$(awk -v ver="${VERSION}" '
  /^## [0-9]/ {
    if (found) exit
    if ($2 == ver) { found=1; next }
  }
  found { print }
' "${CHANGELOG}")"

if [ -z "$(echo "${RAW_BODY}" | tr -d '[:space:]')" ]; then
  echo "Error: Could not find changelog section for version ${VERSION} in ${CHANGELOG}" >&2
  exit 1
fi

# Determine migration wording if not explicitly provided
if [ -z "$MIGRATION" ] && [ -n "${MANIFEST:-}" ] && [ -f "$MANIFEST" ]; then
  target_schema="$(grep -o '"target_schema":[[:space:]]*[0-9]*' "$MANIFEST" | head -n 1 | tr -dc '0-9' || true)"
  if [ "$target_schema" = "9" ]; then
    MIGRATION="No database migration is required."
  fi
fi

if [ -z "$MIGRATION" ]; then
  if grep -qiE "(no database migration|keine datenbankmigration|remains at schema)" <<< "$RAW_BODY"; then
    MIGRATION="No database migration is required."
  elif grep -qiE "migration" <<< "$RAW_BODY"; then
    MIGRATION="$(awk 'tolower($0) ~ /migration/ { print; exit }' <<< "$RAW_BODY" | sed 's/^[-*] //; s/^\*\*Database Schema:\*\*[[:space:]]*//' | tr -d '\r')"
  else
    echo "Error: Unable to determine migration status for version ${VERSION} from manifest or changelog" >&2
    exit 1
  fi
fi

# Clean raw body:
# 1. Promote ### to ##
# 2. Filter out raw Database Schema line because it will be placed cleanly under ## Update
# 3. Trim leading and trailing blank lines
CLEAN_BODY="$(echo "$RAW_BODY" | grep -vE "^[-*] \*\*Database Schema:\*\*" | sed 's/^### /## /' | awk 'NF {p=1} p')"

UPDATE_HEADING="Updates"
if ! grep -qiE "(no database migration|keine datenbankmigration|remains at schema)" <<< "$MIGRATION"; then
  if grep -qiE "migration" <<< "$MIGRATION"; then
    UPDATE_HEADING="Upgrade Notes"
    MIGRATION="$(echo "$MIGRATION" | sed -E 's/([.!?]) ([A-Z])/\1\n\n\2/g')"
  fi
fi

# Build final notes. A release candidate is installed deliberately on the
# development channel with the ytmdlctl binary of the same release.
UPDATE_TEXT="Existing installations can update using:\n\n\`ytmdlctl update\`"
if [ "${VERSION}" = "0.28.1" ]; then
  UPDATE_TEXT="For v0.28.0 installations with Storage Identity Guard disabled, first download the v0.28.1 \`ytmdlctl\` binary for your platform and verify it against \`SHA256SUMS\`. The old v0.28.0 CLI refuses this update during preflight. Follow **Upgrade from v0.28.0** above, then use the verified v0.28.1 binary for \`update --target 0.28.1 --dry-run\` and \`update --target 0.28.1\`."
fi
if [[ "${VERSION}" == *-* ]]; then
  UPDATE_TEXT="This is a prerelease for the development channel. It is never offered on the stable channel. Install it deliberately with \`ytmdlctl\` ${VERSION} from this release, verified against \`SHA256SUMS\`:\n\n\`ytmdlctl update --channel development --target ${VERSION} --dry-run\`\n\n\`ytmdlctl update --channel development --target ${VERSION}\`"
fi
NOTES="$(printf "%s\n\n%s\n\n## %s\n\n${UPDATE_TEXT}\n\n%s\n" \
  "# YTMDL v${VERSION}" \
  "${CLEAN_BODY}" \
  "${UPDATE_HEADING}" \
  "${MIGRATION}")"

# v2 ships a separate stack. Its changelog contains the offline import instructions.
if [[ "$VERSION" == 2.* ]]; then
  NOTES="$(printf '# YTMDL v%s\n\n%s\n' "$VERSION" "$CLEAN_BODY")"
fi

if [ -n "$PREV_TAG" ]; then
  COMPARE_URL="https://github.com/${REPO}/compare/${PREV_TAG}...v${VERSION}"
  NOTES="$(printf "%s\n\n**Full Changelog:** [%s...v%s](%s)\n" \
    "${NOTES}" \
    "${PREV_TAG}" \
    "${VERSION}" \
    "${COMPARE_URL}")"
fi

if [ "$DO_VALIDATE" -eq 1 ]; then
  TMP_VAL="$(mktemp)"
  printf "%s\n" "$NOTES" > "$TMP_VAL"
  validate_notes "$TMP_VAL"
  VAL_RET=$?
  rm -f "$TMP_VAL"
  exit $VAL_RET
fi

if [ -n "$OUTPUT" ]; then
  mkdir -p "$(dirname "$OUTPUT")"
  printf "%s\n" "$NOTES" > "$OUTPUT"
  echo "Generated release notes written to $OUTPUT"
else
  printf "%s\n" "$NOTES"
fi
