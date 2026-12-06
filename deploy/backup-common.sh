# shellcheck shell=bash
# What backup.sh and restore.sh share, sourced by both from this folder (deploy/): backup.env's settings, the
# repository's password, and restic run in compose.yaml's `backup` or `restore` service; and the nightly backup's timer,
# which install.sh and restore.sh switch on. Never run on its own.
#
# The repository's password is HMAC-SHA256 of "mailmind-backup-v1" under the install key (deploy/install-key, 64 hex
# digits: the 32 bytes they write), as 64 hex digits. It is made here from the key with openssl's SHA-256 alone, so the
# key goes on no command line, and written to a file of its own (0600) in a folder under /run that goes when the
# script ends: systemd's RuntimeDirectory when the timer runs it, /run/mailmind-backup otherwise. Whoever holds the
# install key can open the backups, and no one else: the customer's admin keeps its only other copy.

readonly BACKUP_CONTEXT=mailmind-backup-v1
# Where restic's container finds the password file.
readonly BACKUP_PASSWORD_IN=/run/backup/password
# restic's name for every snapshot of this install, whichever server took it, so a restore on a new server finds them.
# shellcheck disable=SC2034 # the scripts that source this use it
readonly BACKUP_HOST=mailmind

# A setting's value in backup.env (the last line that sets it), without quotes around it. backup.env is read, never run.
backup_setting() {
  local value
  value=$(sed -n "s/^$1=//p" backup.env | tail -1)
  value=${value#[\"\']}
  value=${value%[\"\']}
  printf '%s' "$value"
}

# The 64 bytes $1 (hex digits) writes, padded with zeros, each XORed with $2, as printf %b escapes.
backup_pad() {
  local key=$1 mask=$2 out='' i
  while [ "${#key}" -lt 128 ]; do key+="0"; done
  for ((i = 0; i < 128; i += 2)); do
    printf -v out '%s\\x%02x' "$out" $((16#${key:i:2} ^ mask))
  done
  printf '%s' "$out"
}

# Hex digits ($1) as printf %b escapes.
backup_escaped() {
  local hex=$1 out='' i
  for ((i = 0; i < ${#hex}; i += 2)); do out+="\\x${hex:i:2}"; done
  printf '%s' "$out"
}

# Writes the repository's password into the file $1 (made 0600 first): HMAC-SHA256 (RFC 2104) of BACKUP_CONTEXT under
# the install key, which must be 64 hex digits. The key and its pads stay in this shell: printf is bash's own.
backup_password() {
  local file=$1 key inner
  key=$(tr -d ' \t\r\n' < install-key)
  [[ $key =~ ^[0-9A-Fa-f]{64}$ ]] || return 1
  inner=$( { printf '%b' "$(backup_pad "$key" $((0x36)))"; printf '%s' "$BACKUP_CONTEXT"; } \
    | openssl dgst -sha256 -binary | od -An -v -tx1 | tr -d ' \n')
  [ "${#inner}" -eq 64 ] || return 1
  : > "$file"
  chmod 600 "$file"
  { printf '%b' "$(backup_pad "$key" $((0x5c)))"; printf '%b' "$(backup_escaped "$inner")"; } \
    | openssl dgst -sha256 -binary | od -An -v -tx1 | tr -d ' \n' > "$file"
  [ "$(wc -c < "$file")" -eq 64 ]
}

# A folder for the password file under /run, which the caller removes; its path is printed.
backup_run_folder() {
  local folder=${RUNTIME_DIRECTORY:-/run/mailmind-backup}
  mkdir -p "$folder"
  chmod 700 "$folder"
  mktemp -d "$folder/run.XXXXXX"
}

# Where backup.env's RESTIC_REPOSITORY is a folder on this server (an absolute path), which a drill uses: made if it
# isn't there, and handed to restic's container at the same path. R2's (s3:…) needs nothing of the kind.
backup_repository_mount() {
  local repository
  repository=$(backup_setting RESTIC_REPOSITORY)
  [ -n "$repository" ] || return 1
  case $repository in
    /*)
      [[ $repository =~ ^/[A-Za-z0-9._/-]+$ ]] || return 1
      mkdir -p "$repository"
      chmod 700 "$repository"
      printf '%s\n' "--volume=$repository:$repository"
      ;;
  esac
}

# restic in compose.yaml's service $1 (backup or restore), with the password file $2, and then restic's arguments.
backup_restic() {
  local service=$1 password=$2 mount
  shift 2
  mount=$(backup_repository_mount)
  # shellcheck disable=SC2086 # $mount is one --volume=… without spaces, or nothing
  docker compose --profile "$service" run --rm --no-deps -T $mount \
    --volume="$password:$BACKUP_PASSWORD_IN:ro" "$service" "$@" < /dev/null
}

# The nightly backup (backup.sh), once deploy/backup.env names where it goes: its systemd service and timer written for
# this folder, and the timer on. Without backup.env, nothing; without systemd, said. The script that sources this gives
# it `say`, `fail` and EXIT_FAILED.
backup_timer_on() {
  local here unit
  [ -f backup.env ] || return 0
  chmod 600 backup.env
  if ! command -v systemctl > /dev/null; then
    say "deploy/backup.env is here, but this server has no systemd: run deploy/backup.sh each night some other way."
    return 0
  fi
  here=$(pwd -P)
  [[ $here =~ ^/[A-Za-z0-9._/-]+$ ]] || fail "$EXIT_FAILED" "the nightly backup's units can't name this folder: $here"
  for unit in mailmind-backup.service mailmind-backup.timer; do
    sed "s|@DEPLOY@|$here|g" "systemd/$unit" > "/etc/systemd/system/$unit.new"
    chmod 644 "/etc/systemd/system/$unit.new"
    mv "/etc/systemd/system/$unit.new" "/etc/systemd/system/$unit"
  done
  systemctl daemon-reload
  systemctl enable --now mailmind-backup.timer 2> /dev/null
  say "The nightly backup is on (systemctl list-timers mailmind-backup.timer says when it runs next)."
}
