// The «/» menu of the composer, in the app's real window (WebView2 CDP), offers a skill put in the project's folder while
// the app is open: the list is asked again when the user comes back to the window and when a turn ends.
// Fake engine, no GPU.
// `off-screen bun test --cwd integration tests/skills-menu.test.ts`, after `cargo build -p mango-code -p engine` in app/.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { MangoCode, find } from "../client/mango-code";
import { type Environment, start, waitFor } from "./environment";
import { windowPage, type Page } from "./cdp";


let env: Environment;
let mc: MangoCode;
let p: Page;
let id = "";

beforeAll(async () => {
  env = await start([{ text: "ok" }], {
    window: true
  });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
  id = await mc.createSession(env.project, { title: "menu" });
  await p.send("Page.navigate", { url: `${env.agent}/${btoa(env.project).replace(/\+/g, "-").replace(/\//g, "_").replace(/=/g, "")}/session/${id}` });
  await waitFor(p, `document.querySelector('[data-action="titlebar-model"]')?.innerText.includes("Fake model")`, 60_000);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
}, 30_000);

function addSkill(name: string) {
  const dir = path.join(env.project, ".claude", "skills", name);
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, "SKILL.md"), `---\nname: ${name}\ndescription: A skill added while the app is open.\n---\n\nBody.\n`);
}

/** Types «/» in an empty composer and tells whether the menu offers `name`; the composer is emptied again. */
async function menuOffers(name: string) {
  await waitFor(p, `!!document.querySelector('[contenteditable="true"]')`);
  await p.evaluate(`(() => { const el = document.querySelector('[contenteditable="true"]'); el.focus(); document.execCommand('selectAll'); document.execCommand('delete'); })()`);
  await p.send("Input.insertText", { text: "/" });
  try {
    await waitFor(p, `document.body.textContent.includes("/${name}")`, 5_000);
    return true;
  } catch {
    return false;
  } finally {
    await p.evaluate(`(() => { const el = document.querySelector('[contenteditable="true"]'); document.execCommand('selectAll'); document.execCommand('delete'); el.blur(); })()`);
  }
}

test("a skill added while the window was in the background is in the menu when the user comes back to it", async () => {
  expect(await menuOffers("descale")).toBe(false);
  addSkill("descale");
  await p.evaluate(`window.dispatchEvent(new Event("focus"))`);
  expect(await menuOffers("descale")).toBe(true);
}, 60_000);

test("a skill added during a turn, as the model may do, is in the menu when the turn ends", async () => {
  addSkill("polish");
  for await (const _ of mc.turn(id, env.project, "Hello", { model: "fake" }));
  expect(await menuOffers("polish")).toBe(true);
}, 60_000);
