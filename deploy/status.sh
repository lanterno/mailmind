#!/usr/bin/env bash
# How the install fares, in words: what watch.sh would report to healthchecks.io, looked at now and reported nowhere
# (`watch.sh --no-ping`), each code said as a sentence. Run as root from anywhere: `sudo deploy/status.sh`.
#
# Exit codes: 0 all is well; 1 the watch couldn't look (what it said says why); 2 something needs looking at.
set -Eeuo pipefail
cd "$(dirname "$0")"

readonly EXIT_FAILED=1 EXIT_CODES=2

found=0
codes=$(./watch.sh --no-ping) || found=$?
case $found in
  0) printf 'All is well: the disk, the certificates, Stalwart, MailMind, the backup and the panics were looked at.\n'
     exit 0 ;;
  "$EXIT_CODES") ;;
  *) exit "$EXIT_FAILED" ;;
esac

# The sentence for one code.
said() {
  local code=$1 count=${1#*=}
  case $code in
    disk_low) echo "The disk is nearly full: free some room, or the mail and MailMind's data stop being written." ;;
    cert_mail_*d)
      count=${code#cert_mail_}
      echo "The mail server's certificate (IMAP, SMTP) ends in ${count%d} days or less, and wasn't renewed:" \
        "docker compose logs stalwart | grep -i acme says why." ;;
    cert_web_*d)
      count=${code#cert_web_}
      echo "The webmail's certificate ends in ${count%d} days or less, and wasn't renewed:" \
        "docker compose logs caddy says why." ;;
    caddy_down) echo "Caddy doesn't answer on 443: the webmail and Stalwart's web pages can't be reached." ;;
    stalwart_down) echo "Stalwart is down, or doesn't greet on IMAP (993) or SMTP (25): no mail comes or goes." ;;
    mailmind_down) echo "MailMind's webmail doesn't answer its health check: docker compose logs mailmind says why." ;;
    sync_failing=*) echo "$count people's mail isn't syncing well." ;;
    reconcile_refused)
      echo "The nightly look at Stalwart's accounts was refused (an error, or too many people gone at once):" \
        "nobody's data was removed. It is tried again within minutes, a few times, then each night." ;;
    backup_stale) echo "No backup finished in the last 26 hours: journalctl -u mailmind-backup.service says why." ;;
    panics=*) echo "MailMind's server panicked $count times since the watch last ran: its log says where." ;;
    recovery_env_present)
      echo "Stalwart's recovery admin is still here (deploy/stalwart-recovery.env, or a container's environment):" \
        "remove it." ;;
    *) echo "MailMind reports $code." ;;
  esac
}

while IFS= read -r code; do
  [ -n "$code" ] && said "$code"
done <<< "$codes"
exit "$EXIT_CODES"
