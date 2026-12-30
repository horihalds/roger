#!/usr/bin/env bash
# Stage deployment files for roger.
#
# Usage: scripts/prepare-deploy.sh <output-directory> [--force]
#
# Copies Containerfile and docker-compose.yml into the output directory and
# writes a .env with generated required secrets (POSTGRES_PASSWORD and
# VOICE_CONTROL_TOKEN). Optional settings keep safe defaults.
set -euo pipefail

usage() {
  echo "Usage: $0 <output-directory> [--force]" >&2
}

if [[ $# -lt 1 || $# -gt 2 ]]; then
  usage
  exit 2
fi

OUTPUT_DIR="$1"
FORCE=0
if [[ $# -eq 2 ]]; then
  case "$2" in
    --force) FORCE=1 ;;
    *)
      echo "error: unknown option: $2" >&2
      usage
      exit 2
      ;;
  esac
fi

if [[ -z "$OUTPUT_DIR" ]]; then
  echo "error: output directory must not be empty" >&2
  exit 2
fi

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd -- "$SCRIPT_DIR/.." && pwd)"
CONTAINERFILE_SRC="$ROOT_DIR/Containerfile"
COMPOSE_SRC="$ROOT_DIR/docker-compose.yml"
ENV_TEMPLATE="$ROOT_DIR/.env.example"

for required in "$CONTAINERFILE_SRC" "$COMPOSE_SRC" "$ENV_TEMPLATE"; do
  if [[ ! -f "$required" ]]; then
    echo "error: missing source file: $required" >&2
    exit 1
  fi
done

if ! command -v openssl >/dev/null 2>&1; then
  echo "error: openssl is required to generate secrets" >&2
  exit 1
fi

if ! mkdir -p -- "$OUTPUT_DIR" "$OUTPUT_DIR/postgres-data" "$OUTPUT_DIR/backend-uploads"; then
  echo "error: cannot create output directory: $OUTPUT_DIR" >&2
  exit 1
fi

for dest in "$OUTPUT_DIR/Containerfile" "$OUTPUT_DIR/docker-compose.yml" "$OUTPUT_DIR/.env"; do
  if [[ -e "$dest" && "$FORCE" -ne 1 ]]; then
    echo "error: $dest already exists (use --force to overwrite)" >&2
    exit 1
  fi
done

# Generate URL/hex-safe secrets so Compose interpolation cannot misinterpret them.
POSTGRES_PASSWORD="$(openssl rand -hex 24)"
VOICE_CONTROL_TOKEN="$(openssl rand -hex 64)"

TMP_ENV="$(mktemp "$OUTPUT_DIR/.env.tmp.XXXXXX")"
cleanup() { rm -f -- "$TMP_ENV"; }
trap cleanup EXIT

# Start from the documented template, then fill in the required secrets.
sed \
  -e "s|^POSTGRES_PASSWORD=.*$|POSTGRES_PASSWORD=${POSTGRES_PASSWORD}|" \
  -e "s|^VOICE_CONTROL_TOKEN=.*$|VOICE_CONTROL_TOKEN=${VOICE_CONTROL_TOKEN}|" \
  "$ENV_TEMPLATE" > "$TMP_ENV"

# Guard against a template change removing one of the required placeholders.
if ! grep -q '^POSTGRES_PASSWORD=[0-9a-f]\+$' "$TMP_ENV" || \
   ! grep -q '^VOICE_CONTROL_TOKEN=[0-9a-f]\{128\}$' "$TMP_ENV"; then
  echo "error: failed to populate required .env values" >&2
  exit 1
fi
chmod 600 "$TMP_ENV"

cp -- "$CONTAINERFILE_SRC" "$OUTPUT_DIR/Containerfile"
cp -- "$COMPOSE_SRC" "$OUTPUT_DIR/docker-compose.yml"
mv -- "$TMP_ENV" "$OUTPUT_DIR/.env"
trap - EXIT

echo "Deployment files written to: $OUTPUT_DIR"
echo "  - Containerfile"
echo "  - docker-compose.yml"
echo "  - .env (mode 600; POSTGRES_PASSWORD and VOICE_CONTROL_TOKEN generated)"
echo "  - postgres-data/ and backend-uploads/ (bind-mounted beside the compose file)"
echo
echo "Review $OUTPUT_DIR/.env (set VOICE_PUBLIC_HOST, TRUSTED_PROXIES,"
echo "and optionally SERVER_PASSWORD) before starting the stack."
echo "The Containerfile clones the source from GitHub during the image build"
echo "(override ROGER_REPO_URL/ROGER_REF as Docker build args when needed)."
