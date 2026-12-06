#!/usr/bin/env bash
# The install's nightly backup, to its own R2 bucket, with restic: Stalwart's mail, accounts and settings, and MailMind's
# data, encrypted under a password derived from the install key (backup-common.sh says how), so the bucket's owner
# reads nothing in it. The timer install.sh switches on runs it (systemd/mailmind-backup.timer, at 03:15 UTC, give or
# take half an hour) once deploy/backup.env names the bucket (backup.env.example says what goes there); run it by hand
# as root from anywhere: `sudo deploy/backup.sh`. restore.sh brings an install back from what it keeps.
#
# Each run:
#   1. makes the repository the first time (restic init), if backup.env's has none yet;
#   2. takes a checked snapshot of each person's database while MailMind runs (`db snapshot --all-people`), into
#      MailMind's data at /data/snapshots;
#   3. stops Stalwart, so its store is copied as it stands still, backs up the install's three volumes (but MailMind's
#      live databases, which the snapshots stand for, the app's own backups, its logs and temporary files), and starts
#      Stalwart again, however this ends;
#   4. once a week, forgets what is no longer kept (14 daily, 8 weekly and 12 monthly backups) and prunes it; once a
#      month, checks the repository and reads back a twentieth of its data;
#   5. marks it done (deploy/.backed-up holds the time) and pings HC_BACKUP_URL, healthchecks.io's check, if set.
# What fails pings HC_BACKUP_URL/fail with a fixed code (below) as the body, says it, and ends with 1. Nothing it says or
# sends names a person, an address or a secret.
#
# Codes: no_install, busy, password, repository, init, snapshot, stalwart_stop, backup, stalwart_start, prune, check.
# Exit codes: 0 backed up; 1 not (what it said says why).
set -Eeuo pipefail
cd "$(dirname "$0")"
umask 077

readonly EXIT_FAILED=1
# What the weekly and monthly upkeep remember: when each was last done.
readonly PRUNED=.backup-pruned CHECKED=.backup-checked DONE=.backed-up

# shellcheck source=backup-common.sh source-path=SCRIPTDIR
. ./backup-common.sh

say() { printf 'backup: %s\n' "$*"; }

hc_url=
# Pings healthchecks.io's check at HC_BACKUP_URL plus $1, with the body $2: through curl's config on its standard input,
# as the check's URL is all it takes to ping it. A ping that doesn't go through stops nothing.
ping() {
  [ -n "$hc_url" ] || return 0
  printf 'url = "%s%s"\n' "$hc_url" "$1" \
    | curl -fsS -m 10 --retry 3 -o /dev/null -K - --data-raw "${2:-}" 2> /dev/null \
    || say "healthchecks.io wasn't reached"
}

stage=no_install
failed() {
  trap - ERR
  printf 'backup: failed: %s\n' "$stage" >&2
  ping /fail "$stage"
  exit "$EXIT_FAILED"
}
trap failed ERR

# What stops it before it starts, said in its own words.
refuse() { printf 'backup: %s\n' "$*" >&2; failed; }

for program in docker openssl curl flock; do
  command -v "$program" > /dev/null || refuse "$program isn't installed"
done
docker compose version > /dev/null 2>&1 || refuse "Docker's compose plugin isn't installed"
[ "$(id -u)" -eq 0 ] || refuse "run it as root (sudo): the volumes and the install key are root's to read"
[ -f backup.env ] || refuse "deploy/backup.env isn't here (backup.env.example says what goes in it)"
[ -e install-key ] || refuse "deploy/install-key isn't here: the backups' password is derived from it"
[ -e .provisioned ] || refuse "this server holds no finished install (deploy/install.sh makes one)"
chmod 600 backup.env
hc_url=$(backup_setting HC_BACKUP_URL)
if [ -n "$hc_url" ] && [[ ! $hc_url =~ ^https://[A-Za-z0-9.:/_-]+$ ]]; then
  hc_url=
  say "HC_BACKUP_URL isn't an https URL: no ping is sent"
fi

# One run at a time: the timer's and one by hand never both stop Stalwart.
stage=busy
exec 9> .backup.lock
flock -n 9 || refuse "another backup is running"

stage=password
run=$(backup_run_folder)
stalwart_stopped=no
ended() {
  if [ "$stalwart_stopped" = yes ]; then docker compose start stalwart > /dev/null 2>&1 || true; fi
  /bin/rm -rf "$run"
}
trap ended EXIT
backup_password "$run/password"
ping /start

# --- The repository ------------------------------------------------------------------------------------------------

# restic says 10 when there is no repository there yet; anything else that isn't 0 is one it can't reach.
stage=repository
found=0
backup_restic backup "$run/password" cat config > /dev/null 2>&1 || found=$?
case $found in
  0) ;;
  10) stage=init; backup_restic backup "$run/password" init > /dev/null; say "the repository was made" ;;
  *) false ;;
esac

# --- MailMind's databases, while it runs ---------------------------------------------------------------------------

# 2 is no one's database yet, which is nothing to snapshot.
stage=snapshot
taken=0
docker compose run --rm --no-deps -T mailmind db snapshot --all-people --to /data/snapshots < /dev/null || taken=$?
case $taken in 0|2) ;; *) false ;; esac

# --- The volumes, with Stalwart standing still ---------------------------------------------------------------------

stage=stalwart_stop
if [ -n "$(docker compose ps -q --status running stalwart)" ]; then
  stalwart_stopped=yes
  docker compose stop -t 60 stalwart > /dev/null
fi

stage=backup
mailmind=/volumes/mailmind-data
backup_restic backup "$run/password" backup --host "$BACKUP_HOST" --tag nightly \
  --exclude "$mailmind/*.db" --exclude "$mailmind/*.db-wal" --exclude "$mailmind/*.db-shm" \
  --exclude "$mailmind/people/*/*.db" --exclude "$mailmind/people/*/*.db-wal" --exclude "$mailmind/people/*/*.db-shm" \
  --exclude "$mailmind/**/backups" --exclude "$mailmind/**/*.log" --exclude "$mailmind/**/*.log.*" \
  --exclude "$mailmind/tmp" --exclude "$mailmind/people/*/tmp" --exclude "/volumes/**/stalwart-recovery.env" \
  /volumes/stalwart-etc /volumes/stalwart-data /volumes/mailmind-data

stage=stalwart_start
if [ "$stalwart_stopped" = yes ]; then
  docker compose start stalwart > /dev/null
  stalwart_stopped=no
  tries=0
  until curl -s -o /dev/null http://127.0.0.1:8080/healthz/live; do
    tries=$((tries + 1))
    [ "$tries" -le 120 ]
    sleep 1
  done
fi

# --- The weekly and monthly upkeep -----------------------------------------------------------------------------------

# Whether the stamp $1 is missing or older than $2 days.
due() { [ ! -e "$1" ] || [ -n "$(find "$1" -mmin +$(($2 * 24 * 60 - 60)))" ]; }

stage=prune
if due "$PRUNED" 7; then
  backup_restic backup "$run/password" forget --host "$BACKUP_HOST" \
    --keep-daily 14 --keep-weekly 8 --keep-monthly 12 --prune > /dev/null
  touch "$PRUNED"
  say "what is no longer kept was forgotten and pruned"
fi

stage=check
if due "$CHECKED" 30; then
  backup_restic backup "$run/password" check --read-data-subset 5% > /dev/null
  touch "$CHECKED"
  say "the repository was checked, and a twentieth of its data read back"
fi

date -u +%Y-%m-%dT%H:%M:%SZ > "$DONE"
ping ""
say "backed up"
