#!/usr/bin/env bash
# The Apple shell's smoke check, as `just apple smoke [mac|ios|all]` runs it after a release build: each app opens its
# fictional mailbox, jumps nine tenths of the way down the list and waits for mail in the rows there (measure mode's
# MAILMIND_MEASURE=scroll). The Mac app runs here; the iPhone app in the newest iPhone simulator Xcode has.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
which="${1:-all}"
mkdir -p "$here/build/smoke"

# Five minutes for each run: making the fictional mailbox on a first launch, and a simulator's boot, are slow on CI.
limit() {
    if command -v timeout >/dev/null; then timeout 300 "$@"; else perl -e 'alarm shift; exec @ARGV' 300 "$@"; fi
}

if [[ "$which" == all || "$which" == mac ]]; then
    echo "## the Mac app"
    # A measure run isn't a person's, so the app keeps its preferences apart from theirs by itself, in memory only,
    # as it names no home (Sources/Mac/Shared/RunPreferences.swift).
    MAILMIND_MEASURE=scroll limit "$here/build/DerivedData/Build/Products/Release/MailMind.app/Contents/MacOS/MailMind"
fi

if [[ "$which" == all || "$which" == ios ]]; then
    echo "## the iPhone app, in a simulator"
    # The first iPhone of the newest iOS runtime installed: its udid, then its name and runtime.
    found=$(xcrun simctl list devices available --json | python3 -I -c '
import json, sys
runtimes = json.load(sys.stdin)["devices"]
version = lambda key: [int(part) for part in key.rsplit(".", 1)[-1].split("-")[1:]]
for key in sorted((key for key in runtimes if ".iOS-" in key), key=version, reverse=True):
    phones = [device for device in runtimes[key] if device["name"].startswith("iPhone")]
    if phones:
        print(phones[0]["udid"], phones[0]["name"], "on", key.rsplit(".", 1)[-1])
        break
')
    if [[ -z "$found" ]]; then
        echo "No iPhone simulator. Install iOS's with: xcodebuild -downloadPlatform iOS" >&2
        exit 1
    fi
    read -r udid device <<<"$found"
    echo "$device"
    booted=$(xcrun simctl list devices booted | grep -c "$udid" || true)
    xcrun simctl bootstatus "$udid" -b >/dev/null
    echo "booted at $(date '+%H:%M:%S')"
    app="$here/build/ios/Release-iphonesimulator/MailMind.app"
    # Built with signing off; the simulator runs only signed code, and an ad-hoc signature is enough.
    codesign --force --sign - "$app"
    xcrun simctl install "$udid" "$app"
    log="$here/build/smoke/ios.log"
    # What a failed run leaves to read: the simulator's log and the app's crash reports from here on.
    rm -f "$here"/build/smoke/ios-system.log "$here"/build/smoke/MailMind*
    since=$(date '+%Y-%m-%d %H:%M:%S')
    marker="$here/build/smoke/ios.started"
    touch "$marker"
    echo "launched at $(date '+%H:%M:%S')"
    # simctl's own exit status does not carry the app's, so the app's last line says how the check went.
    set +e
    SIMCTL_CHILD_MAILMIND_MEASURE=scroll limit xcrun simctl launch --console --terminate-running-process \
        "$udid" io.github.lanterno.mailmind 2>&1 | tee "$log"
    status=${PIPESTATUS[0]}
    set -e
    passed=0
    grep -q '^scrolled_ms=' "$log" && passed=1
    if [[ "$passed" == 0 ]]; then
        # The app says each stage of its mailbox's opening as it reaches it, and why it quits when the mailbox failed
        # or no rows came in four minutes (Sources/OpeningWatch.swift). A run whose log stops at a stage without
        # saying why was ended from outside: a crash, the system ending it, or the five minutes (124 from timeout,
        # 142 from perl's alarm). Keep what tells them apart, before the simulator shuts.
        echo "simctl returned $status at $(date '+%H:%M:%S')" >&2
        xcrun simctl spawn "$udid" log show --style compact --start "$since" --predicate \
            'process == "MailMind" OR eventMessage CONTAINS "io.github.lanterno.mailmind"' \
            >"$here/build/smoke/ios-system.log" 2>&1 || true
        find "$HOME/Library/Logs/DiagnosticReports" -maxdepth 1 -name 'MailMind*' -newer "$marker" \
            -exec cp {} "$here/build/smoke/" \; 2>/dev/null || true
    fi
    if [[ "$booted" == 0 ]]; then xcrun simctl shutdown "$udid" || true; fi
    if [[ "$passed" == 0 ]]; then
        echo "The iPhone app's list never showed mail far down. Its log, the simulator's and any crash report" \
            "are in build/smoke." >&2
        exit 1
    fi
fi
