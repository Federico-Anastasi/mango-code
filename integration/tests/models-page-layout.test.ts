// The Models page in the app's real window: it says in one line which folder it looks for the models in, with a way to change
// it, and the group of the models a user added that are not on the computer is named for what it is. A model is added from a
// file with the real Windows picker, and its file is taken away. The photos (both themes, wide and narrow) are kept in the
// folder `MANGO_TEST_SCREENSHOTS` names, if it is set.
// `off-screen bun test --cwd integration tests/models-page-layout.test.ts`, after `cargo build -p mango-code -p engine` in app/
// and `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { windowPage, type Page } from "./cdp";
import { answer } from "./dialog";
import { mouseClick, photo, start, waitUntil, type Environment } from "./environment";
import { atSizes, colourScheme } from "./window";

let env: Environment;
let p: Page;

const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;
const titles = () => p.evaluate(`[...document.querySelectorAll("h3")].map((title) => title.textContent)`) as Promise<string[]>;
const openModels = async () => {
  await p.send("Page.navigate", { url: `${env.agent}/settings?section=models` });
  await waitUntil(() => exists('[data-component="settings-models"]'), "Settings › Models");
};

beforeAll(async () => {
  env = await start([{ text: "Here I am." }], { window: true, freeModelsFolder: true, otherModels: ["second"] });
  p = await windowPage(env.cdp!, env.agent, 120_000);
  await waitUntil(() => p.evaluate(`location.href === ${JSON.stringify(env.agent + "/")}`), "the window on the home");
  await openModels();

  // a file of the user, with a header only, taken away once the model is added
  const mine = path.join(env.root, "elsewhere", "my-model.gguf");
  fs.mkdirSync(path.dirname(mine), { recursive: true });
  const string = (s: string) => {
    const bytes = Buffer.from(s);
    const length = Buffer.alloc(8);
    length.writeBigUInt64LE(BigInt(bytes.length));
    return Buffer.concat([length, bytes]);
  };
  const header = Buffer.alloc(24);
  header.write("GGUF", 0);
  header.writeUInt32LE(3, 4);
  header.writeBigUInt64LE(0n, 8);
  header.writeBigUInt64LE(1n, 16);
  const type = Buffer.alloc(4);
  type.writeUInt32LE(8);
  fs.writeFileSync(mine, Buffer.concat([header, string("general.architecture"), type, string("zzz-test"), Buffer.alloc(1024 * 1024)]));
  await mouseClick(p, '[data-action="settings-other-model-file"]');
  const picked = await answer(env.app.pid!, "-Path", mine);
  expect(picked.code, picked.output).toBe(0);
  await waitUntil(() => exists('[data-slot="settings-other-analysis"]'), "the analysis of the file");
  await mouseClick(p, '[data-action="settings-other-model-add"]');
  await waitUntil(() => exists('[data-model-row="local-my-model"]'), "the model added");
  fs.rmSync(mine);
  await env.restart();
  p = await windowPage(env.cdp!, env.agent, 120_000);
  await openModels();
}, 300_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("the page says which folder it looks in, and its link leads to the row that changes it", async () => {
  await waitUntil(() => exists('[data-slot="settings-models-folder-line"]'), "the line about the folder");
  const line = (await p.evaluate(`document.querySelector('[data-slot="settings-models-folder-line"]').innerText`)) as string;
  expect(line).toContain(`Cerco i modelli in ${env.modelsDir}.`);
  expect(line).toContain("Si cambia in Computer");
  await mouseClick(p, '[data-action="settings-models-folder-change"]');
  await waitUntil(() => exists('[data-action="settings-folder-change"]'), "Settings › Computer, the row of the models folder");
  await openModels();
});

test("a model the user added whose file is gone is in a group that says it is not on the computer", async () => {
  await waitUntil(async () => (await titles()).includes("Aggiunti da te, non sul computer"), "the group");
  expect(await titles()).not.toContain("Aggiunti da te, da scaricare");
  expect(await p.evaluate(`document.querySelector('[data-model-row="local-my-model"]') !== null`)).toBe(true);
});

test("pictures: light and dark, wide and narrow", async () => {
  for (const scheme of ["light", "dark"] as const) {
    await colourScheme(p, scheme);
    await atSizes(env.app.pid!, p, [[1360, 900], [390, 800]], async (width) => {
      await openModels();
      await waitUntil(() => exists('[data-slot="settings-models-folder-line"]'), "the line about the folder");
      await p.evaluate(`document.querySelector('[data-slot="settings-models-folder-line"]').scrollIntoView({ block: "start" })`);
      await photo(p, `models-page-${scheme}-${width}-top`);
      await waitUntil(() => exists('[data-model-row="local-my-model"]'), "the row of the model added by the user");
      await p.evaluate(`document.querySelector('[data-model-row="local-my-model"]').scrollIntoView({ block: "center" })`);
      await photo(p, `models-page-${scheme}-${width}-group`);
    });
  }
});
