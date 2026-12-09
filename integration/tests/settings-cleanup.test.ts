// The settings page and the model menu as the app shows them (WebView2 CDP): only its six sections, no
// internal names (the group title of the model menu, the plugins that weigh nothing), no speed bar once the model has
// finished. Fake engine, no GPU.
// With `MANGO_TEST_SCREENSHOTS=<folder>` it saves the screenshots (860 px and 390 px) there.
// `bun test --cwd integration`, after `cargo build -p mango-code -p engine` in app/.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { MangoCode, find } from "../client/mango-code";
import { openConversation } from "./conversation";
import { type Environment, mouseClick, photo, start, waitFor } from "./environment";
import { windowPage, type Page } from "./cdp";
import { atSizes } from "./window";

let env: Environment;
let mc: MangoCode;
let p: Page;

beforeAll(async () => {
  env = await start([{ text: "Done." }], {
    window: true,
  });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

const photoAtWidths = async (name: string) => {
  if (!process.env.MANGO_TEST_SCREENSHOTS) return;
  await atSizes(env.app.pid!, p, [[860, 760], [390, 800]], async (width) => {
    await Bun.sleep(800);
    await photo(p, `${name}-${width}`);
  });
};

/** A real mouse click, where the element has stopped, scrolled into the window first as a user would. */
test("the settings list their six sections and nothing internal, and the general section is short", async () => {
  const id = await mc.createSession(env.project, { title: "test" });
  for await (const _ of mc.turn(id, env.project, "Hello", { model: "fake" }));
  await openConversation(p, env, id);

  await mouseClick(p, '[data-action="titlebar-settings"]');
  await waitFor(p, `document.querySelector('[data-component="settings-page"]') !== null`);
  await Bun.sleep(800);

  const sections = await p.evaluate(`[...document.querySelectorAll('[data-component="settings-page"] [data-section]')].map((b) => b.dataset.section)`);
  expect(sections).toEqual(["models", "computer", "agent", "links", "general", "help"]);
  const nav = await p.evaluate(`document.querySelector('.settings-page-nav').innerText`);
  expect(nav).not.toContain("Desktop");
  // the sections are a navigation: the one shown is the current page, and there are no tabs to read aloud
  await waitFor(p, `document.querySelector('[data-component="settings-page"] [aria-current="page"]') !== null`);
  expect(await p.evaluate(`document.querySelectorAll('[data-component="settings-page"] [role="tab"], [data-component="settings-page"] [role="tablist"]').length`)).toBe(0);
  // the old dialog is gone
  expect(await p.evaluate(`document.querySelector('[data-component="tabs-v2"][data-variant="settings"]')`)).toBeNull();

  await mouseClick(p, '[data-component="settings-page"] [data-section="general"]');
  await waitFor(p, `document.querySelector('[data-pane="general"]') !== null`);
  const general = await p.evaluate(`document.querySelector('[data-pane="general"]').innerText`);
  for (const gone of ["Albero dei file", "Palette dei comandi", "Stato del server", "Mostra agente", "Carattere del terminale", "Shell del terminale"])
    expect(general, gone).not.toContain(gone);
  await photoAtWidths("settings-general");
}, 120_000);

test("the agent section does not list the plugins that weigh nothing", async () => {
  await mouseClick(p, '[data-component="settings-page"] [data-section="agent"]');
  await waitFor(p, `document.querySelector('[data-component="settings-prompt"] [data-slot="prompt-total"]') !== null`);
  // the plugins are in the row of the instructions: opened, it lists them
  await mouseClick(p, '[data-component="settings-prompt"] [data-kind="instructions"] button');
  await waitFor(p, `document.querySelector('[data-component="settings-prompt"] [data-kind="instructions"][data-open]') !== null`);
  const page = await p.evaluate(`document.querySelector('[data-component="settings-prompt"]').innerText`);
  for (const gone of ["mango-documents", "mango-project", "mango-web-diet"]) expect(page, gone).not.toContain(gone);
  await photoAtWidths("settings-agent");
}, 60_000);

test("the model menu has no title above the models, and the speed bar is gone once the model has finished", async () => {
  // back to the conversation, in its tab
  await p.evaluate(`history.back()`);
  await waitFor(p, `!!document.querySelector('[data-action="prompt-model"]')`);
  await Bun.sleep(800);
  expect(await p.evaluate(`document.querySelector('[data-component="engine-speed"]')`)).toBeNull();
  expect(await p.evaluate(`!!document.querySelector('[data-action="prompt-model"]')`)).toBe(true);
  await mouseClick(p, '[data-action="prompt-model"]');
  await waitFor(p, `document.querySelector('[data-slot="model-selector-scroll"]') !== null`);
  const menu = await p.evaluate(`document.querySelector('[data-slot="model-selector-scroll"]').innerText`);
  expect(menu).toContain("Fake model");
  expect(menu).not.toContain("mango-code");
  await photoAtWidths("menu-models");
}, 60_000);
