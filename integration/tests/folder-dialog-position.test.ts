// The Windows folder picker and file pickers (the models' and the message box's) open at the centre of the app's window, not at its corner. The window is put
// away from the screen's corner first, then the real picker is opened from Settings and the test reads where it is
// (`selector.ps1 -Rect`) against where the window is. Fake engine, no GPU.
// `off-screen bun test --cwd integration tests/folder-dialog-position.test.ts`, after `cargo build -p mango-code -p engine` in app/
// and `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { windowPage, type Page } from "./cdp";
import { answer } from "./dialog";
import { MangoCode, find } from "../client/mango-code";
import { b64, mouseClick, start, waitUntil, type Environment } from "./environment";

let env: Environment;
let p: Page;

const appPid = () => JSON.parse(fs.readFileSync(path.join(env.data, "service.json"), "utf8")).pid as number;
const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;

/** Puts the window at `left`, `top` of the screen, keeping its size. */
function moveWindow(pid: number, left: number, top: number) {
  const script = `
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public class M {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int hh, uint f);
}
'@
[M]::SetProcessDPIAware() | Out-Null
$h = (Get-Process -Id ${pid}).MainWindowHandle
[M]::SetWindowPos($h, [IntPtr]::Zero, ${left}, ${top}, 0, 0, 0x0005) | Out-Null`;
  const run = spawnSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" });
  if (run.status !== 0) throw new Error(`the window could not be moved: ${run.stderr}`);
}

const rect = (output: string, name: string) => {
  const found = new RegExp(`^${name}: (-?\\d+) (-?\\d+) (-?\\d+) (-?\\d+)`, "m").exec(output);
  if (!found) throw new Error(`no «${name}» in: ${output}`);
  const [left, top, right, bottom] = found.slice(1).map(Number) as [number, number, number, number];
  return { left, top, right, bottom };
};

beforeAll(async () => {
  env = await start([{ text: "Here I am." }], { window: true, freeModelsFolder: true });
  p = await windowPage(env.cdp!, env.agent, 120_000);
  await waitUntil(() => p.evaluate(`location.href === ${JSON.stringify(env.agent + "/")}`), "the window on the home");
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

// Windows puts such a picker at the owner's top-left corner and then sizes it: the centre is read until it has settled there.
const CENTRED = 4;

/** Opens the picker with `open`, reads where it is against the window until it is at the centre, and cancels it. */
async function seenOverWindow(open: () => Promise<void>) {
  moveWindow(appPid(), 260, 180);
  await open();
  const look = async () => {
    const seen = await answer(appPid(), "-Rect");
    expect(seen.code, seen.output).toBe(0);
    const dialog = rect(seen.output, "dialog");
    const window = rect(seen.output, "window");
    return {
      output: seen.output,
      dx: (dialog.left + dialog.right) / 2 - (window.left + window.right) / 2,
      dy: (dialog.top + dialog.bottom) / 2 - (window.top + window.bottom) / 2,
    };
  };
  let seen = await look();
  for (let looks = 1; looks < 10 && (Math.abs(seen.dx) > CENTRED || Math.abs(seen.dy) > CENTRED); looks++) seen = await look();
  await answer(appPid(), "-Cancel");
  return seen;
}

test("«Change…» of the models folder opens the picker at the centre of the app's window", async () => {
  const change = '[data-action="settings-folder-change"]';
  const seen = await seenOverWindow(async () => {
    await p.send("Page.navigate", { url: `${env.agent}/settings?section=computer` });
    await waitUntil(() => exists(`${change}:not([disabled])`), "«Cambia…» ready");
    await mouseClick(p, change);
  });
  expect(Math.abs(seen.dx), seen.output).toBeLessThanOrEqual(CENTRED);
  expect(Math.abs(seen.dy), seen.output).toBeLessThanOrEqual(CENTRED);
});

test("«Choose a file…» of another model opens its picker at the centre of the app's window", async () => {
  const file = '[data-action="settings-other-model-file"]';
  const seen = await seenOverWindow(async () => {
    await p.send("Page.navigate", { url: `${env.agent}/settings?section=models` });
    await waitUntil(() => exists(`${file}:not([disabled])`), "«Scegli un file…» ready");
    await mouseClick(p, file);
  });
  expect(Math.abs(seen.dx), seen.output).toBeLessThanOrEqual(CENTRED);
  expect(Math.abs(seen.dy), seen.output).toBeLessThanOrEqual(CENTRED);
});

test("«File» of the message box opens its picker at the centre of the app's window, saying what it picks", async () => {
  const id = await new MangoCode((await find(env.data))!).createSession(env.project, { title: "A conversation" });
  await p.send("Page.navigate", { url: `${env.agent}/${b64(env.project)}/session/${id}` });
  await waitUntil(() => exists('[data-action="prompt-attach"]'), "the message box");
  const seen = await seenOverWindow(async () => {
    await mouseClick(p, '[data-action="prompt-attach"]');
    await waitUntil(() => exists('[role="menuitem"]'), "the menu of the + button");
    await mouseClick(p, '[role="menuitem"]', "File");
  });
  expect(Math.abs(seen.dx), seen.output).toBeLessThanOrEqual(CENTRED);
  expect(Math.abs(seen.dy), seen.output).toBeLessThanOrEqual(CENTRED);
  expect(seen.output).toContain("picker: Scegli i file");
});
