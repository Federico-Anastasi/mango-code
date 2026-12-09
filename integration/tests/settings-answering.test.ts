// The settings while a conversation answers, in the app's real window (WebView2 CDP): the page opens all the same, the
// answer goes on in its own tab, and a line at the top names the conversation and its model and says what applies when;
// when the answer ends the line goes away.
// The fake engine writes a long text in slow pieces. `bun test --cwd integration tests/settings-answering.test.ts`,
// after `cargo build -p mango-code -p engine` in app/.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import { windowPage, type Page } from "./cdp";
import { mouseClick, photo, start, waitUntil, type Environment } from "./environment";
import { atSizes } from "./window";

// about forty seconds of answer: time to open the settings and read the line, also on a busy computer
const LONG = Array.from({ length: 400 }, (_, i) => `parola${i}`).join(" ");

let env: Environment;
let p: Page;

const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;

/** Where the controls of the page are, as the page draws them: nothing under the pointer may move when the line comes or goes. */
const CONTROLS = ['[data-section="models"]', '[data-section="help"]', ".settings-page-pane-title", '[data-action="settings-models-add"]', ".settings-page-box", '[data-action="settings-search"] input'];
const where = () =>
  p.evaluate(`${JSON.stringify(CONTROLS)}.map((selector) => {
    const r = document.querySelector(selector)?.getBoundingClientRect();
    return r ? [selector, r.x, r.y, r.width, r.height] : [selector];
  })`) as Promise<(string | number)[][]>;

/** A click with the mouse, like a person. */
const chats = () =>
  (fs.existsSync(env.engineLog) ? fs.readFileSync(env.engineLog, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line)) : []).filter(
    (r: { route: string }) => r.route.startsWith("/v1/chat/completions"),
  );

beforeAll(async () => {
  env = await start([{ text: LONG }], { window: true, chunkMs: 100 });
  p = await windowPage(env.cdp!, env.agent, 120_000);
  await waitUntil(() => p.evaluate(`location.href === ${JSON.stringify(env.agent + "/")}`), "the window on the Home");
  await waitUntil(async () => (await (await fetch(`${env.engine}/control/state`)).json()).model.phase === "ready", "the model ready", 120_000);
}, 240_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("while a conversation answers the settings open and say, at the top, who is answering and what applies when", async () => {
  await mouseClick(p, '[aria-label="Nuova conversazione"]');
  await waitUntil(() => exists('[contenteditable="true"]'), "the composer of a new conversation");
  await p.evaluate(`(() => { const el = document.querySelector('[contenteditable="true"]'); el.focus(); document.execCommand('insertText', false, "Write the October summary"); })()`);
  await Bun.sleep(300);
  await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r" });
  await p.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
  await waitUntil(() => chats().length > 0, "the message at the engine");
  await waitUntil(async () => ((await p.evaluate("document.body.innerText")) as string).includes("parola3"), "the answer being written");

  await mouseClick(p, '[aria-label="Apri le impostazioni"]');
  await waitUntil(() => exists('[data-component="settings-page"]'), "the settings page");
  const line = '[data-component="settings-answering"]';
  await waitUntil(() => exists(line), "the line at the top");
  const text = (await p.evaluate(`document.querySelector(${JSON.stringify(line)}).innerText`)) as string;
  expect(text).toContain("sta rispondendo con Fake model");
  expect(text).toContain("Puoi cambiare tutto: ciò che riguarda quel modello vale dalla prossima risposta, il resto subito.");
  // the sections are all there: nothing is closed to whoever opens the page meanwhile
  expect(await p.evaluate(`document.querySelectorAll('[data-component="settings-page"] [data-section]').length`)).toBe(6);

  // the line is over the foot of the page, not in the flow: the controls are where they are when it is gone
  const shown = await where();
  expect(shown.every((control) => control.length === 5), JSON.stringify(shown)).toBe(true);
  expect(await p.evaluate(`getComputedStyle(document.querySelector(${JSON.stringify(line)})).position`)).toBe("absolute");
  await photo(p, "settings-answering-wide");
  await atSizes(env.app.pid!, p, [[390, 800]], async () => {
    // on a phone the first screen is the list of sections: one is chosen to see the page
    await mouseClick(p, '[data-section="models"]');
    await waitUntil(() => exists(line), "the line on a narrow window");
    await photo(p, "settings-answering-narrow");
    // at the end of the page, its last control is above the line, however many lines the line wraps to
    const cover = (await p.evaluate(`(() => {
      const pane = document.querySelector('.settings-page-pane');
      pane.scrollTop = pane.scrollHeight;
      const controls = [...pane.querySelectorAll('button, input, a, [role="switch"]')].filter((el) => el.getBoundingClientRect().height > 0);
      const last = controls.at(-1).getBoundingClientRect();
      const over = document.querySelector(${JSON.stringify(line)}).getBoundingClientRect();
      return { lastBottom: last.bottom, lineTop: over.top, lineHeight: over.height };
    })()`)) as { lastBottom: number; lineTop: number; lineHeight: number };
    expect(cover.lineHeight, "the line wraps on a narrow window").toBeGreaterThan(40);
    expect(cover.lastBottom, JSON.stringify(cover)).toBeLessThanOrEqual(cover.lineTop);
  });

  // the answer went on in its tab and ends: the line goes away by itself
  await waitUntil(async () => !(await exists(line)), "the line gone when the answer ends", 90_000);
  expect(await where()).toEqual(shown);
  await photo(p, "settings-answering-gone");
}, 180_000);
