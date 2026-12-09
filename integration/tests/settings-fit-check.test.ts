// Settings › Models, a model on several cards: the row does not say it fits before the engine's own projection says so. With the
// cards chosen as «All», the row says it is asking the engine, then (the fake tool projects more than the cards hold) says which
// card is short and what runs the model (the processor: 27B of weights do not fit one card), offers no context, and goes back to its steps with «Automatico». The Where line keeps its place.
// Clicked with the mouse in the app's real window, on a computer with three cards (`MANGO_HARDWARE`), the real catalog, a fake engine.
// `off-screen bun test --cwd integration tests/settings-fit-check.test.ts`, after `cargo build` in app/ and `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { windowPage, type Page } from "./cdp";
import { mouseClick, photo, start, waitUntil, type Environment } from "./environment";

const nvidia = (index: number, name: string, memory_mib: number, cc: [number, number]) => ({ index, name, vendor: "nvidia", memory_mib, shared_mib: 0, cuda_driver: [12, 6], cc });
const hardware = {
  gpus: [nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, [8, 6]), nvidia(1, "NVIDIA GeForce GTX 1080", 8192, [6, 1]), nvidia(2, "NVIDIA GeForce GTX 1660 SUPER", 6144, [7, 5])],
  cpu: { name: "Fake CPU", cores: 8, avx2: true, avx512: false },
  ram_mib: 65_536,
};
const MODEL = "3.8";
const row = `[data-model-row="${MODEL}"]`;

let env: Environment;
let p: Page;

const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;
const saved = () => JSON.parse(fs.readFileSync(path.join(env.data, "choices.json"), "utf8")).models?.[MODEL] ?? {};
const reason = () => p.evaluate(`document.querySelector(${JSON.stringify(`${row} [data-slot="settings-model-where-reason"]`)})?.innerText ?? ""`) as Promise<string>;

beforeAll(async () => {
  // the fake tool projects 40 GB of compute buffer on the first card, whatever the context: no choice of several cards holds it
  env = await start([{ text: "Done." }], { window: true, realCatalog: true, hardware, env: { FAKE_FIT_PRINT: "1000:100:40000,1000:100:100,1000:100:100" } });
  p = await windowPage(env.cdp!, env.agent);
}, 300_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("all the cards: the engine is asked, then says why the model does not run there and what does", async () => {
  await p.send("Page.navigate", { url: `${env.agent}/settings?section=models` });
  await waitUntil(() => exists(`${row} > button`), "the model in the list");
  await mouseClick(p, `${row} > button`);
  await waitUntil(() => exists(`${row} [data-slot="settings-model-detail"]`), "the choices of the model");

  await mouseClick(p, `${row} [data-action="settings-model-where"] button`, "Tutte le schede");
  await waitUntil(() => saved().where === "all", "the choice saved");
  // the verdict is the engine's: «Ci sta» is not said for several cards before it answered
  await waitUntil(async () => /il motore non fa girare/.test(await reason()), "the engine's refusal in words", 60_000);
  const said = await reason();
  expect(said).toContain("NVIDIA GeForce RTX 3060 Ti");
  expect(said).toContain("Ci sta con il processore");
  expect(said).not.toContain("Ci sta nella memoria delle schede video");
  await waitUntil(() => exists(`${row} [data-slot="settings-model-context-none"]`), "no context offered");
  await photo(p, "mango-fit-check-refused");

  await mouseClick(p, `${row} [data-action="settings-model-where"] button`, "Automatico");
  await waitUntil(() => (saved().where ?? "auto") === "auto", "automatic saved");
  await waitUntil(() => exists(`${row} [data-action="settings-model-context"]`), "the steps back");
  // this model has a setup tailored to the PC: «Automatico» runs it, and the engine's refusal of the plain plan is gone
  expect(await reason()).toContain("assetto su misura");
}, 240_000);
