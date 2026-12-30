// End-to-end check of Essenv: starts the release build, drives it through WebView2's debugging
// port, and checks every page, the default versions on PATH, a real project per runtime (start,
// serve, stop), each web server (start, a static and a PHP site, stats, logs, stop, ports freed),
// the WSL page, global packages, Flutter's doctor and requirements, and that nothing Essenv set
// points at a folder that is gone.
//
//   npm run e2e                     everything except big downloads
//   npm run e2e -- --only php,node  some groups (pages, defaults, leftovers, php, node, python, java,
//                                   rust, go, flutter, servers, databases, wsl, packages, groups,
//                                   downloads)
//   npm run e2e -- --only node --name essenv.json   of those groups, the tests with this in their name
//   npm run e2e -- --downloads      also install + uninstall a small Node version, and start a big
//                                   Flutter download and OpenLiteSpeed's Ubuntu image and cancel them,
//                                   and import + remove a throwaway Alpine WSL distribution
//   npm run e2e -- --exe <path>     another build
//
// It never changes your defaults or removes anything you installed. Test projects live in a temp
// folder, use ports 18501-18599 and ids starting with "e2e-", and are deleted afterwards. Close
// Essenv before running it. Report and failure screenshots go to e2e/out/.

import { spawn, spawnSync } from "node:child_process";
import { createHash, createHmac } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import https from "node:https";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { Page, sleep, waitFor } from "./cdp.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OUT = path.join(HERE, "out");
const PORT = 9333;

// ------------------------------------------------------------------ options

const argv = process.argv.slice(2);
const flag = (name) => argv.includes(name);
const value = (name) => {
  const i = argv.indexOf(name);
  return i >= 0 ? argv[i + 1] : undefined;
};
const EXE = value("--exe") ?? path.join(HERE, "..", "src-tauri", "target", "release", "essenv.exe");
const ONLY = value("--only")?.split(",").map((s) => s.trim().toLowerCase());
const NAME = value("--name")?.toLowerCase();
const DOWNLOADS = flag("--downloads") || ONLY?.includes("downloads");
const wanted = (group) => (ONLY ? ONLY.includes(group) : group !== "downloads" || DOWNLOADS);

// ------------------------------------------------------------------ test runner

const results = [];
let page;

async function test(group, name, fn) {
  if (!wanted(group) || (NAME && !name.toLowerCase().includes(NAME))) return;
  const label = `${group}: ${name}`;
  const start = Date.now();
  page?.takeErrors();
  try {
    const skipped = await fn();
    const secs = ((Date.now() - start) / 1000).toFixed(1);
    if (typeof skipped === "string") {
      results.push({ label, status: "SKIP", note: skipped });
      console.log(`SKIP  ${label}: ${skipped}`);
    } else {
      results.push({ label, status: "PASS", secs });
      console.log(`PASS  ${label} (${secs}s)`);
    }
  } catch (e) {
    const secs = ((Date.now() - start) / 1000).toFixed(1);
    const shot = `${label.replace(/[^a-z0-9]+/gi, "-")}.png`;
    try {
      writeFileSync(path.join(OUT, shot), await page.screenshot());
    } catch {
      // no window
    }
    results.push({ label, status: "FAIL", secs, note: e.message, shot });
    console.log(`FAIL  ${label} (${secs}s)\n      ${e.message.split("\n").join("\n      ")}`);
    if (page?.lost) {
      await sleep(1000); // its exit code
      abort(label);
    }
  }
}

/** Someone quit Essenv (or it crashed) in the middle of a test: the rest cannot run. */
function abort(label) {
  const how = app.exitCode ? `ended with exit code ${app.exitCode}` : "was closed";
  results.push({ label: "The run stopped here", status: "FAIL", note: `Essenv ${how} during "${label}": the tests after it did not run` });
  console.log(`\nEssenv ${how} during "${label}": stopping. Leave the test window open until the run is over.`);
  writeReport();
  process.exit(1);
}

function writeReport() {
  const count = (s) => results.filter((r) => r.status === s).length;
  const summary = `${count("PASS")} passed, ${count("FAIL")} failed, ${count("SKIP")} skipped`;
  const report = [
    `# Essenv end-to-end report`,
    "",
    `${new Date().toISOString()} · ${path.basename(EXE)} · ${summary}`,
    "",
    "| Result | Test | Time | Note |",
    "|---|---|---|---|",
    ...results.map((r) => `| ${r.status} | ${r.label} | ${r.secs ? `${r.secs}s` : ""} | ${(r.note ?? "").replace(/\n/g, "<br>").replace(/\|/g, "\\|")}${r.shot ? ` ([screenshot](${r.shot}))` : ""} |`),
    "",
  ].join("\n");
  writeFileSync(path.join(OUT, "report.md"), report);
  for (const f of readdirSync(OUT).filter((f) => f.endsWith(".png") && !results.some((r) => r.shot === f))) rmSync(path.join(OUT, f));
  console.log(`\n${summary}. Report: ${path.join(OUT, "report.md")}`);
}

function check(ok, message) {
  if (!ok) throw new Error(message);
}

// ------------------------------------------------------------------ helpers

const TMP = mkdtempSync(path.join(os.tmpdir(), "essenv-e2e-"));
let nextPort = 18501;

/** Write `files` ({ "rel/path": "text" }) into a new project folder. */
function projectFolder(name, files) {
  const dir = path.join(TMP, name);
  for (const [rel, text] of Object.entries(files)) {
    mkdirSync(path.dirname(path.join(dir, rel)), { recursive: true });
    writeFileSync(path.join(dir, rel), text);
  }
  mkdirSync(dir, { recursive: true });
  return dir;
}

function portFree(port) {
  return new Promise((resolve) => {
    const s = net.createServer();
    s.once("error", () => resolve(false));
    s.listen(port, "127.0.0.1", () => s.close(() => resolve(true)));
  });
}

async function get(url) {
  const res = await fetch(url, { signal: AbortSignal.timeout(5000) });
  return { status: res.status, body: await res.text() };
}

/** User environment variable from the registry (what new terminals get). */
function userVar(name) {
  const r = spawnSync("reg", ["query", "HKCU\\Environment", "/v", name], { encoding: "utf8" });
  const line = r.stdout.split(/\r?\n/).find((l) => l.trim().startsWith(name));
  return line?.trim().split(/\s{2,}/)[2];
}

/** Names of the programs running from a folder. */
function runningFrom(dir) {
  const script = `Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith('${dir.replace(/'/g, "''")}', 'OrdinalIgnoreCase') } | ForEach-Object { $_.ProcessName + ' (PID ' + $_.Id + ')' }`;
  return spawnSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" }).stdout.split(/\r?\n/).filter(Boolean);
}

const expand = (p) => p.replace(/%([^%]+)%/g, (_, v) => process.env[v] ?? `%${v}%`);
const same = (a, b) => path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();

/**
 * A project's whole life: save, start, the page answers with `marker`, it shows as running, stop,
 * the port is free again, delete.
 */
async function projectLifecycle({ runtime, version, name, files, entry = "", marker, startTimeoutMs = 60_000, after }) {
  const root = projectFolder(name, files);
  const port = nextPort++;
  const site = { id: `e2e-${name}`, name: `e2e ${name}`, domain: "", root, runtime, version, port, entry, hosts_entry: false };
  check(await portFree(port), `test port ${port} is taken`);
  await page.invoke("save_site", { site });
  try {
    await page.invoke("start_site", { id: site.id });
    const res = await waitFor(
      async () => {
        const info = (await page.invoke("list_services")).find((s) => s.id === site.id);
        if (info?.status === "exited") {
          const logs = await page.invoke("site_logs", { id: site.id });
          throw Object.assign(new Error(`exited (code ${info.exitCode}):\n${logs.slice(-15).join("\n")}`), { fatal: true });
        }
        const r = await get(`http://127.0.0.1:${port}/`).catch(() => null);
        return r?.status === 200 ? r : null;
      },
      startTimeoutMs,
      `${runtime} project on port ${port}`,
    ).catch(async (e) => {
      const logs = await page.invoke("site_logs", { id: site.id }).catch(() => []);
      throw new Error(`${e.message}\nlast log lines:\n${logs.slice(-15).join("\n")}`);
    });
    check(res.body.includes(marker), `page does not contain "${marker}": ${res.body.slice(0, 200)}`);
    const info = (await page.invoke("list_services")).find((s) => s.id === site.id);
    check(info?.status === "running", `status is ${info?.status}, not running`);
    if (version) check(info.version === version, `runs ${info.version}, not ${version}`);
    if (after) await after(site);
  } finally {
    await page.invoke("stop_site", { id: site.id }).catch(() => {});
    await waitFor(() => portFree(port), 15_000, `port ${port} to be free after Stop`).finally(() =>
      page.invoke("delete_site", { id: site.id }).catch(() => {}),
    );
  }
  const info = (await page.invoke("list_services")).find((s) => s.id === site.id);
  check(!info || info.status !== "running", "still running after Stop");
}

// ------------------------------------------------------------------ start the app

mkdirSync(OUT, { recursive: true });
check(existsSync(EXE), `No build at ${EXE}: run npx tauri build --no-bundle first`);
const running = spawnSync("tasklist", ["/FI", "IMAGENAME eq essenv.exe", "/NH"], { encoding: "utf8" }).stdout;
check(!running.includes("essenv.exe"), "Essenv is running: close it first (the test starts its own window)");

console.log(`Starting ${EXE}\n`);
// ESSENV_NO_STARTUP: the test window never starts the user's groups. `onlyGroup`: start only that
// (test) group with Essenv (ESSENV_STARTUP_ONLY), never one of the user's.
// `keepPage`: seconds a window closed to the tray keeps its page (ESSENV_KEEP_PAGE, else a minute).
const launch = ({ onlyGroup = null, args = [], keepPage = null } = {}) => {
  const env = { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`, ESSENV_NO_STARTUP: "1" };
  if (onlyGroup) {
    delete env.ESSENV_NO_STARTUP;
    env.ESSENV_STARTUP_ONLY = onlyGroup;
  }
  if (keepPage) env.ESSENV_KEEP_PAGE = String(keepPage);
  return spawn(EXE, args, { env, stdio: "ignore" });
};
let app = launch();
// Never leave the window behind, even when the script itself fails.
process.on("exit", () => spawnSync("taskkill", ["/F", "/IM", "essenv.exe"], { stdio: "ignore" }));
page = await Page.connect(PORT);
await waitFor(() => page.eval(`document.querySelectorAll("button").length > 5`), 20_000, "the app to render");

/** Close the test window and open it again (its servers end with it: the kill-on-close job). */
async function restartApp(options) {
  page.close();
  app.kill();
  spawnSync("taskkill", ["/F", "/IM", "essenv.exe"], { stdio: "ignore" });
  const alive = () => spawnSync("tasklist", ["/FI", "IMAGENAME eq essenv.exe", "/NH"], { encoding: "utf8" }).stdout.includes("essenv.exe");
  await waitFor(() => !alive(), 15_000, "the test window to close");
  app = launch(options);
  if (!options?.args?.includes("--startup")) await connectPage();
}

/** The page of a window that was just opened. */
async function connectPage() {
  page = await Page.connect(PORT);
  await waitFor(() => page.eval(`document.querySelectorAll("button").length > 5`), 20_000, "the app to render again");
}

const overview = await page.invoke("get_overview");
const cfg = overview.config;
const installed = overview.installed;
// Versions of each runtime to test with: the default, else the newest installed.
const pick = (rt) => cfg[`default_${rt.toLowerCase()}`] ?? installed[rt]?.[0];
const dataDir = path.resolve(await page.invoke("install_dir", { runtime: "Node", version: "0.0.0" }), "..", "..", "..");

// Projects and server sites left over from an interrupted run.
for (const g of (cfg.groups ?? []).filter((g) => g.id.startsWith("e2e"))) {
  await page.invoke("group_delete", { id: g.id }).catch(() => {});
}
for (const s of (cfg.server_sites ?? []).filter((s) => s.id.startsWith("e2e-"))) {
  await page.invoke("delete_server_site", { id: s.id }).catch(() => {});
}
for (const s of cfg.sites.filter((s) => s.id.startsWith("e2e-"))) {
  await page.invoke("stop_site", { id: s.id }).catch(() => {});
  await page.invoke("delete_site", { id: s.id }).catch(() => {});
}

// ------------------------------------------------------------------ pages

const PAGES = await page.eval(
  `[...document.querySelectorAll("[data-sidebar=menu-button], nav a, aside button")].map(b => b.textContent.trim()).filter(t => t && t.length < 30)`,
);

await test("pages", `every page and tab renders without errors (${PAGES.length} pages)`, async () => {
  const problems = [];
  for (const name of PAGES) {
    await page.eval(`[...document.querySelectorAll("a,button")].find(b => b.textContent.trim() === ${JSON.stringify(name)})?.click()`);
    await sleep(700);
    const tabs = await page.eval(`[...document.querySelectorAll("[role=tab]")].map(t => t.textContent.trim())`);
    for (const tab of tabs) {
      await page.eval(`(() => {
        const t = [...document.querySelectorAll("[role=tab]")].find(t => t.textContent.trim() === ${JSON.stringify(tab)});
        t?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 }));
        t?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 }));
      })()`);
      await sleep(400);
    }
    // A crash unmounts the whole app: the sidebar would be gone.
    const alive = await page.eval(`document.querySelectorAll("button").length > 5`);
    const errors = page.takeErrors();
    if (!alive) problems.push(`${name}: the app went blank`);
    if (errors.length) problems.push(`${name}: ${errors.join("; ")}`);
    if (!alive) break;
  }
  check(problems.length === 0, problems.join("\n"));
});

await test("pages", "Open folder: a folder that is gone and a file are refused, no page uses the opener plugin's openPath", async () => {
  // A folder that exists would open an Explorer window on the user's screen.
  const file = path.join(projectFolder("open-folder", { "run.cmd": "" }), "run.cmd");
  for (const bad of [path.join(TMP, "e2e-gone"), file, "docs"]) {
    const e = await page.invoke("open_folder", { path: bad }).then(() => null, (e) => e.message);
    check(e?.includes("Folder not found"), `${bad}: ${e}`);
  }
  // The page has no permission for openPath: a button using it does nothing but show an error.
  const files = readdirSync(path.join(HERE, "..", "src"), { recursive: true }).filter((f) => /\.tsx?$/.test(f));
  const users = files.filter((f) => /openPath\(/.test(readFileSync(path.join(HERE, "..", "src", f), "utf8")));
  check(files.length > 50 && users.length === 0, `openPath is used in ${users.join(", ")} (${files.length} files read)`);
});

await test("pages", "Settings: the data folder's sizes, the theme in one place and the other, the last crash until Dismiss", async () => {
  const file = path.join(dataDir, "logs", "last-crash.txt");
  const real = existsSync(file) ? readFileSync(file) : null;
  const theme = await page.eval(`localStorage.getItem("essenv-theme")`);
  const text = () => page.eval(`document.querySelector("main").textContent`);
  try {
    writeFileSync(file, "Essenv 0.0.0 crashed in thread 'e2e'\npanicked at src/e2e.rs:1:2:\nmade up by the e2e test\n");
    await openPage("Groups");
    await page.invoke("clear_logs", { id: "e2e-none" }); // says Logs changed: the page reads the file again
    await openPage("Settings");
    await waitFor(async () => (await text()).includes("made up by the e2e test"), 5_000, "the last crash");
    await waitFor(async () => /versions.*(GB|MB)/.test(await text()), 60_000, "the sizes of the data folder");
    check((await text()).includes(dataDir), `the data folder ${dataDir} is not shown`);
    // The sidebar's button and the page's choice are one setting.
    const shown = () => page.eval(`document.querySelector('[aria-label="Theme"]').textContent + " " + document.documentElement.dataset.theme`);
    const toggle = () => page.eval(`document.querySelector('aside [aria-label^="Switch to"]').click()`);
    const before = (await shown()).split(" ").pop();
    await toggle();
    await sleep(200);
    check((await shown()) === (before === "dark" ? "Light light" : "Dark dark"), `after the sidebar's button: ${await shown()}`);
    await toggle();
    await sleep(200);
    check((await shown()) === (before === "dark" ? "Dark dark" : "Light light"), `after a second click: ${await shown()}`);
    await page.eval(`[...document.querySelectorAll("main button")].find(b => b.textContent.trim() === "Dismiss").click()`);
    await waitFor(async () => !existsSync(file) && !(await text()).includes("made up"), 5_000, "the crash to be gone");
  } finally {
    if (real) writeFileSync(file, real);
    else rmSync(file, { force: true });
    await page.eval(theme === null ? `localStorage.removeItem("essenv-theme")` : `localStorage.setItem("essenv-theme", ${JSON.stringify(theme)})`);
  }
});

/** Click a page in the sidebar, then one of its tabs. */
async function openPage(name, tab) {
  await page.eval(`[...document.querySelectorAll("aside button")].find(b => b.textContent.trim() === ${JSON.stringify(name)}).click()`);
  await sleep(500);
  if (tab) await openTab(tab);
}

async function openTab(tab) {
  await page.eval(`(() => {
    const t = [...document.querySelectorAll("[role=tab]")].find(t => t.textContent.trim() === ${JSON.stringify(tab)});
    t.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 }));
    t.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 }));
  })()`);
  await sleep(400);
}

/** Type into the input that matches, as React sees it. */
const setInput = (selector, value) =>
  page.eval(`(() => {
    const i = document.querySelector(${JSON.stringify(selector)});
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, ${JSON.stringify(value)});
    i.dispatchEvent(new Event("input", { bubbles: true }));
  })()`);

async function pressKey(key, code, keyCode, modifiers = 0) {
  for (const type of ["rawKeyDown", "keyUp"]) await page.send("Input.dispatchKeyEvent", { type, key, code, windowsVirtualKeyCode: keyCode, modifiers });
  await sleep(150);
}

await test("pages", "every version list loads (the sites that publish the versions can change what they answer)", async () => {
  // OpenLiteSpeed has no list: it comes from its own repository inside WSL.
  const runtimes = Object.keys(installed).filter((rt) => rt !== "OpenLiteSpeed");
  check(runtimes.length >= 20, `only ${runtimes.length} runtimes: ${runtimes}`);
  const lists = await Promise.all(runtimes.map((runtime) => page.invoke("fetch_remote", { runtime }).then((l) => [runtime, l.length, null], (e) => [runtime, 0, e.message])));
  const failed = lists.filter(([, n]) => !n);
  if (failed.length === lists.length) return `no list loads (offline?): ${failed[0][2]}`;
  // GitHub answers 60 requests an hour without an account: not a broken list.
  const limited = failed.filter(([, , e]) => /403|429|rate limit/i.test(e ?? ""));
  if (limited.length) console.log(`      GitHub's limit is reached: ${limited.map(([rt]) => rt).join(", ")}`);
  const broken = failed.filter((f) => !limited.includes(f));
  check(broken.length === 0, broken.map(([rt, , e]) => `${rt}: ${e ?? "an empty list"}`).join("\n"));
});

await test("pages", "a settings file: Ctrl+Z after opening does not empty it, unsaved text is still there after another tab, Reload discards it", async () => {
  const version = pick("Php");
  if (!version) return "no PHP installed (for its php.ini)";
  const before = (await page.invoke("php_read_ini", { version })).text;
  const firstLine = () => page.eval(`document.querySelector("main .cm-line")?.textContent ?? null`);
  const unsaved = () => page.eval(`document.querySelector("main").textContent.includes("● unsaved")`);
  const focus = () => page.eval(`document.querySelector("main .cm-content").focus()`);
  const reload = () => page.eval(`(() => {
    const ask = window.confirm;
    window.confirm = () => true;
    [...document.querySelectorAll("main button")].find(b => b.textContent.trim() === "Reload").click();
    window.confirm = ask;
  })()`);
  await page.send("Emulation.setFocusEmulationEnabled", { enabled: true });
  try {
    await openPage("PHP", "php.ini");
    const original = await waitFor(firstLine, 10_000, "php.ini in the editor");
    await focus();
    await pressKey("z", "KeyZ", 90, 2);
    check((await firstLine()) === original && !(await unsaved()), `Ctrl+Z after opening changed the file to "${await firstLine()}"`);
    await page.send("Input.insertText", { text: "; e2e draft " });
    await waitFor(unsaved, 3_000, "the typed text to show as unsaved");
    await openTab("Versions");
    await openTab("php.ini");
    await waitFor(async () => (await firstLine())?.startsWith("; e2e draft "), 5_000, "the unsaved text after visiting another tab");
    check(await unsaved(), "the kept text is not marked as unsaved");
    await reload();
    await waitFor(async () => (await firstLine()) === original && !(await unsaved()), 5_000, "Reload to bring back the file");
  } finally {
    if (await unsaved()) await reload();
    await page.send("Emulation.setFocusEmulationEnabled", { enabled: false });
  }
  check((await page.invoke("php_read_ini", { version })).text === before, "php.ini was changed on disk");
});

await test("pages", "RustFS and MinIO keep their own page: a tab opened on one is not open on the other", async () => {
  const selected = () => page.eval(`document.querySelector("main [role=tab][aria-selected=true]")?.textContent.trim()`);
  await openPage("RustFS", "Logs");
  check((await selected()) === "Logs", `RustFS shows ${await selected()}, not Logs`);
  await openPage("MinIO");
  check((await selected()) === "Stats", `MinIO opened on RustFS's tab: ${await selected()}`);
});

// ------------------------------------------------------------------ defaults and leftovers

await test("defaults", "each default version is first on the user PATH (new terminals use it)", async () => {
  const userPath = (userVar("Path") ?? "").split(";").filter(Boolean).map(expand);
  const problems = [];
  for (const rt of ["Php", "Node", "Java", "Python", "Kotlin", "Gradle", "Flutter", "Go"]) {
    const v = cfg[`default_${rt.toLowerCase()}`];
    if (!v) continue;
    const dir = await page.invoke("install_dir", { runtime: rt, version: v });
    const bin = ["Java", "Kotlin", "Gradle", "Flutter", "Go"].includes(rt) ? path.join(dir, "bin") : dir;
    const versionsDir = path.dirname(dir);
    const first = userPath.find((p) => p.toLowerCase().startsWith(versionsDir.toLowerCase()));
    if (!first || !same(first, bin)) problems.push(`${rt} ${v}: first ${rt} entry is ${first ?? "(none)"}, expected ${bin}`);
    if (!existsSync(bin)) problems.push(`${rt} ${v}: ${bin} does not exist`);
  }
  const java = cfg.default_java;
  if (java) {
    const home = userVar("JAVA_HOME");
    const dir = await page.invoke("install_dir", { runtime: "Java", version: java });
    if (home && home.toLowerCase().startsWith(dataDir.toLowerCase()) && !same(home, dir)) problems.push(`JAVA_HOME is ${home}, expected ${dir}`);
  }
  if (cfg.default_flutter) {
    const cache = userVar("PUB_CACHE");
    const dir = path.join(await page.invoke("install_dir", { runtime: "Flutter", version: cfg.default_flutter }), ".pub-cache");
    if (cache && cache.toLowerCase().startsWith(dataDir.toLowerCase()) && !same(cache, dir)) problems.push(`PUB_CACHE is ${cache}, expected ${dir}`);
  }
  if (cfg.default_go) {
    const gobin = userVar("GOBIN");
    const dir = path.join(await page.invoke("install_dir", { runtime: "Go", version: cfg.default_go }), "gobin");
    if (gobin && gobin.toLowerCase().startsWith(dataDir.toLowerCase()) && !same(gobin, dir)) problems.push(`GOBIN is ${gobin}, expected ${dir}`);
  }
  check(problems.length === 0, problems.join("\n"));
});

await test("leftovers", "nothing Essenv set points at a folder that is gone", async () => {
  const inData = (p) => p && p.toLowerCase().startsWith(dataDir.toLowerCase());
  const problems = [];
  for (const entry of (userVar("Path") ?? "").split(";").filter(Boolean).map(expand)) {
    if (!inData(entry) || existsSync(entry)) continue;
    // A version's package-command folders (.pub-cache\bin, composer\vendor\bin) appear with the first
    // package: only a missing version folder means something was left behind.
    const rel = path.relative(dataDir, entry).split(path.sep);
    const owner = rel[0] === "versions" ? path.join(dataDir, ...rel.slice(0, 3)) : entry;
    if (!existsSync(owner)) problems.push(`PATH entry ${entry} is left from something removed`);
  }
  for (const name of ["JAVA_HOME", "PUB_CACHE", "ANDROID_HOME", "RUSTUP_HOME", "CARGO_HOME", "GRADLE_USER_HOME"]) {
    const v = userVar(name);
    if (inData(v) && name !== "GRADLE_USER_HOME" && !existsSync(v)) problems.push(`${name} points at ${v}, which is missing`);
  }
  // Go makes GOPATH / GOCACHE / GOBIN on first use: they must only not outlive Go (GOBIN its version).
  for (const name of ["GOPATH", "GOCACHE", "GOBIN", "GOTOOLCHAIN"]) {
    const v = userVar(name);
    const ours = name === "GOTOOLCHAIN" ? v === "local" : inData(v);
    if (ours && !(installed.Go ?? []).length) problems.push(`${name} is still set to ${v} with no Go version installed`);
    if (name === "GOBIN" && ours && !existsSync(path.dirname(v))) problems.push(`GOBIN points into ${path.dirname(v)}, which is missing`);
  }
  // What the pages report matches the disk.
  const rust = await page.invoke("rust_status");
  if (rust.installed !== existsSync(path.join(rust.root, "cargo", "bin", "rustup.exe"))) problems.push("Rust status disagrees with the disk");
  const android = await page.invoke("android_status");
  if (android.installed && !existsSync(android.root)) problems.push("Android SDK reported installed, folder missing");
  // Rust toolchains live in rustup, not in versions\<runtime>.
  for (const rt of Object.keys(installed).filter((rt) => rt !== "Rust")) {
    for (const v of installed[rt] ?? []) {
      if (!existsSync(await page.invoke("install_dir", { runtime: rt, version: v }))) problems.push(`${rt} ${v} listed but its folder is missing`);
    }
    const def = cfg[`default_${rt.toLowerCase()}`];
    if (def && !(installed[rt] ?? []).includes(def)) problems.push(`default ${rt} ${def} is not installed`);
  }
  check(problems.length === 0, problems.join("\n"));
});

// ------------------------------------------------------------------ projects

const skipIfMissing = (rt) => (pick(rt) ? null : `no ${rt} version installed`);

await test("php", "project serves the folder and stops", async () => {
  if (skipIfMissing("Php")) return skipIfMissing("Php");
  await projectLifecycle({ runtime: "Php", version: pick("Php"), name: "php", files: { "index.php": "<?php echo 'e2e-php ' . PHP_VERSION;" }, marker: `e2e-php ${pick("Php")}` });
});

await test("php", "a taken port is refused with a clear message", async () => {
  if (skipIfMissing("Php")) return skipIfMissing("Php");
  const blocker = net.createServer().listen(18599, "127.0.0.1");
  await new Promise((r) => blocker.once("listening", r));
  const site = { id: "e2e-port", name: "e2e port", domain: "", root: projectFolder("port", { "index.php": "x" }), runtime: "Php", version: null, port: 18599, entry: "", hosts_entry: false };
  try {
    await page.invoke("save_site", { site });
    const err = await page.invoke("start_site", { id: site.id }).then(() => null, (e) => e.message);
    check(err?.includes("already in use"), `expected "already in use", got ${err}`);
  } finally {
    blocker.close();
    await page.invoke("stop_site", { id: site.id }).catch(() => {});
    await page.invoke("delete_site", { id: site.id }).catch(() => {});
  }
});

await test("node", "project runs a script and stops", async () => {
  if (skipIfMissing("Node")) return skipIfMissing("Node");
  await projectLifecycle({
    runtime: "Node",
    version: pick("Node"),
    name: "node",
    entry: "server.js",
    files: { "server.js": `require("http").createServer((q, r) => r.end("e2e-node " + process.version)).listen(process.env.PORT, "127.0.0.1");` },
    marker: `e2e-node v${pick("Node")}`,
  });
});

await test("node", "a project with more processes: all start and stop together, one alone from its log tab, one that is down shows", async () => {
  if (skipIfMissing("Node")) return skipIfMissing("Node");
  const web = (text) => `require("http").createServer((q, r) => r.end("${text} " + (process.env.PORT ?? "none"))).listen(process.env.PORT, "127.0.0.1");`;
  const root = projectFolder("processes", {
    "server.js": web("e2e-main"),
    "api.js": web("e2e-api").replace("(q, r) => ", `(q, r) => q.url === "/end" ? process.exit(5) : `),
    "tick.js": `console.log("e2e tick, port " + (process.env.PORT ?? "none") + ", node " + process.version); setInterval(() => {}, 1000);`,
  });
  const [port, apiPort] = [nextPort++, nextPort++];
  const version = pick("Node");
  const site = {
    id: "e2e-processes", name: "e2e processes", domain: "", root, runtime: "Node", version, port, entry: "server.js", hosts_entry: false,
    processes: [
      { name: "api", command: "node api.js", port: apiPort },
      { name: "tick", command: "node tick.js" },
    ],
  };
  const answers = async (p, text) => (await get(`http://127.0.0.1:${p}/`).catch(() => null))?.body === `${text} ${p}`;
  const info = async () => (await page.invoke("list_services")).find((s) => s.id === site.id);
  const states = async () => { const s = await info(); return [s.status, ...s.processes.map((p) => p.status)].join(" "); };
  const row = `[...document.querySelectorAll("main tr")].find(r => r.textContent.startsWith("e2e processes"))`;
  const click = (where, label) => page.eval(`${where}.querySelector('[aria-label="${label}"]').click()`);
  try {
    for (const [processes, reason] of [
      [[{ name: "a/b", command: "x" }], "process name"],
      [[{ name: "a", command: "x", port }], `Two processes of the project use port ${port}`],
      [[{ name: "a", command: "x", runtime: "Redis" }], "is a server"],
    ]) {
      const e = await page.invoke("save_site", { site: { ...site, processes } }).then(() => "saved", (e) => e.message);
      check(e.includes(reason), `not refused with "${reason}": ${e}`);
    }
    await page.invoke("save_site", { site });
    await openPage("Node.js", "Node.js projects");
    await waitFor(() => page.eval(`${row}?.textContent.includes("+ api, tick")`), 5_000, "the row with its processes");

    // The form shows them, refuses one without a name and saves a new one.
    const dialog = `document.querySelector("[role=dialog]")`;
    const process = (n, field) => `[role=dialog] [aria-label="Process ${n}"] [aria-label="Process ${field}"]`;
    const press = (text) => page.eval(`[...${dialog}.querySelectorAll("button")].find(b => b.textContent.trim() === ${JSON.stringify(text)}).click()`);
    await click(row, "Edit");
    await waitFor(() => page.eval(`!!document.querySelector('${process(2, "name")}')`), 5_000, "the form with two processes");
    const shown = await page.eval(`["name", "command", "port"].map(f => document.querySelector('[role=dialog] [aria-label="Process 1"] [aria-label="Process ' + f + '"]').value).join("|")`);
    check(shown === `api|node api.js|${apiPort}`, `the form shows ${shown}`);
    await press("Add");
    await waitFor(() => page.eval(`!!document.querySelector('${process(3, "name")}')`), 5_000, "a third process");
    await setInput(process(3, "command"), "node tick.js");
    await press("Save");
    await waitFor(() => page.eval(`${dialog}?.textContent.includes("Name it")`), 5_000, "a process without a name to be refused");
    await setInput(process(3, "name"), "third");
    await press("Save");
    await waitFor(() => page.eval(`!${dialog} && ${row}.textContent.includes("+ api, tick, third")`), 5_000, "the third process to be saved");
    await page.invoke("save_site", { site });

    await click(row, "Start");
    await waitFor(async () => (await answers(port, "e2e-main")) && (await answers(apiPort, "e2e-api")), 20_000, "both servers to answer");
    check((await states()) === "running running running", await states());
    const tick = async () => (await page.invoke("site_logs", { id: `${site.id}/tick` })).join("\n");
    await waitFor(async () => (await tick()).includes("e2e tick, port none, node v" + version), 10_000, "the third one's own log");
    check(!(await page.invoke("site_logs", { id: site.id })).join("\n").includes("tick"), "its lines are in the main log too");

    // Its log tab: stop it alone.
    await click(row, "Logs");
    await waitFor(() => page.eval(`!!${dialog}`), 5_000, "the logs");
    await openTab("api");
    await click(dialog, "Stop this process");
    await waitFor(async () => (await states()) === "running stopped running", 10_000, "only api to stop");
    await waitFor(() => page.eval(`${row}.textContent.includes("2 of 3 running")`), 5_000, "the row to say 2 of 3");
    check((await portFree(apiPort)) && (await answers(port, "e2e-main")), "api's port is not free, or the main one stopped too");
    await click(dialog, "Start this process");
    await waitFor(() => answers(apiPort, "e2e-api"), 15_000, "api to answer again");
    await pressKey("Escape", "Escape", 27);

    // "Start again when it ends": one that ends by itself comes back, one that always ends stays down.
    const again = { ...site, processes: [
      { ...site.processes[0], restart: true },
      { name: "broken", command: `node -e "process.exit(3)"`, restart: true },
    ] };
    await page.invoke("save_site", { site: again });
    await get(`http://127.0.0.1:${apiPort}/end`).catch(() => {});
    await waitFor(async () => (await states()).startsWith("running exited"), 5_000, "api to end").catch(() => {});
    await waitFor(() => answers(apiPort, "e2e-api"), 15_000, "api to start again by itself");
    const log = async (name) => (await page.invoke("site_logs", { id: `${site.id}/${name}` })).join("\n");
    check((await log("api")).includes("[ended (exit code 5), starting again]"), await log("api"));
    await page.invoke("process_action", { id: site.id, process: "broken", action: "start" });
    await waitFor(async () => (await log("broken")).includes("5 times within a minute: not started again"), 40_000, "the broken one to be given up");
    await sleep(1_500);
    check((await states()) === "running running exited", `after giving up: ${await states()}`);
    await page.invoke("process_action", { id: site.id, process: "api", action: "stop" });
    await sleep(2_000);
    check(await portFree(apiPort), "a stopped process started again");
    await page.invoke("save_site", { site });
    await page.invoke("start_site", { id: site.id });
    await waitFor(() => answers(apiPort, "e2e-api"), 15_000, "api to answer after Start");

    // Without a process the project no longer has.
    await page.invoke("save_site", { site: { ...site, processes: [site.processes[1]] } });
    await waitFor(() => portFree(apiPort), 10_000, "the removed process to stop");
    check((await states()) === "running running", `after removing api: ${await states()}`);

    // A process that cannot start: the rest runs, and the error says which one.
    await page.invoke("stop_site", { id: site.id });
    await waitFor(() => portFree(port), 10_000, "the main port to be free");
    const held = net.createServer().listen(apiPort, "127.0.0.1");
    await sleep(200);
    try {
      await page.invoke("save_site", { site });
      const e = await page.invoke("start_site", { id: site.id }).then(() => "no error", (e) => e.message);
      check(e.includes(`e2e processes runs without api: port ${apiPort} is already in use`), e);
      check((await states()) === "running stopped running", `with api's port taken: ${await states()}`);
    } finally {
      held.close();
    }
    if (installed.Node.length) {
      const e = await page.invoke("uninstall_version", { runtime: "Node", version }).then(() => "removed", (e) => e.message);
      check(e.includes("The project e2e processes uses this version"), `uninstalling a version in use: ${e}`);
    }
  } finally {
    await page.invoke("stop_site", { id: site.id }).catch(() => {});
    await page.invoke("delete_site", { id: site.id }).catch(() => {});
  }
  await waitFor(async () => (await portFree(port)) && (await portFree(apiPort)), 10_000, "both ports to be free");
});

await test("node", "Save essenv.json: shown first, written as shown, unknown keys and its order kept, a file that is no JSON is left alone", async () => {
  if (skipIfMissing("Node")) return skipIfMissing("Node");
  const root = projectFolder("file", { "server.js": "" });
  const version = pick("Node");
  const site = { id: "e2e-file", name: "e2e file", domain: "", root, runtime: "Node", version, port: nextPort++, entry: "npm start", hosts_entry: false, processes: [{ name: "vite", command: "npm run dev", restart: true }] };
  const file = path.join(root, "essenv.json");
  const read = () => readFileSync(file, "utf8");
  const row = `[...document.querySelectorAll("main tr")].find(r => r.textContent.startsWith("e2e file"))`;
  const dialog = `document.querySelector("[role=dialog]")`;
  const press = (text) => page.eval(`[...${dialog}.querySelectorAll("button")].find(b => b.textContent.trim() === ${JSON.stringify(text)}).click()`);
  const openIt = async () => {
    await page.eval(`${row}.querySelector('[aria-label="Save essenv.json"]').click()`);
    await waitFor(() => page.eval(`!!${dialog}?.querySelector("pre")`), 5_000, "the file to be shown");
  };
  await page.invoke("save_site", { site });
  try {
    await openPage("Node.js", "Node.js projects");
    await waitFor(() => page.eval(`!!${row}`), 5_000, "the row");
    await openIt();
    check(!existsSync(file), "the file was written before Save");
    const shown = await page.eval(`${dialog}.querySelector("pre").textContent`);
    await press("Save");
    await waitFor(() => existsSync(file), 5_000, "the file");
    check(read() === shown, `written: ${read()}\nshown: ${shown}`);
    check(shown === `{\n  "essenv": 1,\n  "name": "e2e file",\n  "runtime": "node",\n  "version": "${version.split(".")[0]}",\n  "port": ${site.port},\n  "command": "npm start",\n  "processes": [\n    { "name": "vite", "command": "npm run dev", "restart": true }\n  ]\n}\n`, shown);
    await waitFor(() => page.eval(`!${dialog}`), 5_000, "the dialog to close");

    // Changed by hand (another order, a key of a newer version), then the project changes.
    writeFileSync(file, `{ "team": "web", "name": "e2e file", "essenv": 1, "version": "${version}", "runtime": "node", "command": "npm start", "port": ${site.port} }`);
    await page.invoke("save_site", { site: { ...site, entry: "npm run serve", processes: [] } });
    await openIt();
    const text = await page.eval(`${dialog}.textContent`);
    check(text.includes("npm start") && text.includes("npm run serve") && text.includes("not known to this Essenv: team"), text);
    await press("Update file");
    await waitFor(() => read().includes("npm run serve"), 5_000, "the update");
    check(Object.keys(JSON.parse(read())).join() === "team,name,essenv,version,runtime,command,port" && JSON.parse(read()).version === version, read());
    await waitFor(() => page.eval(`!${dialog}`), 5_000, "the dialog to close");

    // Shown, then changed by somebody else: not written over.
    const before = await page.invoke("project_file_preview", { id: site.id });
    check(before.same && before.changes.length === 0, JSON.stringify(before));
    writeFileSync(file, "{ not json");
    const refused = await page.invoke("project_file_save", { id: site.id, text: before.text }).then(() => "saved", (e) => e.message);
    check(refused.includes("not valid JSON") && read() === "{ not json", refused);
  } finally {
    await page.invoke("delete_site", { id: site.id }).catch(() => {});
  }
});

await test("node", "essenv.json changed: the row says so, the project stays until the review, Keep as it is, Update project, a file with an error", async () => {
  if (skipIfMissing("Node")) return skipIfMissing("Node");
  const root = projectFolder("file-changed", { "server.js": `require("http").createServer((q, r) => r.end("e2e " + process.argv[2])).listen(process.env.PORT, "127.0.0.1");` });
  const site = { id: "e2e-file-changed", name: "e2e changed", domain: "", root, runtime: "Node", version: pick("Node"), port: nextPort++, entry: "node server.js one", hosts_entry: false };
  const file = path.join(root, "essenv.json");
  const row = `[...document.querySelectorAll("main tr")].find(r => r.textContent.startsWith("e2e changed"))`;
  const dialog = `document.querySelector("[role=dialog]")`;
  const press = (text) => page.eval(`[...${dialog}.querySelectorAll("button")].find(b => b.textContent.trim() === ${JSON.stringify(text)}).click()`);
  const says = (text) => page.eval(`${row}.textContent.includes(${JSON.stringify(text)})`);
  // As after a git pull in a terminal: the user comes back to the window.
  const change = async (text) => { writeFileSync(file, text); await page.eval(`window.dispatchEvent(new Event("focus"))`); };
  const openReview = async (part) => {
    await page.eval(`[...${row}.querySelectorAll("button")].find(b => b.textContent.includes("Review")).click()`);
    await waitFor(() => page.eval(`!!${dialog}?.textContent.includes(${JSON.stringify(part)})`), 20_000, `the review with ${part}`);
  };
  const entry = async () => (await page.invoke("get_overview")).config.sites.find((s) => s.id === site.id).entry;
  const answers = async (word) => (await get(`http://127.0.0.1:${site.port}/`).catch(() => null))?.body === `e2e ${word}`;
  await page.invoke("save_site", { site });
  try {
    await page.invoke("project_file_save", { id: site.id, text: (await page.invoke("project_file_preview", { id: site.id })).text });
    const saved = readFileSync(file, "utf8");
    await openPage("Node.js", "Node.js projects");
    await waitFor(() => page.eval(`!!${row}`), 5_000, "the row");
    await page.invoke("start_site", { id: site.id });
    await waitFor(() => answers("one"), 15_000, "the project to answer");
    check(!(await says("essenv.json")), "a file that was just saved counts as changed");
    // Other line ends and spaces are no change.
    await change(JSON.stringify(JSON.parse(saved)));
    await sleep(700);
    check(!(await says("essenv.json")), "the same content in another layout counts as changed");

    await change(saved.replace("server.js one", "server.js two"));
    await waitFor(() => says("essenv.json changed"), 5_000, "the row to say it changed");
    check((await entry()) === "node server.js one" && (await answers("one")), "the project changed without a review");
    await openReview("node server.js two");
    await press("Keep as it is");
    await waitFor(async () => !(await says("essenv.json")), 5_000, "the row to be quiet");
    check((await entry()) === "node server.js one", "Keep as it is changed the project");

    await change(saved.replace("server.js one", "server.js three"));
    await waitFor(() => says("essenv.json changed"), 5_000, "the row to say it changed again");
    await openReview("node server.js three");
    await press("Update project");
    await waitFor(async () => (await entry()) === "node server.js three", 20_000, "the update");
    await waitFor(async () => !(await says("essenv.json")), 5_000, "the row to be quiet after the update");
    check(await answers("one"), "the running project did not keep running as it was");
    for (let n = 0; n < 3 && (await page.eval(`!!${dialog}`)); n++) await pressKey("Escape", "Escape", 27);
    await page.invoke("restart_site", { id: site.id });
    await waitFor(() => answers("three"), 15_000, "the new command after a restart");

    await change("{ oops");
    await waitFor(() => says("essenv.json has an error"), 5_000, "the row to say the file has an error");
    await openReview("not valid JSON");
    check((await page.eval(`[...${dialog}.querySelectorAll("button")].find(b => b.textContent.trim() === "Set up").disabled`)) === true, "a broken file can be set up");
    await press("Cancel");
  } finally {
    await page.invoke("delete_site", { id: site.id }).catch(() => {});
  }
});

await test("node", "project runs an npm command and stops (the whole process tree)", async () => {
  if (skipIfMissing("Node")) return skipIfMissing("Node");
  await projectLifecycle({
    runtime: "Node",
    version: pick("Node"),
    name: "npm",
    entry: "npm start",
    files: {
      "package.json": JSON.stringify({ name: "e2e", private: true, scripts: { start: "node server.js" } }),
      "server.js": `require("http").createServer((q, r) => r.end("e2e-npm")).listen(process.env.PORT, "127.0.0.1");`,
    },
    marker: "e2e-npm",
  });
});

await test("python", "Virtual envs tab: a hidden task can be opened again, Delete asks first", async () => {
  if (skipIfMissing("Python")) return skipIfMissing("Python");
  // Installing its dependencies fails (there is no such package), so the task stays to be looked at.
  const root = projectFolder("venv-tab", { "requirements.txt": "essenv-e2e-no-such-package==0.0.1\n" });
  const site = { id: "e2e-venv-tab", name: "e2e venv tab", domain: "", root, runtime: "Python", version: pick("Python"), port: nextPort++, entry: "app.py", hosts_entry: false };
  const venv = path.join(root, ".venv");
  const dialog = `document.querySelector("[role=dialog],[role=alertdialog]")`;
  const inDialog = (text) => page.eval(`(() => { const b = [...(${dialog}?.querySelectorAll("button") ?? [])].find(b => b.textContent.trim() === ${JSON.stringify(text)}); b?.click(); return !!b; })()`);
  const hidden = `[...document.querySelectorAll("button")].find(b => b.textContent.includes("Installing dependencies for e2e venv tab") && b.textContent.includes("how"))`;
  const row = `[...document.querySelectorAll("main tr")].find(r => r.textContent.includes("e2e venv tab"))`;
  await page.invoke("save_site", { site });
  try {
    await page.runTask("venv_create", { folder: root, pythonVersion: pick("Python") }, 120_000);
    await openPage("Python", "Virtual envs");
    await waitFor(() => page.eval(`!!${row}?.textContent.includes("Install deps")`), 10_000, "the test project's row");
    await page.eval(`[...${row}.querySelectorAll("button")].find(b => b.textContent.trim() === "Install deps").click()`);
    await waitFor(() => inDialog("Hide"), 5_000, "the running task's Hide button");
    await waitFor(() => page.eval(`!!${hidden} && !${dialog}`), 10_000, "the button of the hidden task");
    await waitFor(() => page.eval(`!!${hidden}?.textContent.includes("Failed")`), 60_000, "the task to fail");
    await page.eval(`${hidden}.click()`);
    await waitFor(() => page.eval(`!!${dialog}?.textContent.includes("essenv-e2e-no-such-package")`), 5_000, "the task's output again");
    check(await inDialog("Close"), "no Close button in the task's window");
    await waitFor(() => page.eval(`!${hidden} && !${dialog}`), 5_000, "the finished task to be gone");

    const askDelete = async () => {
      await page.eval(`${row}.querySelector('[aria-label="Delete .venv"]').click()`);
      await waitFor(() => page.eval(`!!${dialog}?.textContent.includes("Remove the .venv of e2e venv tab?")`), 5_000, "the question before Delete");
    };
    await askDelete();
    check(existsSync(venv), "the .venv went before the answer");
    await inDialog("Cancel");
    await waitFor(() => page.eval(`!${dialog}`), 5_000, "the question to close");
    check(existsSync(venv), "Cancel deleted the .venv");
    await askDelete();
    await inDialog("Remove the .venv of e2e venv tab");
    await waitFor(() => !existsSync(venv), 20_000, "the .venv to be deleted");
  } finally {
    await page.invoke("delete_site", { id: site.id }).catch(() => {});
  }
});

await test("python", "project runs a script and stops", async () => {
  if (skipIfMissing("Python")) return skipIfMissing("Python");
  await projectLifecycle({
    runtime: "Python",
    version: pick("Python"),
    name: "python",
    entry: "app.py",
    files: {
      "app.py": [
        "import http.server, os, platform",
        "class H(http.server.BaseHTTPRequestHandler):",
        "    def do_GET(self):",
        "        self.send_response(200); self.end_headers()",
        "        self.wfile.write(('e2e-python ' + platform.python_version()).encode())",
        "http.server.HTTPServer(('127.0.0.1', int(os.environ['PORT'])), H).serve_forever()",
      ].join("\n"),
    },
    marker: `e2e-python ${pick("Python")}`,
  });
});

await test("java", "project runs a source file with the project's JDK and stops", async () => {
  if (skipIfMissing("Java")) return skipIfMissing("Java");
  await projectLifecycle({
    runtime: "Java",
    version: pick("Java"),
    name: "java",
    entry: "java Server.java",
    files: {
      "Server.java": `import com.sun.net.httpserver.HttpServer; import java.net.InetSocketAddress;
public class Server { public static void main(String[] a) throws Exception {
  HttpServer s = HttpServer.create(new InetSocketAddress("127.0.0.1", Integer.parseInt(System.getenv("PORT"))), 0);
  s.createContext("/", x -> { byte[] b = ("e2e-java " + System.getProperty("java.version")).getBytes(); x.sendResponseHeaders(200, b.length); x.getResponseBody().write(b); x.close(); });
  s.start(); } }`,
    },
    marker: "e2e-java ",
  });
});

await test("rust", "cargo project builds, runs with the default toolchain and stops", async () => {
  const rust = await page.invoke("rust_status");
  if (!rust.installed) return "Rust is not set up";
  await projectLifecycle({
    runtime: "Rust",
    version: null,
    name: "rust",
    files: {
      "Cargo.toml": `[package]\nname = "e2e"\nversion = "0.1.0"\nedition = "2021"\n`,
      "src/main.rs": `use std::io::{Read, Write};
fn main() {
    let port = std::env::var("PORT").unwrap();
    let l = std::net::TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    for s in l.incoming() {
        let mut s = s.unwrap();
        let mut b = [0u8; 1024];
        let _ = s.read(&mut b);
        let _ = s.write_all(b"HTTP/1.1 200 OK\\r\\nContent-Length: 8\\r\\nConnection: close\\r\\n\\r\\ne2e-rust");
    }
}`,
    },
    marker: "e2e-rust",
    startTimeoutMs: 240_000,
  });
});

// ------------------------------------------------------------------ Go

const goVersion = pick("Go");

/** Run Essenv's `go` like a new terminal would: the user variables from the registry. */
function goAsTerminal(args, cwd) {
  const env = { ...process.env };
  delete env.GOROOT;
  for (const name of ["GOPATH", "GOCACHE", "GOBIN", "GOTOOLCHAIN"]) {
    const v = userVar(name);
    if (v) env[name] = v;
    else delete env[name];
  }
  const exe = path.join(dataDir, "versions", "go", goVersion, "bin", "go.exe");
  return spawnSync(exe, args, { cwd, env, encoding: "utf8", windowsHide: true, timeout: 120_000 });
}

await test("go", "go runs, and new terminals get Essenv's GOPATH / GOCACHE / GOBIN and GOTOOLCHAIN=local", async () => {
  if (!goVersion) return "no Go version installed";
  const r = goAsTerminal(["version"]);
  check(r.status === 0 && r.stdout.includes(`go${goVersion} windows/amd64`), `go version: ${r.stdout}${r.stderr}`);
  const e = goAsTerminal(["env", "-json", "GOPATH", "GOCACHE", "GOBIN", "GOTOOLCHAIN", "GOROOT"]);
  const env = JSON.parse(e.stdout);
  const essenvGo = path.join(dataDir, "go");
  const problems = [];
  // The user's own values are kept by Essenv: only check what is Essenv's.
  if (!userVar("GOPATH") || userVar("GOPATH").toLowerCase().startsWith(dataDir.toLowerCase())) {
    if (!same(env.GOPATH, essenvGo)) problems.push(`GOPATH is ${env.GOPATH}, expected ${essenvGo}`);
    if (!same(env.GOCACHE, path.join(essenvGo, "cache"))) problems.push(`GOCACHE is ${env.GOCACHE}`);
  }
  if (cfg.default_go === goVersion && !same(env.GOBIN, path.join(dataDir, "versions", "go", goVersion, "gobin"))) problems.push(`GOBIN is ${env.GOBIN}`);
  if (userVar("GOTOOLCHAIN") !== "auto" && env.GOTOOLCHAIN !== "local") problems.push(`GOTOOLCHAIN is ${env.GOTOOLCHAIN}, expected local`);
  if (!same(env.GOROOT, path.join(dataDir, "versions", "go", goVersion))) problems.push(`GOROOT is ${env.GOROOT}`);
  check(problems.length === 0, problems.join("\n"));
});

await test("go", "project runs go run . (empty command) with PORT and stops", async () => {
  if (!goVersion) return "no Go version installed";
  await projectLifecycle({
    runtime: "Go",
    version: goVersion,
    name: "go",
    files: {
      "go.mod": "module e2e\n\ngo 1.22\n",
      "main.go": `package main

import (
	"fmt"
	"net/http"
	"os"
)

func main() {
	http.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) { fmt.Fprint(w, "e2e-go "+os.Getenv("GOTOOLCHAIN")) })
	http.ListenAndServe("127.0.0.1:"+os.Getenv("PORT"), nil)
}
`,
    },
    marker: "e2e-go local",
    startTimeoutMs: 120_000,
  });
});

await test("go", "a go.mod asking for a newer Go fails with Go's message and downloads no toolchain", async () => {
  if (!goVersion) return "no Go version installed";
  const root = projectFolder("go-newer", { "go.mod": "module e2e\n\ngo 1.99\n", "main.go": "package main\n\nfunc main() {}\n" });
  const toolchains = path.join(dataDir, "go", "pkg", "mod", "golang.org", "toolchain@v0.0.1-go1.99.windows-amd64");
  const port = nextPort++;
  const site = { id: "e2e-go-newer", name: "e2e go-newer", domain: "", root, runtime: "Go", version: goVersion, port, entry: "", hosts_entry: false };
  await page.invoke("save_site", { site });
  try {
    await page.invoke("start_site", { id: site.id });
    await waitFor(async () => (await page.invoke("list_services")).find((s) => s.id === site.id)?.status === "exited" || null, 60_000, "the project to exit");
    const logs = (await page.invoke("site_logs", { id: site.id })).join("\n");
    check(/requires go >= 1\.99/.test(logs) && logs.includes("GOTOOLCHAIN=local"), `log:\n${logs.slice(-600)}`);
    check(!existsSync(toolchains), `a toolchain was downloaded: ${toolchains}`);
  } finally {
    await page.invoke("stop_site", { id: site.id }).catch(() => {});
    await page.invoke("delete_site", { id: site.id }).catch(() => {});
  }
});

await test("go", "go install: a tool is built into the version's gobin, listed with its version, and removed", async () => {
  if (!goVersion) return "no Go version installed";
  const pkg = "golang.org/x/example/hello";
  const manager = "Go";
  const list = () => page.invoke("list_global_packages", { manager, version: goVersion });
  if ((await list()).some((p) => p.name === pkg)) return `${pkg} is already installed: left alone`;
  const exe = path.join(dataDir, "versions", "go", goVersion, "gobin", "hello.exe");
  await page.runTask("global_packages_task", { manager, version: goVersion, action: "Install", packages: [pkg] }, 300_000);
  try {
    const got = (await list()).find((p) => p.name === pkg);
    check(got && got.version.length > 0, `not listed after install: ${JSON.stringify(await list())}`);
    check(existsSync(exe), `${exe} was not built`);
    const run = spawnSync(exe, [], { encoding: "utf8", windowsHide: true });
    check(run.stdout.includes("Hello"), `hello printed: ${run.stdout}${run.stderr}`);
    // The proxy answers for its module, and the search box finds a typed path.
    check((await page.invoke("package_versions", { manager, name: "github.com/go-delve/delve/cmd/dlv" })).length > 10, "no dlv versions from the proxy");
    // hello's module has no tagged releases: no versions (not its parent module's), no error.
    check((await page.invoke("package_versions", { manager, name: pkg })).length === 0, "hello got another module's versions");
    check((await page.invoke("search_packages", { manager, query: "golang.org/x/tools/gopls" })).length === 1, "a typed path is not found");
    await page.invoke("outdated_global_packages", { manager, version: goVersion });
  } finally {
    await page.runTask("global_packages_task", { manager, version: goVersion, action: "Remove", packages: [pkg] }, 120_000);
  }
  check(!(await list()).some((p) => p.name === pkg), "still listed after remove");
  check(!existsSync(exe), `${exe} still there after remove`);
});

await test("go", "Caches tab: both caches in Essenv's go folder with sizes, go env, and a build cache clean", async () => {
  if (!goVersion) return "no Go version installed";
  const c = await page.invoke("go_caches");
  const problems = [];
  if (c.version !== goVersion) problems.push(`read with Go ${c.version}, expected ${goVersion}`);
  if (!userVar("GOPATH") || userVar("GOPATH").toLowerCase().startsWith(dataDir.toLowerCase())) {
    if (!same(c.mod_cache, path.join(dataDir, "go", "pkg", "mod"))) problems.push(`module cache ${c.mod_cache}`);
    if (!same(c.build_cache, path.join(dataDir, "go", "cache"))) problems.push(`build cache ${c.build_cache}`);
  }
  // The project and go install tests above filled both.
  if (!(c.mod_size > 0 && c.build_size > 0)) problems.push(`sizes ${c.mod_size} / ${c.build_size}`);
  if (c.env.find((v) => v.name === "GOTOOLCHAIN")?.value !== "local" && userVar("GOTOOLCHAIN") !== "auto") problems.push("go env misses GOTOOLCHAIN=local");
  check(problems.length === 0, problems.join("\n"));
  // The build cache is only a speed-up: cleaning it is safe for the user's own projects.
  // `go run` starts its program from the build cache: Go cannot delete one that runs.
  const running = runningFrom(c.build_cache);
  const err = await page.runTask("go_clean", { which: "Build" }, 120_000).then(() => null, (e) => e.message);
  if (err && running.length) return `a program started with "go run" keeps its file in the build cache: ${running.join(", ")}`;
  check(!err, err);
  const after = await page.invoke("go_caches");
  check(after.build_size < c.build_size, `build cache ${c.build_size} -> ${after.build_size} after clean`);
});

// ------------------------------------------------------------------ Flutter

let flutterRoot;

await test("flutter", "flutter create works with Essenv's Flutter", async () => {
  if (skipIfMissing("Flutter")) return skipIfMissing("Flutter");
  const dir = await page.invoke("install_dir", { runtime: "Flutter", version: pick("Flutter") });
  const r = spawnSync("cmd", ["/C", path.join(dir, "bin", "flutter.bat"), "--suppress-analytics", "create", "--org", "dev.essenv", "--platforms=web,android", "e2e_flutter"], {
    cwd: TMP,
    encoding: "utf8",
    timeout: 300_000,
    env: { ...process.env, PUB_CACHE: path.join(dir, ".pub-cache"), PATH: `${path.join(dir, "bin")};${process.env.PATH}` },
  });
  check(r.status === 0, `flutter create failed:\n${(r.stdout + r.stderr).split("\n").slice(-10).join("\n")}`);
  flutterRoot = path.join(TMP, "e2e_flutter");
});

await test("flutter", "web project serves on its port with an empty command and stops", async () => {
  if (!flutterRoot) return "no Flutter project (flutter create was skipped or failed)";
  const port = nextPort++;
  const site = { id: "e2e-flutter", name: "e2e flutter", domain: "", root: flutterRoot, runtime: "Flutter", version: pick("Flutter"), port, entry: "", hosts_entry: false };
  await page.invoke("save_site", { site });
  try {
    await page.invoke("start_site", { id: site.id });
    const res = await waitFor(async () => {
      const r = await get(`http://127.0.0.1:${port}/`).catch(() => null);
      return r?.status === 200 ? r : null;
    }, 240_000, `Flutter web server on ${port}`).catch(async (e) => {
      throw new Error(`${e.message}\n${(await page.invoke("site_logs", { id: site.id })).slice(-15).join("\n")}`);
    });
    check(res.body.includes("e2e_flutter"), `unexpected page: ${res.body.slice(0, 200)}`);
    // Requirements of this real project.
    const req = await page.invoke("flutter_requirements", { siteId: site.id });
    check(req.android && req.flutter === pick("Flutter"), `requirements: ${JSON.stringify(req).slice(0, 200)}`);
    const names = req.items.map((r) => r.name);
    for (const n of ["Android SDK Platform", "Build-Tools", "Gradle", "Android Gradle Plugin", "Kotlin", "JDK"]) check(names.includes(n), `no ${n} row (rows: ${names.join(", ")})`);
    const unknown = req.items.filter((r) => r.state === "Unknown");
    check(unknown.length === 0, `unresolved rows in a fresh project: ${unknown.map((r) => r.name).join(", ")}`);
  } finally {
    await page.invoke("stop_site", { id: site.id }).catch(() => {});
    await waitFor(() => portFree(port), 20_000, `port ${port} free after Stop`).finally(() => page.invoke("delete_site", { id: site.id }).catch(() => {}));
  }
});

await test("flutter", "doctor runs and has no errors in Flutter's own checks", async () => {
  if (skipIfMissing("Flutter")) return skipIfMissing("Flutter");
  const sections = await page.invoke("flutter_doctor");
  check(sections.length >= 3, `only ${sections.length} doctor sections`);
  const flutter = sections.find((s) => s.title.startsWith("Flutter"));
  check(flutter, "no Flutter section");
  const ours = flutter.lines.filter((l) => /not inside your current Flutter SDK/.test(l.text));
  check(ours.length === 0, `doctor sees another Flutter first on PATH:\n${ours.map((l) => l.text).join("\n")}`);
  const errors = sections.filter((s) => s.level === "Error").map((s) => s.title);
  if (errors.length) return `doctor reports errors (machine setup, not Essenv): ${errors.join(", ")}`;
});

// ------------------------------------------------------------------ servers (web servers, databases)

/** Start a server, check its page, stats and logs, check that a bad config is refused, stop it. */
async function serverLifecycle(id, rt, badConfig) {
  if (!installed[rt]?.length) return `no ${rt} version installed`;
  const before = await page.invoke("server_status", { id });
  if (before.state === "Running") return `${rt} is already running`;
  const conf = await page.invoke("server_config", { id });
  const logLines = async () => (await page.invoke("server_logs", { id })).reduce((n, f) => n + f.lines.length, 0);
  const linesBefore = await logLines();
  const err = await page.invoke("save_server_config", { id, text: badConfig }).then(() => null, (e) => e.message);
  // Never leave a broken config behind, even when the check let it through.
  if (!err) await page.invoke("save_server_config", { id, text: conf.text }).catch(() => {});
  check(err, "a broken config was saved");
  check((await page.invoke("server_config", { id })).text === conf.text, "the broken config changed the file");
  check((await logLines()) === linesBefore, "the config check wrote to the logs");

  const started = await page.invoke("start_server", { id }).then(() => null, (e) => e.message);
  if (started?.includes("is used by")) return started;
  check(!started, `start failed: ${started}`);
  let servedPorts = [];
  try {
    const st = await page.invoke("server_status", { id });
    check(st.state === "Running" && st.ports.length, `status after start: ${JSON.stringify(st)}`);
    const res = await whenUp(() => fetch(`http://127.0.0.1:${st.ports[0]}/`));
    check(res.ok, `GET / on port ${st.ports[0]} gave ${res.status}`);
    const snap = await waitFor(async () => {
      const s = await page.invoke("server_stats", { id });
      return s.history.length >= 2 && s.ports.length ? s : null;
    }, 15_000, "stats samples and ports");
    // A server in WSL reports its process count, not Windows pids.
    const last = snap.history.at(-1);
    check((snap.pids.length > 0 || last.processes > 0) && last.memory > 0 && typeof last.cpu === "number", `stats: ${JSON.stringify(last)}`);
    servedPorts = st.ports;
    await waitFor(async () => {
      const l = await page.invoke("server_logs", { id });
      const hit = (x) => x.includes("GET / ") || (x.includes('"method":"GET"') && x.includes('"uri":"/"'));
      return l.some((f) => f.lines.some(hit)) ? l : null;
    }, 10_000, "the request in the access log");
  } finally {
    await page.invoke("stop_server", { id });
  }
  const after = await page.invoke("server_status", { id });
  check(after.state === "Stopped", `state after stop: ${after.state}`);
  const left = spawnSync("tasklist", ["/FI", `IMAGENAME eq ${id}.exe`, "/NH"], { encoding: "utf8" }).stdout;
  check(!left.toLowerCase().includes(`${id}.exe`), `${id}.exe still running after stop`);
  // Stop frees every port it listened on (a server in WSL: a few seconds later, see sitesLifecycle).
  for (const port of servedPorts) await waitFor(() => portFree(port), 10_000, `port ${port} to be free after Stop`);
}

await test("servers", "Nginx starts, serves, measures, logs, refuses a bad config and stops", () =>
  serverLifecycle("nginx", "Nginx", "events {}\nhttp { server { listen 18598 } }\n"));

await test("servers", "Start on the page from another tab: Stats shows the ports", async () => {
  if (!installed.Nginx?.length) return "no Nginx version installed";
  if ((await page.invoke("server_status", { id: "nginx" })).state === "Running") return "Nginx is already running";
  const tab = (name) => page.eval(`(() => {
    const t = [...document.querySelectorAll("[role=tab]")].find(t => t.textContent.trim() === ${JSON.stringify(name)});
    t?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 }));
    t?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 }));
  })()`);
  const button = (text) => page.eval(`[...document.querySelectorAll("main button")].find(b => b.textContent.trim() === ${JSON.stringify(text)})?.click()`);
  await page.eval(`[...document.querySelectorAll("nav button")].find(b => b.textContent.trim() === "Nginx").click()`);
  await sleep(500);
  await tab("Logs");
  await button("Start");
  try {
    await waitFor(async () => (await page.invoke("server_status", { id: "nginx" })).state === "Running", 10_000, "Nginx to run");
    await tab("Stats");
    const card = `[...document.querySelectorAll("h3")].find(h => h.textContent === "Listening on")?.parentElement.querySelector("button .font-mono")?.textContent`;
    await waitFor(() => page.eval(card), 8_000, "a port in Listening on");
  } finally {
    await button("Stop");
    await waitFor(async () => (await page.invoke("server_status", { id: "nginx" })).state === "Stopped", 10_000, "Nginx to stop");
  }
});

/** GET http://127.0.0.1:<port><path> with another Host header (a site's domain). */
function getWithHost(port, host, urlPath = "/") {
  return new Promise((resolve, reject) => {
    const req = http.get({ host: "127.0.0.1", port, path: urlPath, headers: { Host: host } }, (res) => {
      let body = "";
      res.on("data", (c) => (body += c));
      res.on("end", () => resolve({ status: res.statusCode, body }));
    });
    req.on("error", reject);
    req.setTimeout(10_000, () => req.destroy(new Error(`GET ${host}:${port}${urlPath} timed out`)));
  });
}

/** Retry a request while the port refuses connections: a server binds a moment after it started. */
/** An S3 request signed with AWS Signature V4 (region us-east-1), as an S3 client makes it. */
async function s3(port, method, path, { user, password, body = "", query = {} } = {}) {
  const sha = (d) => createHash("sha256").update(d).digest("hex");
  const hmac = (k, d) => createHmac("sha256", k).update(d).digest();
  const enc = (v) => encodeURIComponent(v).replace(/[!'()*]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());
  const amzDate = new Date().toISOString().replace(/[-:]|\.\d{3}/g, "");
  const day = amzDate.slice(0, 8);
  const host = `127.0.0.1:${port}`;
  const uri = path.split("/").map(enc).join("/");
  const qs = Object.keys(query).sort().map((k) => `${enc(k)}=${enc(query[k])}`).join("&");
  const payload = sha(body);
  const headers = { host, "x-amz-content-sha256": payload, "x-amz-date": amzDate };
  const signed = Object.keys(headers).sort().join(";");
  const canonical = [method, uri, qs, Object.keys(headers).sort().map((k) => `${k}:${headers[k]}\n`).join(""), signed, payload].join("\n");
  const scope = `${day}/us-east-1/s3/aws4_request`;
  const toSign = ["AWS4-HMAC-SHA256", amzDate, scope, sha(canonical)].join("\n");
  const key = hmac(hmac(hmac(hmac(`AWS4${password}`, day), "us-east-1"), "s3"), "aws4_request");
  const auth = `AWS4-HMAC-SHA256 Credential=${user}/${scope}, SignedHeaders=${signed}, Signature=${createHmac("sha256", key).update(toSign).digest("hex")}`;
  const r = await fetch(`http://${host}${uri}${qs ? `?${qs}` : ""}`, { method, headers: { ...headers, authorization: auth }, body: method === "GET" || method === "HEAD" ? undefined : body });
  return { status: r.status, text: await r.text() };
}

async function whenUp(request, ms = 5_000) {
  const until = Date.now() + ms;
  for (;;) {
    try {
      return await request();
    } catch (e) {
      const code = e.code ?? e.cause?.code;
      if (code !== "ECONNREFUSED" || Date.now() > until) throw e;
      await sleep(200);
    }
  }
}

const countProcesses = (exe) =>
  spawnSync("tasklist", ["/FI", `IMAGENAME eq ${exe}`, "/NH"], { encoding: "utf8" }).stdout.split("\n").filter((l) => l.toLowerCase().startsWith(exe)).length;

/** A static and a PHP site on `port` answer on their domains; a site change restarts; php-cgi ends with Stop. */
async function sitesLifecycle(id, rt, port, { bundled = false } = {}) {
  if (!installed[rt]?.length) return `no ${rt} version installed`;
  // FrankenPHP runs its own PHP; the others a php-cgi pool of an installed PHP version.
  const php = bundled ? "bundled" : pick("Php");
  if (!php) return "no PHP version installed";
  if ((await page.invoke("server_status", { id })).state === "Running") return `${rt} is already running`;
  check(await portFree(port), `test port ${port} is taken`);
  const cgiBefore = countProcesses("php-cgi.exe");
  const phpMarker = bundled ? "e2e-php-site " : `e2e-php-site ${php}`;
  const base = { server: id, port, hosts_entry: false };
  const sites = [
    { ...base, id: `e2e-${id}-static`, domain: "e2e-static.localhost", php: null, root: projectFolder("site-static", { "index.html": "e2e-static-site" }) },
    { ...base, id: `e2e-${id}-php`, domain: "e2e-php.localhost", php, root: projectFolder("site-php", { "index.php": "<?php usleep(300000); echo 'e2e-php-site ' . PHP_VERSION;" }) },
  ];
  try {
    for (const site of sites) check((await page.invoke("save_server_site", { site })) === null, `saving ${site.domain} gave a warning`);
    await page.invoke("start_server", { id });
    const st = await whenUp(() => getWithHost(port, "e2e-static.localhost"));
    check(st.status === 200 && st.body.includes("e2e-static-site"), `static site: ${st.status} ${st.body.slice(0, 200)}`);
    // The first PHP request warms the pool up (OpenLiteSpeed starts lsphp on it and answers 503
    // until it runs; a cold php-cgi loads its extensions).
    const first = await waitFor(async () => {
      const r = await getWithHost(port, "e2e-php.localhost");
      return r.status === 503 ? null : r;
    }, 20_000, "the PHP site to answer (not 503)");
    check(first.status === 200 && first.body.includes(phpMarker), `PHP site: ${first.status} ${first.body.slice(0, 200)}`);
    // Five slow requests at once: the pool answers them in parallel. One after another they take at
    // least 5 x 0.3 s, so less proves it; the best of three tries (a busy machine slows one down).
    let best = Infinity;
    for (let round = 0; round < 3 && best >= 1500; round++) {
      const started = Date.now();
      const answers = await Promise.all([1, 2, 3, 4, 5].map(() => getWithHost(port, "e2e-php.localhost")));
      for (const a of answers) check(a.status === 200 && a.body.includes(phpMarker), `PHP site: ${a.status} ${a.body.slice(0, 200)}`);
      best = Math.min(best, Date.now() - started);
    }
    check(best < 1500, `5 requests of 0.3 s took at best ${best} ms in 3 tries: the requests did not run in parallel`);
    const missing = await getWithHost(port, "e2e-static.localhost", "/nope.html");
    check(missing.status === 404, `a missing file gave ${missing.status}`);
    const snap = await waitFor(async () => {
      const s = await page.invoke("server_stats", { id });
      return Math.max(s.pids.length, s.history.at(-1)?.processes ?? 0) >= (bundled ? 1 : 6) ? s : null;
    }, 10_000, bundled ? `Stats to see ${id}` : `Stats to count ${id} and its 4 php-cgi`);
    check(Math.max(snap.pids.length, snap.history.at(-1).processes) >= (bundled ? 1 : 6), `${snap.pids.length} processes`);
    // A site change restarts the running server with the new sites.
    await page.invoke("delete_server_site", { id: `e2e-${id}-static` });
    const gone = await whenUp(() => getWithHost(port, "e2e-static.localhost"));
    check(!gone.body.includes("e2e-static-site"), "the removed site still answers");
    check((await page.invoke("server_status", { id })).state === "Running", `${rt} is not running after the site change`);
  } finally {
    await page.invoke("stop_server", { id });
    for (const site of sites) await page.invoke("delete_server_site", { id: site.id }).catch(() => {});
  }
  await waitFor(() => countProcesses("php-cgi.exe") <= cgiBefore, 5_000, `php-cgi to stop with ${rt}`);
  // WSL's localhost relay lets a port go a few seconds after the server in WSL stopped.
  await waitFor(() => portFree(port), 10_000, `port ${port} to be free after Stop`);
}

await test("servers", "Nginx sites: a static and a PHP site answer on their domains, php-cgi stops with Nginx", () =>
  sitesLifecycle("nginx", "Nginx", 18580));

await test("servers", "Apache starts, serves, measures, logs, refuses a bad config and stops", () =>
  serverLifecycle("apache", "Apache", "Listen 18597\n<VirtualHost *:18597>\n"));

await test("servers", "Apache sites: a static and a PHP site answer on their domains, php-cgi stops with Apache", () =>
  sitesLifecycle("apache", "Apache", 18581));

await test("servers", "Apache modules: switching one on and off edits httpd.conf, a broken switch is refused", async () => {
  if (!installed.Apache?.length) return "no Apache version installed";
  const before = (await page.invoke("server_config", { id: "apache" })).text;
  const mods = await page.invoke("apache_modules");
  check(mods.find((m) => m.name === "rewrite")?.active, "rewrite is not on by default");
  const target = mods.find((m) => m.name === "expires");
  check(target && !target.active, "expires should be off by default");
  try {
    await page.invoke("set_apache_module", { name: "expires", on: true });
    check((await page.invoke("apache_modules")).find((m) => m.name === "expires").active, "expires did not switch on");
    // A module the version does not have is refused and httpd.conf stays as it was.
    const mid = (await page.invoke("server_config", { id: "apache" })).text;
    const err = await page.invoke("set_apache_module", { name: "nope_module_x", on: true }).then(() => null, (e) => e.message);
    check(err, "a module that does not exist was accepted");
    check((await page.invoke("server_config", { id: "apache" })).text === mid, "a refused switch changed httpd.conf");
    await page.invoke("set_apache_module", { name: "expires", on: false });
  } finally {
    const after = (await page.invoke("server_config", { id: "apache" })).text;
    if (after !== before) await page.invoke("save_server_config", { id: "apache", text: before });
  }
  check((await page.invoke("server_config", { id: "apache" })).text === before, "httpd.conf not back to how it was");
});

await test("servers", "FrankenPHP starts, serves, measures, logs, refuses a bad config and stops", () =>
  serverLifecycle("frankenphp", "FrankenPHP", "http://localhost:18596 {\n\tphp_serverr\n}\n"));

await test("servers", "FrankenPHP sites: a static and a PHP site answer on their domains", () =>
  sitesLifecycle("frankenphp", "FrankenPHP", 18582, { bundled: true }));

await test("servers", "FrankenPHP worker: the app stays in memory and reloads when its file changes", async () => {
  if (!installed.FrankenPHP?.length) return "no FrankenPHP version installed";
  if ((await page.invoke("server_status", { id: "frankenphp" })).state === "Running") return "FrankenPHP is already running";
  const port = 18583;
  check(await portFree(port), `test port ${port} is taken`);
  const worker = (word) => `<?php\n$count = 0;\n$handler = static function () use (&$count) { $count++; echo '${word} ' . $count; };\nwhile (frankenphp_handle_request($handler)) { gc_collect_cycles(); }\n`;
  const root = projectFolder("site-worker", { "index.php": worker("e2e-worker") });
  const site = { id: "e2e-frankenphp-worker", server: "frankenphp", domain: "e2e-worker.localhost", root, php: "bundled", port, hosts_entry: false, worker: "index.php" };
  try {
    check((await page.invoke("save_server_site", { site })) === null, "saving the worker site gave a warning");
    await page.invoke("start_server", { id: "frankenphp" });
    // Each worker thread keeps its own $count: after more requests than threads, some count is 2+.
    let most = 0;
    for (let i = 0; i < 80 && most < 2; i++) {
      const r = await getWithHost(port, "e2e-worker.localhost");
      check(r.status === 200 && r.body.startsWith("e2e-worker "), `worker answered ${r.status} ${r.body.slice(0, 200)}`);
      most = Math.max(most, Number(r.body.split(" ")[1]));
    }
    check(most >= 2, "the worker did not keep its state between requests");
    writeFileSync(path.join(root, "index.php"), worker("e2e-reloaded"));
    await waitFor(async () => (await getWithHost(port, "e2e-worker.localhost")).body.startsWith("e2e-reloaded"), 15_000, "the worker to reload after the file changed");
    // A plain script is no worker: FrankenPHP ends, and its reason comes from its log file.
    await page.invoke("stop_server", { id: "frankenphp" });
    writeFileSync(path.join(root, "index.php"), "<?php echo 'not a worker';");
    const startErr = await page.invoke("start_server", { id: "frankenphp" }).then(() => "", (e) => e.message);
    const why = startErr || (await waitFor(async () => {
      const s = await page.invoke("server_status", { id: "frankenphp" });
      return s.state === "Exited" ? s.output.join("\n") || "(no reason)" : null;
    }, 20_000, "FrankenPHP to end with a script that is no worker"));
    check(why.includes("frankenphp_handle_request"), `the reason does not name the worker problem: ${why}`);
  } finally {
    await page.invoke("stop_server", { id: "frankenphp" });
    await page.invoke("delete_server_site", { id: site.id }).catch(() => {});
  }
});

await test("servers", "OpenLiteSpeed (in WSL) starts, serves, measures, logs, refuses a bad config and stops", () =>
  serverLifecycle("openlitespeed", "OpenLiteSpeed", "listener e2e {\n  address *:18595\n"));

await test("servers", "OpenLiteSpeed sites: a static and an lsphp site in Windows folders answer on their domains", () =>
  sitesLifecycle("openlitespeed", "OpenLiteSpeed", 18584, { bundled: true }));

/** A request to WebAdmin's own self-signed https on localhost (only this request skips the check). */
function webadmin(port, urlPath, form) {
  return new Promise((resolve, reject) => {
    const body = form ? new URLSearchParams(form).toString() : null;
    const req = https.request(
      { host: "127.0.0.1", port, path: urlPath, method: body ? "POST" : "GET", rejectUnauthorized: false, headers: body ? { "content-type": "application/x-www-form-urlencoded", "content-length": Buffer.byteLength(body) } : {} },
      (res) => {
        let text = "";
        res.on("data", (c) => (text += c));
        res.on("end", () => resolve({ status: res.statusCode, location: res.headers.location ?? "", body: text }));
      },
    );
    req.on("error", reject);
    req.setTimeout(10_000, () => req.destroy(new Error(`WebAdmin ${urlPath} timed out`)));
    req.end(body);
  });
}

await test("servers", "OpenLiteSpeed WebAdmin: its login answers on localhost while running and refuses a wrong password", async () => {
  if (!installed.OpenLiteSpeed?.length) return "OpenLiteSpeed is not installed";
  if ((await page.invoke("server_status", { id: "openlitespeed" })).state === "Running") return "OpenLiteSpeed is already running";
  const { webadmin_port: port } = await page.invoke("openlitespeed_status");
  await page.invoke("start_server", { id: "openlitespeed" });
  try {
    // The console ships disabled; Essenv enables it for localhost on start. Read only: the password
    // stays the user's.
    const login = await whenUp(() => webadmin(port, "/login.php"));
    check(login.status === 200 && login.body.includes('name="userid"'), `login page: ${login.status} ${login.body.slice(0, 200)}`);
    const wrong = await webadmin(port, "/login.php", { userid: "admin", pass: "e2e-wrong-password" });
    check(wrong.status === 200 && !wrong.location.includes("index.php"), `a wrong password was let in: ${wrong.status} ${wrong.location}`);
  } finally {
    await page.invoke("stop_server", { id: "openlitespeed" });
  }
  await waitFor(() => portFree(port), 10_000, `port ${port} to be free after Stop`);
});

await test("servers", "a slow start blocks nobody: Starting is shown at once, another server starts and stops meanwhile, Stop waits for it", async () => {
  // A server in WSL needs a few seconds to start (its distribution boots first).
  const slow = [["redis", "Redis"], ["typesense", "Typesense"], ["openlitespeed", "OpenLiteSpeed"]].find(([, rt]) => installed[rt]?.length);
  if (!slow) return "no server in WSL installed";
  if (!installed.Nginx?.length) return "no Nginx version installed";
  const [id, name] = slow;
  const state = async (s) => (await page.invoke("server_status", { id: s })).state;
  if ((await state(id)) === "Running" || (await state("nginx")) === "Running") return `${name} or Nginx is already running`;
  await openPage("Groups");
  // Its row in the sidebar: the name's colour class and which buttons are on.
  const row = () => page.eval(`(() => {
    const li = [...document.querySelectorAll("nav li")].find(l => l.querySelector("button")?.textContent.trim() === ${JSON.stringify(name)});
    const on = (label) => !li?.querySelector('[aria-label="' + label + '"]')?.disabled;
    return li && { amber: li.querySelector("button").className.includes("text-status-starting-text"), start: on("Start"), stop: on("Stop") };
  })()`);
  let done = false;
  const starting = page.invoke("start_server", { id }).then(() => null, (e) => e.message).finally(() => (done = true));
  try {
    await waitFor(async () => (await state(id)) !== "Stopped", 5_000, `${name} to leave Stopped`);
    const asked = Date.now();
    const seen = await state(id);
    check(Date.now() - asked < 1500, `the status took ${Date.now() - asked} ms during a start`);
    if (seen === "Starting" && !done) {
      const r = await waitFor(async () => ((r) => (r?.amber || done ? r : null))(await row()), 5_000, `${name} amber in the sidebar`);
      if (!done) check(r.amber && !r.start && !r.stop, `the sidebar's row while starting: ${JSON.stringify(r)}`);
    }
    const early = !done;
    const err = await page.invoke("start_server", { id: "nginx" }).then(() => null, (e) => e.message);
    if (err?.includes("is used by")) return err;
    check(!err, `Nginx did not start meanwhile: ${err}`);
    if (early) console.log(`      ${name} ${done ? "was up before" : "was still starting when"} Nginx ran`);
    // Stop right away: it waits for the start, then stops.
    await page.invoke("stop_server", { id });
    check(done, "Stop came back before the start was over");
    check((await starting) === null, `${name} did not start: ${await starting}`);
    check((await state(id)) === "Stopped", `${name} is ${await state(id)} after Stop`);
    check((await state("nginx")) === "Running", "Nginx did not stay up");
    const r = await waitFor(async () => ((r) => (r && !r.amber && r.start ? r : null))(await row()), 5_000, "the row to be startable again");
    check(!r.stop, "Stop is still on");
  } finally {
    await starting;
    await page.invoke("stop_server", { id });
    await page.invoke("stop_server", { id: "nginx" });
  }
});

await test("servers", "an unknown server is refused", async () => {
  const err = await page.invoke("start_server", { id: "nope" }).then(() => null, (e) => e.message);
  check(err?.includes("unknown server"), `got ${err}`);
});

// ------------------------------------------------------------------ global packages

// ------------------------------------------------------------------ redis

/**
 * A minimal Redis client (RESP over TCP) for the e2e: sends each command and returns the replies in
 * order. Errors come back as `{ error: "..." }`, arrays as arrays, nil as null.
 */
function redisCommands(port, commands) {
  const encode = (args) => `*${args.length}\r\n` + args.map((a) => `$${Buffer.byteLength(String(a))}\r\n${a}\r\n`).join("");
  return new Promise((resolve, reject) => {
    const sock = net.connect(port, "127.0.0.1");
    let buf = Buffer.alloc(0);
    const replies = [];
    // Parse one reply at `i`: [value, next index] or null when more bytes are needed.
    const parse = (i) => {
      const end = buf.indexOf("\r\n", i);
      if (end < 0) return null;
      const type = String.fromCharCode(buf[i]);
      const line = buf.toString("utf8", i + 1, end);
      if (type === "+") return [line, end + 2];
      if (type === "-") return [{ error: line }, end + 2];
      if (type === ":") return [Number(line), end + 2];
      if (type === "$") {
        const n = Number(line);
        if (n < 0) return [null, end + 2];
        if (buf.length < end + 2 + n + 2) return null;
        return [buf.toString("utf8", end + 2, end + 2 + n), end + 2 + n + 2];
      }
      if (type === "*") {
        const n = Number(line);
        if (n < 0) return [null, end + 2];
        const out = [];
        let j = end + 2;
        for (let k = 0; k < n; k++) {
          const r = parse(j);
          if (!r) return null;
          out.push(r[0]);
          j = r[1];
        }
        return [out, j];
      }
      throw new Error(`unknown RESP reply type ${type}`);
    };
    sock.setTimeout(10_000, () => sock.destroy(new Error("Redis did not answer in 10 s")));
    sock.on("error", reject);
    sock.on("connect", () => sock.write(commands.map(encode).join("")));
    sock.on("data", (d) => {
      buf = Buffer.concat([buf, d]);
      let r;
      while (replies.length < commands.length && (r = parse(0))) {
        replies.push(r[0]);
        buf = buf.subarray(r[1]);
      }
      if (replies.length === commands.length) {
        sock.end();
        resolve(replies);
      }
    });
  });
}

await test("servers", "Redis (official, in WSL) refuses a bad redis.conf, starts, stores keys from Windows, measures, logs and stops cleanly", async () => {
  if (!installed.Redis?.length) return "Redis is not installed";
  const id = "redis";
  if ((await page.invoke("server_status", { id })).state === "Running") return "Redis is already running";
  const conf = await page.invoke("server_config", { id });
  // Redis's own parser refuses it; the file stays as it was.
  const err = await page.invoke("save_server_config", { id, text: conf.text + "\nnot_a_real_option_e2e 1\n" }).then(() => null, (e) => e.message);
  if (!err) await page.invoke("save_server_config", { id, text: conf.text }).catch(() => {});
  check(err?.includes("not_a_real_option_e2e"), `a broken redis.conf was not refused with Redis's reason: ${err}`);
  check((await page.invoke("server_config", { id })).text === conf.text, "the broken redis.conf changed the file");

  const started = await page.invoke("start_server", { id }).then(() => null, (e) => e.message);
  if (started?.includes("is used by")) return started;
  check(!started, `start failed: ${started}`);
  let port;
  try {
    const st = await page.invoke("server_status", { id });
    port = st.ports[0];
    check(st.state === "Running" && port, `status after start: ${JSON.stringify(st)}`);
    // Database 15 and e2e:* keys only: never the user's keys.
    const r = await whenUp(() =>
      redisCommands(port, [["PING"], ["SELECT", "15"], ["SET", "e2e:string", "hello"], ["EXPIRE", "e2e:string", "120"], ["RPUSH", "e2e:list", "a", "b"], ["GET", "e2e:string"], ["LRANGE", "e2e:list", "0", "-1"], ["TTL", "e2e:string"], ["INFO", "server"], ["DEL", "e2e:string", "e2e:list"]]),
      10_000,
    );
    if (r[0]?.error?.startsWith("NOAUTH")) return "Redis has a password set: left alone";
    check(r[0] === "PONG" && r[1] === "OK" && r[2] === "OK", `PING / SELECT / SET: ${JSON.stringify(r.slice(0, 3))}`);
    check(r[5] === "hello" && JSON.stringify(r[6]) === '["a","b"]' && r[7] > 0 && r[7] <= 120, `read back: ${JSON.stringify(r.slice(5, 8))}`);
    const version = /redis_version:([\d.]+)/.exec(r[8])?.[1];
    check(version === installed.Redis[0], `INFO says Redis ${version}, Essenv says ${installed.Redis[0]}`);
    check(/os:Linux/.test(r[8]), "INFO does not say it runs on Linux");
    const snap = await waitFor(async () => {
      const s = await page.invoke("server_stats", { id });
      return s.history.length >= 2 && s.ports.includes(port) ? s : null;
    }, 15_000, "stats samples with Redis's port");
    const last = snap.history.at(-1);
    check(last.processes > 0 && last.memory > 0, `stats: ${JSON.stringify(last)}`);
    const disk = await page.invoke("database_disk", { id });
    check(disk.length > 0, "no disk sample of Redis's data folder while it runs");
    await waitFor(async () => (await page.invoke("server_logs", { id })).some((f) => f.lines.some((l) => l.includes("Ready to accept connections"))), 10_000, "Redis's ready line in its log");
  } finally {
    await page.invoke("stop_server", { id });
  }
  check((await page.invoke("server_status", { id })).state === "Stopped", "Redis is not stopped");
  // Clean stop: SHUTDOWN saved the snapshot and Redis logged its exit.
  const logs = await page.invoke("server_logs", { id });
  check(logs.some((f) => f.lines.some((l) => l.includes("ready to exit"))), "no clean shutdown line in Redis's log");
  check(existsSync("\\\\wsl$\\Essenv-Redis\\var\\lib\\redis\\dump.rdb"), "no dump.rdb after a clean stop");
  await waitFor(() => portFree(port), 15_000, `port ${port} to be free after Stop`);
});

await test("servers", "Redis Keys tab: databases, keys by pattern with type / TTL / size, every type's value, delete, flush", async () => {
  if (!installed.Redis?.length) return "Redis is not installed";
  const id = "redis";
  if ((await page.invoke("server_status", { id })).state === "Running") return "Redis is already running";
  const stopped = await page.invoke("redis_keys", { db: 15, pattern: "" }).then(() => null, (e) => e.message);
  check(stopped?.includes("not running"), `the Keys tab read a stopped Redis: ${stopped}`);
  await page.invoke("start_server", { id });
  try {
    const port = (await page.invoke("server_status", { id })).ports[0];
    // Database 15 and e2e:* keys only. Flush is only tried on a database 15 that was empty.
    const pre = await whenUp(() => redisCommands(port, [["SELECT", "15"], ["DBSIZE"]]), 10_000);
    if (pre[0]?.error?.startsWith("NOAUTH")) return "Redis has a password set: left alone";
    const wasEmpty = pre[1] === 0;
    const made = await redisCommands(port, [
      ["SELECT", "15"],
      ["SET", "e2e:str", "hello world"],
      ["EXPIRE", "e2e:str", "300"],
      ["RPUSH", "e2e:list", ...Array.from({ length: 120 }, (_, i) => `item${i}`)],
      ["SADD", "e2e:set", "a", "b", "c"],
      ["ZADD", "e2e:zset", "1", "one", "2", "two"],
      ["HSET", "e2e:hash", "name", "Essenv", "kind", "test"],
      ["XADD", "e2e:stream", "1-0", "event", "start"],
      ["SET", "e2e:other:x", "1"],
    ]);
    check(!made.some((r) => r?.error), `making the keys: ${JSON.stringify(made.filter((r) => r?.error))}`);
    // JSON is a module: only when this Redis has it (the apt redis-server package does not).
    const json = (await redisCommands(port, [["SELECT", "15"], ["JSON.SET", "e2e:json", "$", '{"a":1,"b":[true,null]}']]))[1] === "OK";
    const dbs = await page.invoke("redis_databases");
    check(dbs.length === 16 && dbs[15].keys >= (json ? 8 : 7), `databases: ${JSON.stringify(dbs.slice(-1))}`);

    const list = await page.invoke("redis_keys", { db: 15, pattern: "e2e:*" });
    const by = Object.fromEntries(list.keys.map((k) => [k.name, k]));
    const kinds = { "e2e:str": "string", "e2e:list": "list", "e2e:set": "set", "e2e:zset": "zset", "e2e:hash": "hash", "e2e:stream": "stream", "e2e:json": "ReJSON-RL" };
    if (!json) delete kinds["e2e:json"];
    for (const [k, kind] of Object.entries(kinds)) check(by[k]?.kind === kind, `${k} is ${by[k]?.kind}, not ${kind}`);
    check(by["e2e:str"].ttl > 0 && by["e2e:str"].ttl <= 300 && by["e2e:hash"].ttl === -1, `TTLs: ${by["e2e:str"].ttl}, ${by["e2e:hash"].ttl}`);
    check(list.keys.every((k) => k.size > 0), "a key without its size");
    const narrow = await page.invoke("redis_keys", { db: 15, pattern: "e2e:other:*" });
    check(narrow.keys.length === 1 && narrow.keys[0].name === "e2e:other:x", `pattern e2e:other:*: ${narrow.keys.map((k) => k.name)}`);

    const value = (key) => page.invoke("redis_value", { db: 15, key });
    const str = await value("e2e:str");
    check(str.text === "hello world" && str.length === 11, `string: ${JSON.stringify(str)}`);
    const l = await value("e2e:list");
    check(l.length === 120 && l.items.length === 100 && l.truncated && l.items[5].value === "item5" && l.items[5].field === "5", `list: ${l.length} ${l.items.length} ${l.truncated}`);
    check((await value("e2e:set")).items.map((i) => i.value).sort().join() === "a,b,c", "set members");
    const z = await value("e2e:zset");
    check(z.items[1].value === "two" && z.items[1].field === "2", `sorted set: ${JSON.stringify(z.items)}`);
    const h = await value("e2e:hash");
    check(h.items.some((i) => i.field === "name" && i.value === "Essenv"), `hash: ${JSON.stringify(h.items)}`);
    const s = await value("e2e:stream");
    check(s.items[0].field === "1-0" && s.items[0].value === "event=start", `stream: ${JSON.stringify(s.items)}`);
    if (json) {
      const j = await value("e2e:json");
      check(JSON.parse(j.text).b[0] === true, `JSON: ${j.text}`);
    }
    check((await value("e2e:nope").then(() => null, (e) => e.message))?.includes("does not exist"), "a missing key was not refused");

    // The tab itself lists them.
    await page.eval(`[...document.querySelectorAll("nav button")].find(b => b.textContent.trim() === "Redis").click()`);
    await sleep(500);
    await page.eval(`(() => { const t = [...document.querySelectorAll("[role=tab]")].find(t => t.textContent.trim() === "Keys"); t.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 })); t.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 })); })()`);
    await waitFor(() => page.eval(`!!document.querySelector("main table")`), 5_000, "the Keys table");

    check((await page.invoke("redis_delete_key", { db: 15, key: "e2e:str" })) === true, "delete said the key was not there");
    check((await page.invoke("redis_delete_key", { db: 15, key: "e2e:str" })) === false, "a second delete found the key again");
    const wrong = await page.invoke("redis_flush_db", { db: 15, typed: "0" }).then(() => null, (e) => e.message);
    check(wrong, "flush accepted the wrong database number");
    check((await redisCommands(port, [["SELECT", "15"], ["EXISTS", "e2e:hash"]]))[1] === 1, "a refused flush deleted keys");
    if (wasEmpty) {
      await page.invoke("redis_flush_db", { db: 15, typed: "15" });
      check((await page.invoke("redis_keys", { db: 15, pattern: "" })).total === 0, "database 15 is not empty after Flush");
    }
  } finally {
    // Whatever happened: no e2e keys left behind.
    const port = (await page.invoke("server_status", { id })).ports[0];
    if (port) await redisCommands(port, [["SELECT", "15"], ["DEL", "e2e:str", "e2e:list", "e2e:set", "e2e:zset", "e2e:hash", "e2e:stream", "e2e:json", "e2e:other:x"]]).catch(() => {});
    await page.invoke("stop_server", { id });
  }
});

// ------------------------------------------------------------------ meilisearch

/** A request to Meilisearch's HTTP API on 127.0.0.1 (JSON in and out). */
async function meili(port, method, urlPath, body, key) {
  const headers = { "Content-Type": "application/json" };
  if (key) headers.Authorization = `Bearer ${key}`;
  const res = await fetch(`http://127.0.0.1:${port}${urlPath}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}

/** Wait for a Meilisearch task (writes are queued) and return it. */
async function meiliTask(port, uid, key) {
  return waitFor(async () => {
    const t = (await meili(port, "GET", `/tasks/${uid}`, undefined, key)).json;
    return ["succeeded", "failed", "canceled"].includes(t?.status) ? t : null;
  }, 30_000, `Meilisearch task ${uid}`);
}

await test("servers", "Typesense (official, in WSL) refuses a bad ini, starts, needs its API key, indexes and finds with a typo, measures, logs and stops cleanly", async () => {
  if (!installed.Typesense?.length) return "Typesense is not installed";
  const id = "typesense";
  if ((await page.invoke("server_status", { id })).state === "Running") return "Typesense is already running";
  const conf = await page.invoke("server_config", { id });
  // Essenv's own check (a port that is no number) and Typesense's (an address it cannot listen on).
  for (const [bad, reason] of [
    [conf.text.replace(/^api-port = .*$/m, "api-port = e2e_not_a_port"), "api-port"],
    [conf.text.replace(/^api-address = .*$/m, "api-address = e2e.invalid"), "Failed to listen"],
  ]) {
    const err = await page.invoke("save_server_config", { id, text: bad }).then(() => null, (e) => e.message);
    if (!err) await page.invoke("save_server_config", { id, text: conf.text }).catch(() => {});
    check(err?.includes(reason), `a broken ini was not refused with "${reason}": ${err}`);
  }
  check((await page.invoke("server_config", { id })).text === conf.text, "the broken ini changed the file");

  const started = await page.invoke("start_server", { id }).then(() => null, (e) => e.message);
  if (started?.includes("is used by")) return started;
  check(!started, `start failed: ${started}`);
  const key = await page.invoke("typesense_api_key");
  const ts = (method, p, body) =>
    fetch(`http://127.0.0.1:${port}${p}`, { method, headers: { "X-TYPESENSE-API-KEY": key, "Content-Type": "application/json" }, body: body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body) }).then(async (r) => ({ status: r.status, json: await r.json().catch(() => null) }));
  const collection = "e2e_movies";
  let port;
  try {
    const st = await page.invoke("server_status", { id });
    port = st.ports[0];
    check(st.state === "Running" && port, `status after start: ${JSON.stringify(st)}`);
    check(key?.length >= 32, "no API key in the ini");
    // Typesense answers 503 until its single-node cluster is ready (about 2.5 s).
    await waitFor(() => fetch(`http://127.0.0.1:${port}/health`).then((r) => r.status === 200, () => false), 60_000, "Typesense's /health to answer 200");
    const debug = await ts("GET", "/debug");
    check(debug.json?.version === installed.Typesense[0], `/debug says ${JSON.stringify(debug.json)}, Essenv says ${installed.Typesense[0]}`);
    check((await fetch(`http://127.0.0.1:${port}/collections`)).status === 401, "the API answered without its key");
    check((await ts("GET", "/collections")).status === 200, "the API refused its own key");
    if ((await ts("GET", `/collections/${collection}`)).status === 200) return `${collection} exists: left alone`;
    const made = await ts("POST", "/collections", { name: collection, fields: [{ name: "title", type: "string" }, { name: "year", type: "int32" }] });
    check(made.status === 201, `create collection: ${made.status} ${JSON.stringify(made.json)}`);
    const docs = [{ id: "1", title: "Interstellar", year: 2014 }, { id: "2", title: "Arrival", year: 2016 }, { id: "3", title: "Gravity", year: 2013 }].map((d) => JSON.stringify(d)).join("\n");
    const imp = await fetch(`http://127.0.0.1:${port}/collections/${collection}/documents/import?action=create`, { method: "POST", headers: { "X-TYPESENSE-API-KEY": key }, body: docs }).then((r) => r.text());
    check(imp.split("\n").every((l) => JSON.parse(l).success), `import: ${imp}`);
    const hit = await ts("GET", `/collections/${collection}/documents/search?q=intrstellar&query_by=title`);
    check(hit.json?.hits?.[0]?.document?.title === "Interstellar", `typo search: ${JSON.stringify(hit.json)}`);
    const snap = await waitFor(async () => {
      const s = await page.invoke("server_stats", { id });
      return s.history.length >= 2 && s.ports.includes(port) ? s : null;
    }, 15_000, "stats samples with Typesense's port");
    const last = snap.history.at(-1);
    check(last.processes > 0 && last.memory > 0, `stats: ${JSON.stringify(last)}`);
    check((await page.invoke("database_disk", { id })).length > 0, "no disk sample of Typesense's data folder while it runs");
    await waitFor(async () => (await page.invoke("server_logs", { id })).some((f) => f.lines.some((l) => l.includes("Typesense") && l.includes("Starting"))), 10_000, "Typesense's start line in its log");
  } finally {
    if (port) await ts("DELETE", `/collections/${collection}`).catch(() => {});
    await page.invoke("stop_server", { id });
  }
  check((await page.invoke("server_status", { id })).state === "Stopped", "Typesense is not stopped");
  const pids = spawnSync("wsl.exe", ["-d", "Essenv-Typesense", "-u", "root", "--exec", "pgrep", "-f", "^/opt/typesense/typesense-server"], { encoding: "utf8" }).stdout.trim();
  check(!pids, `typesense-server still runs after Stop: ${pids}`);
  await waitFor(() => portFree(port), 15_000, `port ${port} to be free after Stop`);
});

await test("servers", "Typesense Collections tab: collections with counts and fields, documents, search, delete by typed name", async () => {
  if (!installed.Typesense?.length) return "Typesense is not installed";
  const id = "typesense";
  if ((await page.invoke("server_status", { id })).state === "Running") return "Typesense is already running";
  const stopped = await page.invoke("typesense_collections").then(() => null, (e) => e.message);
  check(stopped?.includes("not running"), `the Collections tab read a stopped Typesense: ${stopped}`);
  await page.invoke("start_server", { id });
  // A name that needs encoding in a URL.
  const collection = "e2e_books two";
  const key = await page.invoke("typesense_api_key");
  let port;
  const ts = (method, p, body) =>
    fetch(`http://127.0.0.1:${port}${p}`, { method, headers: { "X-TYPESENSE-API-KEY": key }, body }).then(async (r) => ({ status: r.status, text: await r.text() }));
  const enc = encodeURIComponent(collection);
  try {
    port = (await page.invoke("server_status", { id })).ports[0];
    await waitFor(() => fetch(`http://127.0.0.1:${port}/health`).then((r) => r.status === 200, () => false), 60_000, "Typesense's /health to answer 200");
    if ((await ts("GET", `/collections/${enc}`)).status === 200) return `${collection} exists: left alone`;
    const made = await ts("POST", "/collections", JSON.stringify({ name: collection, fields: [{ name: "title", type: "string" }, { name: "author", type: "string" }, { name: "pages", type: "int32" }] }));
    check(made.status === 201, `create collection: ${made.status} ${made.text}`);
    const docs = [
      { id: "1", title: "The Left Hand of Darkness", author: "Ursula K. Le Guin", pages: 304 },
      { id: "2", title: "Dune", author: "Frank Herbert", pages: 412 },
      { id: "3", title: "Neuromancer", author: "William Gibson", pages: 271 },
    ].map((d) => JSON.stringify(d)).join("\n");
    const imp = await ts("POST", `/collections/${enc}/documents/import?action=create`, docs);
    check(imp.text.split("\n").every((l) => JSON.parse(l).success), `import: ${imp.text}`);

    const list = await page.invoke("typesense_collections");
    const books = list.find((c) => c.name === collection);
    check(books?.documents === 3, `collection in the list: ${JSON.stringify(books)}`);
    check(books.fields.map((f) => `${f.name}:${f.type}`).join(",") === "title:string,author:string,pages:int32", `fields: ${JSON.stringify(books.fields)}`);
    const all = await page.invoke("typesense_documents", { collection, query: "" });
    check(all.total === 3 && all.documents.length === 3 && JSON.parse(all.documents[0]).id, `documents: ${all.total} ${all.documents.length}`);
    const hit = await page.invoke("typesense_documents", { collection, query: "nuromancer" });
    check(hit.documents.length >= 1 && JSON.parse(hit.documents[0]).title === "Neuromancer", `search with a typo: ${JSON.stringify(hit.documents)}`);
    const byAuthor = await page.invoke("typesense_documents", { collection, query: "herbert" });
    check(byAuthor.documents.length === 1 && JSON.parse(byAuthor.documents[0]).title === "Dune", `search by another text field: ${JSON.stringify(byAuthor.documents)}`);
    const bad = await page.invoke("typesense_documents", { collection: "a\nb", query: "" }).then(() => null, (e) => e.message);
    check(bad?.includes("Not a collection name"), `a bad collection name was not refused: ${bad}`);

    await page.eval(`[...document.querySelectorAll("nav button")].find(b => b.textContent.trim() === "Typesense").click()`);
    await sleep(500);
    await page.eval(`(() => { const t = [...document.querySelectorAll("[role=tab]")].find(t => t.textContent.trim() === "Collections"); t.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 })); t.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 })); })()`);
    await waitFor(() => page.eval(`[...document.querySelectorAll("main td")].some(td => td.textContent.includes(${JSON.stringify(collection)}))`), 8_000, "the collection in the Collections table");

    const wrong = await page.invoke("typesense_delete_collection", { collection, typed: "e2e_other" }).then(() => null, (e) => e.message);
    check(wrong, "delete accepted the wrong name");
    await page.invoke("typesense_delete_collection", { collection, typed: collection });
    check(!(await page.invoke("typesense_collections")).some((c) => c.name === collection), "the collection is still listed after Delete");
  } finally {
    if (port) await ts("DELETE", `/collections/${enc}`).catch(() => {});
    await page.invoke("stop_server", { id });
  }
});

// The object storage servers: what differs between them in the tests.
const OBJSTORES = [
  {
    runtime: "RustFS",
    id: "rustfs",
    envFile: "rustfs.env",
    prefix: "RUSTFS_",
    // A bool RustFS cannot read: refused by RustFS itself.
    own: ["RUSTFS_CONSOLE_ENABLE=e2e_maybe", "e2e_maybe"],
    consolePath: "/rustfs/console/",
    startLine: ["rustfs.log", "Starting RustFS server"],
    updateCheck: true,
  },
  {
    runtime: "MinIO",
    id: "minio",
    envFile: "minio.env",
    prefix: "MINIO_",
    own: ["MINIO_BROWSER=e2e_maybe", "Invalid MINIO_BROWSER value"],
    consolePath: "/",
    startLine: ["console.log", "API: http://127.0.0.1:"],
    updateCheck: false,
  },
];

for (const o of OBJSTORES) {
await test("servers", `${o.runtime} refuses a bad ${o.envFile}, starts, checks its credentials, serves its console, measures, logs and stops`, async () => {
  if (!installed[o.runtime]?.length) return `${o.runtime} is not installed`;
  const { id, runtime } = o;
  if ((await page.invoke("server_status", { id })).state === "Running") return `${runtime} is already running`;
  const other = OBJSTORES.find((x) => x.id !== id);
  if ((await page.invoke("server_status", { id: other.id })).state === "Running") return `${other.runtime} is running: its ports could be in the way`;
  const conf = await page.invoke("server_config", { id });
  // Essenv's line check, its address check, and the server's own refusal.
  for (const [bad, reason] of [
    [conf.text + "\nnot a setting\n", "not NAME=value"],
    [conf.text + `\n${o.prefix}SECRET_KEY=e2e\n`, "Connection tab"],
    [conf.text + `\n${o.prefix}ADDRESS=e2e-nowhere\n`, "not an address"],
    [conf.text + `\n${o.own[0]}\n`, o.own[1]],
  ]) {
    const err = await page.invoke("save_server_config", { id, text: bad }).then(() => null, (e) => e.message);
    if (!err) await page.invoke("save_server_config", { id, text: conf.text }).catch(() => {});
    check(err?.includes(reason), `a broken ${o.envFile} was not refused with "${reason}": ${err}`);
  }
  check((await page.invoke("server_config", { id })).text === conf.text, `the broken ${o.envFile} changed the file`);

  const status = await page.invoke("objstore_status", { runtime });
  const creds = await page.invoke("objstore_credentials", { runtime });
  const started = await page.invoke("start_server", { id }).then(() => null, (e) => e.message);
  if (started?.includes("is used by")) return started;
  check(!started, `start failed: ${started}`);
  let ports = [];
  try {
    const st = await page.invoke("server_status", { id });
    ports = st.ports;
    check(st.state === "Running" && ports.length === 2 && ports[0] === status.port && ports[1] === status.console_port, `status after start: ${JSON.stringify(st)}`);
    // The first start formats its storage: 503 until then.
    const list = await waitFor(async () => {
      const r = await s3(ports[0], "GET", "/", creds).catch(() => null);
      return r?.status === 200 ? r : null;
    }, 60_000, `${runtime}'s S3 API to list buckets`);
    check(list.text.includes("ListAllMyBucketsResult"), `ListBuckets: ${list.text.slice(0, 200)}`);
    check((await s3(ports[0], "GET", "/", { user: creds.user, password: "e2e-wrong-secret" })).status === 403, "a wrong secret was accepted");
    check((await fetch(`http://127.0.0.1:${ports[0]}/`)).status === 403, "the S3 API answered without credentials");
    // MinIO opens its console a moment after its S3 API.
    const consolePage = await waitFor(() => fetch(`http://127.0.0.1:${ports[1]}${o.consolePath}`).catch(() => null), 15_000, `${runtime}'s console`);
    check(consolePage.status === 200 && consolePage.headers.get("content-type")?.includes("text/html"), `console: ${consolePage.status}`);

    const snap = await waitFor(async () => {
      const s = await page.invoke("server_stats", { id });
      return s.history.length >= 2 && s.ports.includes(ports[0]) ? s : null;
    }, 15_000, `stats samples with ${runtime}'s port`);
    check(snap.history.at(-1).memory > 0, `stats: ${JSON.stringify(snap.history.at(-1))}`);
    check((await page.invoke("database_disk", { id })).length > 0, `no disk sample of ${runtime}'s data folder`);
    const logs = await page.invoke("server_logs", { id });
    const started = logs.find((f) => f.name === o.startLine[0])?.lines.find((l) => l.includes(o.startLine[1]));
    check(started && !started.startsWith("{"), `${runtime}'s start line, as text, in ${o.startLine[0]}: ${started}`);
    if (o.updateCheck) {
      // Essenv turns off RustFS's check for a newer version (version.rustfs.com).
      const own = logs.find((f) => f.name === o.startLine[0]).lines;
      const lastStart = own.findLastIndex((l) => l.includes(o.startLine[1]));
      check(!own.slice(lastStart).some((l) => l.includes("Current version is up to date") || l.includes("New version available")), "RustFS checked for updates");
    }

    // New credentials restart it; only when the defaults are in use (never the user's own).
    if (status.default_credentials) {
      const next = { user: "e2e-user", password: "e2e-secret-123" };
      try {
        await page.invoke("objstore_set_credentials", { runtime, credentials: next });
        await waitFor(async () => (await s3(ports[0], "GET", "/", next).catch(() => null))?.status === 200, 60_000, "the new credentials to work");
        // Right after the restart it can answer 503 (still starting) before it refuses them.
        let old;
        await waitFor(async () => (old = (await s3(ports[0], "GET", "/", creds).catch(() => null))?.status) === 403, 15_000, "the old credentials to be refused").catch(() => {});
        check(old === 403, `the old credentials were not refused after the change: ${old}`);
      } finally {
        await page.invoke("objstore_set_credentials", { runtime, credentials: null });
      }
      await waitFor(async () => (await s3(ports[0], "GET", "/", creds).catch(() => null))?.status === 200, 60_000, "the default credentials to work again");
    }
  } finally {
    await page.invoke("stop_server", { id });
  }
  check((await page.invoke("server_status", { id })).state === "Stopped", `${runtime} is not stopped`);
  check(!(await page.invoke("objstore_status", { runtime })).default_credentials === !status.default_credentials, "the credentials were not put back");
  for (const port of ports) await waitFor(() => portFree(port), 15_000, `port ${port} to be free after Stop`);
});

await test("servers", `${o.runtime} Buckets tab: new bucket, upload into a folder, list, download, delete object and bucket`, async () => {
  if (!installed[o.runtime]?.length) return `${o.runtime} is not installed`;
  const { id, runtime } = o;
  if ((await page.invoke("server_status", { id })).state === "Running") return `${runtime} is already running`;
  const other = OBJSTORES.find((x) => x.id !== id);
  if ((await page.invoke("server_status", { id: other.id })).state === "Running") return `${other.runtime} is running: its ports could be in the way`;
  const creds = await page.invoke("objstore_credentials", { runtime });
  const stopped = await page.invoke("objstore_buckets", { runtime }).then(() => null, (e) => e.message);
  check(stopped?.includes(`Start ${runtime}`), `the bucket list worked while stopped: ${stopped}`);
  const started = await page.invoke("start_server", { id }).then(() => null, (e) => e.message);
  if (started?.includes("is used by")) return started;
  check(!started, `start failed: ${started}`);
  const bucket = `e2e-bucket-${Date.now()}`;
  const name = "e2e report ü+1.txt";
  const content = "essenv e2e ".repeat(30_000);
  const src = path.join(TMP, name);
  writeFileSync(src, content);
  try {
    const port = (await page.invoke("server_status", { id })).ports[0];
    await waitFor(async () => (await s3(port, "GET", "/", creds).catch(() => null))?.status === 200, 60_000, `${runtime}'s S3 API`);
    const bad = await page.invoke("objstore_create_bucket", { runtime, bucket: "E2E_Bad" }).then(() => null, (e) => e.message);
    check(bad?.includes("A bucket name is"), `a bad bucket name was not refused: ${bad}`);
    await page.invoke("objstore_create_bucket", { runtime, bucket });
    check((await page.invoke("objstore_buckets", { runtime })).some((b) => b.name === bucket), "the new bucket is not listed");
    check((await s3(port, "GET", "/", creds)).text.includes(`<Name>${bucket}</Name>`), "the new bucket is not in S3's own list");

    await page.runTask("objstore_upload", { runtime, bucket, prefix: "", path: src }, 60_000);
    await page.runTask("objstore_upload", { runtime, bucket, prefix: "docs/", path: src }, 60_000);
    const root = await page.invoke("objstore_objects", { runtime, bucket, prefix: "" });
    check(root.objects[0]?.key === "docs/" && root.objects[0].folder && root.objects.some((o) => o.key === name && o.size === content.length), `root: ${JSON.stringify(root)}`);
    const docs = await page.invoke("objstore_objects", { runtime, bucket, prefix: "docs/" });
    check(docs.objects.length === 1 && docs.objects[0].key === `docs/${name}` && !docs.truncated, `docs/: ${JSON.stringify(docs)}`);
    // Read back with the test's own S3 client (its own signing).
    const back = await s3(port, "GET", `/${bucket}/docs/${name}`, creds);
    check(back.status === 200 && back.text === content, `the uploaded object read back: ${back.status}, ${back.text.length} bytes`);

    const dest = path.join(TMP, "e2e-download.txt");
    writeFileSync(dest, "an older file");
    await page.runTask("objstore_download", { runtime, bucket, key: `docs/${name}`, path: dest }, 60_000);
    check(readFileSync(dest, "utf8") === content, "the downloaded file differs from the upload");
    check(!existsSync(dest + ".part"), "the download left its .part file");
    for (const [cmd, args, reason] of [
      ["objstore_objects", { runtime, bucket, prefix: "docs" }, "Not a folder"],
      ["objstore_delete_object", { runtime, bucket, key: "../x" }, "Not an object name"],
      ["objstore_upload", { runtime, bucket, prefix: "", path: TMP }, "Not a file"],
      ["objstore_download", { runtime, bucket, key: name, path: path.join(TMP, "e2e-missing-folder", "x.txt") }, "Cannot save"],
    ]) {
      const err = await page.invoke(cmd, args).then(() => null, (e) => e.message);
      check(err?.includes(reason), `${cmd} ${JSON.stringify(args)} was not refused with "${reason}": ${err}`);
    }

    // The tab lists the bucket and, opened, its folder and file.
    await page.eval(`[...document.querySelectorAll("nav button")].find(b => b.textContent.trim() === ${JSON.stringify(runtime)}).click()`);
    await sleep(500);
    await page.eval(`(() => { const t = [...document.querySelectorAll("[role=tab]")].find(t => t.textContent.trim() === "Buckets"); t.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 })); t.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 })); })()`);
    await waitFor(() => page.eval(`[...document.querySelectorAll("main td")].some(td => td.textContent.trim() === ${JSON.stringify(bucket)})`), 8_000, "the bucket in the Buckets table");
    await page.eval(`[...document.querySelectorAll("main td")].find(td => td.textContent.trim() === ${JSON.stringify(bucket)}).click()`);
    await waitFor(() => page.eval(`(() => { const t = [...document.querySelectorAll("main td")].map(td => td.textContent.trim()); return t.includes("docs/") && t.includes(${JSON.stringify(name)}); })()`), 8_000, "the folder and file in the objects table");

    await page.invoke("objstore_delete_object", { runtime, bucket, key: name });
    check(!(await page.invoke("objstore_objects", { runtime, bucket, prefix: "" })).objects.some((o) => o.key === name), "the deleted object is still listed");
    const wrong = await page.invoke("objstore_delete_bucket", { runtime, bucket, typed: "e2e-wrong" }).then(() => null, (e) => e.message);
    check(wrong?.includes(`Type ${bucket}`), `a wrong typed name was not refused: ${wrong}`);
    // Not empty (docs/...): its objects go first.
    await page.runTask("objstore_delete_bucket", { runtime, bucket, typed: bucket }, 60_000);
    check(!(await page.invoke("objstore_buckets", { runtime })).some((b) => b.name === bucket), "the deleted bucket is still listed");

    // A bucket that keeps old versions: every version and delete marker goes, then the bucket.
    await page.invoke("objstore_create_bucket", { runtime, bucket });
    const on = await s3(port, "PUT", `/${bucket}`, { ...creds, query: { versioning: "" }, body: `<VersioningConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Status>Enabled</Status></VersioningConfiguration>` });
    check(on.status === 200, `turning versioning on: ${on.status} ${on.text}`);
    for (let i = 0; i < 2; i++) await page.runTask("objstore_upload", { runtime, bucket, prefix: "docs/", path: src }, 60_000);
    await page.invoke("objstore_delete_object", { runtime, bucket, key: `docs/${name}` });
    const versions = (await s3(port, "GET", `/${bucket}`, { ...creds, query: { versions: "" } })).text;
    check(versions.split("<VersionId>").length === 4, `not two versions and a delete marker: ${versions}`);
    await page.runTask("objstore_delete_bucket", { runtime, bucket, typed: bucket }, 60_000);
    check(!(await page.invoke("objstore_buckets", { runtime })).some((b) => b.name === bucket), "the deleted versioned bucket is still listed");
  } finally {
    if ((await page.invoke("objstore_buckets", { runtime }).catch(() => [])).some((b) => b.name === bucket)) {
      await page.runTask("objstore_delete_bucket", { runtime, bucket, typed: bucket }, 60_000).catch(() => {});
    }
    await page.invoke("stop_server", { id });
  }
});
}

await test("servers", "Meilisearch refuses a bad config.toml, starts, indexes and finds with a typo, measures, logs, guards with a master key and stops", async () => {
  if (!installed.Meilisearch?.length) return "Meilisearch is not installed";
  const id = "meilisearch";
  if ((await page.invoke("server_status", { id })).state === "Running") return "Meilisearch is already running";
  const conf = await page.invoke("server_config", { id });
  const err = await page.invoke("save_server_config", { id, text: conf.text + "\nbogus_option_e2e = 1\n" }).then(() => null, (e) => e.message);
  if (!err) await page.invoke("save_server_config", { id, text: conf.text }).catch(() => {});
  check(err?.includes("bogus_option_e2e"), `a broken config.toml was not refused with Meilisearch's reason: ${err}`);
  check((await page.invoke("server_config", { id })).text === conf.text, "the broken config.toml changed the file");
  const hadKey = (await page.invoke("meilisearch_status")).master_key;
  if (hadKey) return "Meilisearch has a master key: left alone";

  const started = await page.invoke("start_server", { id }).then(() => null, (e) => e.message);
  if (started?.includes("is used by")) return started;
  check(!started, `start failed: ${started}`);
  let port;
  const index = "e2e_movies";
  try {
    port = (await page.invoke("server_status", { id })).ports[0];
    const health = await whenUp(() => meili(port, "GET", "/health"), 10_000);
    check(health.json?.status === "available", `health: ${JSON.stringify(health)}`);
    const v = (await meili(port, "GET", "/version")).json.pkgVersion;
    check(v === installed.Meilisearch[0] || installed.Meilisearch.includes(v), `Meilisearch says ${v}`);
    const home = await fetch(`http://127.0.0.1:${port}/`);
    check(home.status === 200 && (await home.text()).includes("<html"), "no dashboard at /");

    const add = await meili(port, "POST", `/indexes/${index}/documents?primaryKey=id`, [
      { id: 1, title: "Interstellar", year: 2014 },
      { id: 2, title: "Inception", year: 2010 },
      { id: 3, title: "Arrival", year: 2016 },
    ]);
    check(add.status === 202, `adding documents: ${JSON.stringify(add)}`);
    const task = await meiliTask(port, add.json.taskUid);
    check(task.status === "succeeded", `indexing: ${JSON.stringify(task.error)}`);
    const found = (await meili(port, "POST", `/indexes/${index}/search`, { q: "intrstellar" })).json;
    check(found.hits?.[0]?.title === "Interstellar", `a typo did not find the document: ${JSON.stringify(found.hits)}`);

    const snap = await waitFor(async () => {
      const s = await page.invoke("server_stats", { id });
      return s.history.length >= 2 && s.ports.includes(port) ? s : null;
    }, 15_000, "stats samples with Meilisearch's port");
    check(snap.history.at(-1).memory > 0, `stats: ${JSON.stringify(snap.history.at(-1))}`);
    check((await page.invoke("database_disk", { id })).at(-1)?.bytes > 0, "no disk size for Meilisearch's data");
    const logs = await page.invoke("server_logs", { id });
    check(logs.some((f) => f.lines.some((l) => l.includes(`listening on: 127.0.0.1:${port}`))), "Meilisearch's start is not in its log");

    // Master key: set (restarts it), requests without it refused, with it allowed; then removed.
    const key = `e2e-master-key-${Date.now()}`;
    try {
      await page.invoke("meilisearch_set_master_key", { key });
      await whenUp(() => meili(port, "GET", "/health"), 10_000);
      check((await meili(port, "GET", "/indexes")).status === 401, "a request without the master key was allowed");
      check((await meili(port, "GET", "/indexes", undefined, key)).status === 200, "the master key was refused");
    } finally {
      await page.invoke("meilisearch_set_master_key", { key: null });
    }
    await whenUp(() => meili(port, "GET", "/health"), 10_000);
    check((await meili(port, "GET", "/indexes")).status === 200, "still guarded after the key was removed");
  } finally {
    if (port) {
      const del = await meili(port, "DELETE", `/indexes/${index}`).catch(() => null);
      if (del?.json?.taskUid !== undefined) await meiliTask(port, del.json.taskUid).catch(() => {});
    }
    await page.invoke("stop_server", { id });
  }
  check((await page.invoke("server_status", { id })).state === "Stopped", "Meilisearch is not stopped");
  check(countProcesses("meilisearch.exe") === 0, "meilisearch.exe still runs after Stop");
  await waitFor(() => portFree(port), 10_000, `port ${port} to be free after Stop`);
});

await test("servers", "Meilisearch Indexes tab: indexes with counts, documents, search, delete by typed name, a dump", async () => {
  if (!installed.Meilisearch?.length) return "Meilisearch is not installed";
  const id = "meilisearch";
  if ((await page.invoke("server_status", { id })).state === "Running") return "Meilisearch is already running";
  if ((await page.invoke("meilisearch_status")).master_key) return "Meilisearch has a master key: left alone";
  const stopped = await page.invoke("meilisearch_indexes").then(() => null, (e) => e.message);
  check(stopped?.includes("not running"), `the Indexes tab read a stopped Meilisearch: ${stopped}`);
  await page.invoke("start_server", { id });
  const index = "e2e_books";
  const dumpsBefore = new Set(existsSync(path.join(dataDir, "servers", "meilisearch", "dumps")) ? readdirSync(path.join(dataDir, "servers", "meilisearch", "dumps")) : []);
  let port;
  try {
    port = (await page.invoke("server_status", { id })).ports[0];
    await whenUp(() => meili(port, "GET", "/health"), 10_000);
    const add = await meili(port, "POST", `/indexes/${index}/documents?primaryKey=isbn`, [
      { isbn: "1", title: "The Left Hand of Darkness", author: "Ursula K. Le Guin" },
      { isbn: "2", title: "Dune", author: "Frank Herbert" },
      { isbn: "3", title: "Neuromancer", author: "William Gibson" },
    ]);
    check((await meiliTask(port, add.json.taskUid)).status === "succeeded", "indexing the books failed");

    const list = await page.invoke("meilisearch_indexes");
    const books = list.find((i) => i.uid === index);
    check(books?.documents === 3 && books.primary_key === "isbn", `index in the list: ${JSON.stringify(books)}`);
    const all = await page.invoke("meilisearch_documents", { index, query: "" });
    check(all.total === 3 && all.documents.length === 3 && JSON.parse(all.documents[0]).isbn, `documents: ${all.total} ${all.documents.length}`);
    const hit = await page.invoke("meilisearch_documents", { index, query: "nuromancer" });
    check(hit.documents.length >= 1 && JSON.parse(hit.documents[0]).title === "Neuromancer", `search with a typo: ${JSON.stringify(hit.documents)}`);
    const bad = await page.invoke("meilisearch_documents", { index: "../x", query: "" }).then(() => null, (e) => e.message);
    check(bad?.includes("Not an index name"), `a bad index name was not refused: ${bad}`);

    // The tab lists it.
    await page.eval(`[...document.querySelectorAll("nav button")].find(b => b.textContent.trim() === "Meilisearch").click()`);
    await sleep(500);
    await page.eval(`(() => { const t = [...document.querySelectorAll("[role=tab]")].find(t => t.textContent.trim() === "Indexes"); t.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 })); t.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 })); })()`);
    await waitFor(() => page.eval(`[...document.querySelectorAll("main td")].some(td => td.textContent.includes(${JSON.stringify(index)}))`), 8_000, "the index in the Indexes table");

    await page.runTask("meilisearch_create_dump", {}, 120_000);
    const dumps = readdirSync(path.join(dataDir, "servers", "meilisearch", "dumps")).filter((f) => !dumpsBefore.has(f));
    check(dumps.length === 1 && dumps[0].endsWith(".dump"), `dump files made: ${dumps}`);
    for (const f of dumps) rmSync(path.join(dataDir, "servers", "meilisearch", "dumps", f), { force: true });

    const wrong = await page.invoke("meilisearch_delete_index", { index, typed: "e2e_other" }).then(() => null, (e) => e.message);
    check(wrong, "delete accepted the wrong name");
    await page.invoke("meilisearch_delete_index", { index, typed: index });
    check(!(await page.invoke("meilisearch_indexes")).some((i) => i.uid === index), "the index is still listed after Delete");
  } finally {
    if (port) {
      const del = await meili(port, "DELETE", `/indexes/${index}`).catch(() => null);
      if (del?.json?.taskUid !== undefined) await meiliTask(port, del.json.taskUid).catch(() => {});
    }
    await page.invoke("stop_server", { id });
  }
});


/** Install a small package, see it listed, remove it, see it gone. */
async function packageRoundTrip(manager, version, pkg) {
  const names = async () => (await page.invoke("list_global_packages", { manager, version })).map((p) => p.name.toLowerCase());
  if ((await names()).includes(pkg)) return `${pkg} is already installed: left alone`;
  await page.runTask("global_packages_task", { manager, version, action: "Install", packages: [pkg] }, 300_000);
  try {
    check((await names()).includes(pkg), `${pkg} not listed after install`);
  } finally {
    await page.runTask("global_packages_task", { manager, version, action: "Remove", packages: [pkg] }, 300_000);
  }
  check(!(await names()).includes(pkg), `${pkg} still listed after remove`);
}

await test("packages", "npm: install, list and remove a global package", async () =>
  skipIfMissing("Node") ?? packageRoundTrip("Npm", pick("Node"), "is-number"));

await test("packages", "pip: install, list and remove a package", async () =>
  skipIfMissing("Python") ?? packageRoundTrip("Pip", pick("Python"), "six"));

await test("packages", "dart pub: activate, list and deactivate a global package", async () =>
  skipIfMissing("Flutter") ?? packageRoundTrip("Pub", pick("Flutter"), "path"));

await test("packages", "composer: require, list and remove a global package", async () => {
  if (skipIfMissing("Php")) return skipIfMissing("Php");
  if (!(await page.invoke("composer_status")).installed) return "Composer is not installed";
  return packageRoundTrip("Composer", pick("Php"), "psr/log");
});

await test("packages", "uv tool: install, list and remove a tool", async () => {
  if (!(await page.invoke("uv_status")).version) return "uv is not installed";
  return packageRoundTrip("UvTool", null, "pycowsay");
});

await test("packages", "the package box: a suggestion under the mouse is not picked, arrow keys pick one, typing on drops it", async () => {
  if (skipIfMissing("Node")) return skipIfMissing("Node");
  const picked = () => page.eval(`document.querySelectorAll("main [role=option][aria-selected=true]").length`);
  const boxCenter = (selector) => page.eval(`(() => { const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
  await page.send("Emulation.setFocusEmulationEnabled", { enabled: true });
  try {
    await openPage("Node.js", "Global packages");
    await waitFor(() => page.eval(`!!document.querySelector("main input[role=combobox]")`), 5_000, "the package box");
    await page.eval(`document.querySelector("main input[role=combobox]").focus()`);
    await page.send("Input.insertText", { text: "is-numbe" });
    await waitFor(() => page.eval(`document.querySelectorAll("main [role=option]").length > 1`), 15_000, "suggestions");
    await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", ...(await boxCenter("main [role=option]")) });
    await sleep(200);
    check((await picked()) === 0, "the suggestion under the mouse was picked: Enter would install it");
    await pressKey("ArrowDown", "ArrowDown", 40);
    check((await picked()) === 1, "the down arrow did not pick a suggestion");
    await page.send("Input.insertText", { text: "r" });
    await sleep(50);
    check((await picked()) === 0, "the old suggestion is still picked after typing on");
  } finally {
    await pressKey("Escape", "Escape", 27);
    await page.send("Emulation.setFocusEmulationEnabled", { enabled: false });
  }
});

// ------------------------------------------------------------------ databases

/**
 * A database server: a bad config refused, start, an e2e_* database and user made and dropped,
 * Stats (CPU, RAM, disk), its error log, a clean Stop that frees the port. Never touches the
 * user's databases or the root password.
 */
/**
 * Export / import round trip through Essenv only: a .sql file makes a table with a row in `db`,
 * Export writes it out, Import loads that dump into a second database; a broken file is refused.
 */
async function exportImport(id, db) {
  const dir = mkdtempSync(path.join(os.tmpdir(), "essenv-e2e-dump-"));
  const copy = `${db}_copy`;
  try {
    const seed = path.join(dir, "seed.sql");
    writeFileSync(seed, "CREATE TABLE e2e_items (id INT PRIMARY KEY, name VARCHAR(20));\nINSERT INTO e2e_items VALUES (1, 'héllo e2e');\n");
    await page.runTask("database_import", { id, name: db, path: seed }, 60_000);
    check((await page.invoke("database_list", { id })).find((d) => d.name === db)?.tables === 1, "the imported table is not there");
    const dump = path.join(dir, `${db}.sql`);
    await page.runTask("database_export", { id, name: db, path: dump }, 60_000);
    const text = readFileSync(dump, "utf8");
    check(text.includes("e2e_items") && text.includes("héllo e2e"), "the dump misses the table or its row");
    check(!existsSync(`${dump}.part`), "the export left its .part file");
    await page.invoke("database_create", { id, name: copy });
    await page.runTask("database_import", { id, name: copy, path: dump }, 60_000);
    check((await page.invoke("database_list", { id })).find((d) => d.name === copy)?.tables === 1, "the dump did not load into another database");
    // Loading it again replaces its tables (the dump drops them first).
    await page.runTask("database_import", { id, name: copy, path: dump }, 60_000);
    check((await page.invoke("database_list", { id })).find((d) => d.name === copy)?.tables === 1, "the dump did not load again over its own tables");
    const broken = path.join(dir, "broken.sql");
    writeFileSync(broken, "CREATE TABLE ok_first (id INT);\nTHIS IS NOT SQL;\n");
    const err = await page.runTask("database_import", { id, name: copy, path: broken }, 60_000).then(() => null, (e) => e.message);
    check(err && /syntax|error/i.test(err), `a broken .sql file was imported: ${err}`);
  } finally {
    await page.invoke("database_drop", { id, name: copy }).catch(() => {});
    rmSync(dir, { recursive: true, force: true });
  }
}

/**
 * Log in as `user` with the server's own client, outside Essenv, and write (`write`) or read back
 * (`read`) one row in `db`. The password travels in the environment. Returns what it read, or
 * throws with the client's error.
 */
async function asUser(id, rt, db, user, password, op) {
  const SQL = {
    write: "CREATE TABLE e2e_rows (id INT PRIMARY KEY, name VARCHAR(20)); INSERT INTO e2e_rows VALUES (1, 'e2e row');",
    read: "SELECT name FROM e2e_rows WHERE id = 1;",
    existing: "SELECT count(*) FROM e2e_items;",
    alter: "ALTER TABLE e2e_rows ADD COLUMN e2e_more INT;",
  };
  const { port } = await page.invoke("database_info", { id });
  const { version } = await page.invoke("server_status", { id });
  const bin = path.join(await page.invoke("install_dir", { runtime: rt, version }), "bin");
  const env = { ...process.env, MYSQL_PWD: undefined, PGPASSWORD: undefined, ESSENV_E2E_PW: password };
  let exe, args;
  if (rt === "PostgreSQL") {
    exe = path.join(bin, "psql.exe");
    args = ["-h", "127.0.0.1", "-p", String(port), "-U", user, "-d", db, "-w", "-tA", "-v", "ON_ERROR_STOP=1", "-c", SQL[op]];
    env.PGPASSWORD = password;
    env.PGPASSFILE = path.join(os.tmpdir(), "essenv-e2e-no-passfile");
  } else if (rt === "MongoDB") {
    const work = op === "write" ? `x.e2e_rows.insertOne({ _id: 1, name: "e2e row" }); print("ok")` : `print(x.e2e_rows.findOne({ _id: 1 }).name)`;
    exe = path.join(process.env.LOCALAPPDATA, "Essenv", "tools", "mongosh", "bin", "mongosh.exe");
    args = ["--norc", "--quiet", `mongodb://127.0.0.1:${port}/${db}?directConnection=true&serverSelectionTimeoutMS=5000`, "--eval",
      `db.getSiblingDB("admin").auth(${JSON.stringify(user)}, process.env.ESSENV_E2E_PW); const x = db.getSiblingDB(${JSON.stringify(db)}); ${work}`];
    env.MONGOSH_NO_UPDATE_CHECK = "1";
    env.DO_NOT_TRACK = "1";
  } else {
    exe = path.join(bin, rt === "MySQL" ? "mysql.exe" : "mariadb.exe");
    args = ["--no-defaults", "--host=127.0.0.1", `--port=${port}`, `--user=${user}`, "-N", "-B", "-e", SQL[op], db];
    env.MYSQL_PWD = password;
  }
  for (const k of Object.keys(env)) if (env[k] === undefined) delete env[k];
  const r = spawnSync(exe, args, { env, encoding: "utf8", windowsHide: true, timeout: 30_000 });
  if (r.status !== 0) throw new Error((r.stderr || r.stdout || `exit ${r.status}`).trim().split("\n").at(-1));
  return r.stdout.trim().split("\n").at(-1).trim();
}

async function databaseLifecycle(id, rt, badConfig, shutdown = /Shutdown complete/i) {
  if (!installed[rt]?.length) return `no ${rt} version installed`;
  if ((await page.invoke("server_status", { id })).state === "Running") return `${rt} is already running`;
  const conf = await page.invoke("server_config", { id });
  const err = await page.invoke("save_server_config", { id, text: badConfig }).then(() => null, (e) => e.message);
  // Never leave a broken config behind, even when the check let it through.
  if (!err) await page.invoke("save_server_config", { id, text: conf.text }).catch(() => {});
  check(err, "a broken config was saved");
  check((await page.invoke("server_config", { id })).text === conf.text, "the broken config changed the file");
  const { port } = await page.invoke("database_info", { id });
  check(await portFree(port), `port ${port} is taken`);
  const db = `e2e_db_${Date.now() % 100000}`;
  const user = `e2e_user_${Date.now() % 100000}`;
  await page.invoke("start_server", { id });
  try {
    const list = await waitFor(() => page.invoke("database_list", { id }).catch(() => null), 20_000, `${rt} to take connections`);
    check(list.some((d) => d.system), "no system databases listed");
    await page.invoke("database_create", { id, name: db });
    check((await page.invoke("database_list", { id })).some((d) => d.name === db && !d.system), `${db} not listed`);
    const bad = await page.invoke("database_create", { id, name: "e2e; drop" }).then(() => null, (e) => e.message);
    check(bad, "a bad database name was accepted");
    if (rt !== "MongoDB") await exportImport(id, db);
    const first = "e2e 'pw' \\ ok";
    await page.invoke("database_user_create", { id, name: user, password: first, databases: [db] });
    // All rights: also on a table that was there before the user (the import made it).
    if (rt !== "MongoDB") check((await asUser(id, rt, db, user, first, "existing")) === "1", "the user cannot use a table that was there before it");
    const u = (await page.invoke("database_users", { id })).find((x) => x.name === user);
    check(u && u.databases.includes(db) && !u.builtin, `user: ${JSON.stringify(u)}`);
    // The user really logs in with the server's own client and works in its database.
    check((await asUser(id, rt, db, user, first, "write")) !== undefined, "the user could not write");
    // Its own table is still its own after an export is loaded again over it.
    if (rt !== "MongoDB") {
      const dir = mkdtempSync(path.join(os.tmpdir(), "essenv-e2e-again-"));
      try {
        const dump = path.join(dir, "again.sql");
        await page.runTask("database_export", { id, name: db, path: dump }, 60_000);
        await page.runTask("database_import", { id, name: db, path: dump }, 60_000);
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
      check((await asUser(id, rt, db, user, first, "existing")) === "1", "the user cannot use the re-imported table");
      await asUser(id, rt, db, user, first, "alter");
    }
    await page.invoke("database_user_password", { id, name: user, host: u.host, password: "another" });
    const row = await asUser(id, rt, db, user, "another", "read");
    check(row === "e2e row", `the user read ${JSON.stringify(row)} with the new password`);
    const old = await asUser(id, rt, db, user, first, "read").then(() => null, (e) => e.message);
    check(old, "the old password still logs in after the change");
    await page.invoke("database_user_drop", { id, name: user, host: u.host });
    const gone = await asUser(id, rt, db, user, "another", "read").then(() => null, (e) => e.message);
    check(gone, "a dropped user still logs in");
    await page.invoke("database_drop", { id, name: db });
    check(!(await page.invoke("database_list", { id })).some((d) => d.name === db), `${db} still listed after drop`);
    const snap = await waitFor(async () => {
      const s = await page.invoke("server_stats", { id });
      return s.history.length >= 2 ? s : null;
    }, 15_000, "stats samples");
    const last = snap.history.at(-1);
    check(last.memory > 0 && typeof last.cpu === "number" && snap.pids.length > 0, `stats: ${JSON.stringify(last)}`);
    check(snap.ports.includes(port), `Stats ports ${snap.ports} miss ${port}`);
    const disk = await page.invoke("database_disk", { id });
    check(disk.at(-1)?.bytes > 1024 * 1024, `disk: ${JSON.stringify(disk.at(-1))}`);
    const logs = await page.invoke("server_logs", { id });
    check(logs[0].lines.length > 0, "the error log is empty");
  } finally {
    await page.invoke("database_user_drop", { id, name: user, host: "%" }).catch(() => {});
    await page.invoke("database_drop", { id, name: db }).catch(() => {});
    await page.invoke("stop_server", { id });
  }
  check((await page.invoke("server_status", { id })).state === "Stopped", "not stopped");
  await waitFor(() => portFree(port), 10_000, `port ${port} to be free after Stop`);
  // A clean stop: the server's own shutdown, not a kill (it logs that it shut down).
  const end = (await page.invoke("server_logs", { id }))[0].lines.slice(-6).join("\n");
  check(shutdown.test(end), `no clean shutdown in the error log:\n${end}`);
}

await test("databases", "MariaDB starts, makes and drops a database and a user who logs in and writes and reads a row, exports and imports a .sql file, measures CPU / RAM / disk, refuses a bad my.ini and stops cleanly", () =>
  databaseLifecycle("mariadb", "MariaDB", "[mysqld]\nnot_a_real_option_e2e=1\n"));

await test("databases", "MySQL starts, makes and drops a database and a user who logs in and writes and reads a row, exports and imports a .sql file, measures CPU / RAM / disk, refuses a bad my.ini and stops cleanly", () =>
  databaseLifecycle("mysql", "MySQL", "[mysqld]\nnot_a_real_option_e2e=1\n"));

await test("databases", "PostgreSQL starts, makes and drops a database and a user who logs in and writes and reads a row, exports and imports a .sql file, measures CPU / RAM / disk, refuses a bad postgresql.conf and stops cleanly", () =>
  databaseLifecycle("postgresql", "PostgreSQL", "port = 5432\nnot_a_real_option_e2e = 1\n", /database system is shut down/));

await test("databases", "MongoDB starts, makes and drops a database and a user who logs in and writes and reads a row, measures CPU / RAM / disk, refuses a bad mongod.cfg and stops cleanly", () =>
  databaseLifecycle("mongodb", "MongoDB", "net:\n  port: 27017\nnot_a_real_option_e2e: 1\n", /mongod shutdown complete/));

await test("databases", "pgAdmin opens with its key on 127.0.0.1, refuses without it, and stops with PostgreSQL", async () => {
  if (!installed.PostgreSQL?.length) return "no PostgreSQL version installed";
  if (!(await page.invoke("pgadmin_status"))) return "pgAdmin is not installed (its button on the Databases tab)";
  if ((await page.invoke("server_status", { id: "postgresql" })).state === "Running") return "PostgreSQL is already running";
  await page.invoke("start_server", { id: "postgresql" });
  let url;
  try {
    await waitFor(() => page.invoke("database_list", { id: "postgresql" }).catch(() => null), 20_000, "PostgreSQL to take connections");
    url = await page.invoke("pgadmin_open");
    const m = url.match(/^http:\/\/127\.0\.0\.1:(\d+)\/\?key=([0-9a-f]{32})$/);
    check(m, `url: ${url}`);
    // Like a browser: the key sets pgAdmin's cookie and redirects; the cookie opens its pages.
    const first = await fetch(url, { redirect: "manual" });
    const cookie = (first.headers.get("set-cookie") ?? "").split(";")[0];
    check(first.status < 400 && cookie.startsWith("PGADMIN_INT_KEY="), `the key did not set pgAdmin's cookie (${first.status})`);
    const app = await fetch(new URL(first.headers.get("location") ?? "/browser/", url), { headers: { cookie } });
    check(app.status === 200 && (await app.text()).includes("pgAdmin"), `pgAdmin's page with the cookie: ${app.status}`);
    // Its web app is there (a broken PyPI release shipped without it and never got past "Loading").
    const bundle = await fetch(new URL("/static/js/generated/app.bundle.js", url), { headers: { cookie } });
    check(bundle.status === 200, `pgAdmin's web app: ${bundle.status}`);
    check((await fetch(`http://127.0.0.1:${m[1]}/browser/`)).status === 401, "pgAdmin answered without its key");
    check((await page.invoke("pgadmin_open")) === url, "a second Open started another pgAdmin");
    // pgAdmin connects with this file instead of asking for postgres's password.
    const pgPort = (await page.invoke("server_status", { id: "postgresql" })).ports[0];
    const passfile = path.join(process.env.LOCALAPPDATA, "Essenv", "tools", "pgadmin4", "pgpass.conf");
    check(readFileSync(passfile, "utf8").startsWith(`127.0.0.1:${pgPort}:*:postgres:`), `pgAdmin's passfile is not for port ${pgPort}`);
  } finally {
    await page.invoke("stop_server", { id: "postgresql" });
  }
  check((await page.invoke("server_status", { id: "pgadmin@postgresql" })).state === "Stopped", "pgAdmin still runs after PostgreSQL stopped");
  check(await fetch(url).then(() => false, () => true), "pgAdmin still answers after PostgreSQL stopped");
});

await test("databases", "phpMyAdmin opens logged in to MariaDB, is reused, and stops with MariaDB", async () => {
  if (!installed.MariaDB?.length) return "no MariaDB version installed";
  if (!(await page.invoke("phpmyadmin_status"))) return "phpMyAdmin is not installed (its button on the Databases tab)";
  if ((await page.invoke("server_status", { id: "mariadb" })).state === "Running") return "MariaDB is already running";
  const closed = await page.invoke("phpmyadmin_open", { id: "mariadb" }).then(() => null, (e) => e.message);
  check(closed && /not running/.test(closed), `opened while MariaDB was stopped: ${closed}`);
  await page.invoke("start_server", { id: "mariadb" });
  let url;
  try {
    await waitFor(() => page.invoke("database_list", { id: "mariadb" }).catch(() => null), 20_000, "MariaDB to take connections");
    url = await page.invoke("phpmyadmin_open", { id: "mariadb" });
    check(/^http:\/\/127\.0\.0\.1:\d+\/$/.test(url), `url: ${url}`);
    const html = await (await fetch(url)).text();
    check(html.includes("information_schema"), "phpMyAdmin did not log in (no database list on its page)");
    check((await page.invoke("phpmyadmin_open", { id: "mariadb" })) === url, "a second Open started another phpMyAdmin");
  } finally {
    await page.invoke("stop_server", { id: "mariadb" });
  }
  check((await page.invoke("server_status", { id: "phpmyadmin@mariadb" })).state === "Stopped", "phpMyAdmin still runs after MariaDB stopped");
  check(await fetch(url).then(() => false, () => true), "phpMyAdmin still answers after MariaDB stopped");
});

// ------------------------------------------------------------------ wsl

const wslStatus = wanted("wsl") ? await page.invoke("wsl_status") : null;
const wslExe = (...args) => spawnSync("wsl.exe", args, { encoding: "utf8", env: { ...process.env, WSL_UTF8: "1" } });

await test("wsl", "the WSL page shows its tabs and every distribution with who made it", async () => {
  if (!wslStatus.installed) return "WSL is not installed";
  check(wslStatus.versions.some(([k]) => /WSL/i.test(k)), `no WSL version in ${JSON.stringify(wslStatus.versions)}`);
  await page.eval(`[...document.querySelectorAll("nav button")].find(b => b.textContent.trim() === "WSL").click()`);
  await waitFor(() => page.eval(`[...document.querySelectorAll("[role=tab]")].map(t => t.textContent.trim()).join("|") === "Distributions|Stats|wsl|.wslconfig"`), 5_000, "the WSL tabs");
  const distros = await page.invoke("wsl_distros");
  const listed = wslExe("--list", "--quiet").stdout.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
  for (const name of listed) check(distros.some((d) => d.name === name), `${name} is missing from the list`);
  for (const d of distros.filter((d) => d.name.startsWith("docker-desktop"))) check(d.owner === "App", `${d.name} is not marked as Docker Desktop's`);
  const err = await page.invoke("wsl_start", { name: "e2e-no-such-distro" }).then(() => null, (e) => e.message);
  check(err?.includes("no WSL distribution"), `an unknown distribution was not refused: ${err}`);
});

await test("wsl", ".wslconfig: a setting is written to [wsl2], a bad value is refused, the file comes back", async () => {
  if (!wslStatus.installed) return "WSL is not installed";
  const before = (await page.invoke("wsl_read_config")).text;
  try {
    await page.invoke("wsl_set_setting", { key: "memory", value: "6GB" });
    check((await page.invoke("wsl_settings")).memory === "6GB", "memory was not set");
    check(/\[wsl2\][^[]*memory=6GB/.test((await page.invoke("wsl_read_config")).text), "memory is not in [wsl2]");
    for (const [key, value] of [["memory", "6"], ["processors", "999"], ["networkingMode", "bridged"], ["kernel", "x"]]) {
      const err = await page.invoke("wsl_set_setting", { key, value }).then(() => null, (e) => e.message);
      check(err, `${key}=${value} was accepted`);
    }
  } finally {
    await page.invoke("wsl_write_config", { text: before });
  }
  check((await page.invoke("wsl_read_config")).text === before, ".wslconfig is not back to how it was");
});

await test("wsl", "a distribution starts, stays up, shows in Stats, stops and is removed only by its typed name", async () => {
  if (!wslStatus.installed) return "WSL is not installed";
  if (!DOWNLOADS) return "needs --downloads (Alpine minirootfs, 3.7 MB)";
  const name = "e2e-alpine";
  const base = "https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/x86_64/";
  const yaml = await (await fetch(base + "latest-releases.yaml")).text();
  const entry = yaml.split("-\n").find((b) => b.includes("flavor: alpine-minirootfs"));
  const file = entry.match(/file: (\S+)/)[1];
  const sha = entry.match(/sha256: (\S+)/)[1];
  const tar = Buffer.from(await (await fetch(base + file)).arrayBuffer());
  check(createHash("sha256").update(tar).digest("hex") === sha, "the Alpine download does not match its sha256");
  const tarPath = path.join(TMP, file);
  writeFileSync(tarPath, tar);
  const folder = path.join(TMP, "wsl-e2e-alpine");
  mkdirSync(folder, { recursive: true });
  const imp = wslExe("--import", name, folder, tarPath, "--version", "2");
  check(imp.status === 0, `wsl --import failed: ${imp.stdout}${imp.stderr}`);
  const find = async () => (await page.invoke("wsl_distros")).find((d) => d.name === name);
  try {
    const d = await find();
    check(d && !d.running && d.owner === "User" && d.version === 2 && d.disk_bytes > 0, `imported distribution: ${JSON.stringify(d)}`);
    await page.invoke("wsl_watch_stats", { on: true });
    await page.invoke("wsl_start", { name });
    // WSL stops an idle distribution after about 8 s; Essenv keeps it up.
    await sleep(12_000);
    check((await find()).running, "the distribution stopped by itself after Start");
    const snap = await waitFor(async () => {
      const s = await page.invoke("server_stats", { id: "wsl" });
      return s.running && s.history.at(-1)?.memory > 0 ? s : null;
    }, 10_000, "Stats to measure the WSL VM");
    check(snap.started, "the WSL VM has no start time");
    await page.invoke("wsl_stop", { name });
    check(!(await find()).running, "the distribution is still running after Stop");
    const err = await page.invoke("wsl_remove", { name, typed: "e2e-alpin" }).then(() => null, (e) => e.message);
    check(err && (await find()), "a wrong typed name removed the distribution");
    await page.invoke("wsl_remove", { name, typed: name });
    check(!(await find()), "the distribution is still there after Remove");
  } finally {
    await page.invoke("wsl_watch_stats", { on: false });
    if (wslExe("--list", "--quiet").stdout.split(/\r?\n/).some((l) => l.trim() === name)) wslExe("--unregister", name);
  }
});

// ------------------------------------------------------------------ downloads (--downloads)

await test("downloads", "a cancelled big download leaves nothing behind", async () => {
  const remote = (await page.invoke("fetch_remote", { runtime: "Flutter" })).find((r) => !(installed.Flutter ?? []).includes(r.version));
  const file = path.join(dataDir, "downloads", remote.url.split("/").pop());
  const target = await page.invoke("install_dir", { runtime: "Flutter", version: remote.version });
  const install = page.invoke("install_version", { runtime: "Flutter", remote }).then(() => "finished", (e) => e.message);
  // Rust lists it while it runs (the page shows it again after a visit elsewhere) and refuses a second one.
  await waitFor(async () => (await page.invoke("running_installs")).some((i) => i.runtime === "Flutter" && i.version === remote.version), 10_000, "the install to be listed");
  const twice = await page.invoke("install_version", { runtime: "Flutter", remote }).then(() => null, (e) => e.message);
  check(twice?.includes("being installed already"), `a second install of the same version: ${twice}`);
  await waitFor(() => existsSync(file), 30_000, "the download to start");
  await sleep(1500);
  await page.invoke("cancel_install", { runtime: "Flutter", version: remote.version });
  const outcome = await install;
  check(outcome.includes("Cancelled"), `install ended with: ${outcome}`);
  check(!existsSync(file), `download left behind: ${file}`);
  check(!existsSync(target), `install folder left behind: ${target}`);
  check(!existsSync(path.join(path.dirname(target), `.tmp-${remote.version}`)), "temp folder left behind");
});

await test("downloads", "essenv.json: a missing version is downloaded after Confirm, Cancel leaves no version and no project", async () => {
  const remote = (await page.invoke("fetch_remote", { runtime: "Flutter" })).find((r) => !(installed.Flutter ?? []).includes(r.version));
  const root = projectFolder("file-download", {});
  writeFileSync(path.join(root, "essenv.json"), JSON.stringify({ essenv: 1, name: "e2e download", runtime: "flutter", version: remote.version }));
  const zip = path.join(dataDir, "downloads", remote.url.split("/").pop());
  const target = await page.invoke("install_dir", { runtime: "Flutter", version: remote.version });
  const project = async () => (await page.invoke("get_overview")).config.sites.find((s) => s.root === root);
  const review = await page.invoke("project_file_review", { folder: root });
  const need = review.needs[0];
  check(need.state === "Download" && need.version === remote.version && need.size > 100_000_000 && !review.problem, JSON.stringify(review));
  check(!existsSync(zip), "the review started the download");
  await page.listenForTasks();
  const id = await page.invoke("project_file_apply", { folder: root, text: review.text });
  try {
    await waitFor(() => existsSync(zip), 30_000, "the download to start");
    check(!(await project()), "the project was added before its download is over");
    await sleep(1500);
  } finally {
    await page.invoke("cancel_task", { id });
  }
  const done = await waitFor(() => page.eval(`window.__e2eTasks[${JSON.stringify(id)}] ?? null`), 20_000, "the task to end");
  check(!done.ok && done.error === "Cancelled", JSON.stringify(done));
  check(!(await project()) && !existsSync(zip) && !existsSync(target), "the cancelled set-up left something behind");
});

await test("downloads", "Go: a cancelled install leaves nothing behind", async () => {
  const remote = (await page.invoke("fetch_remote", { runtime: "Go" })).find((r) => !(installed.Go ?? []).includes(r.version));
  const file = path.join(dataDir, "downloads", remote.url.split("/").pop());
  const target = await page.invoke("install_dir", { runtime: "Go", version: remote.version });
  const install = page.invoke("install_version", { runtime: "Go", remote }).then(() => "finished", (e) => e.message);
  await waitFor(() => existsSync(file), 30_000, "the download to start");
  await sleep(1500);
  await page.invoke("cancel_install", { runtime: "Go", version: remote.version });
  const outcome = await install;
  check(outcome.includes("Cancelled"), `install ended with: ${outcome}`);
  check(!existsSync(file), `download left behind: ${file}`);
  check(!existsSync(target), `install folder left behind: ${target}`);
  check(!existsSync(path.join(path.dirname(target), `.tmp-${remote.version}`)), "temp folder left behind");
});

await test("downloads", "Meilisearch: a cancelled install leaves nothing behind", async () => {
  const remote = (await page.invoke("fetch_remote", { runtime: "Meilisearch" })).find((r) => !(installed.Meilisearch ?? []).includes(r.version));
  const file = path.join(dataDir, "downloads", remote.url.split("/").pop());
  const target = await page.invoke("install_dir", { runtime: "Meilisearch", version: remote.version });
  const install = page.invoke("install_version", { runtime: "Meilisearch", remote }).then(() => "finished", (e) => e.message);
  await waitFor(() => existsSync(file), 30_000, "the download to start");
  await sleep(1500);
  await page.invoke("cancel_install", { runtime: "Meilisearch", version: remote.version });
  const outcome = await install;
  check(outcome.includes("Cancelled"), `install ended with: ${outcome}`);
  check(!existsSync(file), `download left behind: ${file}`);
  check(!existsSync(target), `install folder left behind: ${target}`);
});

await test("downloads", "OpenLiteSpeed: a cancelled install leaves no Ubuntu image and no distribution", async () => {
  const st = await page.invoke("openlitespeed_status");
  if (!st.wsl) return "WSL is not installed";
  if (st.version) return "OpenLiteSpeed is installed: left alone";
  const images = () => (existsSync(path.join(dataDir, "downloads")) ? readdirSync(path.join(dataDir, "downloads")).filter((f) => f.endsWith(".wsl")) : []);
  const id = await page.invoke("openlitespeed_install");
  try {
    await waitFor(() => images().length > 0, 60_000, "the Ubuntu image to start downloading");
  } finally {
    await page.invoke("cancel_task", { id });
  }
  await waitFor(() => images().length === 0, 15_000, "the partial image to be deleted");
  const after = await page.invoke("openlitespeed_status");
  check(!after.version, `OpenLiteSpeed is listed after Cancel: ${after.version}`);
  const distros = spawnSync("wsl.exe", ["-l", "-q"], { encoding: "utf8", env: { ...process.env, WSL_UTF8: "1" } }).stdout;
  check(!distros.includes(st.distro), `${st.distro} is registered after Cancel`);
});

await test("downloads", "Redis: a cancelled install leaves no Ubuntu image and no distribution", async () => {
  const st = await page.invoke("redis_status");
  if (!st.wsl) return "WSL is not installed";
  if (st.version) return "Redis is installed: left alone";
  const images = () => (existsSync(path.join(dataDir, "downloads")) ? readdirSync(path.join(dataDir, "downloads")).filter((f) => f.endsWith(".wsl")) : []);
  const id = await page.invoke("redis_install", { version: null });
  try {
    await waitFor(() => images().length > 0, 60_000, "the Ubuntu image to start downloading");
  } finally {
    await page.invoke("cancel_task", { id });
  }
  await waitFor(() => images().length === 0, 15_000, "the partial image to be deleted");
  check(!(await page.invoke("redis_status")).version, "Redis is listed after Cancel");
  const distros = spawnSync("wsl.exe", ["-l", "-q"], { encoding: "utf8", env: { ...process.env, WSL_UTF8: "1" } }).stdout;
  check(!distros.includes(st.distro), `${st.distro} is registered after Cancel`);
});

await test("downloads", "Typesense: a cancelled install leaves no Ubuntu image and no distribution", async () => {
  const st = await page.invoke("typesense_status");
  if (!st.wsl) return "WSL is not installed";
  if (st.version) return "Typesense is installed: left alone";
  const images = () => (existsSync(path.join(dataDir, "downloads")) ? readdirSync(path.join(dataDir, "downloads")).filter((f) => f.endsWith(".wsl")) : []);
  const id = await page.invoke("typesense_install", { version: null });
  try {
    await waitFor(() => images().length > 0, 60_000, "the Ubuntu image to start downloading");
  } finally {
    await page.invoke("cancel_task", { id });
  }
  await waitFor(() => images().length === 0, 15_000, "the partial image to be deleted");
  check(!(await page.invoke("typesense_status")).version, "Typesense is listed after Cancel");
  const distros = spawnSync("wsl.exe", ["-l", "-q"], { encoding: "utf8", env: { ...process.env, WSL_UTF8: "1" } }).stdout;
  check(!distros.includes(st.distro), `${st.distro} is registered after Cancel`);
});

for (const runtime of ["RustFS", "MinIO"]) {
await test("downloads", `${runtime}: a cancelled install leaves nothing behind`, async () => {
  const installedNow = (await page.invoke("get_overview")).installed[runtime] ?? [];
  const remote = (await page.invoke("fetch_remote", { runtime })).find((r) => !installedNow.includes(r.version));
  if (!remote) return `every ${runtime} version is installed`;
  const file = path.join(dataDir, "downloads", remote.url.split("/").pop());
  const target = await page.invoke("install_dir", { runtime, version: remote.version });
  const install = page.invoke("install_version", { runtime, remote }).then(() => "finished", (e) => e.message);
  await waitFor(() => existsSync(file), 30_000, "the download to start");
  await sleep(1500);
  await page.invoke("cancel_install", { runtime, version: remote.version });
  const outcome = await install;
  check(outcome.includes("Cancelled"), `the install was not cancelled: ${outcome}`);
  check(!existsSync(file) && !existsSync(target), `a cancelled ${runtime} install left files behind`);
});
}

await test("downloads", "install and uninstall a small Node version", async () => {
  const list = await page.invoke("fetch_remote", { runtime: "Node" });
  // An old line: small, and surely not one you use.
  const remote = list.filter((r) => r.version.startsWith("18.")).at(-1);
  if ((installed.Node ?? []).includes(remote.version)) return `Node ${remote.version} is already installed: left alone`;
  await page.invoke("install_version", { runtime: "Node", remote });
  const dir = await page.invoke("install_dir", { runtime: "Node", version: remote.version });
  try {
    check(existsSync(path.join(dir, "node.exe")), "node.exe missing after install");
    check((await page.invoke("get_overview")).installed.Node.includes(remote.version), "not listed after install");
    await projectLifecycle({
      runtime: "Node",
      version: remote.version,
      name: "node-old",
      entry: "server.js",
      files: { "server.js": `require("http").createServer((q, r) => r.end("e2e " + process.version)).listen(process.env.PORT, "127.0.0.1");` },
      marker: `e2e v${remote.version}`,
    });
  } finally {
    await page.invoke("uninstall_version", { runtime: "Node", version: remote.version });
  }
  check(!existsSync(dir), "folder left after uninstall");
  check((await page.invoke("get_overview")).config.default_node === cfg.default_node, "the default Node changed");
});

// ------------------------------------------------------------------ groups

const groupsView = () => page.invoke("groups_view");
const groupById = async (id) => (await groupsView()).groups.find((g) => g.id === id);
const serverUp = async (id) => (await page.invoke("server_status", { id })).state === "Running";
const projectUp = async (id) => (await page.invoke("list_services")).find((x) => x.id === id)?.status === "running";
/** A test group (names start with "e2e", so leftovers are removed at the next run). */
async function makeGroup(name, members, extra = {}) {
  const made = (await page.invoke("group_create", { name })).groups.find((g) => g.name === name);
  const view = await page.invoke("group_save", { group: { id: made.id, name, members, with_essenv: false, ...extra } });
  return view.groups.find((g) => g.id === made.id);
}
async function deleteTestGroups() {
  for (const g of (await groupsView()).groups.filter((g) => g.id.startsWith("e2e"))) {
    await page.runTask("group_stop", { id: g.id }, 120_000).catch(() => {});
    await page.invoke("group_delete", { id: g.id }).catch(() => {});
  }
}
/** A Node project answering `text` on `port`. */
async function nodeProject(id, port, text) {
  const root = projectFolder(id, { "server.js": `require("http").createServer((q, r) => r.end("${text}")).listen(process.env.PORT, "127.0.0.1");` });
  const site = { id, name: id, domain: "", root, runtime: "Node", version: pick("Node"), port, entry: "server.js", hosts_entry: false };
  await page.invoke("save_site", { site });
  return site;
}
const server = (id, version = null) => ({ kind: "server", id, version });

await test("groups", "groups: new, rename, bad names and members refused, a site brings its server, start order", async () => {
  if (!installed.Nginx?.length) return "Nginx is not installed";
  if (!installed.Meilisearch?.length) return "Meilisearch is not installed";
  const port = nextPort++;
  const site = { id: "e2e-group-site", server: "nginx", domain: "e2e-group.localhost", port, hosts_entry: false, php: null, root: projectFolder("group-site", { "index.html": "e2e-group-site" }) };
  try {
    check((await page.invoke("save_server_site", { site })) === null, "saving the test site gave a warning");
    const a = await makeGroup("e2e A", [{ kind: "site", id: site.id, version: null }, server("meilisearch")]);
    check(a.members.map((m) => m.member.id).join(",") === "meilisearch,nginx,e2e-group-site", `the site's server added, in start order: ${a.members.map((m) => m.member.id)}`);
    const siteRow = a.members.find((m) => m.member.kind === "site");
    check(siteRow.name === "e2e-group.localhost" && siteRow.language === "static files" && siteRow.runtime === "Nginx", `the site's row: ${JSON.stringify(siteRow)}`);
    for (const [name, reason] of [["E2E a", "already"], ["  ", "needs a name"], ["x".repeat(41), "at most 40"]]) {
      const err = await page.invoke("group_create", { name }).then(() => null, (e) => e.message);
      check(err?.includes(reason), `the name "${name}" was not refused with "${reason}": ${err}`);
    }
    const plain = a.members.map((m) => m.member);
    for (const [members, reason] of [
      [plain.filter((m) => m.id !== "nginx"), null], // nginx comes back with the site
      [[...plain, server("meilisearch")], "twice"],
      [[...plain, server("e2e-nope")], "not an installed server"],
      [[...plain.filter((m) => m.kind !== "site"), { kind: "site", id: site.id, version: "1" }], "no version to pin"],
      [[...plain, server("meilisearch", "9.9.9")].filter((m, i, all) => !(m.id === "meilisearch" && all.findIndex((x) => x.id === m.id) === i)), "not installed"],
    ]) {
      const res = await page.invoke("group_save", { group: { id: a.id, name: a.name, members, with_essenv: false } }).then((v) => v, (e) => e.message);
      if (reason === null) check(res.groups.find((g) => g.id === a.id).members.some((m) => m.member.id === "nginx"), "removing the site's server kept it out");
      else check(typeof res === "string" && res.includes(reason), `a bad group was not refused with "${reason}": ${JSON.stringify(res).slice(0, 200)}`);
    }
    const renamed = await page.invoke("group_save", { group: { id: a.id, name: "e2e A renamed", members: plain, with_essenv: false } });
    check(renamed.groups.find((g) => g.id === a.id)?.name === "e2e A renamed", "rename");
  } finally {
    await deleteTestGroups();
    await page.invoke("delete_server_site", { id: site.id }).catch(() => {});
  }
});

await test("groups", "groups: two quick edits of the members both stay", async () => {
  if (!installed.Nginx?.length || !installed.Meilisearch?.length) return "Nginx or Meilisearch is not installed";
  try {
    const g = await makeGroup("e2e quick", [server("meilisearch"), server("nginx")]);
    await openPage("Groups");
    const row = `[...document.querySelectorAll("main tr")].find(r => r.textContent.startsWith("e2e quick"))`;
    await waitFor(() => page.eval(`!!${row}`), 10_000, "the test group's row");
    await page.eval(`${row}.click()`);
    const remove = `[...document.querySelectorAll('main [aria-label="Remove from the group"]')]`;
    await waitFor(() => page.eval(`document.querySelector("main h2")?.textContent === "e2e quick" && ${remove}.length === 2`), 10_000, "its two members");
    // Both clicks before the page shows the first one's result.
    await page.eval(`${remove}.forEach(b => b.click())`);
    await waitFor(async () => (await groupById(g.id)).members.length === 0, 10_000, "both members to be gone");
  } finally {
    await deleteTestGroups();
  }
});

await test("groups", "an open page follows a change made elsewhere: a group, a project and a site come and go without a click", async () => {
  // The commands are called without the page, as the tray or another page would: only Rust's
  // `data-changed` event can tell it.
  const shows = (text) => page.eval(`document.querySelector("main").textContent.includes(${JSON.stringify(text)})`);
  const follows = async (text, change, undo) => {
    check(!(await shows(text)), `"${text}" is there already`);
    try {
      await change();
      await waitFor(() => shows(text), 4_000, `"${text}" to appear by itself`);
    } finally {
      await undo();
    }
    await waitFor(async () => !(await shows(text)), 4_000, `"${text}" to go by itself`);
  };
  let id = null;
  await openPage("Groups");
  await follows(
    "e2e follows",
    async () => (id = (await page.invoke("group_create", { name: "e2e follows" })).groups.find((g) => g.name === "e2e follows").id),
    () => page.invoke("group_delete", { id }),
  );
  if (installed.Node?.length) {
    const site = { id: "e2e-follows", name: "e2e follows project", domain: "", root: projectFolder("follows", { "server.js": "" }), runtime: "Node", version: null, port: nextPort++, entry: "server.js", hosts_entry: false };
    await openPage("Node.js", "Node.js projects");
    await follows(site.name, () => page.invoke("save_site", { site }), () => page.invoke("delete_site", { id: site.id }));
  }
  if (installed.Nginx?.length) {
    const site = { id: "e2e-follows-site", server: "nginx", domain: "e2e-follows.localhost", port: nextPort++, hosts_entry: false, php: null, root: projectFolder("follows-site", { "index.html": "hi" }) };
    await openPage("Nginx", "Sites");
    await follows(site.domain, () => page.invoke("save_server_site", { site }), () => page.invoke("delete_server_site", { id: site.id }));
  }
});

await test("groups", "groups: opening the page does not start the WSL distribution of a server in a group", async () => {
  const wslServers = [["redis", "Redis", "Essenv-Redis"], ["typesense", "Typesense", "Essenv-Typesense"]].filter(([, rt]) => installed[rt]?.length);
  if (!wslServers.length) return "neither Redis nor Typesense is installed";
  const up = () => spawnSync("wsl.exe", ["--list", "--running", "--quiet"], { encoding: "utf8", env: { ...process.env, WSL_UTF8: "1" } }).stdout.split(/\r?\n/).map((l) => l.trim());
  const stopped = wslServers.filter(([, , distro]) => !up().includes(distro));
  if (!stopped.length) return "their distributions are running already";
  try {
    const a = await makeGroup("e2e A", stopped.map(([id]) => server(id)));
    check(a.members.every((m) => m.ports[0] > 0), `ports: ${JSON.stringify(a.members.map((m) => m.ports))}`);
    await openPage("Groups");
    await sleep(3000);
    for (const [, , distro] of stopped) check(!up().includes(distro), `${distro} was started by the Groups page`);
  } finally {
    await deleteTestGroups();
  }
});

await test("groups", "groups: two groups share Meilisearch and Nginx, Stop leaves what the other needs, one started by hand stays, a member that fails, the page", async () => {
  for (const [id, rt] of [["meilisearch", "Meilisearch"], ["rustfs", "RustFS"], ["nginx", "Nginx"]]) {
    if (!installed[rt]?.length) return `${rt} is not installed`;
    if (await serverUp(id)) return `${rt} is running: left alone`;
  }
  if (!pick("Node")) return "no Node.js installed (for the test projects)";
  const php = pick("Php");
  const [sitePort, portA, portB] = [nextPort++, nextPort++, nextPort++];
  for (const p of [sitePort, portA, portB]) check(await portFree(p), `test port ${p} is taken`);
  const marker = php ? `e2e-group-php ${php}` : "e2e-group-static";
  const site = {
    id: "e2e-group-a-site", server: "nginx", domain: "e2e-group-a.localhost", port: sitePort, hosts_entry: false, php: php ?? null,
    root: projectFolder("group-a-site", php ? { "index.php": "<?php echo 'e2e-group-php ' . PHP_VERSION;" } : { "index.html": marker }),
  };
  let holder;
  try {
    check((await page.invoke("save_server_site", { site })) === null, "saving the test site gave a warning");
    const projA = await nodeProject("e2e-group-a", portA, "e2e-group-a");
    const projB = await nodeProject("e2e-group-b", portB, "e2e-group-b");
    const pinned = installed.RustFS[0];
    const a = await makeGroup("e2e A", [server("meilisearch"), server("rustfs", pinned), { kind: "site", id: site.id, version: null }, { kind: "project", id: projA.id, version: null }]);
    const b = await makeGroup("e2e B", [server("meilisearch"), server("nginx"), { kind: "project", id: projB.id, version: null }]);
    const answers = async (port, text) => (await get(`http://127.0.0.1:${port}/`).catch(() => null))?.body === text;
    const siteAnswers = async () => (await getWithHost(sitePort, site.domain).catch(() => null))?.body?.includes(marker);

    await page.runTask("group_start", { id: a.id }, 180_000);
    check((await serverUp("meilisearch")) && (await serverUp("rustfs")) && (await serverUp("nginx")), "A's servers (Nginx for its site) are not all running");
    check((await page.invoke("server_status", { id: "rustfs" })).version === pinned, "RustFS did not start with its pinned version");
    await waitFor(siteAnswers, 20_000, "A's site on Nginx");
    await waitFor(() => answers(portA, "e2e-group-a"), 30_000, "A's project");
    await page.runTask("group_start", { id: b.id }, 180_000);
    await waitFor(() => answers(portB, "e2e-group-b"), 30_000, "B's project");
    check((await groupById(a.id)).state === "Running" && (await groupById(b.id)).state === "Running", "both groups are not Running");

    // The page: both groups Running; A's members in its table.
    await page.eval(`[...document.querySelectorAll("nav button")].find(b => b.textContent.trim() === "Groups").click()`);
    await waitFor(
      () => page.eval(`(() => { const rows = [...document.querySelectorAll("main tr")].map(r => r.textContent); return ["e2e A", "e2e B"].every(n => rows.some(r => r.startsWith(n) && r.includes("Running"))); })()`),
      10_000,
      "both test groups as Running in the table",
    );
    await page.eval(`[...document.querySelectorAll("main tr")].find(r => r.textContent.startsWith("e2e A")).click()`);
    await waitFor(
      () => page.eval(`(() => { const names = [...document.querySelectorAll("main td .font-medium")].map(d => d.textContent.trim()); return ["Meilisearch", "RustFS", "Nginx", "e2e-group-a.localhost", "e2e-group-a"].every(n => names.includes(n)); })()`),
      10_000,
      "A's members in its table",
    );

    // Stop A: RustFS and A's project stop; Meilisearch and Nginx stay for B.
    await page.runTask("group_stop", { id: a.id }, 120_000);
    check(!(await serverUp("rustfs")) && !(await projectUp(projA.id)), "RustFS or A's project still runs after Stop A");
    check((await serverUp("meilisearch")) && (await serverUp("nginx")), "Stop A stopped a server B needs");
    check(await answers(portB, "e2e-group-b"), "B's project stopped with A");
    check(await siteAnswers(), "A's site went with A although Nginx still runs (it serves all its sites)");
    check((await groupById(a.id)).state === "Stopped", "A is not Stopped");

    // Stop B: now Meilisearch and Nginx (started by A) stop too.
    await page.runTask("group_stop", { id: b.id }, 120_000);
    check(!(await serverUp("meilisearch")) && !(await serverUp("nginx")) && !(await projectUp(projB.id)), "something still runs after Stop B");
    for (const p of [sitePort, portB]) await waitFor(() => portFree(p), 15_000, `port ${p} to be free`);

    // Started by hand: never stopped by a group.
    await page.invoke("start_server", { id: "meilisearch" });
    await page.runTask("group_start", { id: a.id }, 180_000);
    await page.runTask("group_stop", { id: a.id }, 120_000);
    check(await serverUp("meilisearch"), "Stop A stopped Meilisearch, started by hand");
    check(!(await serverUp("nginx")) && !(await serverUp("rustfs")), "Stop A left what it started");
    await page.invoke("stop_server", { id: "meilisearch" });
    await waitFor(async () => !(await serverUp("meilisearch")), 20_000, "Meilisearch to stop");

    // A member whose port is taken fails with the reason; the rest of B starts.
    const meiliPort = b.members.find((m) => m.member.id === "meilisearch").ports[0];
    holder = net.createServer().listen(meiliPort, "127.0.0.1");
    await new Promise((r) => holder.once("listening", r));
    const err = await page.runTask("group_start", { id: b.id }, 180_000).then(() => null, (e) => e.message);
    check(err?.includes("1 of 3 did not start") && err.includes(`Port ${meiliPort} is used by`), `the task's error: ${err}`);
    check((await serverUp("nginx")) && (await projectUp(projB.id)) && !(await serverUp("meilisearch")), "the rest of B did not start");
    const failed = (await groupById(b.id)).members.find((m) => m.member.id === "meilisearch");
    check(failed.last_error?.includes(String(meiliPort)), `Meilisearch's reason on its row: ${failed.last_error}`);
    check((await groupById(b.id)).state === "Partly", "B is not Partly running");
    await new Promise((r) => holder.close(r));
    holder = null;
    await page.runTask("group_stop", { id: b.id }, 120_000);
  } finally {
    if (holder) holder.close();
    await deleteTestGroups();
    await page.invoke("delete_server_site", { id: site.id }).catch(() => {});
    for (const id of ["e2e-group-a", "e2e-group-b"]) {
      await page.invoke("stop_site", { id }).catch(() => {});
      await page.invoke("delete_site", { id }).catch(() => {});
    }
  }
});

await test("groups", "essenv.json: reviewed from the project form, set up with its site and group, starts and stops, an update, what is refused", async () => {
  if (!installed.Nginx?.length) return "Nginx is not installed";
  if (await serverUp("nginx")) return "Nginx is running: left alone";
  const version = pick("Node");
  if (!version) return "no Node.js installed";
  const [port, second, sitePort] = [nextPort++, nextPort++, nextPort++];
  const web = (text) => `require("http").createServer((q, r) => r.end("${text}")).listen(process.env.PORT, "127.0.0.1");`;
  const root = projectFolder("shop", { "server.js": web("e2e-shop"), "api.js": web("e2e-shop-api") });
  mkdirSync(path.join(root, "web"));
  writeFileSync(path.join(root, "web", "index.html"), "e2e-shop-site");
  const file = path.join(root, "essenv.json");
  const text = `{
  "essenv": 1,
  "name": "e2e shop",
  "runtime": "node",
  "version": "${version.split(".")[0]}",
  "port": ${port},
  "command": "server.js",
  "processes": [
    { "name": "api", "command": "node api.js", "port": ${second} }
  ],
  "site": { "server": "nginx", "domain": "e2e-shop.localhost", "root": "web", "port": ${sitePort} }
}
`;
  writeFileSync(file, text);
  const mine = async () => {
    const c = (await page.invoke("get_overview")).config;
    return { project: c.sites.find((s) => s.root === root), site: c.server_sites.find((s) => s.domain === "e2e-shop.localhost"), group: c.groups.find((g) => g.name === "e2e shop") };
  };
  const nothing = async () => Object.values(await mine()).every((x) => !x);
  const review = () => page.invoke("project_file_review", { folder: root });
  const answers = async (p, body) => (await get(`http://127.0.0.1:${p}/`).catch(() => null))?.body === body;
  const dialog = `document.querySelector("[role=dialog]")`;
  const press = (where, label) => page.eval(`[...${where}.querySelectorAll("button")].find(b => b.textContent.trim() === ${JSON.stringify(label)}).click()`);
  const openReview = async () => {
    await press("document", "New Project");
    await waitFor(() => page.eval(`!!${dialog}?.querySelector("input[name=root]")`), 5_000, "the project form");
    await setInput("[role=dialog] input[name=root]", root);
    await waitFor(() => page.eval(`${dialog}.textContent.includes("This folder has an essenv.json: e2e shop")`), 5_000, "the form to see the file");
    await press(dialog, "Set up from the file");
    await waitFor(() => page.eval(`!!${dialog}?.textContent.includes("node api.js")`), 20_000, "the review with its commands");
  };
  try {
    // What a file may not do.
    for (const [from, to, why] of [
      [`"root": "web"`, `"root": "../web"`, "must be a folder inside the project"],
      [`"domain": "e2e-shop.localhost"`, `"domain": "example.com", "hosts": true`, "may not go into the hosts file"],
      [`"essenv": 1`, `"essenv": 2`, "made by a newer Essenv"],
    ]) {
      writeFileSync(file, text.replace(from, to));
      const e = await review().then(() => "accepted", (e) => e.message);
      check(e.includes(why), `${to}: ${e}`);
    }
    writeFileSync(file, text);

    // Cancel adds nothing; Set up adds the project, its site and the group, and starts nothing.
    await openPage("Node.js", "Node.js projects");
    await openReview();
    const shown = await page.eval(`${dialog}.textContent`);
    for (const part of ["server.js", `Node.js ${version.split(".")[0]}`, "e2e-shop.localhost on Nginx, folder web", "Nothing starts by itself"]) check(shown.includes(part), `the review does not show ${part}: ${shown}`);
    await press(dialog, "Cancel");
    await sleep(500);
    check(await nothing(), "Cancel added something");
    await openReview();
    await press(dialog, "Set up");
    await waitFor(async () => !!(await mine()).group, 60_000, "the project to be set up");
    const { project, site, group } = await mine();
    check(project.version.startsWith(version.split(".")[0] + ".") && project.port === port && project.processes[0].port === second, JSON.stringify(project));
    check(site.server === "nginx" && site.port === sitePort && site.php === null && site.root === path.join(root, "web"), JSON.stringify(site));
    check(group.members.map((m) => m.kind).join() === "server,site,project", JSON.stringify(group.members));
    check(!(await serverUp("nginx")) && !(await projectUp(project.id)), "something was started");
    await sleep(500);
    for (let n = 0; n < 3 && (await page.eval(`!!${dialog}`)); n++) await pressKey("Escape", "Escape", 27);

    // The group runs all of it and stops all of it.
    await page.runTask("group_start", { id: group.id }, 120_000);
    await waitFor(async () => (await answers(port, "e2e-shop")) && (await answers(second, "e2e-shop-api")), 30_000, "the project's two processes");
    await waitFor(async () => (await getWithHost(sitePort, "e2e-shop.localhost").catch(() => null))?.body === "e2e-shop-site", 20_000, "its site on Nginx");

    // Its own file is the one it came from; a second review finds nothing to do.
    const preview = await page.invoke("project_file_preview", { id: project.id });
    check(preview.same, `the file would change: ${preview.text}`);
    check((await review()).changes.length === 0, "a set-up project still has differences");

    // An update shows what changes, keeps the project, and what runs keeps running until it is restarted.
    writeFileSync(file, text.replace("node api.js", "node api.js --v2"));
    const late = await page.runTask("project_file_apply", { folder: root, text }, 60_000).then(() => "done", (e) => e.message);
    check(late.includes("changed since you looked at it"), `a text that was not shown was used: ${late}`);
    const update = await review();
    check(update.project === "e2e shop" && update.changes.length === 1 && update.changes[0].what === "Process api", JSON.stringify(update.changes));
    await page.runTask("project_file_apply", { folder: root, text: update.text }, 60_000);
    const after = await mine();
    check(after.project.id === project.id && after.site.id === site.id && after.project.processes[0].command === "node api.js --v2", JSON.stringify(after));
    check(await answers(second, "e2e-shop-api"), "the running process ended with the update");
    await page.runTask("group_stop", { id: group.id }, 120_000);
    await waitFor(async () => (await portFree(port)) && (await portFree(second)) && !(await serverUp("nginx")), 15_000, "all of it to stop");
  } finally {
    const left = await mine();
    if (left.group) {
      await page.runTask("group_stop", { id: left.group.id }, 120_000).catch(() => {});
      await page.invoke("group_delete", { id: left.group.id }).catch(() => {});
    }
    if (left.project) await page.invoke("delete_site", { id: left.project.id }).catch(() => {});
    if (left.site) await page.invoke("delete_server_site", { id: left.site.id }).catch(() => {});
  }
  check(await nothing(), "the test left something behind");
});

await test("groups", "groups: a server running in another version for one group is refused for the other, which still starts the rest", async () => {
  const pickServer = [["meilisearch", "Meilisearch"], ["rustfs", "RustFS"], ["nginx", "Nginx"]].find(([, rt]) => (installed[rt]?.length ?? 0) >= 2);
  if (!pickServer) return "no server among Meilisearch, RustFS, Nginx has two versions installed";
  const [id, rt] = pickServer;
  const other = id === "meilisearch" ? ["rustfs", "RustFS"] : ["meilisearch", "Meilisearch"];
  if (!installed[other[1]]?.length) return `${other[1]} is not installed`;
  for (const s of [id, other[0]]) if (await serverUp(s)) return `${s} is running: left alone`;
  const [v1, v2] = installed[rt];
  try {
    const a = await makeGroup("e2e A", [server(id, v1)]);
    const b = await makeGroup("e2e B", [server(id, v2), server(other[0])]);
    await page.runTask("group_start", { id: a.id }, 180_000);
    const err = await page.runTask("group_start", { id: b.id }, 180_000).then(() => null, (e) => e.message);
    check(err?.includes(`${rt} ${v1} is running (for group e2e A), this group pins ${v2}`), `B's error: ${err}`);
    check(await serverUp(other[0]), `the rest of B (${other[1]}) did not start`);
    check((await page.invoke("server_status", { id })).version === v1, `${rt} was switched to B's version`);
    // Stop B: its other server stops; A's server stays (A runs and started it).
    await page.runTask("group_stop", { id: b.id }, 120_000);
    check(!(await serverUp(other[0])) && (await serverUp(id)), "Stop B did the wrong thing");
    await page.runTask("group_stop", { id: a.id }, 120_000);
    check(!(await serverUp(id)), `${rt} still runs after Stop A`);
  } finally {
    await deleteTestGroups();
  }
});

await test("groups", "groups: a group set to start with Essenv starts in a new window", async () => {
  if (!installed.Meilisearch?.length) return "Meilisearch is not installed";
  if (await serverUp("meilisearch")) return "Meilisearch is running: left alone";
  try {
    const e = await makeGroup("e2e E", [server("meilisearch")], { with_essenv: true });
    await restartApp({ onlyGroup: e.id });
    await waitFor(() => serverUp("meilisearch"), 60_000, "the group to start with Essenv");
    await waitFor(async () => (await groupById(e.id))?.state === "Running", 10_000, "the group to be Running");
    await page.runTask("group_stop", { id: e.id }, 120_000);
    check(!(await serverUp("meilisearch")), "Meilisearch still runs after Stop");
  } finally {
    await deleteTestGroups();
    await restartApp();
  }
});

// ------------------------------------------------------------------ tray

/** The test window's handle (.NET's MainWindowHandle: its visible top-level window). */
const windowHandle = (pid) =>
  Number(spawnSync("powershell", ["-NoProfile", "-Command", `(Get-Process -Id ${pid}).MainWindowHandle.ToInt64()`], { encoding: "utf8" }).stdout.trim() || 0);
const user32 = (call) =>
  spawnSync("powershell", [
    "-NoProfile",
    "-Command",
    `Add-Type -Name W -Namespace E2E -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l); [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h); [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t); [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int t, bool p); public struct RECT { public int L, T, R, B; } [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);'; [E2E.W]::${call}`,
  ], { encoding: "utf8" }).stdout.trim();
/** What the window's close button does: WM_CLOSE. */
const closeWindow = (hwnd) => user32(`PostMessage([IntPtr]${hwnd}, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)`);
const visible = (hwnd) => user32(`IsWindowVisible([IntPtr]${hwnd})`) === "True";
const essenvWindow = () => Number(user32(`FindWindow("Tauri Window", "Essenv").ToInt64()`));
/** A second essenv.exe: it hands over to the test window's and exits. */
async function secondExe() {
  const second = spawn(EXE, [], { env: { ...process.env, ESSENV_NO_STARTUP: "1" }, stdio: "ignore" });
  const code = await Promise.race([new Promise((r) => second.on("exit", r)), sleep(20_000).then(() => "still running")]);
  if (code === "still running") second.kill();
  check(code === 0, `the second essenv.exe did not exit (${code})`);
}
/** WebView2's processes of the test window (the memory a page takes). */
const webviews = () =>
  Number(spawnSync("powershell", ["-NoProfile", "-Command", `@(Get-CimInstance Win32_Process -Filter "ParentProcessId=${app.pid} AND Name='msedgewebview2.exe'").Count`], { encoding: "utf8" }).stdout.trim());

await test("groups", "tray: closing the window hides it (Essenv and a running server stay), a second essenv.exe brings it back and exits", async () => {
  const id = "meilisearch";
  if (!installed.Meilisearch?.length) return "Meilisearch is not installed";
  if ((await page.invoke("server_status", { id })).state === "Running") return "Meilisearch is running: left alone";
  await page.invoke("start_server", { id });
  try {
    const hwnd = await waitFor(() => windowHandle(app.pid) || null, 10_000, "the window");
    closeWindow(hwnd);
    await waitFor(() => !visible(hwnd), 10_000, "the window to hide");
    await sleep(1000);
    check(app.exitCode === null, "Essenv quit when its window was closed");
    check((await page.invoke("server_status", { id })).state === "Running", "Meilisearch stopped when the window was closed");
    await secondExe();
    await waitFor(() => visible(hwnd), 10_000, "the window to come back");
    check(app.exitCode === null && (await page.invoke("server_status", { id })).state === "Running", "Essenv or Meilisearch ended");
  } finally {
    await page.invoke("stop_server", { id }).catch(() => {});
  }
});

await test("groups", "tray: the page is given up after a while (not with an open form), a server goes on, opened again it is the same page, size and place", async () => {
  if (skipIfMissing("Node")) return skipIfMissing("Node");
  const meili = installed.Meilisearch?.length && (await page.invoke("server_status", { id: "meilisearch" })).state !== "Running";
  const rect = () => {
    const out = user32(`Equals(1, 1); $r = New-Object 'E2E.W+RECT'; $null = [E2E.W]::GetWindowRect([IntPtr]${essenvWindow()}, [ref]$r); $r.L, $r.T, $r.R, $r.B -join ','`);
    return out.split(/\s+/).pop();
  };
  const dialog = `document.querySelector("[role=dialog]")`;
  try {
    await restartApp({ keepPage: 3 });
    if (meili) await page.invoke("start_server", { id: "meilisearch" });
    await openPage("Node.js", "Node.js projects");
    const first = essenvWindow();
    user32(`MoveWindow([IntPtr]${first}, 140, 90, 1000, 640, $true)`);
    const place = rect();
    check(place === "140,90,1140,730", `the window did not move: ${place}`);
    await page.eval(`[...document.querySelectorAll("button")].find(b => b.textContent.trim() === "New Project").click()`);
    await waitFor(() => page.eval(`!!${dialog}?.querySelector("input[name=name]")`), 5_000, "the form");
    await setInput("[role=dialog] input[name=name]", "half typed");

    // An open form keeps the page, however long.
    closeWindow(first);
    await waitFor(() => !visible(first), 10_000, "the window to hide");
    await sleep(8000);
    check((await page.eval(`${dialog}?.querySelector("input[name=name]").value`)) === "half typed", "the form was lost in the tray");
    await secondExe();
    await waitFor(() => visible(first), 10_000, "the window with the form to come back");
    await pressKey("Escape", "Escape", 27);
    await waitFor(() => page.eval(`!${dialog}`), 5_000, "the form to close");

    // Closed and opened at once: still the same page, also after the first wait is over.
    closeWindow(first);
    await waitFor(() => !visible(first), 10_000, "the window to hide");
    await secondExe();
    await waitFor(() => visible(first), 10_000, "the window to come back at once");
    await sleep(5000);
    check(visible(first) && !page.lost, "an open window lost its page");

    // Nothing to keep: the page goes, Essenv and the server stay.
    page.close();
    closeWindow(first);
    await waitFor(() => webviews() === 0, 30_000, "WebView2 to end in the tray");
    check(app.exitCode === null, "Essenv ended with its page");
    check(essenvWindow() === 0, "the window is still there");
    if (meili) check(countProcesses("meilisearch.exe") > 0, "Meilisearch ended with the page");

    await secondExe();
    await connectPage();
    check(await page.eval(`document.querySelector("header h1").textContent === "Node.js"`), "another page after opening again");
    await waitFor(() => essenvWindow() && visible(essenvWindow()), 10_000, "the new window to show");
    check(rect() === place, `another place: ${rect()}, was ${place}`);
    if (meili) check((await page.invoke("server_status", { id: "meilisearch" })).state === "Running", "Meilisearch is not running for the new page");
    // The new page hears events, and it can be given up as well.
    page.close();
    closeWindow(essenvWindow());
    await waitFor(() => webviews() === 0, 30_000, "WebView2 to end the second time");
    await secondExe();
    await connectPage();
  } finally {
    await restartApp();
  }
});

await test("groups", "start with Windows: the Run key is only read, --startup opens hidden in the tray without a page, a second essenv.exe shows it", async () => {
  // Read only: the test never writes the Run key (its value is checked by unit tests).
  const status = await page.invoke("autostart_status");
  check(typeof status.enabled === "boolean" && typeof status.this_exe === "boolean", `autostart_status: ${JSON.stringify(status)}`);
  check(!status.this_exe || status.exe?.toLowerCase() === EXE.toLowerCase(), `this_exe for another exe: ${JSON.stringify(status)}`);
  try {
    await restartApp({ args: ["--startup"] });
    await sleep(3000);
    check(app.exitCode === null, "Essenv ended without a window");
    check(essenvWindow() === 0 && webviews() === 0, "--startup made a window or a page");
    await secondExe();
    await connectPage();
    await waitFor(() => essenvWindow() && visible(essenvWindow()), 10_000, "the window to show");
  } finally {
    await restartApp();
  }
});

// ------------------------------------------------------------------ last: Essenv killed

// The window is killed here anyway: with a server running, its processes must end with it.
let serverAtKill = false;
await test("servers", "a server ends when Essenv is killed (job object)", async () => {
  if (!installed.Nginx?.length) return "no Nginx version installed";
  if ((await page.invoke("server_status", { id: "nginx" })).state === "Running") return "Nginx is already running";
  check(countProcesses("nginx.exe") === 0, "an nginx.exe from elsewhere is running");
  await page.invoke("start_server", { id: "nginx" });
  check(countProcesses("nginx.exe") > 0, "Nginx did not start");
  serverAtKill = true;
});

// The same for a project (its own job): a npm command, so a tree of cmd, npm and node.
let projectAtKill = 0;
await test("servers", "a project ends when Essenv is killed (its job object)", async () => {
  if (skipIfMissing("Node")) return skipIfMissing("Node");
  const root = projectFolder("killed", {
    "package.json": JSON.stringify({ name: "e2e", private: true, scripts: { start: "node server.js" } }),
    "server.js": `require("http").createServer((q, r) => r.end("e2e-killed")).listen(process.env.PORT, "127.0.0.1");`,
  });
  const site = { id: "e2e-killed", name: "e2e killed", domain: "", root, runtime: "Node", version: pick("Node"), port: nextPort++, entry: "npm start", hosts_entry: false };
  // A second process, on the port after it: both are checked after the kill.
  site.processes = [{ name: "second", command: "node server.js", port: nextPort++ }];
  await page.invoke("save_site", { site });
  try {
    await page.invoke("start_site", { id: site.id });
    const answers = async (port) => (await get(`http://127.0.0.1:${port}/`).catch(() => null))?.body.includes("e2e-killed");
    await waitFor(async () => (await answers(site.port)) && (await answers(site.port + 1)), 30_000, "the project to answer");
    projectAtKill = site.port;
  } finally {
    // Deleting a project stops it: after the kill, below.
    if (!projectAtKill) await page.invoke("delete_site", { id: site.id }).catch(() => {});
  }
});

// ------------------------------------------------------------------ report

page.close();
app.kill();
spawnSync("taskkill", ["/F", "/IM", "essenv.exe"], { stdio: "ignore" });
await sleep(500);
if (serverAtKill) {
  const left = await waitFor(() => countProcesses("nginx.exe") === 0, 5_000, "nginx to end").then(() => 0, () => countProcesses("nginx.exe"));
  const r = results.find((x) => x.label.endsWith("(job object)"));
  if (left) {
    Object.assign(r, { status: "FAIL", note: `${left} nginx.exe still running after Essenv was killed` });
    spawnSync("taskkill", ["/F", "/IM", "nginx.exe"], { stdio: "ignore" });
  }
  console.log(`${left ? "FAIL" : "PASS"}  servers: after the kill, ${left ? `${left} nginx.exe left` : "no nginx.exe left"}`);
}
if (projectAtKill) {
  const ended = await waitFor(() => portFree(projectAtKill), 5_000, "the project to end").then(() => true, () => false);
  if (!ended) Object.assign(results.find((x) => x.label.endsWith("(its job object)")), { status: "FAIL", note: `the project still has port ${projectAtKill} after Essenv was killed` });
  console.log(`${ended ? "PASS" : "FAIL"}  servers: after the kill, the project ${ended ? "ended" : "still runs"}`);
  await restartApp();
  await page.invoke("delete_site", { id: "e2e-killed" }).catch((e) => console.log(`could not delete the project e2e-killed: ${e.message}`));
  page.close();
  app.kill();
  spawnSync("taskkill", ["/F", "/IM", "essenv.exe"], { stdio: "ignore" });
  await sleep(500);
}
rmSync(TMP, { recursive: true, force: true });

writeReport();
process.exit(results.some((r) => r.status === "FAIL") ? 1 : 0);
