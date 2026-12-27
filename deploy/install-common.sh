# shellcheck shell=bash
# What install.sh, relay.sh, restore.sh and watch.sh share, sourced by each from this folder (deploy/): .env's settings,
# the relay it may name, the addresses the webmail reaches Stalwart from, the provisioning Stalwart and its recovery
# admin, whether Caddy answers, and the watch's timer. Never run on its own. The script that sources it gives it `say`,
# `fail`, EXIT_FAILED and PROJECT.

# A setting's value in .env, or in the file $2 (the last line that sets it), without quotes around it; empty if the file
# isn't there. The file is read, never run.
setting() {
  local file=${2:-.env} value
  [ -f "$file" ] || return 0
  value=$(sed -n "s/^$1=//p" "$file" | tail -1)
  value=${value#[\"\']}
  value=${value%[\"\']}
  printf '%s' "$value"
}

# A name in DNS's form: lowercase letters, digits and hyphens, in two labels or more; a name or an IPv4 address; a port.
is_name() { [[ $1 =~ ^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]([a-z0-9-]*[a-z0-9])?$ ]]; }
is_host() { is_name "$1" || [[ $1 =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]]; }
is_port() { [[ $1 =~ ^[1-9][0-9]{0,4}$ ]] && [ "$1" -le 65535 ]; }

# The relay .env names for the mail that leaves this server, into relay_host, relay_port and relay_user, each checked;
# relay_host is empty where it names none, and the mail goes straight to each address's own server.
relay_settings() {
  relay_host=$(setting RELAY_HOST)
  relay_port=$(setting RELAY_PORT)
  relay_port=${relay_port:-587}
  relay_user=$(setting RELAY_USER)
  [ -n "$relay_host" ] || return 0
  is_name "$relay_host" || fail "$EXIT_FAILED" "RELAY_HOST isn't a name: $relay_host"
  is_port "$relay_port" || fail "$EXIT_FAILED" "RELAY_PORT isn't a port: $relay_port"
  [[ $relay_user =~ ^[^[:space:]\"\\]+$ ]] \
    || fail "$EXIT_FAILED" "RELAY_USER, who signs in to $relay_host, is missing, or holds a space, a quote or a backslash"
}

# The relay's password, into the file $1: from the file RELAY_PASSWORD_FILE names, or asked for at the terminal, which
# doesn't show it. It is never a setting of .env, which is kept in our records.
relay_password() {
  local password=''
  if [ -n "${RELAY_PASSWORD_FILE:-}" ]; then
    [ -f "$RELAY_PASSWORD_FILE" ] && [ -r "$RELAY_PASSWORD_FILE" ] \
      || fail "$EXIT_FAILED" "RELAY_PASSWORD_FILE names no readable file (give its whole path)"
    IFS= read -r password < "$RELAY_PASSWORD_FILE" || true
  elif [ "${INSTALL_NONINTERACTIVE:-0}" != 1 ] && [ -t 0 ]; then
    IFS= read -r -s -p "The password $relay_user signs in to $relay_host with: " password
    printf '\n' >&2
  else
    fail "$EXIT_FAILED" "nobody is here to ask for the relay's password: name a file that holds it, RELAY_PASSWORD_FILE=<its whole path>"
  fi
  [ -n "$password" ] || fail "$EXIT_FAILED" "the relay's password is empty"
  printf '%s\n' "$password" > "$1"
}

# Stops unless the relay answers this server over TLS with a certificate for its name, which Stalwart asks of it too:
# TLS from the first byte on 465, after STARTTLS on any other port, as provision.sh sets it.
relay_answers() {
  local starttls=(-starttls smtp)
  if [ "$relay_port" = 465 ]; then starttls=(); fi
  timeout 20 openssl s_client -connect "$relay_host:$relay_port" ${starttls[@]+"${starttls[@]}"} -servername "$relay_host" \
    -verify_return_error -verify_hostname "$relay_host" < /dev/null > /dev/null 2>&1 \
    || fail "$EXIT_FAILED" "the relay didn't answer at $relay_host on port $relay_port over TLS with a certificate for that name.
Nothing was changed. Check RELAY_HOST and RELAY_PORT in deploy/.env: a provider that shuts port 25 may shut 465 or 587
too, and most relays answer on another port as well, 2525 often."
}

# The addresses the webmail reaches Stalwart's IMAP and SMTP from, which Stalwart never bans for failed logins
# (provision.sh's WEBMAIL_FROM), as networks separated by commas: every person's come from them, so one person's token
# that stopped working must not shut the rest out. Loopback; and unless the webmail goes to 127.0.0.1, every address
# this server has and every one MAILMIND_MAIL_HOST (MAIL_NAME when .env names none) resolves to, since a connection to
# this server's own public name leaves from one of them.
webmail_from() {
  local from=127.0.0.1/32 mail_host address own resolved
  mail_host=$(setting MAILMIND_MAIL_HOST)
  mail_host=${mail_host:-$(setting MAIL_NAME)}
  if [ "$mail_host" != 127.0.0.1 ]; then
    read -ra own <<< "$(hostname -I 2> /dev/null || true)"
    read -ra resolved <<< "$( (getent ahosts "$mail_host" 2> /dev/null || true) | awk '{print $1}' | sort -u | tr '\n' ' ')"
    for address in "${own[@]}" "${resolved[@]}"; do
      [[ $address =~ ^[0-9A-Fa-f.:]+$ ]] || continue
      case $address in *:*) address+=/128 ;; *) address+=/32 ;; esac
      case ,$from, in *,"$address",*) ;; *) from+=",$address" ;; esac
    done
  fi
  printf '%s' "$from"
}

# The containers of the provisioning Stalwart, however many there are.
provisioning() { docker ps -aq --filter "label=com.docker.compose.project=$PROJECT" --filter "label=com.docker.compose.service=stalwart-provision"; }

# The loopback port the provisioning Stalwart answers on.
provision_port() {
  local port
  port=$(setting STALWART_PROVISION_PORT)
  port=${port:-18080}
  is_port "$port" || fail "$EXIT_FAILED" "STALWART_PROVISION_PORT isn't a port"
  printf '%s' "$port"
}

# Starts the provisioning Stalwart, its recovery admin as stalwart-recovery.env names them, and waits until it answers,
# at provision_url.
provisioning_up() {
  local tries=0
  provision_url="http://127.0.0.1:$(provision_port)"
  docker compose --profile provision up -d stalwart-provision
  until [ "$(curl -s -o /dev/null -w '%{http_code}' "$provision_url/healthz/live")" = 200 ]; do
    tries=$((tries + 1))
    [ "$tries" -le 120 ] || fail "$EXIT_FAILED" "the provisioning Stalwart never answered at $provision_url"
    sleep 1
  done
}

# The same over an install's own volumes, whose Stalwart must be stopped, in Stalwart's recovery mode: it answers on
# 8080 in its container, which compose.yaml publishes on this server's loopback alone, where the install's listeners,
# bound for the host's network, would answer nothing; and it opens no other listener. Its recovery admin is made here,
# kept in the file $1 for provision.sh to sign in with, and lasts until drop_provisioning.
recovery_mode_up() {
  printf 'recovery:%s\n' "$(openssl rand -hex 32)" > "$1"
  {
    printf 'STALWART_RECOVERY_ADMIN=%s\n' "$(cat "$1")"
    printf '%s\n' STALWART_RECOVERY_MODE=1 STALWART_RECOVERY_MODE_BIND=0.0.0.0 STALWART_RECOVERY_MODE_PORT=8080
  } > stalwart-recovery.env
  provisioning_up
}

drop_provisioning() {
  local id
  for id in $(provisioning); do docker rm -f -v "$id" > /dev/null; done
  /bin/rm -f stalwart-recovery.env
}

# Where the recovery admin is still to be found, a line each: its file, and the containers whose environment names it.
recovery_admin_left() {
  local id
  [ ! -e stalwart-recovery.env ] || echo "deploy/stalwart-recovery.env"
  for id in $(docker ps -aq --filter "label=com.docker.compose.project=$PROJECT"); do
    if docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$id" | grep -q '^STALWART_RECOVERY_ADMIN='; then
      echo "container $id"
    fi
  done
}

# Stops unless the recovery admin is gone.
recovery_admin_gone() {
  local left
  left=$(recovery_admin_left)
  [ -z "$left" ] || fail "$EXIT_FAILED" "Stalwart's recovery admin is still here: $left"
}

# The certificate 127.0.0.1:$1 shows for the name $2, as PEM; nothing when no TLS answers.
certificate_on() {
  timeout 15 openssl s_client -connect "127.0.0.1:$1" -servername "$2" < /dev/null 2> /dev/null \
    | openssl x509 2> /dev/null || true
}

# Whether Caddy shows a certificate for the webmail's name on 443, asked for a minute; where it doesn't, says so, with
# where to look. MailMind's own health check answers beside a Caddy that is down.
caddy_answers() {
  local name tries=0
  name=$(setting WEBMAIL_NAME)
  until [ -n "$(certificate_on 443 "$name")" ]; do
    tries=$((tries + 1))
    if [ "$tries" -ge 30 ]; then
      say "" "Caddy shows no certificate for $name on 443, so nobody reaches the webmail or Stalwart's web pages." \
        "Check that the install's names point at this server and ports 80 and 443 are open, then:" \
        "docker compose logs caddy"
      return 1
    fi
    sleep 2
  done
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
