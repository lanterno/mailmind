// `just desktop measure`: the desktop shell's numbers, on the release build. Each run launches the app as a person
// does and reads:
// - launch to first rows: from the launch to the page's title change once its first rows are in the DOM (the app
//   reports it with MAILMIND_MEASURE set), and the app's own count from the start of main;
// - memory, idle with the list open, of the app's process and the web view's processes that started with it;
// - on Windows and Linux, frame times: the app scrolls its list a screen a frame and times each frame
//   (MAILMIND_MEASURE=frames, src-tauri/src/measure.rs), the 95th percentile of each run.
//
// On macOS the app is the bundle `just desktop bundle` makes, launched through LaunchServices (`open`), and its
// memory is the physical footprint `top` gives the app, WebContent and Networking. On Linux it is the unbundled
// binary, its memory the anonymous pages (and swap) of the app and of its WebKitGTK processes, from /proc. On
// Windows it is the unbundled .exe, its memory the private working set Task Manager shows, of the app and every
// WebView2 process under it. Each counts what the processes hold of their own, not the pages of the system's
// libraries they share with every other app.
//
// The first launch makes the 100,000-message demo mailbox if the app's data folder has none; it is not counted.
// A window nobody sees paints nothing: on a locked Mac rows reach the DOM but no frame shows them, and no frame is
// timed (Linux CI runs the app in a virtual display, `xvfb-run`).
// `node scripts/measure.mjs [runs]`; prints JSON, and on standard error the name=value lines budgets.toml's
// [desktop] holds, for tests/support/budgets.py.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const RUNS = Number(process.argv[2] ?? 5);
const FRAME_RUNS = 3;
const IDLE_MS = 5000;
const system = { darwin: "mac", linux: "linux", win32: "windows" }[process.platform];
if (!system) throw new Error(`no measure for ${process.platform}`);
const release = resolve(import.meta.dirname, "../../../core/target/release");
const app =
  system === "mac" ? join(release, "bundle/macos/MailMind.app") : join(release, `mailmind-desktop${system === "windows" ? ".exe" : ""}`);
if (!existsSync(app)) throw new Error(`no app at ${app}: run ${system === "mac" ? "just desktop bundle" : "just desktop build"}`);
const binary = system === "mac" ? join(app, "Contents/MacOS/mailmind-desktop") : app;
// What each system's numbers are called in budgets.toml's [desktop].
const NAMES = {
  mac: { rows: "mac_first_rows_ms", memory: "mac_idle_memory_mb" },
  linux: { rows: "linux_first_rows_ms", memory: "linux_idle_memory_mb", frames: "linux_frame_p95_ms" },
  windows: { rows: "windows_first_rows_ms", memory: "windows_idle_memory_mb", frames: "windows_frame_p95_ms" },
}[system];
const logs = mkdtempSync(join(tmpdir(), "mailmind-desktop-measure-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const round = (n) => Math.round(n * 10) / 10;

// The app, started as a person starts it, with `mode` for MAILMIND_MEASURE and its reports going to `log`.
// Resolves to something to wait on for its exit, and its pid where it is known now.
function start(mode, log) {
  const env = { ...process.env, MAILMIND_MEASURE: mode, MAILMIND_MEASURE_LOG: log };
  if (system === "mac") {
    const open = spawn("open", ["-n", "-W", app, "--env", `MAILMIND_MEASURE=${mode}`, "--env", `MAILMIND_MEASURE_LOG=${log}`, "--stdout", "/dev/null", "--stderr", "/dev/null"]);
    return { exited: new Promise((r) => open.on("exit", (code) => r(code))) };
  }
  const child = spawn(binary, [], { env, stdio: "ignore" });
  return { pid: child.pid, child, exited: new Promise((r) => child.on("exit", (code) => r(code))) };
}

// Waits for `pattern` in the app's reports, or for the app to end; the match, or null.
async function report(log, pattern, exited, timeoutMs) {
  let done = false;
  exited.then(() => (done = true));
  for (let waited = 0; waited < timeoutMs; waited += 10) {
    const m = existsSync(log) ? pattern.exec(readFileSync(log, "utf8")) : null;
    if (m) return m;
    if (done) return null;
    await sleep(10);
  }
  return null;
}

// macOS: every process, with its resident size; the app's and the WebKit processes that came with it.
function macProcesses() {
  const out = execFileSync("ps", ["-axo", "pid=,rss=,command="], { encoding: "utf8" });
  return out
    .split("\n")
    .map((line) => line.trim().match(/^(\d+)\s+(\d+)\s+(.*)$/))
    .filter(Boolean)
    .map(([, pid, rss, command]) => ({ pid: Number(pid), rssKb: Number(rss), command }));
}

// The memory Activity Monitor shows for a process (its physical footprint), as `top` reports it.
function footprintMb(pid) {
  try {
    const out = execFileSync("top", ["-l", "1", "-pid", String(pid), "-stats", "pid,mem"], { encoding: "utf8" });
    const m = out.trim().split("\n").at(-1).match(/^\d+\s+([\d.]+)([KMG])/);
    if (!m) return undefined;
    return Number(m[1]) * { K: 1 / 1024, M: 1, G: 1024 }[m[2]];
  } catch {
    return undefined;
  }
}

const webkit = (p) => /com\.apple\.WebKit\.(WebContent|Networking|GPU)/.exec(p.command)?.[1];

function macMemory(before) {
  const now = macProcesses().filter((p) => !before.has(p.pid));
  const mine = now.filter((p) => p.command.startsWith(binary) || webkit(p));
  const parts = mine.map((p) => ({
    process: p.command.startsWith(binary) ? "app" : webkit(p),
    pid: p.pid,
    footprintMb: footprintMb(p.pid),
    rssMb: round(p.rssKb / 1024),
  }));
  const sum = (key, names) => round(parts.filter((p) => names.includes(p.process)).reduce((n, p) => n + (p[key] ?? 0), 0));
  return {
    memoryMb: sum("footprintMb", ["app", "WebContent", "Networking"]),
    withGpuMb: sum("footprintMb", ["app", "WebContent", "Networking", "GPU"]),
    rssMb: sum("rssMb", ["app", "WebContent", "Networking"]),
    parts,
  };
}

// A process and every process under it, as [{pid, ...}] from a list of {pid, parent}: those under it still, if it has
// just ended.
function tree(all, root) {
  const found = all.filter((p) => p.pid === root);
  const under = [root];
  for (let i = 0; i < under.length; i++) {
    const children = all.filter((p) => p.parent === under[i] && p.pid !== root);
    found.push(...children);
    under.push(...children.map((p) => p.pid));
  }
  return found;
}

// The memory of a process the measure can't read is never counted as none: the run fails, naming it.
function unread(p) {
  throw new Error(`the memory of ${p.name} (pid ${p.pid}) couldn't be read`);
}

// Linux: the app and its WebKitGTK processes (WebKitWebProcess, WebKitNetworkProcess), each one's own memory (its
// anonymous pages, and its share of those swapped out), and for reference its PSS and RSS, which also count the pages
// of GTK's and WebKit's libraries that every other app using them shares.
function linuxMemory(pid) {
  return linuxParts(linuxProcesses(), pid);
}

// Linux: every process, with its parent and name, from /proc.
function linuxProcesses() {
  return readdirSync("/proc")
    .filter((d) => /^\d+$/.test(d))
    .map((d) => {
      try {
        const status = readFileSync(`/proc/${d}/status`, "utf8");
        const field = (name) => new RegExp(`^${name}:\\s*(.*)$`, "m").exec(status)?.[1].trim();
        return { pid: Number(d), parent: Number(field("PPid")), name: field("Name") };
      } catch {
        return null; // gone since the listing
      }
    })
    .filter(Boolean);
}

function linuxParts(all, pid) {
  const parts = tree(all, pid).flatMap((p) => {
    let rollup;
    try {
      rollup = readFileSync(`/proc/${p.pid}/smaps_rollup`, "utf8");
    } catch {
      if (!alive(p.pid)) return []; // ended since the listing, holding nothing
      unread(p);
    }
    const kb = (name) => Number(new RegExp(`^${name}:\\s*(\\d+) kB`, "m").exec(rollup)?.[1] ?? 0);
    const mb = (n) => round(n / 1024);
    if (!/^Anonymous:/m.test(rollup)) unread(p);
    return [{ process: p.name, pid: p.pid, ownMb: mb(kb("Anonymous") + kb("SwapPss")), pssMb: mb(kb("Pss")), rssMb: mb(kb("Rss")) }];
  });
  const sum = (key) => round(parts.reduce((n, p) => n + p[key], 0));
  return { memoryMb: sum("ownMb"), pssMb: sum("pssMb"), rssMb: sum("rssMb"), parts };
}

// Windows: the app and every WebView2 process under it (msedgewebview2.exe: the browser, its renderer, GPU and
// utility processes), each one's private working set (Task Manager's "Memory") and its commit (private bytes).
function windowsMemory(pid) {
  return windowsParts(windowsProcesses(), pid);
}

// Windows: every process, with its parent, name, private working set (none where the performance counters don't
// have it) and commit.
function windowsProcesses() {
  const script = [
    "$sets = @{}",
    "Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | ForEach-Object { $sets[[int]$_.IDProcess] = [long]$_.WorkingSetPrivate }",
    "Get-CimInstance Win32_Process | ForEach-Object { '{0} {1} {2} {3} {4}' -f $_.ProcessId, $_.ParentProcessId, $sets[[int]$_.ProcessId], $_.PrivatePageCount, $_.Name }",
  ].join("; ");
  const out = execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], { encoding: "utf8" });
  return out
    .split(/\r?\n/)
    .map((line) => line.trim().match(/^(\d+) (\d+) (\d*) (\d*) (.*)$/))
    .filter(Boolean)
    .map(([, id, parent, set, commit, name]) => ({ pid: Number(id), parent: Number(parent), set: set === "" ? null : Number(set), commit: Number(commit || 0), name }));
}

function windowsParts(all, pid) {
  // A process the performance counters haven't picked up has no private working set to count.
  const parts = tree(all, pid).map((p) => (p.set === null ? unread(p) : p)).map((p) => ({
    process: p.name,
    pid: p.pid,
    privateWorkingSetMb: round(p.set / 1048576),
    commitMb: round(p.commit / 1048576),
  }));
  const sum = (key) => round(parts.reduce((n, p) => n + p[key], 0));
  return { memoryMb: sum("privateWorkingSetMb"), commitMb: sum("commitMb"), parts };
}

// Ends the app and the web view's processes under it, and waits until they are gone: a WebView2 browser process
// left running would take the next run's page into it, outside that run's tree.
async function stop(running, parts) {
  if (system === "windows") {
    try {
      execFileSync("taskkill", ["/PID", String(running.pid), "/T", "/F"], { stdio: "ignore" });
    } catch {}
  } else if (running.child) running.child.kill();
  else for (const p of parts.filter((p) => p.process === "app")) process.kill(p.pid, "SIGTERM");
  await running.exited;
  for (let waited = 0; waited < 10_000 && parts.some((p) => alive(p.pid)); waited += 100) await sleep(100);
  for (const p of parts.filter((p) => alive(p.pid))) {
    try {
      process.kill(p.pid, "SIGKILL");
    } catch {}
  }
  await sleep(1500);
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e.code === "EPERM";
  }
}

// One launch: to first rows, then idle with the list open, then memory.
async function launch(run) {
  const log = join(logs, `run-${run}.log`);
  const before = system === "mac" ? new Set(macProcesses().map((p) => p.pid)) : undefined;
  const started = performance.now();
  const running = start("1", log);
  const line = await report(log, /mailmind-measure rows-committed (\d+) ms/, running.exited, 600_000);
  const launchMs = performance.now() - started;
  if (!line) throw new Error(`run ${run}: the app reported no rows (${readLog(log)})`);
  await sleep(IDLE_MS);
  const memory = system === "mac" ? macMemory(before) : system === "linux" ? linuxMemory(running.pid) : windowsMemory(running.pid);
  await stop(running, memory.parts);
  return { launchToRowsMs: Math.round(launchMs), mainToRowsMs: Number(line[1]), ...memory };
}

// One launch that scrolls a screen a frame and reports its frame times. The app and its web view's processes are
// ended and waited for before the next run, whether it reported or not: one never left running holds the measure,
// nor takes the next run's page into it.
async function frames(run) {
  const log = join(logs, `frames-${run}.log`);
  const running = start("frames", log);
  const line = await report(log, /mailmind-measure frames p95 ([\d.]+) ms median ([\d.]+) ms of (\d+)/, running.exited, 600_000);
  const code = running.child.exitCode;
  const processes = system === "linux" ? linuxProcesses() : windowsProcesses();
  await stop(running, tree(processes, running.pid).map((p) => ({ process: p.name, pid: p.pid })));
  if (!line) throw new Error(`frames run ${run}: no frame times, exit ${code ?? "none: stopped"} (${readLog(log)})`);
  return { p95Ms: Number(line[1]), medianMs: Number(line[2]), frames: Number(line[3]) };
}

function readLog(log) {
  return existsSync(log) ? readFileSync(log, "utf8").trim().replaceAll("\n", "; ") || "an empty log" : "no log";
}

const median = (values) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];

try {
  const first = await launch(0);
  const runs = [];
  for (let i = 1; i <= RUNS; i++) runs.push(await launch(i));
  const frameRuns = [];
  if (NAMES.frames) for (let i = 1; i <= FRAME_RUNS; i++) frameRuns.push(await frames(i));
  const result = {
    app,
    firstLaunch: first,
    median: {
      launchToRowsMs: median(runs.map((r) => r.launchToRowsMs)),
      mainToRowsMs: median(runs.map((r) => r.mainToRowsMs)),
      memoryMb: median(runs.map((r) => r.memoryMb)),
      ...(frameRuns.length && {
        frameP95Ms: median(frameRuns.map((r) => r.p95Ms)),
        frameMedianMs: median(frameRuns.map((r) => r.medianMs)),
      }),
    },
    runs,
    frameRuns,
  };
  console.log(JSON.stringify(result, null, 2));
  // The numbers budgets.toml's [desktop] holds, as name=value lines (tests/support/budgets.py judges them), on
  // standard error: standard output is the JSON above alone.
  console.error(`${NAMES.rows}=${result.median.launchToRowsMs}`);
  console.error(`${NAMES.memory}=${result.median.memoryMb}`);
  if (NAMES.frames) console.error(`${NAMES.frames}=${result.median.frameP95Ms}`);
} finally {
  rmSync(logs, { recursive: true, force: true });
}
