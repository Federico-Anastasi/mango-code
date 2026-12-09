// Settings › Computer on a laptop with only the processor's graphics (`MANGO_HARDWARE`, development builds only): the row
// of the integrated graphics shows the memory it may borrow, shared with the RAM, with its switch off; turned on, the
// choice is saved and the model in use loads again on it. Fake engine. `bun test --cwd integration`, after
// `cargo build -p mango-code -p engine` in app/.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { type Environment, photo, start, waitFor, waitUntil } from "./environment";
import { windowPage, type Page } from "./cdp";
import { resizeWindow } from "./window";

const RADEON = "AMD Radeon(TM) Graphics";

let env: Environment;
let p: Page;

beforeAll(async () => {
  env = await start([{ text: "Done." }], {
    window: true,
    hardware: {
      gpus: [{ index: 0, name: RADEON, vendor: "amd", memory_mib: 512, shared_mib: 7700, cuda_driver: null, cc: null }],
      cpu: { name: "AMD Ryzen 7 5825U", cores: 8, avx2: true, avx512: false },
      ram_mib: 15700,
    },
  });
  p = await windowPage(env.cdp!, env.agent);
  await resizeWindow(env.app.pid!, p, 1280, 900);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

const choices = () => {
  const file = path.join(env.data, "choices.json");
  return fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : {};
};

const engineGpus = async (): Promise<string[]> =>
  ((await (await fetch(`${env.engine}/engine`)).json()).gpus as { name: string }[]).map((g) => g.name);

test("Computer: the integrated graphics is off at first, shows the memory it may borrow, and once on the model runs there", async () => {
  expect(await engineGpus()).toEqual([]);
  await p.send("Page.navigate", { url: `${env.agent}/settings?section=computer` });
  const row = `document.querySelector('[data-component="settings-computer"] [data-action="settings-gpu-used"][data-gpu=${JSON.stringify(RADEON)}]')`;
  await waitFor(p, `!!${row}`, 30_000);
  const toggle = `${row}.querySelector('input')`;
  const text: string = await p.evaluate(`document.querySelector('[data-component="settings-computer"]').textContent`);
  expect(text).toContain(`${RADEON} · `);
  expect(text).toContain("(condivisi con la RAM)");
  // one card alone: nothing to choose between one card and all the cards
  const smallModels = `!!document.querySelector('[data-action="settings-small-models"]')`;
  expect(await p.evaluate(smallModels)).toBe(false);
  expect(await p.evaluate(`${toggle}.checked`)).toBe(false);
  expect(await p.evaluate(`${toggle}.disabled`)).toBe(false);

  await p.evaluate(`${toggle}.click()`);
  await waitUntil(() => choices().computer?.integrated === true, "the choice saved", 20_000);
  await waitFor(p, `${toggle}.checked === true`);
  await waitUntil(async () => (await engineGpus()).includes(RADEON), "the model on the integrated graphics", 60_000);
  expect(await p.evaluate(smallModels)).toBe(false);
  await photo(p, "mango-settings-integrated-graphics");

  await p.evaluate(`${toggle}.click()`);
  await waitUntil(() => choices().computer?.integrated === false, "the choice off", 20_000);
  await waitUntil(async () => (await engineGpus()).length === 0, "the model back on the processor", 60_000);
}, 180_000);
