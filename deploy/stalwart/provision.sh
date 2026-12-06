#!/usr/bin/env bash
# Stalwart, set up for MailMind's webmail with no setup wizard: the customer's mail domain, its admin, MailMind's OAuth
# client and a read-only API key MailMind lists the customer's people with. The install runs it once, against a new
# Stalwart, and `just test-stalwart` runs it as the install does, so the two can't drift.
#
#   provision.sh config-json   prints Stalwart's /etc/stalwart/config.json (the data store alone), for the caller to
#                              put in place before Stalwart's first start, so it starts set up and not in its wizard
#   provision.sh identity      sets up the domain, the admin, the OAuth client and the API key, and reloads Stalwart
#
# `identity` reads, from the environment:
#   STALWART_URL         Stalwart's HTTP listener as this machine reaches it, e.g. http://127.0.0.1:8080
#   MAIL_DOMAIN          the customer's mail domain, e.g. example.test
#   MAIL_NAME            Stalwart's own name, the issuer's, e.g. mail.example.test
#   WEBMAIL_NAME         the webmail's name, which the OAuth client sends people back to, e.g. webmail.example.test
#   ADMIN_NAME           the customer's admin's account (default admin), who gets Stalwart's built-in Admin role
#   API_KEY_NET          where the API key is honoured from (default 127.0.0.1/32: MailMind, on this machine)
#   ADMIN_PASSWORD_FILE  a file holding the admin's password
#   CLIENT_SECRET_FILE   a file holding the OAuth client's secret
#   RECOVERY_CREDS_FILE  a file holding STALWART_RECOVERY_ADMIN's name:password, which this signs in to Stalwart with
# Each file is the secret alone on one line, readable by its owner alone (0600 or 0400). No secret goes on a command
# line, so `ps` never shows one: curl reads its credentials from a 0600 file (--config) and its body from a pipe. The
# API key's secret is written to file descriptor 3 alone (`3>api-key`), and nothing secret to standard output or error.
#
# Exit codes: 0 done; 2 usage; 3 a setting or secret file missing, or a secret file readable by others; 4 Stalwart
# didn't answer, or answered other than 200; 5 Stalwart refused part of the request; 6 no API key came back, or file
# descriptor 3 isn't open.
set -euo pipefail

readonly EXIT_USAGE=2 EXIT_SETTING=3 EXIT_UNREACHABLE=4 EXIT_REFUSED=5 EXIT_NO_KEY=6
readonly USING='"using":["urn:ietf:params:jmap:core","urn:stalwart:jmap"]'

say() { printf 'provision: %s\n' "$*" >&2; }
fail() { local code=$1; shift; say "$*"; exit "$code"; }

usage() {
  echo "usage: $0 config-json | identity   (the comment at the top says what identity reads)" >&2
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

# curl's credentials, in a 0600 file it reads with --config: a value as a curl config string, quotes included.
curl_string() {
  local s=$1
  s=${s//\\/\\\\}
  s=${s//\"/\\\"}
  printf '"%s"' "$s"
}

# POST a JMAP request (on standard input) as the user in the curl config $1; the answer goes to the file $2.
jmap() {
  local auth=$1 out=$2 status
  status=$(curl -sS --max-time 60 --config "$auth" -o "$out" -w '%{http_code}' \
    -H 'content-type: application/json' --data-binary @- "$STALWART_URL/jmap/") \
    || fail "$EXIT_UNREACHABLE" "Stalwart didn't answer at $STALWART_URL"
  [ "$status" = 200 ] || fail "$EXIT_UNREACHABLE" "Stalwart answered $status to the JMAP request"
}

# Stops when Stalwart refused any part of the answer in $1, naming the methods and the kinds of refusal only: a
# refusal's description can quote what was sent.
refused() {
  local answer=$1 what
  if grep -q '"notCreated"\|"notUpdated"\|"notDestroyed"\|\["error",' "$answer"; then
    what=$(grep -o '\["[^"]*/set"\|\["error"\|"type":"[A-Za-z]*"' "$answer" | tr -d '["' | sort -u | tr '\n' ' ')
    fail "$EXIT_REFUSED" "Stalwart refused part of the request: $what"
  fi
}

identity() {
  local domain mail_name webmail_name admin net admin_password client_secret recovery tmp
  STALWART_URL=$(setting STALWART_URL)
  domain=$(setting MAIL_DOMAIN)
  mail_name=$(setting MAIL_NAME)
  webmail_name=$(setting WEBMAIL_NAME)
  admin=$(setting ADMIN_NAME admin)
  net=$(setting API_KEY_NET 127.0.0.1/32)
  admin_password=$(secret ADMIN_PASSWORD_FILE)
  client_secret=$(secret CLIENT_SECRET_FILE)
  recovery=$(secret RECOVERY_CREDS_FILE)
  case $recovery in ?*:?*) ;; *) fail "$EXIT_SETTING" "RECOVERY_CREDS_FILE must hold name:password";; esac
  { true >&3; } 2>/dev/null || fail "$EXIT_NO_KEY" "file descriptor 3 isn't open: run it with 3>api-key"

  tmp=$(umask 077 && mktemp -d)
  # shellcheck disable=SC2064 # $tmp is fixed now, and must be removed however this ends
  trap "/bin/rm -rf '$tmp'" EXIT
  (umask 077
   printf 'user = %s\n' "$(curl_string "$recovery")" > "$tmp/recovery.curl"
   printf 'user = %s\n' "$(curl_string "$admin:$admin_password")" > "$tmp/admin.curl")

  # One request: the domain and the server's name, the admin, MailMind's client, the OIDC provider's signature, the
  # registration endpoint shut, the log to standard output, and a reload so all of it applies now.
  # allowedEndpoints answers 403 to any path that starts /auth/register, in any case: Stalwart has no switch for
  # dynamic client registration, and the proxy in front refuses it too.
  {
    printf '{%s,"methodCalls":[' "$USING"
    printf '["x:Domain/set",{"create":{"dom":{"name":%s,"enable":true}}},"domain"],' "$(json "$domain")"
    printf '["x:SystemSettings/set",{"update":{"singleton":{"defaultHostname":%s,"defaultDomainId":"#dom"}}},"settings"],' \
      "$(json "$mail_name")"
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
    printf '["x:Tracer/set",{"create":{"stdout":{"@type":"Stdout","enable":true,"level":"info","ansi":false}}},"tracer"],'
    printf '["x:Action/set",{"create":{"reload":{"@type":"ReloadSettings"}}},"reload"]'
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

case ${1:-} in
  config-json) [ $# -eq 1 ] || usage; config_json ;;
  identity) [ $# -eq 1 ] || usage; identity ;;
  *) usage ;;
esac
