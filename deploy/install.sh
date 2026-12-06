#!/usr/bin/env bash
# A customer's install on this Linux server, or its update: Stalwart and MailMind's webmail, as compose.yaml runs them.
# Run as root from a clone of the repo: `sudo deploy/install.sh`. Run again to update: it keeps the install key it made
# the first time, pulls the image .env names (or builds the repo as it stands), and restarts what changed.
# docs/installing.md says what comes before and after.
set -euo pipefail
cd "$(dirname "$0")"

command -v docker > /dev/null || { echo "Docker isn't installed: https://docs.docker.com/engine/install/" >&2; exit 1; }
docker compose version > /dev/null 2>&1 || { echo "Docker's compose plugin isn't installed." >&2; exit 1; }
[ "$(id -u)" -eq 0 ] || { echo "Run it as root (sudo), so the install key can belong to MailMind's user alone." >&2; exit 1; }

# MailMind's user in its image: the install key is that user's to read, and nobody else's.
readonly MAILMIND_UID=10001
made_key=no
if [ ! -e install-key ]; then
  umask 077
  head -c 32 /dev/urandom | od -An -v -tx1 | tr -d ' \n' > install-key.new
  chown "$MAILMIND_UID:$MAILMIND_UID" install-key.new
  chmod 400 install-key.new
  mv install-key.new install-key
  made_key=yes
fi

if grep -qs '^MAILMIND_IMAGE=' .env; then
  docker compose pull
  docker compose up -d
else
  docker compose up -d --build
fi

if [ "$made_key" = yes ]; then
  cat << 'SAID'

The install key is new: deploy/install-key. Hand a copy to the customer's admin now, for their password manager, and
keep none of our own. Without it, MailMind's data can't be opened again on another server, nor its backups.
SAID
fi
cat << 'SAID'

Stalwart: a new install starts in its setup wizard. Its one-time admin password is in its log:
  docker compose logs stalwart 2>&1 | grep -A8 'bootstrap mode'
From your computer, open a tunnel to this server:
  ssh -L 8080:127.0.0.1:8080 -L 8721:127.0.0.1:8721 <this server>
finish the setup at http://127.0.0.1:8080/admin, and then, here:
  docker compose restart stalwart
MailMind is at http://127.0.0.1:8721 through the same tunnel.
SAID
