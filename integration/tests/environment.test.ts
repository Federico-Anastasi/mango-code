// The test environment cleans after itself: its folder (hundreds of MB while the app runs) is removed when it is
// closed and also when the start fails. Run in a temporary folder of its own, so that it sees only its own leftovers.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { FAKE_COMPUTER, freePort, installedChrome, removeRoot, start, waitUntil } from "./environment";

let scratch: string;
/** What the environments left in the temporary folder (the app and its engine have temporary files of their own). */
const leftovers = () => fs.readdirSync(scratch).filter((name) => name.startsWith("mango-integration-"));
const saved = { TEMP: process.env.TEMP, TMP: process.env.TMP };

beforeAll(() => {
  scratch = fs.mkdtempSync(path.join(os.tmpdir(), "mango-environment-test-"));
  process.env.TEMP = scratch;
  process.env.TMP = scratch;
});

afterAll(() => {
  process.env.TEMP = saved.TEMP;
  process.env.TMP = saved.TMP;
  fs.rmSync(scratch, { recursive: true, force: true });
});

test("a start that fails leaves no folder behind", async () => {
  await expect(
    start(() => {
      throw new Error("the script cannot be made");
    }),
  ).rejects.toThrow("the script cannot be made");
  expect(leftovers()).toEqual([]);
}, 60_000);

test("a folder that a process holds open fails the removal with what it could not remove, and goes once the process lets go", async () => {
  const folder = fs.mkdtempSync(path.join(scratch, "it's held-"));
  const file = path.join(folder, "held.txt");
  fs.writeFileSync(file, "x");
  // Opened for reading and sharing only reading: Windows will not delete the file, or the folder, while the process is there.
  const holder = spawn(
    "powershell.exe",
    ["-NoProfile", "-NonInteractive", "-Command", "$f = [IO.File]::Open($env:HELD_FILE, 'Open', 'Read', 'Read'); Write-Output 'held'; Start-Sleep -Seconds 120"],
    { stdio: ["ignore", "pipe", "ignore"], windowsHide: true, env: { ...process.env, HELD_FILE: file } },
  );
  try {
    await new Promise<void>((resolve) => holder.stdout.on("data", (data) => String(data).includes("held") && resolve()));
    let failure: unknown;
    try {
      removeRoot(folder, 2);
    } catch (error) {
      failure = error;
    }
    expect(String(failure)).toContain("could not be removed");
    expect((failure as Error).cause).toMatchObject({ code: "EBUSY" });
    expect(fs.existsSync(folder)).toBe(true);

    // the holder is stopped by its own id; the removal that was waiting for it then succeeds
    const gone = new Promise((resolve) => holder.once("exit", resolve));
    process.kill(holder.pid!);
    await gone;
    removeRoot(folder);
    expect(fs.existsSync(folder)).toBe(false);
  } finally {
    if (holder.exitCode === null) process.kill(holder.pid!);
  }
}, 60_000);

test("closing the environment stops the apps launched in it by hand and removes the keys the app saved for it in the Credential Manager", async () => {
  const env = await start([{ text: "Done." }]);
  const target = `MANGO_SERVER_KEY_SERVER_1.MangoCode-test-${createHash("sha256").update(env.data).digest("hex").slice(0, 12)}`;
  const listed = () => (spawnSync("cmdkey", ["/list"], { encoding: "utf8" }).stdout ?? "").includes(`target=${target}`);
  spawnSync("cmdkey", [`/generic:${target}`, "/user:MANGO_SERVER_KEY_SERVER_1", "/pass:invented-key"], { windowsHide: true });
  expect(listed()).toBe(true);
  // A start while the app runs hands over to it and exits on its own: the one that stays is the start of an app that is not running.
  const first = env.app;
  const stopped = new Promise((resolve) => first.once("exit", resolve));
  spawnSync("taskkill", ["/PID", String(first.pid), "/T", "/F"]);
  await stopped;
  const second = env.launch([]);
  await Bun.sleep(3000);
  // The start is this test's own child: its exit is read from the child, not from a process id that the system may give to another.
  expect(second.exitCode).toBeNull();
  const closed = new Promise<void>((resolve) => second.once("exit", () => resolve()));
  env.close();
  await Promise.race([closed, Bun.sleep(10_000).then(() => Promise.reject(new Error("the app launched by hand was still running 10 s after the environment closed")))]);
  expect(listed()).toBe(false);
  expect(leftovers()).toEqual([]);
}, 240_000);

test("Chrome is found in whichever of its places Windows installed it, and missing from all the error names them", () => {
  const places = { ProgramFiles: path.join(scratch, "for-everyone"), "ProgramFiles(x86)": path.join(scratch, "32-bit"), LOCALAPPDATA: path.join(scratch, "for-the-user") };
  const before = Object.fromEntries(Object.keys(places).map((name) => [name, process.env[name]]));
  Object.assign(process.env, places);
  try {
    expect(() => installedChrome()).toThrow(places.LOCALAPPDATA);
    const exe = path.join(places["ProgramFiles(x86)"], "Google", "Chrome", "Application", "chrome.exe");
    fs.mkdirSync(path.dirname(exe), { recursive: true });
    fs.writeFileSync(exe, "");
    expect(installedChrome()).toBe(exe);
  } finally {
    Object.assign(process.env, before);
  }
});

test("a test with the window refuses to open it on the screen: it needs off-screen, unless it says it is on the screen", async () => {
  const before = process.env.MANGO_OFF_SCREEN;
  delete process.env.MANGO_OFF_SCREEN;
  try {
    await expect(start([{ text: "Done." }], { window: true })).rejects.toThrow("off-screen");
    expect(leftovers()).toEqual([]);
  } finally {
    if (before !== undefined) process.env.MANGO_OFF_SCREEN = before;
  }
});

test("the app runs on a made-up computer, the test holds the model's loading for as long as it needs, and closing the environment removes the folder", async () => {
  const env = await start([{ text: "Done." }], { loadHeld: true });
  try {
    const computer = await (await fetch(`${env.engine}/control/computer`)).json();
    expect(computer.gpus.map((g: { name: string }) => g.name)).toEqual(FAKE_COMPUTER.gpus.map((g) => g.name));
    expect(computer.cpu).toBe(FAKE_COMPUTER.cpu.name);
    const phase = async () => ((await (await fetch(`${env.engine}/engine`)).json()) as { phase: string }).phase;
    await waitUntil(async () => (await phase()) === "starting", "the model loading");
    env.loading.release();
    await waitUntil(async () => (await phase()) === "running", "the model loaded once released");
  } finally {
    env.close();
  }
  expect(fs.existsSync(env.root)).toBe(false);
  expect(leftovers()).toEqual([]);
}, 240_000);

test("a free port can be listened on", async () => {
  const port = await freePort();
  const server = net.createServer();
  await new Promise<void>((ok, fail) => server.once("error", fail).listen(port, "127.0.0.1", ok));
  server.close();
});
