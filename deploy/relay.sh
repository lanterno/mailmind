#!/usr/bin/env bash
# How an install's mail leaves for other servers, changed once it is installed: through the relay deploy/.env names
# (RELAY_HOST, RELAY_PORT and RELAY_USER, as .env.example says), or, with no RELAY_HOST there, straight to each
# address's own server on port 25. Change .env, then run it as root from anywhere: `sudo deploy/relay.sh`. It asks for
# the relay's password, or reads it from the file RELAY_PASSWORD_FILE names, so run it again too when that password
# changes.
#
# It:
#   1. checks that the relay answers this server, with a certificate for its name, and changes nothing if it doesn't;
#   2. stops Stalwart, and sets the relay (stalwart/provision.sh relay, or direct) through the provisioning Stalwart in
#      Stalwart's recovery mode, with a recovery admin that lives only as long as this step, as restore.sh does;
#   3. starts Stalwart again, however step 2 ended, and waits for it to answer.
# Mail stands still for the few seconds that takes: other servers try theirs again, and mail apps connect again. What
# waits to leave goes the new way at its next try.
#
# Exit codes: 0 done; 1 something it needs is missing, or a step failed (what it said says why).
set -Eeuo pipefail
cd "$(dirname "$0")"
umask 077

readonly PROJECT=mailmind
readonly EXIT_FAILED=1
trap 'printf "relay: a step failed (line %s): what it said above says why\n" "$LINENO" >&2; exit "$EXIT_FAILED"' ERR

say() { printf '%s\n' "$@"; }
fail() { local code=$1; shift; printf 'relay: %s\n' "$*" >&2; exit "$code"; }

# shellcheck source=install-common.sh source-path=SCRIPTDIR
. ./install-common.sh

for program in docker openssl curl timeout flock; do
  command -v "$program" > /dev/null || fail "$EXIT_FAILED" "$program isn't installed"
done
docker compose version > /dev/null 2>&1 || fail "$EXIT_FAILED" "Docker's compose plugin isn't installed"
[ "$(id -u)" -eq 0 ] || fail "$EXIT_FAILED" "run it as root (sudo), as install.sh is"
[ -e .provisioned ] || fail "$EXIT_FAILED" "this server holds no finished install (deploy/install.sh makes one, with the relay .env names)"

run=$(mktemp -d)
stalwart_stopped=no
ended() {
  drop_provisioning || true
  if [ "$stalwart_stopped" = yes ]; then docker compose start stalwart > /dev/null 2>&1 || true; fi
  /bin/rm -rf "$run"
}
trap ended EXIT

relay_settings
if [ -n "$relay_host" ]; then
  relay_password "$run/relay-password"
  relay_answers
fi

# The nightly backup stops and starts Stalwart too: never the two at once.
exec 9> .backup.lock
flock -n 9 || fail "$EXIT_FAILED" "a backup is running: run this again once it is done. Nothing was changed."

stalwart_stopped=yes
docker compose stop -t 60 stalwart > /dev/null
recovery_mode_up "$run/recovery"
export STALWART_URL="$provision_url" RECOVERY_CREDS_FILE="$run/recovery"
if [ -n "$relay_host" ]; then
  RELAY_HOST=$relay_host RELAY_PORT=$relay_port RELAY_USER=$relay_user RELAY_PASSWORD_FILE="$run/relay-password" \
    stalwart/provision.sh relay
else
  stalwart/provision.sh direct
fi
drop_provisioning
recovery_admin_gone

docker compose start stalwart > /dev/null
stalwart_stopped=no
tries=0
until curl -s -o /dev/null http://127.0.0.1:8080/healthz/live; do
  tries=$((tries + 1))
  [ "$tries" -le 120 ] || fail "$EXIT_FAILED" "Stalwart didn't start again: docker compose logs stalwart says why"
  sleep 1
done
if [ -n "$relay_host" ]; then
  say "Mail for other servers leaves through $relay_host. Send one to an address elsewhere to see it arrive; if it doesn't," \
    "docker compose logs stalwart | grep delivery says what the relay answered."
else
  say "Mail for other servers leaves straight for each address's own server, on port 25."
fi
