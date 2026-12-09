// The window is born in the theme the user chose, whatever Windows' own is: the app's first page (it stays in the window when
// the start fails, here on the engine's port, which another program holds) and, once the agent runs, the interface. A theme
// chosen while the app runs reaches the window at once. Fake engine, no GPU.
// `off-screen bun test --cwd integration tests/window-theme.test.ts`, after `cargo build -p mango-code -p engine` in app/ and
// `app\scripts\build-agent.ps1`.

import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { page, windowPage, type Page } from "./cdp";
import { start, waitUntil, type Environment } from "./environment";

let failed: Environment | undefined;
let env: Environment | undefined;
let p: Page | undefined;
let busy: net.Server | undefined;

afterEach(() => {
  p?.close();
  p = undefined;
});

afterAll(() => {
  busy?.close();
  failed?.close();
  env?.close();
});

const prefersDark = () => p!.evaluate(`matchMedia("(prefers-color-scheme: dark)").matches`) as Promise<boolean>;
/** The perceived brightness of the page's ground, from 0 to 255. */
const ground = () =>
  p!.evaluate(`(() => { const [r, g, b] = getComputedStyle(document.documentElement).backgroundColor.match(/[0-9.]+/g).map(Number); return (299 * r + 587 * g + 114 * b) / 1000; })()`) as Promise<number>;

const remember = (data: string, scheme: string) =>
  fs.writeFileSync(path.join(data, "ui-state.json"), JSON.stringify({ version: 1, imported: true, entries: { "opencode-color-scheme": scheme }, drafts: {}, superseded: {} }));

// One app whose start fails (the engine's port is held): for each theme it is started again with that theme in its saved state.
describe("the app's first page", () => {
  beforeAll(async () => {
    busy = net.createServer();
    await new Promise<void>((ok) => busy!.listen(0, "127.0.0.1", ok));
    failed = await start([{ text: "ok" }], {
      window: true,
      noModels: true,
      env: { MANGO_ENGINE_PORT: String((busy.address() as net.AddressInfo).port) },
    });
  }, 200_000);

  for (const [scheme, dark] of [["dark", true], ["light", false]] as const) {
    test(`with the ${scheme} theme chosen, the first page and the interface are in it`, async () => {
      await failed!.restart(async () => remember(failed!.data, scheme));
      p = await page(failed!.cdp!, (t) => t.url.includes("tauri.localhost"), 90_000);
      expect(await prefersDark()).toBe(dark);
      expect((await ground()) < 128).toBe(dark);
    }, 120_000);
  }
});

test("a theme chosen while the app runs reaches the window, and the next start is in it", async () => {
  env = await start([{ text: "ok" }], { window: true });
  await env.restart(async () => remember(env!.data, "light"));
  p = await windowPage(env.cdp!, env.agent);
  expect(await prefersDark()).toBe(false);
  await p.evaluate(`window.__MANGO_DESKTOP__.uiState.apply([{ area: "entries", key: "opencode-color-scheme", value: "dark" }])`);
  await waitUntil(prefersDark, "the window dark", 20_000);
  p.close();
  await env.restart();
  p = await windowPage(env.cdp!, env.agent);
  expect(await prefersDark()).toBe(true);
}, 240_000);
