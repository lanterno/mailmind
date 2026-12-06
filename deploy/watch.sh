#!/usr/bin/env bash
# The install's watch: every five minutes (systemd/mailmind-watch.timer, which install.sh switches on once
# deploy/monitor.env is there) it looks at what keeps the install up, and reports what it finds to healthchecks.io as
# fixed codes. Run it by hand as root from anywhere: `sudo deploy/watch.sh`, or `--no-ping` to look without reporting
# (status.sh does, and says the same in words).
#
# Codes, one a line on its standard output, in this order:
#   disk_low              the disk holding Docker's data or this folder is WATCH_DISK_PERCENT full or more (90)
#   cert_mail_<n>d        the certificate IMAP shows on 993 ends within WATCH_CERT_DAYS (14), in <n> whole days (0: ended)
#   cert_web_<n>d         the same of the webmail's certificate on 443, Caddy's
#   caddy_down            nothing answers TLS on 443 by the webmail's name
#   stalwart_down         Stalwart's container isn't running, or IMAP's greeting on 993 or SMTP's banner on 25 isn't there
#   mailmind_down         MailMind's /healthz doesn't answer 200 on 127.0.0.1:8721
#   sync_failing=<k>      <k> people's accounts aren't syncing well (/healthz's people_sync_failing)
#   reconcile_refused     and any other code /healthz raises: a run of reconcile was refused, and nothing was removed
#   backup_stale          backup.env is here, and no backup finished in the last 26 hours
#   panics=<n>            MailMind's server logged <n> panics since the watch last ran (in the last 5 minutes, the first time)
#   recovery_env_present  Stalwart's recovery admin is still here: its file, or a container's environment
# With none, healthchecks.io's check at HC_WATCH_URL (monitor.env) is pinged; with any, its /fail, the codes as the
# body. Nothing it says or sends names a person, an address or a secret: the codes are fixed, and the counts are counts.
#
# Exit codes: 0 nothing to report; 1 it couldn't look (what it said says why); 2 it reported codes.
set -Eeuo pipefail
cd "$(dirname "$0")"
umask 077

readonly EXIT_FAILED=1 EXIT_CODES=2
# When the watch last ran, which the next counts panics from; and the lock that keeps two runs that ping apart.
readonly WATCHED=.watched LOCK=.watch.lock
# MailMind's server as the host reaches it, and how long a backup may be ago.
readonly MAILMIND=http://127.0.0.1:8721 BACKUP_STALE_MINUTES=$((26 * 60))

say() { printf 'watch: %s\n' "$*" >&2; }
fail() { say "$*"; exit "$EXIT_FAILED"; }

ping=yes
case ${1:-} in
  '') ;;
  --no-ping) ping=no ;;
  *) fail "usage: watch.sh [--no-ping]" ;;
esac

for program in docker openssl curl flock timeout; do
  command -v "$program" > /dev/null || fail "$program isn't installed"
done
docker compose version > /dev/null 2>&1 || fail "Docker's compose plugin isn't installed"
[ "$(id -u)" -eq 0 ] || fail "run it as root (sudo): Docker and the install's files are root's"
[ -e .provisioned ] || fail "this server holds no finished install (deploy/install.sh makes one)"

# A setting's value in the file $1 (the last line that sets $2), without quotes around it; empty if the file isn't
# there. The file is read, never run.
setting() {
  local value
  [ -f "$1" ] || return 0
  value=$(sed -n "s/^$2=//p" "$1" | tail -1)
  value=${value#[\"\']}
  value=${value%[\"\']}
  printf '%s' "$value"
}

# A whole number from monitor.env's $1, or $2 when it sets none.
number() {
  local value
  value=$(setting monitor.env "$1")
  value=${value:-$2}
  [[ $value =~ ^[0-9]+$ ]] || fail "$1 isn't a whole number: $value"
  printf '%s' "$value"
}

disk_percent=$(number WATCH_DISK_PERCENT 90)
cert_days=$(number WATCH_CERT_DAYS 14)
hc_url=$(setting monitor.env HC_WATCH_URL)
if [ -n "$hc_url" ] && [[ ! $hc_url =~ ^https://[A-Za-z0-9.:/_-]+$ ]]; then
  hc_url=
  say "HC_WATCH_URL isn't an https URL: no ping is sent"
fi
mail_name=$(setting .env MAIL_NAME)
webmail_name=$(setting .env WEBMAIL_NAME)
[ -n "$mail_name" ] && [ -n "$webmail_name" ] || fail "deploy/.env names no MAIL_NAME or WEBMAIL_NAME"

# Only a run that pings writes .watched, so only one keeps another apart: a look with --no-ping (status.sh's) neither
# waits for the timer's run nor shuts it out of its ping.
if [ "$ping" = yes ]; then
  exec 9> "$LOCK"
  flock -n 9 || fail "another watch is running"
fi

codes=()
raise() { codes+=("$1"); }

# --- The disk --------------------------------------------------------------------------------------------------------

# How full the file system holding $1 is, in percent.
used() { df -P "$1" | awk 'NR == 2 { sub("%", "", $5); print $5 }'; }
docker_root=$(docker info --format '{{.DockerRootDir}}' 2> /dev/null || true)
full=no
for folder in . "$docker_root"; do
  [ -n "$folder" ] && [ -d "$folder" ] || continue
  percent=$(used "$folder")
  if [[ $percent =~ ^[0-9]+$ ]] && [ "$percent" -ge "$disk_percent" ]; then full=yes; fi
done
if [ "$full" = yes ]; then raise disk_low; fi

# --- The certificates ------------------------------------------------------------------------------------------------

# The certificate 127.0.0.1:$1 shows for the name $2, as PEM; nothing when no TLS answers.
certificate() {
  timeout 15 openssl s_client -connect "127.0.0.1:$1" -servername "$2" < /dev/null 2> /dev/null \
    | openssl x509 2> /dev/null || true
}

# Whether the certificate $1 (PEM) is still good $2 seconds from now.
good_for() { printf '%s\n' "$1" | openssl x509 -noout -checkend "$2" > /dev/null 2>&1; }

# The code cert_$1_<n>d for the certificate $2 (PEM) when it ends within cert_days: <n> the whole days it has left.
expiry() {
  local which=$1 pem=$2 days=0
  good_for "$pem" $((cert_days * 86400)) && return 0
  while [ "$days" -lt "$cert_days" ] && good_for "$pem" $(((days + 1) * 86400)); do days=$((days + 1)); done
  raise "cert_${which}_${days}d"
}

mail_certificate=$(certificate 993 "$mail_name")
if [ -n "$mail_certificate" ]; then expiry mail "$mail_certificate"; fi
web_certificate=$(certificate 443 "$webmail_name")
if [ -n "$web_certificate" ]; then expiry web "$web_certificate"; else raise caddy_down; fi

# --- Stalwart --------------------------------------------------------------------------------------------------------

# IMAP's greeting on 993, over TLS; the server ends the connection at the LOGOUT.
greeting() {
  printf 'a LOGOUT\r\n' \
    | timeout 15 openssl s_client -quiet -ign_eof -connect 127.0.0.1:993 -servername "$mail_name" 2> /dev/null \
    | head -1 || true
}

# SMTP's banner on 25, in the clear.
banner() {
  # shellcheck disable=SC2016 # the inner shell expands its own
  timeout 15 bash -c 'exec 3<> /dev/tcp/127.0.0.1/25 && IFS= read -r line <&3 && printf "QUIT\r\n" >&3 &&
    printf "%s\n" "$line"' 2> /dev/null || true
}

stalwart_running=$(docker compose ps -q --status running stalwart 2> /dev/null || true)
if [ -z "$stalwart_running" ] || [[ $(greeting) != "* OK"* ]] || [[ $(banner) != 220* ]]; then
  raise stalwart_down
fi

# --- MailMind ----------------------------------------------------------------------------------------------------------

answer=$(curl -s -m 10 -w '\n%{http_code}' "$MAILMIND/healthz" 2> /dev/null || true)
status=${answer##*$'\n'}
body=${answer%$'\n'*}
if [ "$status" != 200 ]; then
  raise mailmind_down
else
  # The server writes its JSON with a space after each colon and comma (mm_server::json::dumps); either is taken.
  failing=$(printf '%s' "$body" | grep -oE '"people_sync_failing": *[0-9]+' | head -1 | grep -oE '[0-9]+$' || true)
  if [[ $failing =~ ^[0-9]+$ ]] && [ "$failing" -gt 0 ]; then raise "sync_failing=$failing"; fi
  # /healthz's own codes, each a fixed word; anything else in its list is passed over.
  listed=$(printf '%s' "$body" | grep -oE '"watch": *\[[^]]*\]' | head -1 || true)
  listed=${listed#*\[}
  listed=${listed%]}
  IFS=, read -ra raised <<< "$listed"
  for code in ${raised[@]+"${raised[@]}"}; do
    code=${code//\"/}
    code=${code#"${code%%[! ]*}"}
    code=${code%"${code##*[! ]}"}
    if [[ $code =~ ^[a-z_]+$ ]]; then raise "$code"; fi
  done
fi

# --- The backup --------------------------------------------------------------------------------------------------------

# Once backup.env is here, a backup is due each night: the last one finished (.backed-up, backup.sh's) is no more than
# 26 hours ago, or backup.env itself is newer than that, as the first is still to come.
if [ -f backup.env ]; then
  if [ -e .backed-up ]; then
    [ -z "$(find .backed-up -mmin +"$BACKUP_STALE_MINUTES")" ] || raise backup_stale
  elif [ -n "$(find backup.env -mmin +"$BACKUP_STALE_MINUTES")" ]; then
    raise backup_stale
  fi
fi

# --- Panics --------------------------------------------------------------------------------------------------------

# Each panic is one line of MailMind's log (ERROR [panic] …, by thread and place, never its message), counted since the
# watch last ran.
now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
since=$(cat "$WATCHED" 2> /dev/null || true)
[[ $since =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$ ]] || since=5m
panics=$( (docker compose logs --no-color --no-log-prefix --since "$since" mailmind 2> /dev/null || true) \
  | grep -c 'ERROR \[panic\] ' || true)
if [[ $panics =~ ^[0-9]+$ ]] && [ "$panics" -gt 0 ]; then raise "panics=$panics"; fi

# --- Stalwart's recovery admin -----------------------------------------------------------------------------------------

recovery=no
[ ! -e stalwart-recovery.env ] || recovery=yes
for id in $(docker ps -aq --filter label=com.docker.compose.project=mailmind 2> /dev/null || true); do
  if docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$id" 2> /dev/null \
      | grep -q '^STALWART_RECOVERY_ADMIN='; then
    recovery=yes
  fi
done
if [ "$recovery" = yes ]; then raise recovery_env_present; fi

# --- What it found -------------------------------------------------------------------------------------------------

# Pings healthchecks.io's check at HC_WATCH_URL plus $1, with the body $2: through curl's config on its standard input,
# as the check's URL is all it takes to ping it. A ping that doesn't go through stops nothing.
send() {
  [ -n "$hc_url" ] || return 0
  printf 'url = "%s%s"\n' "$hc_url" "$1" \
    | curl -fsS -m 10 --retry 3 -o /dev/null -K - --data-raw "$2" 2> /dev/null \
    || say "healthchecks.io wasn't reached"
}

if [ "$ping" = yes ]; then
  printf '%s\n' "$now" > "$WATCHED"
  if [ "${#codes[@]}" -eq 0 ]; then send "" ""; else send /fail "${codes[*]}"; fi
fi
[ "${#codes[@]}" -eq 0 ] && exit 0
printf '%s\n' "${codes[@]}"
exit "$EXIT_CODES"
