// Settings › Models, the Context row of a model that does not fit the cards chosen by hand: the row stays and says that no
// context fits (the reason is in the line under «Dove gira»), and goes back to its steps with «Automatico». Clicked with the
// mouse in the app's real window, on a computer with three cards (`MANGO_HARDWARE`), the real catalog, a fake engine.
// `off-screen bun test --cwd integration tests/settings-context-none.test.ts`, after `cargo build` in app/ and
// `app\scripts\build-agent.ps1`. The picture is kept in the folder `MANGO_TEST_SCREENSHOTS` names, if it is set.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { windowPage, type Page } from "./cdp";
import { mouseClick, photo, start, waitUntil, type Environment } from "./environment";

const nvidia = (index: number, name: string, memory_mib: number, cc: [number, number]) => ({ index, name, vendor: "nvidia", memory_mib, shared_mib: 0, cuda_driver: [12, 6], cc });
const SMALL = "NVIDIA GeForce GTX 1660 SUPER";
const hardware = {
  gpus: [nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, [8, 6]), nvidia(1, "NVIDIA GeForce GTX 1080", 8192, [6, 1]), nvidia(2, SMALL, 6144, [7, 5])],
  cpu: { name: "Fake CPU", cores: 8, avx2: true, avx512: false },
  ram_mib: 65_536,
};
// the 27B model of the catalog: 14 GB of weights, more than the 6 GB card holds at any context
const MODEL = "3.8";
const row = `[data-model-row="${MODEL}"]`;

let env: Environment;
let p: Page;

const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;
const saved = () => JSON.parse(fs.readFileSync(path.join(env.data, "choices.json"), "utf8")).models?.[MODEL] ?? {};

/** A click with the mouse on the switch of the card called `name`, once it is on the page. The card switches stay on while a choice is being saved. */
async function clickCardSwitch(name: string) {
  const find = `(() => {
    const card = [...document.querySelectorAll(${JSON.stringify(`${row} .settings-page-card`)})].find((e) => e.innerText.trim().startsWith(${JSON.stringify(name)}));
    const input = card?.querySelector("input");
    const q = input && !input.disabled && input.getBoundingClientRect();
    return q && { x: q.x + q.width / 2, y: q.y + q.height / 2 };
  })()`;
  await waitUntil(async () => !!(await p.evaluate(find)), `the switch of ${name} ready`);
  const at = await p.evaluate(find);
  for (const type of ["mouseMoved", "mousePressed", "mouseReleased"])
    await p.send("Input.dispatchMouseEvent", { type, x: at.x, y: at.y, button: "left", clickCount: 1 });
}

beforeAll(async () => {
  env = await start([{ text: "Done." }], { window: true, realCatalog: true, hardware });
  p = await windowPage(env.cdp!, env.agent);
}, 300_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("cards chosen by hand that cannot hold the model leave the Context row saying that no context fits", async () => {
  await p.send("Page.navigate", { url: `${env.agent}/settings?section=models` });
  await waitUntil(() => exists(`${row} > button`), "the model in the list");
  await mouseClick(p, `${row} > button`);
  await waitUntil(() => exists(`${row} [data-slot="settings-model-detail"]`), "the choices of the model");
  // with room for it, the row offers its steps and has nothing to say about a missing context
  expect(await exists(`${row} [data-action="settings-model-context"]`)).toBe(true);
  expect(await exists(`${row} [data-slot="settings-model-context-none"]`)).toBe(false);

  await mouseClick(p, `${row} [data-action="settings-model-where"] button`, "Scelgo io");
  await waitUntil(() => saved().where === "pick", "the cards chosen by hand saved");
  await waitUntil(() => exists(`${row} .settings-page-cards`), "the list of cards");
  // only the small card stays chosen: the others are switched off one by one, as the last one cannot be
  for (const name of (saved().gpus as string[]).filter((gpu) => gpu !== SMALL)) {
    await clickCardSwitch(name);
    await waitUntil(() => !(saved().gpus as string[]).includes(name), `${name} off`);
  }
  expect(saved().gpus).toEqual([SMALL]);

  await waitUntil(() => exists(`${row} [data-slot="settings-model-context-none"]`), "the Context row saying that no context fits");
  // the page has read the choice again: only the small card is on, and the controls are on again
  await waitUntil(() => p.evaluate(`(() => {
    const on = [...document.querySelectorAll(${JSON.stringify(`${row} .settings-page-card input`)})].filter((i) => i.checked).length;
    return on === 1 && !document.querySelector(${JSON.stringify(`${row} [data-action="settings-model-where"] [data-slot="segmented-control-v2-item"]:disabled`)});
  })()`) as Promise<boolean>, "the page up to date");
  expect(await exists(`${row} [data-action="settings-model-context"]`)).toBe(false);
  const detail = (await p.evaluate(`document.querySelector(${JSON.stringify(`${row} [data-slot="settings-model-detail"]`)}).innerText`)) as string;
  expect(detail).toContain("Contesto");
  expect(detail).toContain("Nessun contesto da scegliere dove hai scelto: il motivo è qui sopra.");
  expect(detail).toContain("non ci sta nelle schede indicate");
  await photo(p, "mango-context-none");

  await mouseClick(p, `${row} [data-action="settings-model-where"] button`, "Automatico");
  await waitUntil(() => (saved().where ?? "auto") === "auto", "automatic saved");
  await waitUntil(() => exists(`${row} [data-action="settings-model-context"]`), "the steps back");
  expect(await exists(`${row} [data-slot="settings-model-context-none"]`)).toBe(false);
}, 240_000);
