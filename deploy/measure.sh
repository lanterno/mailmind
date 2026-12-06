#!/usr/bin/env bash
# What a customer's install costs as its people use it, for the pilot: once a minute, MailMind's server's memory and
# threads, and Stalwart's, with how many people have a folder in MailMind's data, appended to a CSV. Run as root on the
# install's server, beside a running install (deploy/install.sh made it): `sudo deploy/measure.sh [file]`, the file
# measure.csv in this folder unless named. It runs until stopped (Ctrl-C, or kill); `--once` writes one line and ends.
# MEASURE_EVERY sets the seconds between lines (60).
#
# Each line: when (UTC), MailMind's resident memory (VmRSS, kB) and its threads, the people with a folder in its data
# (everyone who has signed in and not been removed, signed in now or not), Stalwart's memory and threads, and
# MailMind's threads by name (`name:count`, between spaces), so a pool that grows with people shows by its name.
#
# The people with data are not the people signed in: someone who signed in once last month is counted every minute.
# budgets.toml's [webmail] says what each *signed-in* person costs on the fakes (an open App each,
# tests/perf/test_people_cost.py), and this records no count of them, so dividing memory by people_with_data is not
# that slope and understates it. It is the same measure on real mail only for its totals, memory and threads.
#
# It reads /proc and Docker's own records only: it writes nothing but its CSV, and nothing in it is a person's (a
# thread's name is the program's, and people are only counted).
#
# A minute MailMind's server isn't running (it crashed and compose is starting it again, or it is being redeployed) is a
# line with its memory, threads and thread names empty, and sampling goes on.
#
# Exit codes: 0 stopped, or --once done; 1 something it needs is missing, or the install isn't running when it starts.
set -Eeuo pipefail
umask 077

readonly PROJECT=mailmind
readonly EXIT_FAILED=1
readonly HEADER="time,mailmind_rss_kb,mailmind_threads,people_with_data,stalwart_rss_kb,stalwart_threads,mailmind_thread_names"

fail() { printf 'measure: %s\n' "$*" >&2; exit "$EXIT_FAILED"; }

once=0
file=
for arg in "$@"; do
  case $arg in
    --once) once=1 ;;
    -*) fail "usage: measure.sh [--once] [file]" ;;
    *) [ -z "$file" ] || fail "usage: measure.sh [--once] [file]"; file=$arg ;;
  esac
done
file=${file:-$(dirname "$0")/measure.csv}
every=${MEASURE_EVERY:-60}
[[ $every =~ ^[1-9][0-9]*$ ]] || fail "MEASURE_EVERY is a whole number of seconds: $every"

[ "$(uname -s)" = Linux ] || fail "it reads /proc, so it runs on the install's Linux server"
command -v docker > /dev/null || fail "docker isn't installed"
[ "$(id -u)" -eq 0 ] || fail "run it as root (sudo): MailMind's data and Stalwart's process are theirs to read"

# The process of the compose service $1 runs, named $2 (as /proc says its name): the child of the container's init,
# as compose.yaml starts each with `init: true`. Nothing when the service isn't running.
process_of() {
  local service=$1 name=$2 container init child children=()
  container=$(docker ps -q --filter "label=com.docker.compose.project=$PROJECT" \
    --filter "label=com.docker.compose.service=$service" | head -1) || return 0
  [ -n "$container" ] || return 0
  init=$(docker inspect --format '{{.State.Pid}}' "$container" 2> /dev/null) || return 0
  [ -n "$init" ] && [ "$init" != 0 ] || return 0
  if [ "$(cat "/proc/$init/comm" 2> /dev/null)" = "$name" ]; then printf '%s' "$init"; return 0; fi
  read -r -a children 2> /dev/null < "/proc/$init/task/$init/children" || true
  for child in "${children[@]}"; do
    if [ "$(cat "/proc/$child/comm" 2> /dev/null)" = "$name" ]; then printf '%s' "$child"; return 0; fi
  done
}

# A field of /proc/$1/status, its number alone (VmRSS in kB, Threads); empty when the process has gone.
status_field() { sed -n "s/^$2:[[:space:]]*\([0-9]*\).*/\1/p" "/proc/$1/status" 2> /dev/null; }

# The process $1's threads by name, `name:count` between spaces, the commonest first. A name never holds a space here:
# one that does (none of MailMind's does) has it turned into `_`, so the column stays one field.
thread_names() {
  local comm
  for comm in /proc/"$1"/task/*/comm; do
    tr ' ,' '__' 2> /dev/null < "$comm" || true
  done | sort | uniq -c | sort -k1,1nr -k2 | awk '{printf "%s%s:%s", (NR > 1 ? " " : ""), $2, $1}'
}

# The people with a folder in MailMind's data: the folders under people/ in its volume.
people() {
  local data
  data=$(docker volume inspect --format '{{.Mountpoint}}' "${PROJECT}_mailmind-data" 2> /dev/null) || return 0
  [ -d "$data/people" ] || { printf 0; return 0; }
  find "$data/people" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' '
}

# One line. A server that isn't running (restarted after a crash, or redeployed) leaves its fields empty, so a restart
# shows in the CSV as a gap and the minutes after it are still sampled.
line() {
  local mailmind stalwart
  mailmind=$(process_of mailmind mailmind-server)
  stalwart=$(process_of stalwart stalwart)
  printf '%s,%s,%s,%s,%s,%s,"%s"\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    "${mailmind:+$(status_field "$mailmind" VmRSS)}" "${mailmind:+$(status_field "$mailmind" Threads)}" "$(people)" \
    "${stalwart:+$(status_field "$stalwart" VmRSS)}" "${stalwart:+$(status_field "$stalwart" Threads)}" \
    "${mailmind:+$(thread_names "$mailmind")}"
}

# MailMind's server must be running when sampling starts; after that, a minute it isn't is a line with its fields empty.
[ -n "$(process_of mailmind mailmind-server)" ] || fail "MailMind's server isn't running: \`docker compose ps\` in deploy/ says why"
if [ ! -s "$file" ]; then printf '%s\n' "$HEADER" > "$file"; fi
[ "$(head -1 "$file")" = "$HEADER" ] || fail "$file is another CSV than this one writes: name another file"

trap 'exit 0' INT TERM
while :; do
  line >> "$file"
  [ "$once" = 0 ] || exit 0
  sleep "$every" &
  wait $! || true
done
