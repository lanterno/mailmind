#!/usr/bin/env bash
# Stalwart, set up for MailMind's webmail with no setup wizard: the customer's mail domain, its admin, MailMind's OAuth
# client and a read-only API key MailMind lists the customer's people with. The install runs it once, against a new
# Stalwart, and `just test-stalwart` runs it as the install does, so the two can't drift.
#
#   provision.sh config-json   prints Stalwart's /etc/stalwart/config.json (the data store alone), for the caller to
#                              put in place before Stalwart's first start, so it starts set up and not in its wizard
#   provision.sh identity      sets up the domain, the admin, the OAuth client and the API key, and reloads Stalwart;
#                              once: it makes and never updates, so a Stalwart that already holds the domain (set up,
#                              or a run that stopped part-way) is refused with nothing sent, and is set up again from a
#                              new data volume
#   provision.sh network       binds Stalwart's listeners for the host's network and, with ACME on, asks Let's Encrypt
#                              for the mail server's certificate; no reload: Stalwart takes it at its next start. The
#                              listeners are bound first, in a request of their own, so Let's Encrypt refusing its
#                              account (down, limiting, or refusing ACME_EMAIL) leaves them bound and exits 8
#   provision.sh allowed       puts WEBMAIL_FROM's addresses on Stalwart's allowed list in place of those it put there
#                              before (each with the reason "MailMind's webmail"; any other is left), and reloads the
#                              list: restore.sh runs it on a restored Stalwart, whose list names the addresses of the
#                              server its backup was taken on
#   provision.sh relay         has Stalwart hand its mail for other servers to a relay (a sending service), signed in,
#                              rather than to each address's own server on port 25: for a server whose provider shuts
#                              that port, or whose address other servers don't trust yet. Run again, it takes the
#                              relay's new settings in place of the old
#   provision.sh direct        has Stalwart send to each address's own server again, as it does when it is made
#
# `identity` reads, from the environment:
#   STALWART_URL         Stalwart's HTTP listener as this machine reaches it, e.g. http://127.0.0.1:8080
#   MAIL_DOMAIN          the customer's mail domain, e.g. example.test
#   MAIL_NAME            Stalwart's own name, the issuer's, e.g. mail.example.test
#   WEBMAIL_NAME         the webmail's name, which the OAuth client sends people back to, e.g. webmail.example.test
#   ADMIN_NAME           the customer's admin's account (default admin), who gets Stalwart's built-in Admin role
#   API_KEY_NET          where the API key is honoured from (default 127.0.0.1/32: MailMind, on this machine)
#   WEBMAIL_FROM         the addresses the webmail reaches IMAP and SMTP from, comma-separated networks (default
#                        127.0.0.1/32): put on Stalwart's allowed list, so its ban on an address with too many failed
#                        logins (100 a day by default) never shuts every person's mail out at once, when one person's
#                        token stops working and their App keeps trying
#   ADMIN_PASSWORD_FILE  a file holding the admin's password
#   CLIENT_SECRET_FILE   a file holding the OAuth client's secret
#   RECOVERY_CREDS_FILE  a file holding STALWART_RECOVERY_ADMIN's name:password, which this signs in to Stalwart with
#
# `allowed` reads STALWART_URL, RECOVERY_CREDS_FILE and WEBMAIL_FROM as `identity` does.
#
# `relay` reads STALWART_URL and RECOVERY_CREDS_FILE as `identity` does, and the relay's:
#   RELAY_HOST           its name, which its certificate must hold, e.g. smtp.relay.example.test
#   RELAY_PORT           its port (default 587): TLS from the first byte on 465, and STARTTLS on any other
#   RELAY_USER           who to sign in to it as
#   RELAY_PASSWORD_FILE  a file holding that one's password, which Stalwart then keeps in its own store
# `direct` reads STALWART_URL and RECOVERY_CREDS_FILE alone. No reload after either: Stalwart takes it at its next start.
#
# `network` reads STALWART_URL and RECOVERY_CREDS_FILE as `identity` does, and STALWART_ACME (on, the default, or off);
# with ACME on, MAIL_DOMAIN, MAIL_NAME and ACME_EMAIL (Let's Encrypt's contact for the certificate) too. It leaves
# Stalwart's listeners as the install runs them, on the host's network behind Caddy:
#   http         127.0.0.1:8080  MailMind's back channel, and the admin's SSH tunnel
#   proxied      127.0.0.1:8081  plain HTTP for Caddy alone, which opens every connection with a PROXY v2 header
#   https        127.0.0.1:8443  off 443, which is Caddy's
#   smtp 25, submissions 465 and imaps 993 stay on every address, as Stalwart makes them
#   pop3s and sieve are deleted: no install publishes them
# The install runs it once, after `identity`, while Stalwart runs bridged with only 8080 published on the machine's
# loopback. None of it applies until the install starts Stalwart on the host's network, so 8080 is never public.
#
# Each file is the secret alone on one line, readable by its owner alone (0600 or 0400). No secret goes on a command
# line, so `ps` never shows one: curl reads its credentials from a 0600 file (--config) and its body from a pipe. The
# API key's secret is written to file descriptor 3 alone (`3>api-key`), and nothing secret to standard output or error.
#
# Exit codes: 0 done; 2 usage; 3 a setting or secret file missing, or a secret file readable by others; 4 Stalwart
# didn't answer, or answered other than 200; 5 Stalwart refused part of the request; 6 no API key came back, or file
# descriptor 3 isn't open; 7 `identity` found the domain already there; 8 `network` bound the listeners, but Stalwart
# couldn't make its Let's Encrypt account or ask for the certificate.
set -euo pipefail

readonly EXIT_USAGE=2 EXIT_SETTING=3 EXIT_UNREACHABLE=4 EXIT_REFUSED=5 EXIT_NO_KEY=6 EXIT_SET_UP=7 EXIT_ACME=8
readonly USING='"using":["urn:ietf:params:jmap:core","urn:stalwart:jmap"]'
# The reason each of the webmail's addresses is on Stalwart's allowed list with, which `allowed` finds them by.
readonly WEBMAIL_REASON="MailMind's webmail"
# Stalwart's admin page, which it downloads as it starts and doesn't carry: the newest that runs on the Stalwart
# compose.yaml pins. Left as Stalwart makes it, its address is the newest 2.x, which soon asks for a newer Stalwart
# and is then refused, and /admin answers 404. Raise the two together: an install keeps the address it was made with.
readonly ADMIN_PAGE=https://github.com/stalwartlabs/webui/releases/download/v2.1.3/webui.zip

say() { printf 'provision: %s\n' "$*" >&2; }
fail() { local code=$1; shift; say "$*"; exit "$code"; }

usage() {
  echo "usage: $0 config-json | identity | network | allowed | relay | direct   (the comment at the top says what each reads)" >&2
  exit "$EXIT_USAGE"
}

config_json() {
  printf '%s\n' '{"@type":"RocksDb","path":"/var/lib/stalwart/"}'
}

# A setting from the environment, which must be set and hold no quote, backslash or control character.
setting() {
  local name=$1 value=${!1:-${2:-}}
  [ -n "$value" ] || fail "$EXIT_SETTING" "$name is not set"
  case $value in *[\"\\[:cntrl:][:space:]]*) fail "$EXIT_SETTING" "$name holds a quote, a backslash, a space or a control character";; esac
  printf '%s' "$value"
}

# The one line a secret file holds, once the file is shown to be its owner's alone. Its value never reaches a message.
secret() {
  local name=$1 file=${!1:-} mode value
  [ -n "$file" ] || fail "$EXIT_SETTING" "$name is not set"
  [ -f "$file" ] && [ -r "$file" ] || fail "$EXIT_SETTING" "$name names no readable file"
  mode=$(ls -lL "$file")
  case ${mode:4:6} in ------) ;; *) fail "$EXIT_SETTING" "$name names a file others can read: make it 0600";; esac
  IFS= read -r value < "$file" || [ -n "$value" ] || fail "$EXIT_SETTING" "$name names an empty file"
  [ -n "$value" ] || fail "$EXIT_SETTING" "$name names an empty file"
  case $value in *[[:cntrl:]]*) fail "$EXIT_SETTING" "$name holds a control character";; esac
  printf '%s' "$value"
}

# A value as a JSON string, quotes included. Control characters are refused before a value gets here.
json() {
  local s=$1
  s=${s//\\/\\\\}
  s=${s//\"/\\\"}
  printf '"%s"' "$s"
}

# WEBMAIL_FROM, checked: networks separated by commas (127.0.0.1/32 when unset).
webmail_from() {
  local from
  from=$(setting WEBMAIL_FROM 127.0.0.1/32)
  [[ $from =~ ^[0-9A-Fa-f.:/]+(,[0-9A-Fa-f.:/]+)*$ ]] || fail "$EXIT_SETTING" "WEBMAIL_FROM is networks separated by commas"
  printf '%s' "$from"
}

# The networks $1 (WEBMAIL_FROM's) as the objects x:AllowedIp/set's create takes, from0, from1 and on.
allowed_ips() {
  local networks network allowed='' n=0
  IFS=, read -ra networks <<< "$1"
  for network in "${networks[@]}"; do
    allowed+="${allowed:+,}\"from$n\":{\"address\":$(json "$network"),\"reason\":$(json "$WEBMAIL_REASON")}"
    n=$((n + 1))
  done
  printf '%s' "$allowed"
}

# curl's credentials, in a 0600 file it reads with --config: a value as a curl config string, quotes included.
curl_string() {
  local s=$1
  s=${s//\\/\\\\}
  s=${s//\"/\\\"}
  printf '"%s"' "$s"
}

# POST a JMAP request (on standard input) as the user in the curl config $1; the answer goes to the file $2, whose name
# says in a failure which request it was, and as whom.
jmap() {
  local auth=$1 out=$2 status
  status=$(curl -sS --max-time 60 --config "$auth" -o "$out" -w '%{http_code}' \
    -H 'content-type: application/json' --data-binary @- "$STALWART_URL/jmap/") \
    || fail "$EXIT_UNREACHABLE" "Stalwart didn't answer at $STALWART_URL"
  [ "$status" = 200 ] || fail "$EXIT_UNREACHABLE" \
    "Stalwart answered $status to the JMAP request ($(basename "$out" .json), as $(basename "$auth" .curl))"
}

# Stops, with the exit code $2 (5 unless given), when Stalwart refused any part of the answer in $1, naming the methods
# and the kinds of refusal only: a refusal's description can quote what was sent.
refused() {
  local answer=$1 code=${2:-$EXIT_REFUSED} what
  if grep -q '"notCreated"\|"notUpdated"\|"notDestroyed"\|\["error",' "$answer"; then
    what=$(grep -o '\["[^"]*/set"\|\["error"\|"type":"[A-Za-z]*"' "$answer" | tr -d '["' | sort -u | tr '\n' ' ')
    fail "$code" "Stalwart refused part of the request: $what"
  fi
}

# Signs in to Stalwart, at STALWART_URL, as the recovery admin: curl's credentials for it in recovery.curl, in `tmp`, a
# folder of this run's own that goes however it ends. The caller declares `tmp`.
recovery_admin() {
  local recovery
  STALWART_URL=$(setting STALWART_URL)
  recovery=$(secret RECOVERY_CREDS_FILE)
  case $recovery in ?*:?*) ;; *) fail "$EXIT_SETTING" "RECOVERY_CREDS_FILE must hold name:password";; esac
  tmp=$(umask 077 && mktemp -d)
  # shellcheck disable=SC2064 # $tmp is fixed now, and must be removed however this ends
  trap "/bin/rm -rf '$tmp'" EXIT
  (umask 077 && printf 'user = %s\n' "$(curl_string "$recovery")" > "$tmp/recovery.curl")
}

identity() {
  local domain mail_name webmail_name admin net from admin_password client_secret tmp page id limits=''
  domain=$(setting MAIL_DOMAIN)
  mail_name=$(setting MAIL_NAME)
  webmail_name=$(setting WEBMAIL_NAME)
  admin=$(setting ADMIN_NAME admin)
  net=$(setting API_KEY_NET 127.0.0.1/32)
  from=$(webmail_from)
  admin_password=$(secret ADMIN_PASSWORD_FILE)
  client_secret=$(secret CLIENT_SECRET_FILE)
  { true >&3; } 2>/dev/null || fail "$EXIT_NO_KEY" "file descriptor 3 isn't open: run it with 3>api-key"

  recovery_admin
  (umask 077 && printf 'user = %s\n' "$(curl_string "$admin:$admin_password")" > "$tmp/admin.curl")

  # Made once: a second run would make again what the first made, or be refused part-way through, so a Stalwart that
  # holds the domain is left as it is.
  printf '{%s,"methodCalls":[["x:Domain/get",{"properties":["name"]},"domains"],%s,%s]}' "$USING" \
    '["x:Application/get",{"properties":["resourceUrl"]},"pages"]' \
    '["x:MtaInboundThrottle/get",{"properties":["rate"]},"limits"]' \
    | jmap "$tmp/recovery.curl" "$tmp/found.json"
  refused "$tmp/found.json"
  if [ -n "$(id_of "$domain" "$(named "$tmp/found.json" 'x:Domain/get')")" ]; then
    fail "$EXIT_SET_UP" "Stalwart already holds $domain, so nothing was sent: identity sets up a new Stalwart once, and one a run stopped part-way through is set up again from a new data volume"
  fi

  # The admin page's own entry: a flat {"resourceUrl":…,"id":…} object, the two in either order.
  page=$(tr -d ' \t\r\n' < "$tmp/found.json" | grep -o '{[^{}]*}' | grep -F '/stalwartlabs/webui/' \
    | sed -n 's/.*"id":"\([A-Za-z0-9]*\)".*/\1/p' || true)
  [ -n "$page" ] || fail "$EXIT_REFUSED" "Stalwart has no admin page to pin"

  # Stalwart limits what it takes in, 5 connections a second from an address and 25 messages an hour from a domain to a
  # person, whoever brings it. Mail from other servers alone, on port 25, is held to that from here: the webmail sends
  # everyone's from one address, and colleagues may well write to one of them more often. Each is a "rate" and an "id".
  while IFS= read -r id; do
    limits+="${limits:+,}$(json "$id"):{\"match\":{\"match\":{\"0\":{\"if\":\"local_port == 25\",\"then\":\"true\"}},\"else\":\"false\"}}"
  done < <(tr -d ' \t\r\n' < "$tmp/found.json" | sed -n 's|.*\["x:MtaInboundThrottle/get",\(.*\),"limits"\].*|\1|p' \
    | grep -o '"id":"[A-Za-z0-9]*"' | cut -d'"' -f4)
  [ -n "$limits" ] || fail "$EXIT_REFUSED" "Stalwart has no limit on what it takes in to keep to other servers' mail"

  # One request: the domain and the server's name, an Archive in each mailbox, the headers searched too, the admin,
  # MailMind's client, the OIDC provider's signature, the registration endpoint shut, the admin page pinned, the limits
  # kept to other servers' mail, the webmail's addresses never banned, the log to standard output, and a reload so all
  # of it applies now, then the admin page downloaded again.
  # Stalwart makes each person an Inbox, Sent, Drafts, Junk and Trash, and an Archive only where it is told to: without
  # one, Archive has nowhere to put a message, in the webmail and in their other mail apps.
  # indexEmailFields is Stalwart's own list with the headers added: it leaves them out, and a search by Message-ID, as
  # mail apps look a message up again, then finds nothing and says nothing of why.
  # allowedEndpoints answers 403 to any path that starts /auth/register, in any case: Stalwart has no switch for
  # dynamic client registration, and the proxy in front refuses it too.
  {
    printf '{%s,"methodCalls":[' "$USING"
    printf '["x:Domain/set",{"create":{"dom":{"name":%s,"enable":true}}},"domain"],' "$(json "$domain")"
    printf '["x:SystemSettings/set",{"update":{"singleton":{"defaultHostname":%s,"defaultDomainId":"#dom"}}},"settings"],' \
      "$(json "$mail_name")"
    printf '["x:Email/set",{"update":{"singleton":{"defaultFolders":{"archive":%s}}}},"folders"],' \
      '{"name":"Archive","create":true,"subscribe":true}'
    printf '["x:Search/set",{"update":{"singleton":{"indexEmailFields":{%s}}}},"search"],' \
      '"from":true,"to":true,"cc":true,"bcc":true,"subject":true,"body":true,"attachment":true,"headers":true'
    printf '["x:Account/set",{"create":{"admin":{"@type":"User","name":%s,"domainId":"#dom","description":"Admin",' \
      "$(json "$admin")"
    printf '"roles":{"@type":"Admin"},"credentials":{"0":{"@type":"Password","secret":%s}}}}},"admin"],' \
      "$(json "$admin_password")"
    printf '["x:OAuthClient/set",{"create":{"webmail":{"clientId":"mailmind-webmail","description":"MailMind webmail",'
    printf '"redirectUris":{%s:true},"postLogoutRedirectUris":{%s:true},' \
      "$(json "https://$webmail_name/auth/callback")" "$(json "https://$webmail_name/")"
    printf '"grantTypes":{"authorizationCode":true,"refreshToken":true},"scopes":{"mail":true},"secret":%s}}},"client"],' \
      "$(json "$client_secret")"
    printf '["x:OidcProvider/set",{"update":{"singleton":{"signatureAlgorithm":"es256"}}},"oidc"],'
    printf '["x:Http/set",{"update":{"singleton":{"allowedEndpoints":{"match":{"0":{"if":%s,"then":"403"}},"else":"200"}}}},"http"],' \
      "$(json "starts_with(to_lowercase(path), '/auth/register')")"
    printf '["x:Application/set",{"update":{%s:{"resourceUrl":%s}}},"pages"],' "$(json "$page")" "$(json "$ADMIN_PAGE")"
    printf '["x:MtaInboundThrottle/set",{"update":{%s}},"limits"],' "$limits"
    printf '["x:AllowedIp/set",{"create":{%s}},"allowed"],' "$(allowed_ips "$from")"
    printf '["x:Tracer/set",{"create":{"stdout":{"@type":"Stdout","enable":true,"level":"info","ansi":false}}},"tracer"],'
    printf '["x:Action/set",{"create":{"reload":{"@type":"ReloadSettings"},"allowed":{"@type":"ReloadBlockedIps"}}},"reload"],'
    printf '["x:Action/set",{"create":{"pages":{"@type":"UpdateApps"}}},"download"]'
    printf ']}'
  } | jmap "$tmp/recovery.curl" "$tmp/identity.json"
  refused "$tmp/identity.json"

  # The API key belongs to the account that asks for it, so the admin asks, once the first request has made them.
  # It can sign in and read accounts, nothing more, and only from API_KEY_NET.
  {
    printf '{%s,"methodCalls":[' "$USING"
    printf '["x:ApiKey/set",{"create":{"key":{"description":"MailMind reads the people here",'
    printf '"permissions":{"@type":"Replace","permissions":{"authenticate":true,"sysAccountGet":true,"sysAccountQuery":true}},'
    printf '"allowedIps":{%s:true}}}},"key"]' "$(json "$net")"
    printf ']}'
  } | jmap "$tmp/admin.curl" "$tmp/key.json"
  refused "$tmp/key.json"
  local key
  key=$(sed -n 's/.*"x:ApiKey\/set",{[^]]*"created":{"key":{[^}]*"secret":"\([^"]*\)".*/\1/p' "$tmp/key.json")
  [ -n "$key" ] || fail "$EXIT_NO_KEY" "Stalwart made no API key"
  printf '%s\n' "$key" >&3
  say "Stalwart is set up for $domain: its admin is $admin@$domain, and MailMind's client and API key are made"
}

# The objects of one kind Stalwart holds, as `name id` lines, from the answer in $1 to the call $2, which asked for their
# names alone: its list is flat, one {"name":…,"id":…} object to each, the two in either order.
named() {
  local answer=$1 call=$2 list object name id
  list=$(tr -d ' \t\r\n' < "$answer" | sed -n "s|.*\[\"$call\",{[^]]*\"list\":\[\([^]]*\)\].*|\1|p")
  for object in $(printf '%s' "$list" | grep -o '{[^{}]*}'); do
    name=$(printf '%s' "$object" | sed -n 's/.*"name":"\([^"]*\)".*/\1/p')
    id=$(printf '%s' "$object" | sed -n 's/.*"id":"\([A-Za-z0-9]*\)".*/\1/p')
    if [ -n "$name" ] && [ -n "$id" ]; then printf '%s %s\n' "$name" "$id"; fi
  done
}

# The id of the object named $1 among `named`'s lines in $2, or nothing.
id_of() {
  local name id
  while read -r name id; do
    if [ "$name" = "$1" ]; then printf '%s' "$id"; return; fi
  done <<< "$2"
}

network() {
  local acme tmp listeners domains http https proxied gone id update create='' destroy='' behind
  local domain='' mail_name='' email='' domain_id=''
  acme=$(setting STALWART_ACME on)
  case $acme in on|off) ;; *) fail "$EXIT_SETTING" "STALWART_ACME is on or off";; esac
  if [ "$acme" = on ]; then
    domain=$(setting MAIL_DOMAIN)
    mail_name=$(setting MAIL_NAME)
    email=$(setting ACME_EMAIL)
    case $email in ?*@?*.?*) ;; *) fail "$EXIT_SETTING" "ACME_EMAIL is not an address";; esac
  fi

  recovery_admin

  # What there is: the listeners Stalwart was made with, by name, and the customer's domain.
  {
    printf '{%s,"methodCalls":[' "$USING"
    printf '["x:NetworkListener/get",{"properties":["name"]},"listeners"],'
    printf '["x:Domain/get",{"properties":["name"]},"domains"]'
    printf ']}'
  } | jmap "$tmp/recovery.curl" "$tmp/found.json"
  refused "$tmp/found.json"
  listeners=$(named "$tmp/found.json" 'x:NetworkListener/get')
  domains=$(named "$tmp/found.json" 'x:Domain/get')
  http=$(id_of http "$listeners")
  https=$(id_of https "$listeners")
  proxied=$(id_of proxied "$listeners")
  [ -n "$http" ] && [ -n "$https" ] || fail "$EXIT_REFUSED" "Stalwart has no http or https listener to bind"
  if [ "$acme" = on ]; then
    domain_id=$(id_of "$domain" "$domains")
    [ -n "$domain_id" ] || fail "$EXIT_REFUSED" "Stalwart has no domain $domain: run identity first"
  fi

  # Bound as the comment at the top says, on a first run or another. A listener's bind, set, replaces what it had.
  update="$(json "$http"):{\"bind\":{\"127.0.0.1:8080\":true}},$(json "$https"):{\"bind\":{\"127.0.0.1:8443\":true}}"
  behind='"protocol":"http","bind":{"127.0.0.1:8081":true},"useTls":false,"implicitTls":false,'
  behind+='"overrideProxyTrustedNetworks":{"127.0.0.1/32":true}'
  if [ -n "$proxied" ]; then
    update+=",$(json "$proxied"):{$behind}"
  else
    create="\"proxied\":{\"name\":\"proxied\",$behind}"
  fi
  for gone in pop3s sieve; do
    id=$(id_of "$gone" "$listeners")
    if [ -n "$id" ]; then destroy+="${destroy:+,}$(json "$id")"; fi
  done

  {
    printf '{%s,"methodCalls":[' "$USING"
    printf '["x:NetworkListener/set",{"update":{%s},"create":{%s},"destroy":[%s]},"listeners"]' \
      "$update" "$create" "$destroy"
    printf ']}'
  } | jmap "$tmp/recovery.curl" "$tmp/network.json"
  refused "$tmp/network.json"

  # Let's Encrypt's certificate for the mail server's name, which IMAP and SMTP present: Caddy holds the HTTPS names'
  # own. Its HTTP-01 challenge reaches Stalwart through Caddy on port 80, which passes that path alone on. Stalwart
  # makes its account with Let's Encrypt as the provider is made, so this is a request of its own, after the listeners.
  if [ "$acme" = on ]; then
    {
      printf '{%s,"methodCalls":[' "$USING"
      printf '["x:AcmeProvider/set",{"create":{"letsencrypt":{"description":"Let%ss Encrypt",' "'"
      printf '"directory":"https://acme-v02.api.letsencrypt.org/directory","challengeType":"Http01",'
      printf '"contact":{%s:true}}}},"acme"],' "$(json "$email")"
      printf '["x:Domain/set",{"update":{%s:{"certificateManagement":{"@type":"Automatic",' "$(json "$domain_id")"
      printf '"acmeProviderId":"#letsencrypt","subjectAlternativeNames":{%s:true}}}}},"certificate"]' "$(json "$mail_name")"
      printf ']}'
    } | jmap "$tmp/recovery.curl" "$tmp/acme.json" || exit "$EXIT_ACME"
    refused "$tmp/acme.json" "$EXIT_ACME"
  fi
  if [ "$acme" = on ]; then
    say "Stalwart's listeners are bound for the host's network, and $mail_name's certificate asked of Let's Encrypt, from its next start"
  else
    say "Stalwart's listeners are bound for the host's network, from its next start"
  fi
}

# The webmail's addresses on the allowed list, WEBMAIL_FROM's in place of those put there before: the old ones destroyed
# first, in a call of their own, as Stalwart makes before it destroys and refuses an address it holds already.
allowed() {
  local from tmp object id gone=''
  from=$(webmail_from)
  recovery_admin

  printf '{%s,"methodCalls":[["x:AllowedIp/get",{"properties":["reason"]},"found"]]}' "$USING" \
    | jmap "$tmp/recovery.curl" "$tmp/found.json"
  refused "$tmp/found.json"
  # Each entry is a flat {"reason":…,"id":…} object, the two in either order.
  while IFS= read -r object; do
    case $object in *"\"reason\":$(json "$WEBMAIL_REASON")"*) ;; *) continue ;; esac
    id=$(printf '%s' "$object" | sed -n 's/.*"id":"\([A-Za-z0-9]*\)".*/\1/p')
    if [ -n "$id" ]; then gone+="${gone:+,}$(json "$id")"; fi
  done < <(tr -d '\r\n' < "$tmp/found.json" | grep -o '{[^{}]*}' || true)

  {
    printf '{%s,"methodCalls":[' "$USING"
    printf '["x:AllowedIp/set",{"destroy":[%s]},"gone"],' "$gone"
    printf '["x:AllowedIp/set",{"create":{%s}},"allowed"],' "$(allowed_ips "$from")"
    printf '["x:Action/set",{"create":{"allowed":{"@type":"ReloadBlockedIps"}}},"reload"]'
    printf ']}'
  } | jmap "$tmp/recovery.curl" "$tmp/allowed.json"
  refused "$tmp/allowed.json"
  say "Stalwart's allowed list holds the webmail's addresses: $from"
}

# The name the relay goes by in Stalwart, as a route and as that route's TLS.
readonly RELAY=relay
# Stalwart's rule for where a message goes: its own people's to their mailboxes, and the rest by the route $1.
routed_by() {
  printf '"route":{"match":{"0":{"if":"is_local_domain(rcpt_domain)","then":%s}},"else":%s}' "$(json "'local'")" "$(json "'$1'")"
}

# What Stalwart holds of the relay's, into `route` and `tls`: the ids of its route and its TLS, or nothing.
relay_found() {
  {
    printf '{%s,"methodCalls":[' "$USING"
    printf '["x:MtaRoute/get",{"properties":["name"]},"routes"],'
    printf '["x:MtaTlsStrategy/get",{"properties":["name"]},"tls"]'
    printf ']}'
  } | jmap "$tmp/recovery.curl" "$tmp/found.json"
  refused "$tmp/found.json"
  route=$(id_of "$RELAY" "$(named "$tmp/found.json" 'x:MtaRoute/get')")
  tls=$(id_of "$RELAY" "$(named "$tmp/found.json" 'x:MtaTlsStrategy/get')")
}

# Stalwart's outbound strategy set to $1, its fields.
send_by() {
  printf '{%s,"methodCalls":[["x:MtaOutboundStrategy/set",{"update":{"singleton":{%s}}},"strategy"]]}' "$USING" "$1" \
    | jmap "$tmp/recovery.curl" "$tmp/strategy.json"
  refused "$tmp/strategy.json"
}

# An x:…/set of the relay's one object of a kind: $1 its call, $2 its id where Stalwart holds it, $3 its fields, and
# $4 those it is only made with.
relay_set() {
  if [ -n "$2" ]; then
    printf '["%s",{"update":{%s:{%s}}},"relay"]' "$1" "$(json "$2")" "$3"
  else
    printf '["%s",{"create":{"relay":{%s,%s}}},"relay"]' "$1" "$4" "$3"
  fi
}

relay() {
  local host port user password implicit=false tmp route tls name
  host=$(setting RELAY_HOST)
  port=$(setting RELAY_PORT 587)
  [[ $port =~ ^[1-9][0-9]{0,4}$ ]] || fail "$EXIT_SETTING" "RELAY_PORT is not a port"
  if [ "$port" = 465 ]; then implicit=true; fi
  user=$(setting RELAY_USER)
  password=$(secret RELAY_PASSWORD_FILE)
  recovery_admin
  relay_found

  # The relay's TLS is its own, as Stalwart's is made for servers it hands no password to: it goes on in the clear where
  # STARTTLS isn't offered, and takes any certificate at a message's second try, either of which would give the relay's
  # password to whoever stands in its place. This one asks for TLS and the relay's own certificate, at every try.
  name="\"name\":$(json "$RELAY")"
  {
    printf '{%s,"methodCalls":[' "$USING"
    relay_set x:MtaTlsStrategy/set "$tls" \
      '"startTls":"require","allowInvalidCerts":false,"dane":"disable","mtaSts":"disable"' \
      "$name,\"description\":\"The relay, its certificate always checked\""
    printf ','
    relay_set x:MtaRoute/set "$route" \
      "\"host\":$(json "$host"),\"port\":$port,\"implicitTls\":$implicit,\"allowInvalidCerts\":false,\"auth\":$(
        printf '{"@type":"Basic","username":%s,"secret":{"@type":"Value","secret":%s}}' "$(json "$user")" "$(json "$password")")" \
      "\"@type\":\"Relay\",\"protocol\":\"smtp\",$name,\"description\":\"Mail for other servers\""
    printf ']}'
  } | jmap "$tmp/recovery.curl" "$tmp/relay.json"
  refused "$tmp/relay.json"

  # Only once both are there: Stalwart sends to each address's own server, and says nothing, by a route it doesn't know.
  send_by "$(routed_by "$RELAY"),\"tls\":{\"match\":{},\"else\":$(json "'$RELAY'")}"
  say "Stalwart hands its mail for other servers to $host, on port $port, from its next start"
}

direct() {
  local tmp route tls gone='' retried
  recovery_admin
  relay_found
  # Stalwart's own rules, as it is made with them, before the relay's route and TLS go.
  retried=$(json "retry_num > 0 && last_error == 'tls'")
  send_by "$(routed_by mx),\"tls\":{\"match\":{\"0\":{\"if\":$retried,\"then\":$(json "'invalid-tls'")}},\"else\":$(json "'default'")}"
  if [ -n "$route" ]; then gone+="[\"x:MtaRoute/set\",{\"destroy\":[$(json "$route")]},\"route\"]"; fi
  if [ -n "$tls" ]; then gone+="${gone:+,}[\"x:MtaTlsStrategy/set\",{\"destroy\":[$(json "$tls")]},\"tls\"]"; fi
  if [ -n "$gone" ]; then
    printf '{%s,"methodCalls":[%s]}' "$USING" "$gone" | jmap "$tmp/recovery.curl" "$tmp/gone.json"
    refused "$tmp/gone.json"
  fi
  say "Stalwart sends its mail to each address's own server, on port 25, from its next start"
}

case ${1:-} in
  config-json) [ $# -eq 1 ] || usage; config_json ;;
  identity) [ $# -eq 1 ] || usage; identity ;;
  network) [ $# -eq 1 ] || usage; network ;;
  allowed) [ $# -eq 1 ] || usage; allowed ;;
  relay) [ $# -eq 1 ] || usage; relay ;;
  direct) [ $# -eq 1 ] || usage; direct ;;
  *) usage ;;
esac
