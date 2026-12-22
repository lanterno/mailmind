#!/usr/bin/env bash
# An install brought back from its backup (backup.sh's), on this server or a new one: run as root from a clone of the
# repo, with deploy/.env, deploy/backup.env and the install key the customer's admin keeps at deploy/install-key (owned
# by 10001, mode 0400), and with none of the install's volumes here yet: `sudo deploy/restore.sh [snapshot]`, the
# latest backup unless a snapshot's id is named (`restic snapshots` lists them).
#
# It:
#   1. refuses if any of the install's volumes is already here: what is in them would be mixed with the backup's;
#   2. pulls or builds the images, as install.sh does;
#   3. restores Stalwart's two volumes and MailMind's data into fresh volumes, each file with its owner and mode;
#   4. puts each person's snapshot (/data/snapshots/<id>.db) back as their database, as the backup kept the snapshots
#      and not the live databases they were taken of;
#   5. checks what the next start's migrations do to each person's database (`db check-upgrade --all-people`), and
#      stops unless it passes;
#   6. puts this server's addresses on Stalwart's allowed list in place of those of the server the backup was taken on
#      (stalwart/provision.sh allowed, with install.sh's WEBMAIL_FROM), through the provisioning Stalwart in Stalwart's
#      recovery mode, with a recovery admin that lives only as long as this step, as install.sh's does;
#   7. starts everything as compose.yaml runs it, and waits for Stalwart and MailMind to answer;
#   8. keeps .env as deploy/.env.previous, the version the next update goes back to if its own doesn't come up, as
#      install.sh does once an install or update came up;
#   9. switches the nightly backup on, and the watch once deploy/monitor.env is there, as install.sh does;
#   10. asks whether Caddy shows a certificate for the webmail's name, which on a new server it takes anew.
# The volumes keep install.sh's mark, so install.sh afterwards updates this install, and never sets it up again. People
# sign in again: their sessions were in memory.
#
# Exit codes: 0 restored; 1 something it needs is missing, or a step failed; 2 refused: the install's volumes are here;
# 3 restored, but Caddy shows no certificate for the webmail (what it says then is where to look).
set -Eeuo pipefail
cd "$(dirname "$0")"
umask 077

readonly PROJECT=mailmind
readonly EXIT_FAILED=1 EXIT_REFUSED=2 EXIT_NO_CERTIFICATE=3
trap 'printf "restore: a step failed (line %s): what it said above says why\n" "$LINENO" >&2; exit "$EXIT_FAILED"' ERR

# shellcheck source=backup-common.sh source-path=SCRIPTDIR
. ./backup-common.sh
# shellcheck source=install-common.sh source-path=SCRIPTDIR
. ./install-common.sh

say() { printf '%s\n' "$@"; }
fail() { local code=$1; shift; printf 'restore: %s\n' "$*" >&2; exit "$code"; }

snapshot=${1:-latest}
[ "$#" -le 1 ] && [[ $snapshot =~ ^(latest|[0-9a-f]{8,64})$ ]] || fail "$EXIT_FAILED" "usage: restore.sh [snapshot id]"

for program in docker openssl curl timeout; do
  command -v "$program" > /dev/null || fail "$EXIT_FAILED" "$program isn't installed"
done
docker compose version > /dev/null 2>&1 || fail "$EXIT_FAILED" "Docker's compose plugin isn't installed"
[ "$(id -u)" -eq 0 ] || fail "$EXIT_FAILED" "run it as root (sudo), as install.sh is"
[ -f .env ] || fail "$EXIT_FAILED" "deploy/.env isn't here: the install's names, as it had them (.env.example)"
[ -f backup.env ] || fail "$EXIT_FAILED" "deploy/backup.env isn't here: where the backups are (backup.env.example)"
[ -e install-key ] || fail "$EXIT_FAILED" "deploy/install-key isn't here: put the customer's admin's copy there (owned by 10001, mode 0400); without it the backups can't be opened"
chmod 600 backup.env

# --- Only into fresh volumes -----------------------------------------------------------------------------------------

for volume in stalwart-etc stalwart-data mailmind-data; do
  if docker volume inspect "${PROJECT}_$volume" > /dev/null 2>&1; then
    fail "$EXIT_REFUSED" "the install's volume $volume is already here. A restore goes into fresh volumes only. To replace
this install with its backup, which deletes everything in it since, in deploy/ run
  docker compose down --volumes
and then this again."
  fi
done

# --- The images ----------------------------------------------------------------------------------------------------

if [ -n "$(sed -n 's/^MAILMIND_IMAGE=//p' .env | tail -1)" ]; then
  docker compose pull --quiet
else
  docker compose pull --quiet --ignore-buildable
  docker compose build mailmind
fi

# --- The volumes ---------------------------------------------------------------------------------------------------

run=$(backup_run_folder)
# shellcheck disable=SC2064 # $run is fixed now, and goes however this ends, with the recovery admin of step 6
trap "/bin/rm -rf '$run'; drop_provisioning" EXIT
backup_password "$run/password" || fail "$EXIT_FAILED" "deploy/install-key doesn't hold a key: 64 hex digits"

say "Restoring the install's volumes from its backup ($snapshot)…"
backup_restic restore "$run/password" restore "$snapshot:/volumes" --host "$BACKUP_HOST" --target /volumes

# --- Each person's database, from their snapshot ---------------------------------------------------------------------

# As MailMind's user, in its own image: each snapshot copied beside the database it stands for, then renamed over it.
# A snapshot whose person has no folder (taken away since) is left where it is.
docker compose run --rm --no-deps -T --entrypoint sh mailmind -c '
set -eu
cd /data
placed=0
for snapshot in snapshots/*.db; do
  [ -f "$snapshot" ] || continue
  id=$(basename "$snapshot" .db)
  if [ "$id" = mailmind ]; then
    database=mailmind.db
  else
    [ -d "people/$id" ] || continue
    database=people/$id/mailmind.db
  fi
  cp "$snapshot" "$database.part"
  mv "$database.part" "$database"
  rm -f "$database-wal" "$database-shm"
  placed=$((placed + 1))
done
echo "Databases put back from their snapshots: $placed."
' < /dev/null

# --- What the next start does to them ----------------------------------------------------------------------------

# 2 is no person's database at all: an install no one had signed in to.
checked=0
docker compose run --rm --no-deps -T mailmind db check-upgrade --all-people < /dev/null || checked=$?
case $checked in
  0|2) ;;
  *) fail "$EXIT_FAILED" "the restored databases didn't pass their check (db check-upgrade said $checked): nothing was started" ;;
esac

# --- The webmail's addresses on Stalwart's allowed list ---------------------------------------------------------------

# The restored Stalwart's list names the addresses of the server the backup was taken on: this server's go there in their
# place, so one person's token that stopped working never bans the address every person's mail comes from. Stalwart's
# recovery mode answers on 8080 in its container, which compose.yaml publishes on this server's loopback alone, where the
# restored listeners, bound for the host's network, would answer nothing; and it opens no other listener.
provision_port=$(setting STALWART_PROVISION_PORT)
provision_port=${provision_port:-18080}
[[ $provision_port =~ ^[0-9]+$ ]] || fail "$EXIT_FAILED" "STALWART_PROVISION_PORT isn't a port"
printf 'recovery:%s\n' "$(openssl rand -hex 32)" > "$run/recovery"
{
  printf 'STALWART_RECOVERY_ADMIN=%s\n' "$(cat "$run/recovery")"
  printf '%s\n' STALWART_RECOVERY_MODE=1 STALWART_RECOVERY_MODE_BIND=0.0.0.0 STALWART_RECOVERY_MODE_PORT=8080
} > stalwart-recovery.env
docker compose --profile provision up -d stalwart-provision
url="http://127.0.0.1:$provision_port"
tries=0
until [ "$(curl -s -o /dev/null -w '%{http_code}' "$url/healthz/live")" = 200 ]; do
  tries=$((tries + 1))
  [ "$tries" -le 120 ] || fail "$EXIT_FAILED" "the provisioning Stalwart never answered at $url"
  sleep 1
done
STALWART_URL="$url" WEBMAIL_FROM="$(webmail_from)" RECOVERY_CREDS_FILE="$run/recovery" stalwart/provision.sh allowed
drop_provisioning
recovery_admin_gone

# --- Started --------------------------------------------------------------------------------------------------------

docker compose up -d
touch .provisioned
# MailMind's port answers while it still opens people's mail: its health check says 503 until everyone's is open.
tries=0
until curl -s -o /dev/null http://127.0.0.1:8080/healthz/live \
  && [ "$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8721/healthz)" = 200 ]; do
  tries=$((tries + 1))
  [ "$tries" -le 300 ] || fail "$EXIT_FAILED" "Stalwart or MailMind didn't start: docker compose logs says why"
  sleep 1
done
# The version that came up, which the next update goes back to if its own doesn't.
cp .env .env.previous
# The nightly backup and the watch on again: a restore onto a new server has no timer yet.
backup_timer_on
watch_on
say "Restored: Stalwart and MailMind answer, on the backup's data. People sign in again."
caddy_answers || exit "$EXIT_NO_CERTIFICATE"
