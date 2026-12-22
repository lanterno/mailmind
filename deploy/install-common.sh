# shellcheck shell=bash
# What install.sh, restore.sh and watch.sh share, sourced by each from this folder (deploy/): .env's settings, the
# addresses the webmail reaches Stalwart from, the provisioning Stalwart and its recovery admin, whether Caddy answers,
# and the watch's timer. Never run on its own. The script that sources it gives it `say`, `fail`, EXIT_FAILED and
# PROJECT.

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
