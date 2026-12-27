# MailMind — common commands. `just` with no argument lists everything.
# The app is the Rust server (core/crates/mm-server) and the page it serves (web/). The tests are pytest's, which uv
# runs with the dev tools it installs on first use.

_default:
    @just --list --unsorted

# Install everything the checks and the app use: the test tools, node_modules, Chromium, osv-scanner
setup: _web-deps
    @command -v cargo >/dev/null || { echo 'Rust builds the app: install it from https://rustup.rs' >&2; exit 1; }
    uv sync
    uv run playwright install chromium
    command -v osv-scanner >/dev/null || brew install osv-scanner

# node_modules from the lockfile, when they are missing or older than it
_web-deps:
    cd web && (test node_modules/.package-lock.json -nt package-lock.json || npm ci --no-audit --no-fund)

# The server, built for use: core/target/release/mailmind-server
_server:
    cargo build -q --release --manifest-path core/Cargo.toml -p mm-server

# The server as the tests start it: core/target/debug/mm-served, the launcher that runs core/crates/mm-server behind
# the suites' line protocol (tests/support/served.py)
_served:
    cargo build -q --manifest-path core/Cargo.toml -p mm-served

# ── run ───────────────────────────────────────────────────────────────────────

# Build the app and the server, then run it on your data (default http://127.0.0.1:8721)
run port="": build-web _server
    core/target/release/mailmind-server {{port}}

# Run read-only: nothing written to a mail server (sends and moves wait), no background sync or AI
dev port="": build-web _server
    MAILMIND_PROFILE=read-only core/target/release/mailmind-server {{port}}

# The whole app on fictional mail and fake servers, in a temp directory: nothing of yours is read or changed
demo port="8721": build-web _served
    uv run python tests/support/demo.py {{port}}

# ── checks ────────────────────────────────────────────────────────────────────

# Everything a change should pass before committing
verify: lint test-full check-frontend check-web core-verify audit check-apple-api

# Every test but the browser's, against the server as a program, a process for each core (pytest-xdist). Pick some with
# `just test -k hardening`; `just test -n0` runs them in this one process
test *args: _served
    uv run pytest -n auto {{args}}

# Every test, the browser's included, four processes at a time: each runs a Chromium, which keeps cores of its own busy, and
# with a process for each core the browser tests' waits run out. `just test-full -n0` runs them in one
test-full *args: _web-deps _served
    uv run pytest -n 4 --browser {{args}}

# Only the browser tests, which drive the app in Chromium, four processes at a time as test-full runs them
test-browser *args: _web-deps _served
    uv run pytest -n 4 --browser tests/e2e/browser {{args}}

# The sanitizer's output as Chromium, Firefox and WebKit each parse it, installing the two `setup` leaves out (about 300 MB)
test-engines *args: _web-deps _served
    uv run playwright install firefox webkit
    uv run pytest -n 4 --browser tests/e2e/browser/test_sanitize_in_browsers.py {{args}}

# The end-to-end scenarios (tests/scenarios): the app through a client on a fictional world, the page on the Rust server
# and MailMind Dev through its driver (built once into shells/apple/build), four processes at a time. `--client mac` (or
# page) runs one client; `just e2e -m compose` runs one feature; `just e2e tests/scenarios/compose/test_reply.py --keep`
# leaves a failure up for `just mm attach`; `just e2e catalogue` also writes build/catalogue.md (docs/test-architecture.md)
[positional-arguments]
e2e *args: _web-deps
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build -q --manifest-path core/Cargo.toml -p mm-served
    if [ "${1:-}" = catalogue ]; then shift; set -- --catalogue "$@"; fi
    workers=(-n 4)
    where=(tests/scenarios)
    for a in "$@"; do
        case "$a" in --keep|-n*|--numprocesses*) workers=();; tests/*) where=();; esac
    done
    uv run pytest ${workers[@]+"${workers[@]}"} --e2e ${where[@]+"${where[@]}"} "$@"

# Drive a live app on a fictional world by hand: `just mm up page` (or mac), `just mm shown`, `just mm press e`, `just mm attach`,
# `just mm down` (docs/test-architecture.md section 3; `just mm help` once one is up lists the verbs)
[positional-arguments]
mm *args: _web-deps
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "${1:-}" = up ]; then cargo build -q --manifest-path core/Cargo.toml -p mm-served; fi
    uv run python tests/framework/mm "$@"

# The IMAP session's contract (core/crates/mm-imap/tests/real_server.rs) against a real server, Dovecot in Docker, over
# TLS from the first byte and then over STARTTLS, and then against the tests' fake IMAP server, held to the same cases
# so it can't drift from a real one. Needs Docker running, and openssl for the server's throwaway certificate; the first
# run pulls the image (43 MB). The container goes as the recipe ends, however it ends. `just test-dovecot idle` picks cases
[positional-arguments]
test-dovecot *args:
    #!/usr/bin/env bash
    set -euo pipefail
    image='dovecot/dovecot:2.3.21@sha256:1c18c756f20d03867077a1b509a6e2e3008ab1eafa56377b6f2eca12dc1ba581'
    conf=tests/support/dovecot
    name="mailmind-dovecot-$$"
    tmp=$(mktemp -d)
    trap 'docker rm -f "$name" >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
    trap 'exit 130' INT TERM
    cargo test -q --manifest-path core/Cargo.toml -p mm-imap --test real_server --no-run
    openssl req -x509 -newkey rsa:2048 -nodes -keyout "$tmp/key.pem" -out "$tmp/cert.pem" -days 2 -subj /CN=localhost 2>/dev/null
    docker create --name "$name" --platform linux/amd64 -p 127.0.0.1::143 -p 127.0.0.1::993 "$image" >/dev/null
    for f in "$conf/dovecot.conf" "$conf/users" "$tmp/cert.pem" "$tmp/key.pem"; do docker cp -q "$f" "$name:/etc/dovecot/"; done
    docker start "$name" >/dev/null
    port() { docker port "$name" "$1/tcp" | head -1 | sed 's/.*://'; }
    greets() { (exec 3<>"/dev/tcp/127.0.0.1/$1" && IFS= read -r -t 2 said <&3 && [[ $said == "* OK"* ]]) 2>/dev/null; }
    tries=0
    until greets "$(port 143)"; do
        tries=$((tries + 1))
        if [ "$tries" -gt 120 ]; then echo "Dovecot never answered:"; docker logs --tail 40 "$name"; exit 1; fi
        sleep 0.5
    done
    user() { sed -n "$1s/:.*//p" "$conf/users"; }
    password() { sed -n "$1s/^[^:]*:{PLAIN}//p" "$conf/users"; }
    against() {
        echo "── mm-imap against Dovecot, port $2 ($1)"
        MAILMIND_TEST_IMAP_HOST=127.0.0.1 MAILMIND_TEST_IMAP_PORT="$(port "$2")" MAILMIND_TEST_IMAP_TLS="$1" \
        MAILMIND_TEST_IMAP_CERT="$tmp/cert.pem" MAILMIND_TEST_IMAP_USER="$(user 1)" MAILMIND_TEST_IMAP_PASSWORD="$(password 1)" \
        MAILMIND_TEST_IMAP_OTHER_USER="$(user 2)" MAILMIND_TEST_IMAP_OTHER_PASSWORD="$(password 2)" \
            cargo test -q --manifest-path core/Cargo.toml -p mm-imap --test real_server -- --ignored "${@:3}"
    }
    failed=0
    against implicit 993 "$@" || failed=1
    against starttls 143 "$@" || failed=1
    echo "── mm-imap against the fake IMAP server"
    uv run python tests/support/imap_fake.py \
        cargo test -q --manifest-path core/Cargo.toml -p mm-imap --test real_server -- --ignored "$@" || failed=1
    exit "$failed"

# That contract against the fake IMAP server alone (tests/support/imap_fake.py starts it), which needs no Docker
[positional-arguments]
test-imap-fake *args:
    uv run python tests/support/imap_fake.py \
        cargo test -q --manifest-path core/Cargo.toml -p mm-imap --test real_server -- --ignored "$@"

# Stalwart in Docker, the image deploy/compose.yaml pins, provisioned for example.test as an install is
# (deploy/stalwart/provision.sh identity), with ada and bob made; then the tests marked stalwart against it (tests/stalwart),
# some of which run the served program in people mode against it, so it is built first. Needs Docker running; the first
# run pulls the image (a few hundred MB). The container, its volumes and its secrets go as the recipe ends, however it
# ends. `just test-stalwart -k refresh` picks tests
[positional-arguments]
test-stalwart *args:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build -q --manifest-path core/Cargo.toml -p mm-served
    image=$(sed -n 's/^ *image: *\(stalwartlabs\/stalwart:[^ ]*\).*/\1/p' deploy/compose.yaml | head -1)
    [ -n "$image" ] || { echo "deploy/compose.yaml names no Stalwart image"; exit 1; }
    name="mailmind-stalwart-$$"
    tmp=$(mktemp -d)
    chmod 700 "$tmp"
    trap 'docker rm -f -v "$name" >/dev/null 2>&1 || true; /bin/rm -rf "$tmp"' EXIT
    trap 'exit 130' INT TERM
    # Throwaway secrets, each in a file of its own that only this user reads: none goes on a command line.
    umask 077
    random() { head -c 18 /dev/urandom | od -An -v -tx1 | tr -d ' \n'; }
    random > "$tmp/admin-password"
    random > "$tmp/client-secret"
    printf 'recovery:%s\n' "$(random)" > "$tmp/recovery"
    printf 'STALWART_RECOVERY_ADMIN=%s\n' "$(cat "$tmp/recovery")" > "$tmp/recovery.env"
    printf 'admin:%s\n' "$(cat "$tmp/admin-password")" > "$tmp/admin"
    # Stalwart starts set up, not in its wizard, when its config.json names its data store; that file holds no secret.
    deploy/stalwart/provision.sh config-json > "$tmp/config.json"
    chmod 644 "$tmp/config.json"
    # Bridged, with each port published on this machine's loopback alone. The install runs Stalwart on the host's
    # network and binds its listeners (provision.sh network); the harness leaves them as they are.
    # It reaches this machine by a relay's name, for the tests that run one here (tests/stalwart/test_relay.py).
    docker create --name "$name" --env-file "$tmp/recovery.env" --add-host relay.example.test:host-gateway \
        -p 127.0.0.1::8080 -p 127.0.0.1::993 -p 127.0.0.1::465 -p 127.0.0.1::25 "$image" >/dev/null
    docker cp -q "$tmp/config.json" "$name:/etc/stalwart/config.json"
    port() { docker port "$name" "$1/tcp" | head -1 | sed 's/.*://'; }
    # Each start publishes the ports anew: where Stalwart is then, once it answers there.
    answers() {
        url="http://127.0.0.1:$(port 8080)"
        local tries=0
        until [ "$(curl -s -o /dev/null -w '%{http_code}' "$url/healthz/live")" = 200 ]; do
            tries=$((tries + 1))
            if [ "$tries" -gt 120 ]; then echo "Stalwart never answered:"; docker logs --tail 40 "$name"; exit 1; fi
            sleep 0.5
        done
    }
    docker start "$name" >/dev/null
    answers
    # Every request the tests make reaches Stalwart from Docker's bridge, not from 127.0.0.1 as MailMind's do on an
    # install, so the API key is honoured, and the webmail's address never banned, from the bridge's network here. This
    # is the harness's alone: an install names the addresses its webmail connects from (install.sh).
    bridge=$(docker network inspect bridge -f '{{{{(index .IPAM.Config 0).Subnet}}')
    echo "── Stalwart at $url, provisioned for example.test"
    STALWART_URL="$url" MAIL_DOMAIN=example.test MAIL_NAME=mail.example.test WEBMAIL_NAME=webmail.example.test \
    ADMIN_NAME=admin API_KEY_NET="$bridge" WEBMAIL_FROM="$bridge" ADMIN_PASSWORD_FILE="$tmp/admin-password" \
    CLIENT_SECRET_FILE="$tmp/client-secret" RECOVERY_CREDS_FILE="$tmp/recovery" \
        deploy/stalwart/provision.sh identity 3> "$tmp/api-key"
    # The authority the fake relay's certificate comes from, trusted beside the real ones, which Stalwart reads as it
    # starts.
    uv run python tests/support/stalwart.py relay-ca "$tmp/relay-ca.pem" \
        | docker exec -i -u 0 "$name" sh -c 'cat >> /etc/ssl/certs/ca-certificates.crt'
    # Where that name leads: on Linux the bridge's own address, and in Docker Desktop's machine back to this one.
    host_address=127.0.0.1
    if [ "$(uname)" = Linux ]; then
        host_address=$(docker network inspect bridge -f '{{{{(index .IPAM.Config 0).Gateway}}')
    fi
    # Started again with what it was given, as an install starts its own. The reload provision.sh asks for once left two
    # of the settings out of force until then: the registration endpoint open, and the webmail's address banned.
    docker restart "$name" >/dev/null
    answers
    MAILMIND_STALWART_IMAP_PORT=$(port 993)
    MAILMIND_STALWART_SMTP_PORT=$(port 465)
    MAILMIND_STALWART_MX_PORT=$(port 25)
    export MAILMIND_STALWART_URL="$url" MAILMIND_STALWART_IMAP_PORT MAILMIND_STALWART_SMTP_PORT MAILMIND_STALWART_MX_PORT \
        MAILMIND_STALWART_ADMIN_FILE="$tmp/admin" MAILMIND_STALWART_CLIENT_SECRET_FILE="$tmp/client-secret" \
        MAILMIND_STALWART_API_KEY_FILE="$tmp/api-key" MAILMIND_STALWART_RECOVERY_FILE="$tmp/recovery" \
        MAILMIND_STALWART_CONTAINER="$name" MAILMIND_STALWART_HOST_ADDRESS="$host_address" \
        MAILMIND_STALWART_RELAY_CA_FILE="$tmp/relay-ca.pem"
    uv run python tests/support/stalwart.py prepare "$bridge"
    uv run pytest -m stalwart tests/stalwart "$@"

# Undefined names, unused imports and pyflakes' other checks over the tests and the scripts, run by ruff
lint:
    uv run ruff check

# Reject raw control bytes in the app's source and an inline script in its page, parse theme.js (needs node) and balance the CSS
check-frontend:
    #!/usr/bin/env python3
    import glob, re, subprocess, sys
    html, theme, styles = "web/index.html", "web/assets/theme.js", glob.glob("web/assets/styles/*.css") + glob.glob("web/src/**/*.css", recursive=True)
    code = glob.glob("web/src/**/*.ts", recursive=True) + glob.glob("web/src/**/*.tsx", recursive=True)
    for path in (html, theme, *styles, *code):
        raw = open(path, "rb").read()
        bad = [i for i, b in enumerate(raw) if b < 0x09 or b in (0x0b, 0x0c) or 0x0e <= b < 0x20]
        if bad:
            sys.exit(f"raw control byte(s) in {path} at offset(s) {bad[:5]}: they make grep treat the file as binary")
    if re.search(r"<script(?![^>]*\bsrc=)", open(html, encoding="utf-8").read()):
        sys.exit(f"an inline script in {html}: the page's content security policy runs script files only")
    r = subprocess.run(["node", "--check", theme], capture_output=True, text=True)
    if r.returncode:
        sys.exit(f"JS syntax error in {theme}:\n{r.stderr}")
    for path in styles:
        css = open(path, encoding="utf-8").read()
        if css.count("{") != css.count("}"):
            sys.exit(f"unbalanced CSS braces in {path}")
    print(f"frontend ok: theme.js parses, {len(styles)} stylesheets balanced, no inline script, no control bytes")

# Check the API's types, the limits and the contract's types still match the core's, then type-check the TypeScript, lint it and run its tests (needs node)
check-web: _web-deps
    #!/usr/bin/env bash
    set -euo pipefail
    fresh="$(mktemp -d)"
    trap 'rm -rf "$fresh"' EXIT
    {{just_executable()}} _api-types "$fresh"
    for gen in api/schema.gen.ts api/limits.gen.ts contract.gen; do
        if ! diff -rq "$fresh/$gen" "web/src/lib/$gen" >/dev/null; then
            echo "web/src/lib/$gen doesn't match the server's: run just gen-api, and review the diff" >&2
            exit 1
        fi
    done
    cd web && npx tsc --noEmit && npx eslint --max-warnings 0 && npx vitest run --silent

# ── web ───────────────────────────────────────────────────────────────────────

# Known vulnerabilities in what the lockfiles pin. With no network it says so and passes.
audit:
    #!/usr/bin/env sh
    set -eu
    if ! curl -sS -m 5 -o /dev/null https://api.osv.dev/; then
        echo "audit: skipped, no network"
        exit 0
    fi
    command -v osv-scanner >/dev/null || { echo "audit: osv-scanner is missing: brew install osv-scanner" >&2; exit 1; }
    req=$(mktemp)
    trap 'rm -f "$req"' EXIT
    uv export --frozen --format requirements-txt --all-groups --no-emit-project -q -o "$req"
    uv run pip-audit --strict --require-hashes --disable-pip --progress-spinner off -r "$req"
    osv-scanner scan source --lockfile uv.lock --lockfile web/package-lock.json --lockfile core/Cargo.lock \
        --lockfile shells/web/package-lock.json --lockfile shells/desktop/package-lock.json \
        --lockfile shells/desktop/src-tauri/Cargo.lock

# Build the app, its files named by their content, into web/dist (needs node). It doesn't exist without this:
# with nothing built, `/` answers 404 and says to run this.
build-web: _web-deps
    cd web && npx vite build

# Write web/src/lib/api/schema.gen.ts, the API's types, from the schema document api/openapi.json, through openapi-typescript;
# web/src/lib/api/limits.gen.ts, the limits the page holds a person to, from the server's own (`mailmind-server page-limits`);
# and web/src/lib/contract.gen/, the core contract's types, from the Rust that declares them (mm-kernel and mm-app, through ts-rs).
# A route or a schema that changes is changed in api/openapi.json first.
gen-api: _web-deps
    {{just_executable()}} _api-types web/src/lib

# The API's types, the page's limits and the contract's types, written into `dir` as web/src/lib holds them
_api-types dir:
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p "{{dir}}/api" "{{dir}}/contract.gen"
    into="$(cd "{{dir}}" && pwd)"
    cargo build -q --manifest-path core/Cargo.toml -p mm-server
    core/target/debug/mailmind-server page-limits > "$into/api/limits.gen.ts"
    web/gen-api/node_modules/.bin/openapi-typescript api/openapi.json -o "$into/api/schema.gen.ts" --default-non-nullable false
    # ts-rs writes each type as its own test runs, where TS_RS_EXPORT_DIR says.
    rm -f "$into"/contract.gen/*.ts
    TS_RS_EXPORT_DIR="$into/contract.gen" cargo test -q --manifest-path core/Cargo.toml -p mm-kernel -p mm-app --features ts \
        export_bindings > /dev/null

# ── data ──────────────────────────────────────────────────────────────────────

# Try the next start's migrations on a copy of the database: counts and checks only, never contents
db-check-upgrade *args: _server
    core/target/release/mailmind-server db check-upgrade {{args}}

# ── the clients ───────────────────────────────────────────────────────────────
# The Rust core every client runs (core/). Needs Rust: the toolchain is pinned in core/rust-toolchain.toml.
# Each shell has recipes of its own: `just apple`, `just android`, `just web` and `just desktop` list them.

mod? apple 'shells/apple/justfile'
mod? android 'shells/android/justfile'
mod? web 'shells/web/justfile'
mod? desktop 'shells/desktop/justfile'

# The core's checks: formatting, lints as errors, and its tests
core-verify:
    cd core && cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace

# Measure the core against budgets.toml on 100,000 fictional messages, in a release build; fails when one is over
budgets:
    cd core && cargo run --release -q -p mm-budgets

# A fictional mailbox at `path`, keyed with the fixture key: `just fixtures /tmp/inbox.db 5000`
fixtures path count="100000":
    cd core && cargo run --release -q -p mm-fixtures -- "{{absolute_path(path)}}" {{count}}

# The core as a program on a fictional mailbox, speaking JSON lines on standard input and output (mm_app::wire)
core-serve count="100000":
    #!/usr/bin/env bash
    set -euo pipefail
    cd core
    db=target/fixtures/inbox-{{count}}.db
    mkdir -p target/fixtures
    test -f "$db" || cargo run --release -q -p mm-fixtures -- "$db" {{count}}
    # The fixture key (mm_fixtures::FIXTURE_KEY_HEX): it guards only fictional mail
    MAILMIND_DB_KEY=f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7f1c7 cargo run --release -q -p mm-daemon -- "$db"

# The Mac app's API types still match the routes' schemas, as check-web holds the page's (`just apple gen-api` rewrites them)
check-apple-api:
    {{just_executable()}} apple check-api

# The Swift and Kotlin bindings from the core, into each shell's generated folder
gen-bindings:
    #!/usr/bin/env bash
    set -euo pipefail
    cd core
    cargo build -q -p mm-ffi
    lib=target/debug/libmailmind_core.dylib
    test -f "$lib" || lib=target/debug/libmailmind_core.so
    cargo run -q -p mm-ffi --bin uniffi-bindgen -- generate --library "$lib" --language swift --out-dir ../shells/apple/Generated
    # The Kotlin bindings include the Android device credential callback.
    cargo build -q -p mm-ffi --no-default-features --features android-host
    cargo run -q -p mm-ffi --no-default-features --features android-host --bin uniffi-bindgen -- generate --library "$lib" --language kotlin --no-format --out-dir ../shells/android/core/src/main/kotlin
