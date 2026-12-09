// The two model menus (the app's real window, WebView2 CDP): the one in the top bar and the one under the chat list the
// same models, those on the computer, and say which one is in use and which is the default. Under the chat each row has
// its line: weight, where it runs, whether it reads images, and no judgment of the model, not even for the one the
// catalog marks `on_request`. Choosing a model in the bar uses it at once, and the conversation's model follows it.
// Fake engine, no GPU used (the models are small files; where they run is what this PC's hardware says, so the test
// checks the form of the line and not the place).
// With `MANGO_TEST_SCREENSHOTS=<folder>` it saves the screenshots (860 px and 390 px) there.
// `bun test --cwd integration tests/model-menu.test.ts`, after `cargo build -p mango-code -p engine` in app/.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { MangoCode, find } from "../client/mango-code";
import { b64, type Environment, mouseClick, photo, start, waitFor } from "./environment";
import { windowPage, type Page } from "./cdp";
import { atSizes } from "./window";

const GB = 1024 ** 3;

let env: Environment;
let mc: MangoCode;
let p: Page;
let id = "";


beforeAll(async () => {
  env = await start([{ text: "ok" }], {
    window: true,
    otherModels: ["small", "huge", "weak"],
    bytes: { small: 3 * GB, huge: 10 * 2 ** 40, weak: GB },
    onRequest: ["weak"]
  });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
  id = await mc.createSession(env.project, { title: "modelli" });
  for await (const _ of mc.turn(id, env.project, "Hello", { model: "fake" }));
  await p.send("Page.navigate", { url: `${env.agent}/${b64(env.project)}/session/${id}` });
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
}, 60_000);

/** A real mouse click: the menu does not open on the DOM's `click()`. */
test("the agent tells what the menu says: weight and where it runs, with no judgment of the model", async () => {
  const catalog = await (await fetch(`${env.agent}/mango/models`)).json();
  const by = Object.fromEntries(catalog.models.map((m: { key: string }) => [m.key, m]));
  expect(Object.keys(by)).toEqual(expect.arrayContaining(["fake", "small", "huge", "weak"]));
  for (const key of ["fake", "small", "huge", "weak"]) expect(by[key].present, key).toBe(true);
  expect(by.small).toMatchObject({ bytes: 3 * GB, verdict: { fits: true } });
  expect(["gpu", "cpu"]).toContain(by.small.verdict.where.placement);
  expect(by.huge.verdict).toMatchObject({ fits: false, where: null });
  for (const key of ["fake", "small", "huge", "weak"]) expect(by[key], key).not.toHaveProperty("weak");
}, 60_000);

test("each row of the menu that fits says its context after the name, and the processor when it runs there; none has a warning; no internal name is above them", async () => {
  await waitFor(p, `document.querySelector('[data-action="prompt-model"]')?.innerText.includes("Fake model")`, 60_000);
  await mouseClick(p, '[data-action="prompt-model"]');
  await waitFor(p, `document.querySelectorAll('[data-slot="model-detail"]').length >= 3`);
  const rows: { name: string; detail: string; warning: string }[] = await p.evaluate(`[...document.querySelectorAll('[data-option-key]')]
    .filter((r) => r.querySelector('[data-slot="model-detail"]'))
    .map((r) => ({ name: r.querySelector('[data-slot="model-detail"]').parentElement.firstElementChild.textContent, detail: r.querySelector('[data-slot="model-detail"]').textContent, warning: r.querySelector('[data-slot="model-warning"]')?.textContent ?? "" }))`);
  const by = (name: string) => rows.find((r) => r.name === name)!;
  // «128K», or «Processore · 32K»: the cards are not named; the model that does not fit is not in the menu
  expect(by("Model small").detail).toMatch(/^(Processore · )?\d+K$/);
  expect(by("Fake model").detail).toMatch(/^(Processore · )?\d+K$/);
  expect(rows.some((r) => r.name === "Model huge")).toBe(false);
  for (const name of ["Fake model", "Model small", "Model weak"]) expect(by(name).warning, name).toBe("");
  const text: string = await p.evaluate(`document.querySelector('[data-slot="model-selector-scroll"]').innerText`);
  expect(text).not.toContain("mango");
  if (process.env.MANGO_TEST_SCREENSHOTS) {
    await atSizes(env.app.pid!, p, [[860, 800], [390, 800]], async (width) => {
      await Bun.sleep(900);
      await photo(p, `menu-models-${width}`);
    });
  }
  // closed before the next test: a menu still open would be read with the top bar's one
  await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await p.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await waitFor(p, `!document.querySelector('[role="menu"]')`);
}, 90_000);

const optionKeys = (menu: string) =>
  p.evaluate(`[...document.querySelectorAll('${menu} [data-option-key]')].map((r) => r.getAttribute('data-option-key'))`) as Promise<string[]>;

test("the top bar names the model in use, and its menu lists the same models as the one under the chat", async () => {
  await waitFor(p, `document.querySelector('[data-action="titlebar-model"]')?.innerText.includes("Fake model")`, 60_000);
  await mouseClick(p, '[data-action="titlebar-model"]');
  await waitFor(p, `document.querySelectorAll('[role="menu"] [data-option-key^="mango:"]').length >= 4`);
  const bar = (await optionKeys('[role="menu"]')).filter((key) => key.startsWith("mango:")).map((key) => key.replace(/^mango:/, ""));
  expect(bar.sort()).toEqual(["fake", "huge", "small", "weak"]);
  const tag: string = await p.evaluate(`document.querySelector('[role="menu"] [data-option-key="mango:fake"] [data-slot="model-tag"]')?.textContent ?? ""`);
  expect(tag).toBe("Predefinito · In uso");
  expect(await p.evaluate(`document.querySelector('[role="menu"]').innerText`)).toContain("Gestisci i modelli…");
  await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await p.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await Bun.sleep(500);
  await mouseClick(p, '[data-action="prompt-model"]');
  await waitFor(p, `document.querySelectorAll('[role="menu"] [data-option-key^="mango:"]').length >= 4`);
  const composer = (await optionKeys('[role="menu"]')).filter((key) => key.startsWith("mango:")).map((key) => key.replace(/^mango:/, ""));
  expect(composer.sort()).toEqual(bar.sort());
  await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await p.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
}, 90_000);

test("a model chosen in the bar is used at once, and the conversation's model follows it", async () => {
  await Bun.sleep(500);
  await mouseClick(p, '[data-action="titlebar-model"]');
  await waitFor(p, `!!document.querySelector('[role="menu"] [data-option-key="mango:small"]')`);
  await mouseClick(p, '[role="menu"] [data-option-key="mango:small"]');
  for (let i = 0; i < 120; i++) {
    const state = await (await fetch(`${env.engine}/control/state`)).json();
    if (state.model.phase === "ready" && state.model.model === "small") break;
    await Bun.sleep(500);
  }
  expect((await (await fetch(`${env.engine}/control/state`)).json()).model).toMatchObject({ phase: "ready", model: "small" });
  await waitFor(p, `document.querySelector('[data-action="titlebar-model"]')?.innerText === "Model small"`);
  await waitFor(p, `document.querySelector('[data-action="prompt-model"]')?.innerText.includes("Model small")`);
}, 120_000);
