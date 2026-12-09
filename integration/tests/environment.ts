// A Mango Code instance of its own for the tests: a distribution with a single model (the fake engine of
// app/crates/engine, which answers from a script), data, ports and project in a temporary folder.
// The app runs with --service (no window), next to the real app without touching it.
// The agent is the one built from the repo, where `app\scripts\build-agent.ps1` puts it: the `opencode` folder of
// `launcher\mango-paths.json` if there is one, otherwise `launcher\opencode`. `MANGO_OPENCODE` (a folder with
// `web\mango-code.exe`) replaces it, to try a separate build.
// The data folder starts with `settings.json` set to Italian, so the Italian texts the tests check hold on any PC.
// The computer is a made-up one (`FAKE_COMPUTER`, or the `hardware` a test gives), never the PC the tests run on.
// A window opens only under `off-screen`: `start({ window: true })` refuses to put one on the screen unless the test says
// `onScreen` (the one test that needs Windows' own wheel and pointer).

import { createHash } from "node:crypto";
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { openPages, type Page } from "./cdp";

export const REPO = path.resolve(import.meta.dir, "..", "..");
const LAUNCHER = path.join(REPO, "launcher");
// Where cargo puts the builds: its own CARGO_TARGET_DIR, if set.
const DEBUG = path.join(path.resolve(process.env.CARGO_TARGET_DIR ?? path.join(REPO, "app", "target")), "debug");
export const APP_EXE = path.join(DEBUG, "mango-code.exe");
export const FAKE_ENGINE_EXE = path.join(DEBUG, "fake-engine.exe");
export const FAKE_FIT_EXE = path.join(DEBUG, "fake-fit-params.exe");
export const LAUNCH_EXE = path.join(DEBUG, "mango-launch.exe");
export const MCP_EXE = path.join(DEBUG, "mango-mcp.exe");
export const FAKE_SD_EXE = path.join(DEBUG, "fake-sd.exe");
export const OFF_SCREEN_EXE = path.join(DEBUG, "off-screen.exe");

/** Chrome's program, from the places Windows installs it in (for everyone, 32-bit, for the user): the ones the app looks in. */
export function installedChrome() {
  const places = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].flatMap((name) => (process.env[name] ? [path.join(process.env[name], "Google", "Chrome", "Application", "chrome.exe")] : []));
  const found = places.find((exe) => fs.existsSync(exe));
  if (!found) throw new Error(`Chrome is not installed: it is in none of ${places.join(", ")}`);
  return found;
}

// What must not end up in the distribution: machine files, generated files, packages (linked separately).
const EXCLUDED = new Set(["node_modules", "runtime", "opencode", "mango-paths.json", "mango-secrets.json", "opencode.json"]);

export interface Environment {
  root: string;
  data: string;
  project: string;
  /** A method folder (CLAUDE.md, rule, skill) outside the project: for the extra folders of the integration. */
  method: string;
  engineLog: string;
  agent: string;
  engine: string;
  app: ChildProcess;
  /** What the app runs with (distribution, data, ports, fake engine): a program that starts it from here must give it the same. */
  appEnv: Record<string, string>;
  /** With the window: the remote debugging port of WebView2 (CDP). */
  cdp?: number;
  /** The models folder and the engines folder of this environment. */
  modelsDir: string;
  enginesDir: string;
  /** Another start of the app with the same data and these arguments: if the app is already open it hands the work over and exits. */
  launch: (args: string[]) => ChildProcess;
  /**
   * Closes the app (only the process started here) and starts it again on the same folders: to test resumes. `between` runs
   * once the app is closed and before the new one starts.
   */
  restart: (between?: () => Promise<void>) => Promise<void>;
  /**
   * The loading of the models, which the fake engine reports until the test says «loaded now»: `hold()` keeps every engine
   * started from now on loading, `release()` lets them (and the ones held already) go. An environment starts released,
   * unless `loadHeld` says otherwise.
   */
  loading: { hold: () => void; release: () => void };
  close: () => void;
}

/** The computer the app runs on in the tests when a test does not give another: one NVIDIA card, a processor with AVX2. */
export const FAKE_COMPUTER = {
  gpus: [{ index: 0, name: "NVIDIA GeForce RTX 3060", vendor: "nvidia", memory_mib: 12_288, shared_mib: 0, cuda_driver: [12, 6], cc: [8, 6] }],
  cpu: { name: "Fake CPU", cores: 8, avx2: true, avx512: false },
  ram_mib: 32_768,
};

/** The fake engine in a zip, as the catalog of the engines serves it: the server and the tool of the memory fit, as official llama.cpp has them. */
export function engineZip(env: Pick<Environment, "root">, name: string) {
  const work = path.join(env.root, name);
  fs.mkdirSync(work, { recursive: true });
  fs.copyFileSync(FAKE_ENGINE_EXE, path.join(work, "llama-server.exe"));
  fs.copyFileSync(FAKE_FIT_EXE, path.join(work, "llama-fit-params.exe"));
  const zipFile = path.join(env.root, `${name}.zip`);
  const zipped = spawnSync("powershell", ["-NoProfile", "-Command", `Compress-Archive -Path '${path.join(work, "*.exe")}' -DestinationPath '${zipFile}'`]);
  if (zipped.status !== 0) throw new Error(`Compress-Archive ended with ${zipped.status}: ${zipped.stderr}`);
  return new Uint8Array(fs.readFileSync(zipFile));
}

/** The catalog of the engines with `version`, every build served at `url`. */
export function engineCatalog(env: Pick<Environment, "root">, version: string, url: string, zip: Uint8Array) {
  const file = { url, size: zip.length, sha256: new Bun.CryptoHasher("sha256").update(zip).digest("hex") };
  const builds = Object.fromEntries(["cpu", "vulkan", "cuda-12", "cuda-13"].map((b) => [b, file]));
  fs.writeFileSync(path.join(env.root, "dist", "mango-engines.json"), JSON.stringify({ llamacpp: { version, gpu_check: false, build: builds } }));
}

/**
 * Takes a picture of `p` in the folder `MANGO_TEST_SCREENSHOTS` names, as `<name>.png`, to look at it afterwards. Without
 * the variable it does nothing.
 */
export async function photo(p: Page, name: string) {
  const folder = process.env.MANGO_TEST_SCREENSHOTS;
  if (!folder) return;
  fs.mkdirSync(folder, { recursive: true });
  fs.writeFileSync(path.join(folder, `${name}.png`), Buffer.from((await p.send("Page.captureScreenshot", { format: "png" })).result.data, "base64"));
}

/** The longest one look may take: a page or an agent that answers nothing more does not hold the wait past its limit. */
const LOOK_MS = 15_000;

/**
 * Waits until `condition` gives a truthy value, and returns it (a throw counts as false). The limit is wall-clock time,
 * whatever each look costs. A look that gives no answer within its ceiling is left running and the next one starts: a
 * condition must be safe to run twice at once. When it gives up it says what was waited for and what the window showed:
 * the end of its text and of its console, and a picture if `MANGO_TEST_SCREENSHOTS` is set.
 */
export async function waitUntil<T>(condition: () => Promise<T> | T, what: string, ms = 90_000): Promise<NonNullable<T>> {
  const t0 = Date.now();
  for (;;) {
    const cap = Math.max(1_000, Math.min(LOOK_MS, ms - (Date.now() - t0)));
    let timer: ReturnType<typeof setTimeout> | undefined;
    const seen = await Promise.race([
      Promise.resolve()
        .then(condition)
        .then((value) => ({ value, thrown: undefined as unknown }), (thrown: unknown) => ({ value: undefined, thrown })),
      new Promise<{ value: undefined; thrown: unknown }>((done) => {
        timer = setTimeout(() => done({ value: undefined, thrown: new Error(`one look gave no answer in ${cap} ms`) }), cap);
      }),
    ]);
    clearTimeout(timer);
    if (seen.value) return seen.value;
    if (Date.now() - t0 > ms) throw new Error(await gaveUp(what, seen.thrown));
    await Bun.sleep(100);
  }
}

/** Waits until `expression`, evaluated in the page, is truthy. */
export const waitFor = (p: Page, expression: string, ms = 30_000) => waitUntil(() => p.evaluate(expression), expression, ms);

/** `condition` is true now and at every look for `ms`: for what must not change by itself a moment later. */
export async function stays(condition: () => Promise<boolean> | boolean, what: string, ms: number) {
  for (const t0 = Date.now(); Date.now() - t0 < ms; await Bun.sleep(100)) {
    if (!(await condition())) throw new Error(`did not stay so, after ${Date.now() - t0} ms: ${what}`);
  }
}

async function gaveUp(what: string, thrown: unknown) {
  const said = `waited too long for: ${what}${thrown === undefined ? "" : `\nthe last look threw: ${thrown}`}`;
  const shown = openPages().at(-1);
  if (!shown) return said;
  const text = await Promise.race([shown.evaluate("document.body.innerText.slice(-700)"), Bun.sleep(3000).then(() => "")]).catch(() => "");
  await photo(shown, `failed-${what.replace(/[^a-z0-9]+/gi, "-").slice(0, 80)}`).catch(() => {});
  return [said, "--- the page ---", text, "--- console ---", ...shown.console.slice(-5)].join("\n");
}

/**
 * A server standing in for Hugging Face (`MANGO_HF_URL`): `files` maps a file's name to its bytes, served at
 * `/test/<id>/resolve/main/<name>`, with the `Range` of a download that goes on. A file goes out up to its half at once
 * and waits there, the connection open (a byte every ten seconds, so that the app does not give up on it), until the test calls `release()`: the download is on its way for exactly as long as
 * the test needs, with no clock to run against. `held` says which files wait (all of them by default); one asked again from
 * where it stopped (`Range`) waits at the half of what is missing.
 */
export async function modelServer(files: Record<string, Uint8Array>, held: (name: string) => boolean = () => true) {
  const requests: { path: string; range?: string }[] = [];
  let release!: () => void;
  let released!: Promise<void>;
  const hold = () => (released = new Promise<void>((ok) => (release = ok)));
  hold();
  const server = http.createServer((req, res) => {
    requests.push({ path: req.url ?? "", range: req.headers.range });
    const name = /^\/test\/[\w-]+\/resolve\/main\/([\w.-]+)$/.exec(req.url ?? "")?.[1];
    const bytes = name ? files[name] : undefined;
    if (!name || !bytes) return void res.writeHead(404).end("not there");
    const from = Number(/^bytes=(\d+)-$/.exec(req.headers.range ?? "")?.[1] ?? 0);
    res.writeHead(from ? 206 : 200, { "Content-Length": bytes.length - from, ...(from ? { "Content-Range": `bytes ${from}-${bytes.length - 1}/${bytes.length}` } : {}) });
    const half = from + Math.floor((bytes.length - from) / 2);
    if (!held(name)) return void res.end(bytes.subarray(from));
    res.write(bytes.subarray(from, half));
    const gone = new Promise<void>((ok) => res.once("close", ok));
    const waiting = released;
    void (async () => {
      // a byte every ten seconds: the app gives up on a download that sends nothing for a minute
      let sent = half;
      let over = false;
      void Promise.race([waiting, gone]).then(() => (over = true));
      while (!over) {
        await Promise.race([waiting, gone, Bun.sleep(10_000)]);
        if (!over) res.write(bytes.subarray(sent, ++sent));
      }
      if (!res.destroyed) res.end(bytes.subarray(sent));
    })();
  });
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  return {
    /** What `MANGO_HF_URL` is given. */
    base: `http://127.0.0.1:${(server.address() as net.AddressInfo).port}`,
    /** The requests the server received: the path and the `Range` header. */
    requests,
    /** Lets every file that waits go on to its end, and the ones asked from now on come whole. */
    release: () => release(),
    /** Holds the files asked from now on halfway again, after a `release()`. */
    hold: () => void hold(),
    close: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}

/** The text as the base64 of its UTF-8 bytes, with the URL alphabet and no padding: how the app writes a folder in an address. */
export const b64 = (text: string) => btoa(String.fromCharCode(...new TextEncoder().encode(text))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=/g, "");

/**
 * A click with the mouse (on a page, or on a world that has one as `p`), like a person: the menus and the switches answer to the pointer, not to `click()`. It takes the
 * first element of `selector` that is on, whose text starts with `label` (the `nth`, from 0), brings it into view and waits until it stands
 * still there by itself (a panel that slides in, a list that settles, a conversation that goes back to its end) before the pointer goes
 * down. Fails if there is none in 15 s.
 */
export async function mouseClick(from: Page | { p: Page }, selector: string, label = "", nth = 0) {
  const p = "p" in from ? from.p : from;
  const where = (scroll: boolean) =>
    p.evaluate(`(() => {
      const el = [...document.querySelectorAll(${JSON.stringify(selector)})].filter((e) => !e.disabled && !e.closest("[disabled], [aria-disabled='true']") && e.innerText.trim().startsWith(${JSON.stringify(label)}))[${nth}];
      if (${scroll}) el?.scrollIntoView({ block: "center" });
      const q = el?.getBoundingClientRect();
      const at = q && { x: q.x + q.width / 2, y: q.y + q.height / 2 };
      return at && q.width > 0 && q.height > 0 && at.x >= 0 && at.y >= 0 && at.x < innerWidth && at.y < innerHeight ? at : null;
    })()`) as Promise<{ x: number; y: number } | null>;
  const t0 = Date.now();
  for (;;) {
    // brought into view once, then only looked at: scrolling again at every look would hide what moves it back
    let before = await where(true);
    for (let still = 0, look = 0; look < 12; look++) {
      await Bun.sleep(60);
      const now = await where(false);
      still = before && now && before.x === now.x && before.y === now.y ? still + 1 : 0;
      before = now;
      if (!now || still < 3) continue;
      for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await p.send("Input.dispatchMouseEvent", { type, x: now.x, y: now.y, button: "left", clickCount: 1 });
      return;
    }
    if (Date.now() - t0 > 15_000) throw new Error(`not on the page, or never still (or off): ${selector} ${label}`);
  }
}

/** The ids of the processes that the kill of an app's tree ended, until `webViewsGone` has seen them gone. */
const treeOf = new WeakMap<ChildProcess, number[]>();

const running = (pid: number) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

/** Stops the app with all its processes (the engine, the agent, WebView2) and waits until it is gone. */
function stopTree(app: ChildProcess) {
  const ended = spawnSync("taskkill", ["/PID", String(app.pid), "/T", "/F"], { encoding: "utf8", windowsHide: true }).stdout ?? "";
  // taskkill names every process it ended, the app's parent (this one) too
  const pids = [...ended.matchAll(/PID (\d+)/g)].map((m) => Number(m[1])).filter((pid) => pid !== process.pid);
  if (pids.length) treeOf.set(app, pids);
  for (let waited = 0; waited < 10_000; waited += 20) {
    if (!running(app.pid!)) return;
    Bun.sleepSync(20);
  }
}

/**
 * WebView2's own processes of the environment in `root` outlive the app that started them for a moment and keep its user
 * data: an app started meanwhile fails with «the resource is in use». When every one of `apps` was stopped here, the processes
 * its tree held are the ones to wait for, and they are known by id. Otherwise (an app that went by itself, or none) the
 * processes are looked for by their command line, which holds the environment's folder, with an interpreter at every look.
 * What is still there after three seconds is stopped by id (the folder is the environment's own, so they are its processes).
 */
function webViewsGone(root: string, apps: ChildProcess[]) {
  if (apps.length && apps.every((app) => treeOf.has(app))) {
    const ended = apps.flatMap((app) => treeOf.get(app)!);
    for (let waited = 0; waited < 3000; waited += 20) {
      if (!ended.some(running)) {
        for (const app of apps) treeOf.set(app, []);
        return;
      }
      Bun.sleepSync(20);
    }
  }
  const find = `Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -like '*${root.replaceAll("'", "''")}*' } | ForEach-Object { $_.ProcessId }`;
  for (let waited = 0; waited < 30_000; waited += 500) {
    const ids = spawnSync("powershell", ["-NoProfile", "-Command", find], { encoding: "utf8", windowsHide: true }).stdout.split(/\s+/).filter(Boolean);
    if (!ids.length) return;
    if (waited >= 3000) for (const id of ids) spawnSync("taskkill", ["/PID", id, "/T", "/F"], { windowsHide: true });
    Bun.sleepSync(500);
  }
}

/** Stops every process launched in an environment that is still running, with its tree. */
function stopAll(launched: ChildProcess[]) {
  launched.filter((p) => p.exitCode === null && p.signalCode === null).forEach(stopTree);
}

/** Waits until nothing listens on the port any more: the processes of a closed app (WebView2's above all) can hold it for a few seconds, longer on a busy computer. */
async function portReleased(port: number, ms = 30_000) {
  for (let waited = 0; waited < ms; waited += 50) {
    const open = await new Promise<boolean>((ok) => {
      const s = net.connect(port, "127.0.0.1");
      s.once("connect", () => (s.destroy(), ok(true)));
      s.once("error", () => ok(false));
    });
    if (!open) return;
    await Bun.sleep(50);
  }
  throw new Error(`port ${port} is still held 30 s after the app was closed`);
}

/**
 * A port nothing listens on: the tests never use a fixed one, two trees testing together would meet on it. It is taken below the
 * range Windows gives to outgoing connections (from 49152): a port of that range that was just freed, while an app is started
 * again on it, is taken by the connection of another test.
 */
// A port is free when it is handed out, not when the app binds it: the process never hands the same one out twice.
const handedOut = new Set<number>();

export async function freePort(): Promise<number> {
  for (let attempt = 0; attempt < 200; attempt++) {
    const port = 20_000 + Math.floor(Math.random() * 29_000);
    if (handedOut.has(port)) continue;
    const free = await new Promise<boolean>((ok) => {
      const s = net.createServer();
      s.once("error", () => ok(false));
      s.listen(port, "127.0.0.1", () => s.close(() => ok(true)));
    });
    if (!free) continue;
    handedOut.add(port);
    return port;
  }
  throw new Error("no free port between 20000 and 49000 after 200 tries");
}

/** The folder where `build-agent.ps1` puts the agent (same rule, see the top of the file). */
function builtAgent() {
  const paths = path.join(LAUNCHER, "mango-paths.json");
  const chosen = fs.existsSync(paths) ? JSON.parse(fs.readFileSync(paths, "utf8")).opencode : undefined;
  return chosen ?? path.join(LAUNCHER, "opencode");
}

function copy(from: string, to: string) {
  fs.cpSync(from, to, { recursive: true, filter: (src) => !EXCLUDED.has(path.basename(src)) });
}

/** A data folder with the language fixed to Italian: the tests check the Italian texts. */
export function writeLanguage(data: string, language = "it") {
  fs.mkdirSync(data, { recursive: true });
  fs.writeFileSync(path.join(data, "settings.json"), JSON.stringify({ language }));
}

/**
 * `script`: the fake engine's steps (see fake-engine.rs), or a function that gives them knowing the folders of the
 * environment (the paths are born with the environment). `window`: the app with its window and WebView2 remote
 * debugging, to drive the web UI; without it, --service. `noDebug`: the window without that debugging. `env`: extra
 * variables for the app and what it starts. `context`: the context tokens of the fake model (default 16384).
 * `freeModelsFolder`: the distribution does not fix the models folder, which is then `<data>/models` and can be chosen.
 * `otherModels`: other catalog models after the fake one, in the given order, already on disk; `bytes` says how much
 * one of them (the fake one too) declares to weigh (1000 bytes by default: it fits any computer); `onRequest` marks some of them `on_request`
 * (the catalog does not trust them as agents). `args`: the arguments of the first
 * start (a folder to open). `noModels`: the models folder stays empty, the engines are there: the app opens with no model. `files`: the real size and
 * hash of the file of some models, which the app can then download (from `MANGO_HF_URL`, repository `test/<model>`,
 * revision `main`). `imageModels`: models that make images, after the fake one that writes, the first the catalog's
 * default for pictures; each has three files (`<id>-d.gguf`, `<id>-e.gguf`, `<id>-v.safetensors`, 1000 bytes each unless
 * `bytes` or `files` say otherwise) and `imagePresent` says which of them are already on disk. The image engine is the
 * fake one of app/crates/images (`fake-sd.exe`), installed for every build. `vision`: the fake model sees images (it has a
 * multimodal projector, an empty file). `strict`: the fake engine refuses what the strictest chat templates of real models
 * refuse (see fake-engine.rs), as an engine with such a model does. `harness`: the harness the fake model was given
 * (saved in the choices, as the model's detail saves it). `servers`: external servers already added (`servers.json`, no key),
 * each with one model, numbered `server-1`, `server-2`… in order.
 *
 * `start` returns when the app is in use: the agent answers (`service.json`) and, if a model is on disk, it is loaded,
 * so a test talks to it at once. `modelLoading`: it returns as soon as the agent answers, while the model still loads.
 * `loadHeld`: the same, and the model stays loading until the test calls `env.loading.release()`.
 */
type Options = { /** The window on the screen's own desktop (Windows' wheel and pointer): the only test that needs it is `zoom.test.ts`. */ onScreen?: boolean; /** The computer (what `MANGO_HARDWARE` reads, with what other programs hold on its cards in `used_mib`), `FAKE_COMPUTER` if not given. */ hardware?: object; freeModelsFolder?: boolean; onRequest?: string[]; window?: boolean; args?: string[]; otherModels?: string[]; bytes?: Record<string, number>; chunkMs?: number; noDebug?: boolean; env?: Record<string, string>; context?: number; noModels?: boolean; modelLoading?: boolean; loadHeld?: boolean; files?: Record<string, { size: number; sha256: string }>; imageModels?: string[]; imagePresent?: string[]; vision?: boolean; strict?: boolean; reasoning?: string[]; harness?: string; servers?: { url: string; model: string; ctx: number }[]; projectServersAsked?: boolean;
  /** The real catalog and the real profiles, with every model's files on the disk (empty) and the fake engine in the
   *  place of each one: a model is placed with its real memory on the hardware the test gives (`MANGO_HARDWARE`). */
  realCatalog?: boolean };

/**
 * Removes the environment's folder (hundreds of MB). Its files (WebView2's above all) stay locked for a few seconds after
 * the app exits: it retries every tenth of a second for `attempts` times (30 s), then fails with what it could not remove.
 */
export function removeRoot(root: string, attempts = 300) {
  for (let attempt = 1; ; attempt++) {
    try {
      return fs.rmSync(root, { recursive: true, force: true });
    } catch (error) {
      if (attempt === attempts) throw new Error(`the test environment ${root} could not be removed`, { cause: error });
      Bun.sleepSync(100);
    }
  }
}

/** Removes the keys the app saved in the Credential Manager for a data folder: their service is derived from its path. */
function removeCredentials(data: string) {
  const service = `.MangoCode-test-${createHash("sha256").update(data).digest("hex").slice(0, 12)}`;
  (spawnSync("cmdkey", ["/list"], { encoding: "utf8", windowsHide: true }).stdout ?? "")
    .split(/\r?\n/)
    .map((line) => line.replace(/^.*target=/, "").trim())
    .filter((target) => target.endsWith(service))
    .forEach((target) => spawnSync("cmdkey", [`/delete:${target}`], { windowsHide: true }));
}

export async function start(script: unknown[] | ((folders: { project: string; method: string }) => unknown[]), options: Options = {}): Promise<Environment> {
  if (options.window && !options.onScreen && !process.env.MANGO_OFF_SCREEN) {
    throw new Error("a test with the app's window runs under off-screen, or it opens the window on the screen: off-screen bun test --cwd integration <file>");
  }
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "mango-integration-"));
  const launched: ChildProcess[] = [];
  try {
    return await startIn(root, launched, script, options);
  } catch (error) {
    stopAll(launched);
    if (launched.length) webViewsGone(root, []);
    removeCredentials(path.join(root, "data"));
    try {
      removeRoot(root);
    } catch (removal) {
      throw new AggregateError([error, removal], `the start failed and its folder could not be removed: ${error}`);
    }
    throw error;
  }
}

async function startIn(
  root: string,
  launched: ChildProcess[],
  script: unknown[] | ((folders: { project: string; method: string }) => unknown[]),
  options: Options,
): Promise<Environment> {
  for (const f of [APP_EXE, FAKE_ENGINE_EXE]) if (!fs.existsSync(f)) throw new Error(`${f} is missing: cargo build -p mango-code -p engine`);
  const agent = process.env.MANGO_OPENCODE ?? builtAgent();
  if (!fs.existsSync(path.join(agent, "web", "mango-code.exe"))) throw new Error(`${path.join(agent, "web", "mango-code.exe")} is missing: app\\scripts\\build-agent.ps1`);
  const dist = path.join(root, "dist");
  copy(LAUNCHER, dist);
  for (const nm of ["node_modules", path.join("opencode-home", "node_modules")]) {
    // without them the agent starts with its plugins missing, and a test fails far from the cause
    if (!fs.existsSync(path.join(LAUNCHER, nm))) throw new Error(`${path.join(LAUNCHER, nm)} is missing: bun install in its folder`);
    fs.symlinkSync(path.join(LAUNCHER, nm), path.join(dist, nm), "junction");
  }
  const engines = path.join(root, "engines");
  // The models folder is the distribution's (`mango-paths.json`), which the user cannot change, unless the test wants to choose it.
  const models = path.join(root, options.freeModelsFolder ? path.join("data", "models") : "models");
  fs.mkdirSync(engines, { recursive: true });
  fs.mkdirSync(models, { recursive: true });
  // The fake general engine sits where the download puts it (`<engines>/llamacpp/<version>-<build>/`), for every build.
  const pictures = options.imageModels ?? [];
  fs.writeFileSync(
    path.join(dist, "mango-engines.json"),
    JSON.stringify({ llamacpp: { version: "fake", build: {} }, ...(pictures.length ? { sd: { version: "fake", exe: "sd-server.exe", build: {} } } : {}) }),
  );
  if (pictures.length && !fs.existsSync(FAKE_SD_EXE)) throw new Error(`${FAKE_SD_EXE} is missing: cargo build -p images`);
  // Every build is there, so the real plan finds the engine whatever build it picks for the test's computer.
  for (const b of ["cpu", "vulkan", "cuda-12", "cuda-13"]) {
    fs.mkdirSync(path.join(engines, "llamacpp", `fake-${b}`), { recursive: true });
    fs.copyFileSync(FAKE_ENGINE_EXE, path.join(engines, "llamacpp", `fake-${b}`, "llama-server.exe"));
    // The memory fit run before a start on dedicated cards: the fake says the cards hold what the plan asks.
    fs.copyFileSync(FAKE_FIT_EXE, path.join(engines, "llamacpp", `fake-${b}`, "llama-fit-params.exe"));
    if (!pictures.length) continue;
    fs.mkdirSync(path.join(engines, "sd", `fake-${b}`), { recursive: true });
    fs.copyFileSync(FAKE_SD_EXE, path.join(engines, "sd", `fake-${b}`, "sd-server.exe"));
  }
  const others = options.otherModels ?? [];
  const empty = options.noModels === true;
  if (!empty) for (const id of ["fake", ...others]) fs.writeFileSync(path.join(models, `${id}.gguf`), "");
  // Models whose chat template has the on/off switch of their reasoning: the app reads the levels it offers from there.
  if (!empty && options.reasoning?.length) {
    const text = (s: string) => {
      const bytes = Buffer.from(s, "utf8");
      const size = Buffer.alloc(8);
      size.writeBigUInt64LE(BigInt(bytes.length));
      return Buffer.concat([size, bytes]);
    };
    const u32 = (n: number) => {
      const b = Buffer.alloc(4);
      b.writeUInt32LE(n);
      return b;
    };
    const u64 = (n: number) => {
      const b = Buffer.alloc(8);
      b.writeBigUInt64LE(BigInt(n));
      return b;
    };
    const template =
      "{%- for m in messages %}<|im_start|>{{ m.role }}\n{{ m.content }}<|im_end|>\n{%- endfor %}" +
      "{%- if add_generation_prompt %}<|im_start|>assistant\n{%- if enable_thinking is defined and enable_thinking is false %}<think>\n\n</think>\n\n{%- else %}<think>\n{%- endif %}{%- endif %}";
    const string = (key: string, value: string) => Buffer.concat([text(key), u32(8), text(value)]);
    const gguf = Buffer.concat([Buffer.from("GGUF"), u32(3), u64(0), u64(2), string("general.architecture", "llama"), string("tokenizer.chat_template", template)]);
    for (const id of options.reasoning) fs.writeFileSync(path.join(models, `${id}.gguf`), gguf);
  }
  if (!empty && options.vision) fs.writeFileSync(path.join(models, "fake-mmproj.gguf"), "");
  const fakeModel = (gguf: string, label: string, size = 1000, onRequest = false, vision = false) => {
    const id = gguf.replace(/\.gguf$/, "");
    const file = options.files?.[id];
    return {
      label,
      gguf,
      ...(file ? { repo: `test/${id}`, revision: "main" } : {}),
      files: [{ path: gguf, size: file?.size ?? size, sha256: file?.sha256 ?? "0".repeat(64) }, ...(vision ? [{ path: "fake-mmproj.gguf", size: 1000, sha256: "0".repeat(64) }] : [])],
      ...(vision ? { mmproj: "fake-mmproj.gguf" } : {}),
      memory: { kv_kib_token: 1, state_mib: 0 },
      // the fake models reason, as most of the catalog: the reasoning chosen for them reaches the requests
      reasoning: true,
      ...(onRequest ? { on_request: true } : {}),
    };
  };
  const pictureModel = (id: string) => {
    const file = options.files?.[id];
    const names = { diffusion: `${id}-d.gguf`, encoder: `${id}-e.gguf`, vae: `${id}-v.safetensors` };
    return {
      label: `Picture ${id}`,
      license: "Apache-2.0",
      about: { it: `Disegna ${id}.`, en: `Draws ${id}.` },
      image: { ...names, steps: 4, cfg_scale: 1.0 },
      ...(file ? { repo: `test/${id}`, revision: "main" } : {}),
      files: Object.values(names).map((name) => ({ path: name, size: file?.size ?? options.bytes?.[id] ?? 1000, sha256: file?.sha256 ?? "0".repeat(64) })),
    };
  };
  for (const id of options.imagePresent ?? []) for (const name of ["d.gguf", "e.gguf", "v.safetensors"]) fs.writeFileSync(path.join(models, `${id}-${name}`), "");
  if (options.realCatalog) {
    const catalog = JSON.parse(fs.readFileSync(path.join(dist, "mango-models.json"), "utf8"));
    for (const model of Object.values(catalog.models) as { cloud?: unknown; gguf?: string; mmproj?: string; files?: { path: string }[] }[]) {
      if (model.cloud) continue;
      for (const rel of [model.gguf, model.mmproj, ...(model.files ?? []).map((f) => f.path)]) {
        if (!rel) continue;
        fs.mkdirSync(path.dirname(path.join(models, rel)), { recursive: true });
        fs.writeFileSync(path.join(models, rel), "");
      }
    }
    // the engines of the profiles, in the layout that serves the CUDA 12 build
    for (const engine of ["prism", "prism2", "toq"]) {
      fs.mkdirSync(path.join(engines, engine), { recursive: true });
      fs.copyFileSync(FAKE_ENGINE_EXE, path.join(engines, engine, "llama-server.exe"));
    }
  } else fs.writeFileSync(
    path.join(dist, "mango-models.json"),
    JSON.stringify({
      ctx: options.context ?? 16384,
      default: "fake",
      order: ["fake", ...others],
      ...(pictures.length ? { image_default: pictures[0] } : {}),
      models: {
        fake: fakeModel("fake.gguf", "Fake model", options.bytes?.fake, false, options.vision),
        ...Object.fromEntries(others.map((id) => [id, fakeModel(`${id}.gguf`, `Model ${id}`, options.bytes?.[id], options.onRequest?.includes(id))])),
        ...Object.fromEntries(pictures.map((id) => [id, pictureModel(id)])),
      },
    }),
  );
  fs.writeFileSync(path.join(dist, "mango-paths.json"), JSON.stringify({ llama: engines, ...(options.freeModelsFolder ? {} : { models }), opencode: agent }));

  const data = path.join(root, "data");
  writeLanguage(data);
  if (options.harness) fs.writeFileSync(path.join(data, "choices.json"), JSON.stringify({ models: { fake: { harness: options.harness } } }));
  if (options.servers) {
    const list = options.servers.map((s, i) => ({ id: `server-${i + 1}`, url: s.url, key: false, models: [{ id: s.model, ctx: s.ctx, images: false }], context: null }));
    fs.writeFileSync(path.join(data, "servers.json"), JSON.stringify({ list, default: null }));
  }
  const project = path.join(root, "project");
  fs.cpSync(path.join(REPO, "integration", "example"), project, { recursive: true });
  // The example project's MCP server is allowed, as the user does once in the window; `projectServersAsked` leaves it
  // to be asked. The approval is the file's servers as the mango-project plugin hashes them.
  if (!options.projectServersAsked) {
    const file = path.join(project, ".mcp.json");
    const servers = JSON.parse(fs.readFileSync(file, "utf8")).mcpServers;
    const hash = createHash("sha256").update(JSON.stringify(servers)).digest("hex");
    const settings = path.join(data, "settings.json");
    const json = JSON.parse(fs.readFileSync(settings, "utf8"));
    fs.writeFileSync(settings, JSON.stringify({ ...json, mcpApproved: { [path.resolve(file).toLowerCase()]: hash } }));
  }
  const method = path.join(root, "method");
  fs.cpSync(path.join(REPO, "integration", "example-method"), method, { recursive: true });
  const scriptFile = path.join(root, "script.json");
  fs.writeFileSync(scriptFile, JSON.stringify(typeof script === "function" ? script({ project, method }) : script));
  const engineLog = path.join(root, "engine-requests.jsonl");
  const [agentPort, enginePort] = [await freePort(), await freePort()];
  // Remote debugging goes through an environment variable that applies to ALL the process's WebView2s, Preview
  // panel included (it replaces its port): the panel tests keep it off.
  const cdp = options.window && !options.noDebug ? await freePort() : undefined;

  const hardware = path.join(root, "hardware.json");
  fs.writeFileSync(hardware, JSON.stringify(options.hardware ?? FAKE_COMPUTER));

  const temp = path.join(root, "temp");
  fs.mkdirSync(temp);
  // The fake engines say they are loading until this file exists (see fake-engine.rs).
  const loaded = path.join(root, "engine-loaded");
  if (!options.loadHeld) fs.writeFileSync(loaded, "");

  const appEnv = {
    // Nothing of the app's own from the shell or from a test before this one; the temporary folder is the environment's too.
    ...Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^(MANGO|OPENCODE)_/i.test(name))),
    TEMP: temp,
    TMP: temp,
    MANGO_HARDWARE: hardware,
    MANGO_DIST: dist,
    MANGO_DATA: data,
    MANGO_AGENT_PORT: String(agentPort),
    MANGO_ENGINE_PORT: String(enginePort),
    FAKE_ENGINE_SCRIPT: scriptFile,
    FAKE_ENGINE_LOG: engineLog,
    FAKE_ENGINE_LOADED_FILE: loaded,
    FAKE_ENGINE_CHUNK_MS: String(options.chunkMs ?? 20),
    ...(options.strict ? { FAKE_ENGINE_STRICT: "1" } : {}),
    // Where the app makes a project, and the folder of the conversations without one: never the user's Documents.
    MANGO_PROJECTS_FOLDER: path.join(root, "projects"),
    // A test never shows a Windows notification or writes the app's entry for them: they go to this file.
    MANGO_NOTIFICATIONS_FILE: path.join(root, "notifications.jsonl"),
    ...(cdp ? { WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${cdp}` } : {}),
    ...options.env,
  } as Record<string, string>;
  const launch = (args: string[] = []) => {
    // an app that was stopped leaves its WebView2 for a moment: one that is started meanwhile would not find its folder free
    if (launched.length > 0 && !launched.some((app) => running(app.pid!))) webViewsGone(root, launched);
    const app = spawn(APP_EXE, [...(options.window ? [] : ["--service"]), ...args], { env: appEnv, stdio: "ignore" });
    launched.push(app);
    return app;
  };
  const env: Environment = {
    root, data, project, method, engineLog, agent: "", engine: "", app: launch(options.args), appEnv, cdp, modelsDir: models, enginesDir: engines,
    launch,
    loading: { hold: () => fs.rmSync(loaded, { force: true }), release: () => fs.writeFileSync(loaded, "") },
    restart: async (between) => {
      // With the tree of its processes (WebView2's too): the new start takes the same debugging port again.
      stopTree(env.app);
      // A new app that finds the debugging port still taken shows no page at all.
      if (cdp) await portReleased(cdp);
      await between?.();
      env.app = launch();
    },
    close: () => {
      stopAll(launched);
      webViewsGone(root, launched);
      removeCredentials(data);
      removeRoot(root);
    },
  };
  const serviceFile = path.join(data, "service.json");
  const t0 = Date.now();
  while (!fs.existsSync(serviceFile)) {
    if (env.app.exitCode !== null) throw new Error(`the app closed (code ${env.app.exitCode}); log in ${path.join(data, "logs")}`);
    if (Date.now() - t0 > 180_000) {
      env.close();
      throw new Error(`no service.json after 180 s; log in ${path.join(data, "logs")}`);
    }
    await Bun.sleep(50);
  }
  const service = JSON.parse(fs.readFileSync(serviceFile, "utf8"));
  env.agent = service.agent;
  env.engine = service.engine;
  // A start meant to fail (`noModels` with a reason) is the test's to read; any other failed start stops here, with its reason.
  if (empty) return env;
  if (service.reason) throw new Error(`the app could not start: ${service.reason}; log in ${path.join(data, "logs")}`);
  if (options.modelLoading || options.loadHeld) return env;
  // The model loads after the agent answers, in the background.
  for (;;) {
    const state = await (await fetch(`${env.engine}/engine`)).json();
    if (state.phase === "running") return env;
    if (state.failed || Date.now() - t0 > 180_000) {
      env.close();
      throw new Error(`the model did not load: ${JSON.stringify(state)}; log in ${path.join(data, "logs")}`);
    }
    await Bun.sleep(50);
  }
}
