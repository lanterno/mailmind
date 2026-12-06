#!/usr/bin/env bash
# A customer's install on this Linux server, or its update: Stalwart, MailMind's webmail and Caddy in front of both, as
# compose.yaml runs them. Run as root from a clone of the repo, with deploy/.env made from .env.example:
# `sudo deploy/install.sh`. It asks for a name .env lacks and writes it there; INSTALL_NONINTERACTIVE=1 asks nothing
# and stops instead. docs/installing.md says what comes before and after.
#
# A first install (no Stalwart data yet) sets Stalwart up without its setup wizard:
#   1. the install key, made once and kept;
#   2. Stalwart's config.json, which names its data store, so it starts set up;
#   3. three secrets, made here: the customer's admin's password, the OAuth client's secret, and a recovery admin's
#      password that lives only as long as the provisioning does;
#   4. Stalwart started bridged, on 127.0.0.1:STALWART_PROVISION_PORT alone, with that recovery admin, and provisioned
#      through it (stalwart/provision.sh identity, then network);
#   5. the API key and the client secret sealed into MailMind's data (`mailmind-server seal`), with a new people salt;
#   6. the provisioning Stalwart and the recovery admin's file removed, and checked gone from every container;
#   7. everything started as compose.yaml runs it, Stalwart on the host's network with its listeners as provisioned;
#   8. a wait for Let's Encrypt's certificate on the mail server's IMAP (unless STALWART_ACME=off, or Let's Encrypt
#      refused Stalwart's account in step 4, which stops nothing: the install goes on, and ends with 3);
#   9. the admin's password shown, once.
# Once done it leaves its mark in Stalwart's own volume (/etc/stalwart/mailmind-provisioned) and deploy/.provisioned,
# and a run after that updates. The mark in the volume is the server's record, so a run from a new clone of the repo
# finds the install too; it then needs the install key the customer's admin keeps, put back at deploy/install-key, and
# never makes another. The secrets live only in a folder removed however this ends, and none goes on a command line.
#
# An update takes the image .env names by its digest (MAILMIND_IMAGE=ghcr.io/lanterno/mailmind-server@sha256:…, as
# each release's notes give it), or builds the repo as it stands when .env names none, and:
#   1. backs the install up (backup.sh, which needs deploy/backup.env), with the version that runs, and stops if it
#      can't;
#   2. pulls the new version (or builds it);
#   3. tries the new version's migrations on a copy of each person's database (`db check-upgrade --all-people`), and
#      stops unless they pass, with the version before still running;
#   4. starts what changed, and gives MailMind two minutes to answer its health check with 200, with no more people
#      whose mail it couldn't open as it started than the version before had (the check's people_unopened);
#   5. if it doesn't, goes back: MAILMIND_IMAGE as deploy/.env.previous has it (.env as the last install or update
#      that came up left it), started again, and if that doesn't come up either, or can't open someone's mail the
#      version before had open (a database the new version migrated already), says how to restore the backup of
#      step 1.
# A restart signs everyone out of the webmail, as their sessions are in memory: they sign in again.
# Whichever it does, once deploy/backup.env is there (backup.env.example), it switches the nightly backup on: backup.sh,
# by systemd's mailmind-backup.timer; and once deploy/monitor.env is there (monitor.env.example), the watch: watch.sh,
# every five minutes by mailmind-watch.timer.
#
# Exit codes: 0 done; 1 something it needs is missing, or a step failed (whatever the step's own exit code was), an
# update among them; 2 refused: a Stalwart from before this install, or one it stopped setting up half-way (no mark),
# or an install whose install key isn't at deploy/install-key; 3 installed, but the mail server's certificate isn't
# issued yet, or wasn't asked for as Let's Encrypt refused Stalwart's account (what it says then is how to ask again);
# 4 the update didn't come up, and the version before runs again.
set -Eeuo pipefail
cd "$(dirname "$0")"
umask 077

readonly PROJECT=mailmind
# MailMind's user in its image: the install key is that user's to read, and nobody else's.
readonly MAILMIND_UID=10001
readonly EXIT_FAILED=1 EXIT_REFUSED=2 EXIT_NO_CERTIFICATE=3 EXIT_ROLLED_BACK=4
# A step that fails ends the install with 1, never with the step's own code: a seal's 3 isn't EXIT_NO_CERTIFICATE.
trap 'printf "install: a step failed (line %s): what it said above says why\n" "$LINENO" >&2; exit "$EXIT_FAILED"' ERR

say() { printf '%s\n' "$@"; }
fail() { local code=$1; shift; printf 'install: %s\n' "$*" >&2; exit "$code"; }

for program in docker openssl curl; do
  command -v "$program" > /dev/null || fail "$EXIT_FAILED" "$program isn't installed"
done
docker compose version > /dev/null 2>&1 || fail "$EXIT_FAILED" "Docker's compose plugin isn't installed"
[ "$(id -u)" -eq 0 ] || fail "$EXIT_FAILED" "run it as root (sudo), so the install key can belong to MailMind's user alone"

# --- The names, from deploy/.env ---------------------------------------------------------------------------------

[ -f .env ] || touch .env
# A setting's value in .env, or in the file $2 (the last line that sets it), without quotes around it. .env is read,
# never run.
setting() {
  local value
  value=$(sed -n "s/^$1=//p" "${2:-.env}" | tail -1)
  value=${value#[\"\']}
  value=${value%[\"\']}
  printf '%s' "$value"
}

# A name in DNS's form: lowercase letters, digits and hyphens, in two labels or more.
is_name() { [[ $1 =~ ^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]([a-z0-9-]*[a-z0-9])?$ ]]; }
is_address() { [[ $1 =~ ^[A-Za-z0-9._%+-]+@([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]+$ ]]; }

# The setting $1, which $2 (is_name or is_address) must accept: from .env, or asked for ($3, with a default $4) and
# written to .env. Without a terminal, or with INSTALL_NONINTERACTIVE=1, a missing setting stops the install.
need() {
  local name=$1 check=$2 question=$3 default=${4:-} value
  value=$(setting "$name")
  if [ -z "$value" ] && [ -n "$default" ] && [ "${INSTALL_NONINTERACTIVE:-0}" = 1 ]; then value=$default; fi
  if [ -z "$value" ]; then
    [ "${INSTALL_NONINTERACTIVE:-0}" != 1 ] && [ -t 0 ] || fail "$EXIT_FAILED" "deploy/.env sets no $name (.env.example says what it is)"
    read -r -p "$question${default:+ [$default]}: " value
    value=${value:-$default}
  fi
  "$check" "$value" || fail "$EXIT_FAILED" "$name isn't one: $value"
  if [ "$(setting "$name")" != "$value" ]; then printf '%s=%s\n' "$name" "$value" >> .env; fi
  printf '%s' "$value"
}

MAIL_DOMAIN=$(need MAIL_DOMAIN is_name "The customer's mail domain (people's addresses end @it)")
MAIL_NAME=$(need MAIL_NAME is_name "The mail server's name" "mail.$MAIL_DOMAIN")
WEBMAIL_NAME=$(need WEBMAIL_NAME is_name "The webmail's name" "webmail.$MAIL_DOMAIN")
ACME_EMAIL=$(need ACME_EMAIL is_address "Let's Encrypt's contact for the certificates (ours)")
acme=$(setting STALWART_ACME)
acme=${acme:-on}
case $acme in on|off) ;; *) fail "$EXIT_FAILED" "STALWART_ACME is on or off";; esac
provision_port=$(setting STALWART_PROVISION_PORT)
provision_port=${provision_port:-18080}
[[ $provision_port =~ ^[0-9]+$ ]] || fail "$EXIT_FAILED" "STALWART_PROVISION_PORT isn't a port"

# Where each person's IMAP and SMTP go, which the webmail reads from .env through compose.yaml: Stalwart's name and
# its 993 and 465 unless .env says otherwise (CI names 127.0.0.1, where nothing has a certificate from Let's Encrypt).
# A default is written to .env, so what the webmail reaches is there to read; nothing is asked.
is_host() { is_name "$1" || [[ $1 =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]]; }
is_port() { [[ $1 =~ ^[1-9][0-9]{0,4}$ ]] && [ "$1" -le 65535 ]; }
kept() {
  local name=$1 check=$2 default=$3 value
  value=$(setting "$name")
  if [ -z "$value" ]; then
    value=$default
    printf '%s=%s\n' "$name" "$value" >> .env
  fi
  "$check" "$value" || fail "$EXIT_FAILED" "$name isn't one: $value"
}
kept MAILMIND_MAIL_HOST is_host "$MAIL_NAME"
kept MAILMIND_MAIL_IMAP_PORT is_port 993
kept MAILMIND_MAIL_SMTP_PORT is_port 465
chmod 600 .env

# The addresses the webmail reaches Stalwart's IMAP and SMTP from, which Stalwart never bans for failed logins
# (provision.sh's WEBMAIL_FROM): every person's come from them, so one person's token that stopped working must not shut
# the rest out. Loopback; and unless the webmail goes to 127.0.0.1, every address this server has and every one
# MAILMIND_MAIL_HOST resolves to, since a connection to this server's own public name leaves from one of them.
webmail_from=127.0.0.1/32
mail_host=$(setting MAILMIND_MAIL_HOST)
if [ "$mail_host" != 127.0.0.1 ]; then
  read -ra own <<< "$(hostname -I 2> /dev/null || true)"
  read -ra resolved <<< "$( (getent ahosts "$mail_host" 2> /dev/null || true) | awk '{print $1}' | sort -u | tr '\n' ' ')"
  for address in "${own[@]}" "${resolved[@]}"; do
    [[ $address =~ ^[0-9A-Fa-f.:]+$ ]] || continue
    case $address in *:*) address+=/128 ;; *) address+=/32 ;; esac
    case ,$webmail_from, in *,"$address",*) ;; *) webmail_from+=",$address" ;; esac
  done
fi

# --- The images ----------------------------------------------------------------------------------------------------

# The images compose.yaml runs: MailMind's as .env names it, or built from the repo as it stands when .env names none.
images() {
  if [ -n "$(setting MAILMIND_IMAGE)" ]; then
    docker compose pull --quiet
  else
    docker compose pull --quiet --ignore-buildable
    docker compose build mailmind
  fi
}

# --- Whether this server holds an install --------------------------------------------------------------------------

# The mark a finished install leaves in Stalwart's volume, beside its config.json.
readonly MARK=/etc/stalwart/mailmind-provisioned
# Whether Stalwart's volume holds the mark. A volume that can't be read stops the install: it says nothing either way.
marked() {
  local found=0
  docker volume inspect "${PROJECT}_stalwart-etc" > /dev/null 2>&1 || return 1
  docker compose run --rm --no-deps -T --entrypoint sh stalwart -c "test -e $MARK" < /dev/null > /dev/null 2>&1 || found=$?
  case $found in
    0) return 0 ;;
    1) return 1 ;;
    *) fail "$EXIT_FAILED" "Stalwart's volume couldn't be read for the install's mark: docker compose logs says why" ;;
  esac
}

if [ ! -e .provisioned ] && marked; then
  touch .provisioned
fi
if [ -e .provisioned ] && [ ! -e install-key ]; then
  fail "$EXIT_REFUSED" "this server holds a working install, and deploy/install-key isn't here (a new clone of the repo?).
Never set it up again: that deletes its mail, its accounts and MailMind's data. Put the customer's admin's copy of the
install key at deploy/install-key (owned by $MAILMIND_UID, mode 0400), and run this again."
fi

# --- The install key -----------------------------------------------------------------------------------------------

made_key=no
if [ ! -e install-key ]; then
  head -c 32 /dev/urandom | od -An -v -tx1 | tr -d ' \n' > install-key.new
  chown "$MAILMIND_UID:$MAILMIND_UID" install-key.new
  chmod 400 install-key.new
  mv install-key.new install-key
  made_key=yes
fi

key_note() {
  if [ "$made_key" = yes ]; then
    cat << 'SAID'

The install key is new: deploy/install-key. Hand a copy to the customer's admin now, for their password manager, and
keep none of our own. Without it, MailMind's data can't be opened again on another server, nor its backups.
SAID
  fi
}

# The nightly backup (backup.sh), once deploy/backup.env names where it goes: backup-common.sh's backup_timer_on,
# sourced only then, so an install with no backup needs none of it.
backups_on() {
  [ -f backup.env ] || return 0
  backup_common
  backup_timer_on
}

# backup-common.sh, sourced once: what it declares is read-only.
backup_common() {
  # shellcheck source=backup-common.sh source-path=SCRIPTDIR
  [ -n "${BACKUP_HOST:-}" ] || . ./backup-common.sh
}

# The watch (watch.sh), once deploy/monitor.env says how it reports (monitor.env.example): its systemd service and
# timer written for this folder, and the timer on, every five minutes. Without monitor.env, nothing; without systemd,
# said.
watch_on() {
  local here unit
  [ -f monitor.env ] || return 0
  chmod 600 monitor.env
  if ! command -v systemctl > /dev/null; then
    say "deploy/monitor.env is here, but this server has no systemd: run deploy/watch.sh every five minutes some other way."
    return 0
  fi
  here=$(pwd -P)
  [[ $here =~ ^/[A-Za-z0-9._/-]+$ ]] || fail "$EXIT_FAILED" "the watch's units can't name this folder: $here"
  for unit in mailmind-watch.service mailmind-watch.timer; do
    sed "s|@DEPLOY@|$here|g" "systemd/$unit" > "/etc/systemd/system/$unit.new"
    chmod 644 "/etc/systemd/system/$unit.new"
    mv "/etc/systemd/system/$unit.new" "/etc/systemd/system/$unit"
  done
  systemctl daemon-reload
  systemctl enable --now mailmind-watch.timer 2> /dev/null
  say "The watch is on, every five minutes (deploy/status.sh says what it finds)."
}

# --- An update ---------------------------------------------------------------------------------------------------

# The image MailMind runs as the update starts, under a name of this machine's own while it lasts: the backup's
# snapshots are taken with it, and a build of the repo over it is undone from it.
readonly BEFORE=mailmind-server:before-update
# How many times, two seconds apart, MailMind is asked its health check after an update: two minutes.
readonly HEALTH_TRIES=60

# MailMind's health check, asked once: `answered`, its status (000 when nothing answered), and `unopened`, how many
# people's mail it couldn't open as it started (people_unopened; 0 when it doesn't say: a version from before it said
# is taken at its 200 alone).
fared() {
  local said
  said=$(curl -s -m 3 -w '\n%{http_code}' http://127.0.0.1:8721/healthz 2> /dev/null || true)
  answered=${said##*$'\n'}
  unopened=0
  if [[ $said =~ \"people_unopened\":\ *([0-9]+) ]]; then unopened=${BASH_REMATCH[1]}; fi
}

# Whether MailMind came up: 0 when its health check answers 200 within two minutes (503 while it opens people's mail)
# with no more people whose mail it couldn't open than the version that ran before the update (`unopened_before`); 1
# when it never answered; 2 when there are more, as when a database's migrations failed, or the version before is back
# over a database the update's version migrated already, which it can't open.
healthy() {
  local tries=0
  fared
  until [ "$answered" = 200 ]; do
    tries=$((tries + 1))
    [ "$tries" -lt "$HEALTH_TRIES" ] || return 1
    sleep 2
    fared
  done
  [ "$unopened" -le "$unopened_before" ] || return 2
}

# MAILMIND_IMAGE in .env set to $1, or taken out when $1 is empty: written over .env itself, which keeps its owner.
image_back() {
  local rest
  rest=$(grep -v '^MAILMIND_IMAGE=' .env || true)
  {
    [ -z "$rest" ] || printf '%s\n' "$rest"
    [ -z "$1" ] || printf 'MAILMIND_IMAGE=%s\n' "$1"
  } > .env
}

# The id of the backup just taken (restic's), or nothing when it can't be read: backup-common.sh's restic, with the
# repository's password in a folder of its own that goes at once.
backup_taken() {
  local run id=''
  backup_common
  run=$(backup_run_folder) || return 0
  if backup_password "$run/password"; then
    id=$(backup_restic backup "$run/password" snapshots --latest 1 --host "$BACKUP_HOST" --json 2> /dev/null \
      | grep -o '"id":"[0-9a-f]\{64\}"' | tail -1 | cut -d'"' -f4) || id=''
  fi
  /bin/rm -rf "$run"
  printf '%s' "$id"
}

if [ -e .provisioned ]; then
  image=$(setting MAILMIND_IMAGE)
  if [ -n "$image" ] && [[ ! $image =~ ^[^@[:space:]]+@sha256:[0-9a-f]{64}$ ]]; then
    fail "$EXIT_FAILED" "MAILMIND_IMAGE names no digest: $image. An update takes its image by its digest
(ghcr.io/lanterno/mailmind-server@sha256:…, as the release's notes give it), so the version it goes back to if this
one doesn't come up is the one that ran. Nothing was changed."
  fi
  [ -f backup.env ] || fail "$EXIT_FAILED" "an update backs the install up first, and deploy/backup.env isn't here
(backup.env.example says what goes in it). Nothing was changed."
  # The version to go back to: MAILMIND_IMAGE as the last install or update that came up had it (none: the repo).
  previous_known=no
  previous=''
  if [ -f .env.previous ]; then
    previous_known=yes
    previous=$(setting MAILMIND_IMAGE .env.previous)
  fi
  before=$(docker compose ps -aq mailmind | sed -n 1p)
  if [ -n "$before" ]; then
    docker tag "$(docker inspect -f '{{.Image}}' "$before")" "$BEFORE"
  fi

  # MAILMIND_IMAGE back to the version before, and a build of the repo over it undone, so the next start is that one.
  put_back() {
    image_back "$previous"
    if [ -z "$previous" ] && [ -n "$before" ]; then docker tag "$BEFORE" mailmind-server:local; fi
  }

  # How many people's mail the version that runs couldn't open as it started: no version after the update may leave
  # more unopened.
  fared
  unopened_before=$unopened

  # 1. The backup, taken by the version that runs: its snapshots are of the databases as that version left them.
  say "Backing up the install before the update…"
  backed_up=0
  if [ -n "$before" ]; then MAILMIND_IMAGE=$BEFORE ./backup.sh || backed_up=$?; else ./backup.sh || backed_up=$?; fi
  [ "$backed_up" = 0 ] || fail "$EXIT_FAILED" "the backup before the update failed (backup.sh said why above). Nothing was changed."
  taken=$(backup_taken)

  # 2. The new version.
  images

  # 3. What its migrations do to each person's database, tried on a copy. 2 is no one's database yet.
  checked=0
  docker compose run --rm --no-deps -T mailmind db check-upgrade --all-people < /dev/null || checked=$?
  case $checked in
    0|2) ;;
    *)
      [ "$previous_known" = no ] || put_back
      fail "$EXIT_FAILED" "the new version's migrations didn't pass their check on a copy of the databases (db
check-upgrade said $checked): the version before still runs, and nothing was restarted."
      ;;
  esac

  # 4. Started, and given two minutes to answer.
  docker compose up -d || say "docker compose up didn't finish: the health check says whether MailMind came up."
  after=$(docker compose ps -aq mailmind | sed -n 1p)
  came_up=0
  healthy || came_up=$?
  if [ "$came_up" = 0 ]; then
    cp .env .env.previous
    docker image rm "$BEFORE" > /dev/null 2>&1 || true
    backups_on
    watch_on
    key_note
    say "Updated: Stalwart, MailMind and Caddy run as compose.yaml says."
    if [ "$after" != "$before" ]; then
      say "MailMind was restarted: everyone signs in to the webmail again, as their sessions were in memory."
    fi
    exit 0
  fi

  # 5. Back to the version before.
  if [ "$came_up" = 1 ]; then
    printf '%s\n' "install: MailMind didn't answer its health check within two minutes of the update. The last of its log:" >&2
  else
    printf '%s\n' "install: MailMind came up after the update, but couldn't open $((unopened - unopened_before)) more people's mail than the version before. The last of its log:" >&2
  fi
  docker compose logs --no-color --tail 40 mailmind >&2 || true
  # The backup to restore is named by its id: a run of install.sh after this one takes another, of the databases as
  # the new version left them.
  restore="sudo ./restore.sh $taken"
  if [ -z "$taken" ]; then
    restore="sudo ./restore.sh <the id of the backup taken at $(cat .backed-up 2> /dev/null || true), which restic snapshots lists>"
  fi
  restore_steps="the new version's migrations may have changed the databases already, which the version before can't
open: put the install back as the update's backup has it, which loses what came since, mail among it. In deploy/:
  docker compose down
  docker volume rm ${PROJECT}_stalwart-etc ${PROJECT}_stalwart-data ${PROJECT}_mailmind-data
  $restore
docker compose logs mailmind says why it didn't come up."
  [ "$previous_known" = yes ] || fail "$EXIT_FAILED" "no record of the version before (deploy/.env.previous isn't here), so
nothing was put back. Set MAILMIND_IMAGE in deploy/.env to the version that ran before (each release's notes give its
digest), and run sudo ./install.sh again. If that doesn't come up either: $restore_steps"
  say "Going back to the version before…"
  put_back
  docker compose up -d || true
  back=0
  healthy || back=$?
  case $back in
    0) ;;
    1) fail "$EXIT_FAILED" "the version before didn't answer its health check either: $restore_steps" ;;
    *) fail "$EXIT_FAILED" "the version before came up, but couldn't open $((unopened - unopened_before)) more people's mail than it did
before the update: $restore_steps" ;;
  esac
  printf '%s\n' "install: the update didn't come up, and the version before runs again: MAILMIND_IMAGE in deploy/.env names it as it was." \
    "Everyone signs in to the webmail again, as their sessions were in memory." >&2
  exit "$EXIT_ROLLED_BACK"
fi

# --- A first install ---------------------------------------------------------------------------------------------

if docker volume inspect "${PROJECT}_stalwart-data" > /dev/null 2>&1; then
  fail "$EXIT_REFUSED" "this server already holds a Stalwart that this script didn't finish setting up (its volume holds no
mark of a finished install): an install from before Stalwart was provisioned here, or one that stopped half-way. It is
set up again from scratch, which deletes its mail, its accounts and MailMind's data: in deploy/, run
  docker compose --profile provision down --volumes
and then this script again."
fi

images

# The containers of the provisioning Stalwart, however many there are.
provisioning() { docker ps -aq --filter "label=com.docker.compose.project=$PROJECT" --filter "label=com.docker.compose.service=stalwart-provision"; }

drop_provisioning() {
  local id
  for id in $(provisioning); do docker rm -f -v "$id" > /dev/null; done
  /bin/rm -f stalwart-recovery.env
}

# Stops unless the recovery admin is gone: its file, and from every container's environment.
recovery_admin_gone() {
  local id
  [ ! -e stalwart-recovery.env ] || fail "$EXIT_FAILED" "deploy/stalwart-recovery.env is still there"
  for id in $(docker ps -aq --filter "label=com.docker.compose.project=$PROJECT"); do
    if docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$id" | grep -q '^STALWART_RECOVERY_ADMIN='; then
      fail "$EXIT_FAILED" "a container still holds STALWART_RECOVERY_ADMIN: $id"
    fi
  done
}

secrets=$(mktemp -d)
# shellcheck disable=SC2064 # $secrets is fixed now, and must go however this ends, with the recovery admin
trap "/bin/rm -rf '$secrets'; drop_provisioning" EXIT

say "Installing for $MAIL_DOMAIN: Stalwart at $MAIL_NAME, the webmail at $WEBMAIL_NAME."
openssl rand -hex 32 > "$secrets/admin-password"
openssl rand -hex 32 > "$secrets/client-secret"
printf 'recovery:%s\n' "$(openssl rand -hex 32)" > "$secrets/recovery"
printf 'STALWART_RECOVERY_ADMIN=%s\n' "$(cat "$secrets/recovery")" > stalwart-recovery.env

# Stalwart starts set up, not in its wizard, when its config.json names its data store. Written as Stalwart's user,
# whose the folder is, into the volume Stalwart runs on.
stalwart/provision.sh config-json \
  | docker compose run --rm --no-deps -T --entrypoint sh stalwart -c 'umask 077 && cat > /etc/stalwart/config.json'

docker compose --profile provision up -d stalwart-provision
url="http://127.0.0.1:$provision_port"
tries=0
until [ "$(curl -s -o /dev/null -w '%{http_code}' "$url/healthz/live")" = 200 ]; do
  tries=$((tries + 1))
  [ "$tries" -le 120 ] || fail "$EXIT_FAILED" "the provisioning Stalwart never answered at $url"
  sleep 1
done

export STALWART_URL="$url" MAIL_DOMAIN MAIL_NAME WEBMAIL_NAME ACME_EMAIL STALWART_ACME="$acme" ADMIN_NAME=admin \
  WEBMAIL_FROM="$webmail_from" \
  ADMIN_PASSWORD_FILE="$secrets/admin-password" CLIENT_SECRET_FILE="$secrets/client-secret" \
  RECOVERY_CREDS_FILE="$secrets/recovery"
# The API key comes out on file descriptor 3, straight into the seal: it is never written down here.
stalwart/provision.sh identity 3>&1 1>&2 | docker compose run --rm --no-deps -T mailmind seal stalwart-api-key
# provision.sh exits 8 when the listeners are bound but Let's Encrypt refused Stalwart's account: the install goes on.
acme_refused=no
network=0
stalwart/provision.sh network || network=$?
case $network in
  0) ;;
  8) acme_refused=yes ;;
  *) fail "$EXIT_FAILED" "provisioning Stalwart's listeners failed (provision.sh network ended with $network)" ;;
esac
docker compose run --rm --no-deps -T mailmind seal oauth-client-secret < "$secrets/client-secret"
docker compose run --rm --no-deps -T mailmind seal people-salt --random < /dev/null

drop_provisioning
recovery_admin_gone

docker compose up -d
recovery_admin_gone
docker compose run --rm --no-deps -T --entrypoint sh stalwart -c "umask 077 && : > $MARK" < /dev/null
touch .provisioned

# Stalwart's back channel and MailMind, before anything is said to be ready.
# MailMind's port answers while it still opens people's mail: its health check says 503 until everyone's is open.
tries=0
until curl -s -o /dev/null http://127.0.0.1:8080/healthz/live \
  && [ "$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8721/healthz)" = 200 ]; do
  tries=$((tries + 1))
  [ "$tries" -le 300 ] || fail "$EXIT_FAILED" "Stalwart or MailMind didn't start: docker compose logs says why"
  sleep 1
done
# The version that came up, which the first update goes back to if its own doesn't.
cp .env .env.previous
backups_on
watch_on

# Let's Encrypt's certificate for IMAP and SMTP, which Stalwart asks for at its start, through Caddy on port 80.
certificate=issued
if [ "$acme_refused" = yes ]; then
  certificate=refused
elif [ "$acme" = on ]; then
  certificate=waiting
  say "Waiting for $MAIL_NAME's certificate from Let's Encrypt (ten minutes at most)…"
  for _ in $(seq 60); do
    if openssl s_client -connect 127.0.0.1:993 -servername "$MAIL_NAME" -verify_return_error \
        -verify_hostname "$MAIL_NAME" < /dev/null > /dev/null 2>&1; then
      certificate=issued
      break
    fi
    sleep 10
  done
fi

key_note
cat << SAID

Stalwart's admin, for the customer's admin, shown this once:
  address:  admin@$MAIL_DOMAIN
  password: $(cat "$secrets/admin-password")
Before anything else, sign in at https://$MAIL_NAME/admin and turn on two-factor sign-in. The domain's DNS records
(MX, SPF, DKIM, DMARC) are listed there, under the domain.
The webmail is at https://$WEBMAIL_NAME: people sign in there through Stalwart, with the address and password
its admin gives them.
SAID

if [ "$certificate" = refused ]; then
  say "" "Let's Encrypt refused Stalwart's account (it may be down or limiting, or refuse ACME_EMAIL), so no certificate" \
    "was asked for $MAIL_NAME: IMAP and SMTP present Stalwart's own. Once it answers, ask again in Stalwart's admin" \
    "(https://$MAIL_NAME/admin): an ACME provider for Let's Encrypt (HTTP-01, contact $ACME_EMAIL), and the domain" \
    "$MAIL_DOMAIN's certificate managed by it for $MAIL_NAME."
  exit "$EXIT_NO_CERTIFICATE"
fi
if [ "$certificate" != issued ]; then
  say "" "The certificate for $MAIL_NAME is not yet issued: IMAP and SMTP present Stalwart's own until it is." \
    "Check that $MAIL_NAME points at this server and port 80 is open, then: docker compose logs stalwart | grep -i acme"
  exit "$EXIT_NO_CERTIFICATE"
fi
say "" "Installed."
