// Starting to write with no project, and the folders that cannot be projects, from the app's window (WebView2 CDP):
//  - with no project at all, "New conversation" opens a draft in the "Conversazioni" folder of the projects folder
//    (made the first time) and the conversation is found in the home under that name; a "New conversation" tab left
//    empty closes by itself when the user goes elsewhere;
//  - a folder too broad to be a project (the PC's own Desktop, and a folder the test makes pass for OneDrive) is refused
//    with a sentence and a subfolder is offered; the agent refuses the same on its own (the route and the conversation).
// The Windows picker is the real one (`selector.ps1` drives it). Fake engine, no GPU.
// With `MANGO_TEST_SCREENSHOTS=<folder>` it saves the screenshots (860 px and 390 px) there.
// `bun test --cwd integration`, after `cargo build -p mango-code -p engine` in app/.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { mouseClick, photo, start, waitUntil, type Environment } from "./environment";
import { windowPage, type Page } from "./cdp";
import { answer } from "./dialog";
import { atSizes } from "./window";

// A folder the test makes pass for the OneDrive folder (the agent reads the variable), and the PC's real Desktop (only read: it
// is refused, nothing is made there). The projects folder is the environment's, never the user's Documents.
const oneDrive = fs.mkdtempSync(path.join(os.tmpdir(), "onedrive-"));
const desktop = path.join(os.homedir(), "Desktop");

let env: Environment;
let p: Page;
let projectsFolder = "";
let defaultFolder = "";

beforeAll(async () => {
  env = await start([{ text: "ok" }], {
    window: true,
    env: {
      OneDrive: oneDrive,
    },
  });
  p = await windowPage(env.cdp!, env.agent);
  await waitUntil(async () => ((await p.evaluate("document.body.innerText")) as string).includes("Nuova conversazione"), "the home");
  projectsFolder = await p.evaluate("window.__MANGO_DESKTOP__.projectsFolder()");
  expect(projectsFolder).toBe(path.join(env.root, "projects"));
  defaultFolder = path.join(projectsFolder, "Conversazioni");
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
  // only what the test made: the fake OneDrive
  fs.rmSync(oneDrive, { recursive: true, force: true });
});

const text = () => p.evaluate("document.body.innerText") as Promise<string>;
const photoAtWidths = async (name: string) => {
  if (!process.env.MANGO_TEST_SCREENSHOTS) return;
  await atSizes(env.app.pid!, p, [[860, 700], [390, 800]], async (width) => {
    await Bun.sleep(700);
    await photo(p, `${name}-${width}`);
  });
};

/** Clicks a page button, found by its text, once it is there and on. */
async function click(label: string) {
  await waitUntil(
    () =>
      p.evaluate(`(() => {
        const el = [...document.querySelectorAll('button')].find(e => e.innerText.trim().split('\\n')[0].trim() === ${JSON.stringify(label)});
        if (!el || el.disabled) return false;
        el.click();
        return true;
      })()`),
    `the button «${label}»`,
    30_000,
  );
}

/** A click with the mouse, like a person: the tabs do not answer the DOM's `click()`. */
const tabs = () => p.evaluate("document.querySelectorAll('[data-titlebar-tab]').length") as Promise<number>;

/** Types in the field of the dialog that is open. */
const typeInDialog = (value: string) =>
  p.evaluate(`(() => {
    const input = document.querySelector('[role="dialog"] input, dialog input');
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    set.call(input, ${JSON.stringify(value)});
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);

test("the home with no project invites to write, with one button", async () => {
  expect(await text()).toContain("Nuova conversazione");
  expect(await text()).not.toContain("crea un progetto");
  await photoAtWidths("home-start-writing");
}, 60_000);

test("one click from the home to the first question, in a Conversazioni folder that is a project like the others", async () => {
  await click("Nuova conversazione");
  await waitUntil(async () => (await p.evaluate("location.pathname")) === "/new-session", "the new conversation");
  expect(fs.existsSync(defaultFolder)).toBe(true);
  await waitUntil(async () => !!(await p.evaluate("document.querySelector('[data-component=\"prompt-input\"], [contenteditable=\"true\"]')")), "the composer");
  expect(await tabs()).toBe(1);
  await photoAtWidths("new-conversation-without-project");

  // the first question
  await p.evaluate(`(() => { const el = document.querySelector('[contenteditable="true"]'); el.focus(); document.execCommand('insertText', false, 'hello'); })()`);
  await Bun.sleep(300);
  await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r" });
  await p.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
  // the answer is a line of its own: «ok» is also inside words of the page, such as «token»
  await waitUntil(async () => (await p.evaluate("location.pathname")).includes("/session/") && (await text()).split("\n").includes("ok"), "the answer in a conversation", 60_000);
}, 180_000);

test("the conversations with no project are found in the home under one name", async () => {
  await p.evaluate("document.querySelector('[data-action=\"home\"], [data-component=\"titlebar-home\"]')?.click()");
  await p.evaluate("history.pushState(null, '', '/'); window.dispatchEvent(new PopStateEvent('popstate'))");
  await waitUntil(async () => (await text()).includes("Conversazioni"), "the page says: Conversazioni");
  await photoAtWidths("home-conversations");
}, 60_000);

test("a New conversation tab left empty closes by itself when the user goes elsewhere", async () => {
  // the home hides the tabs: the conversation of the test is the one tab there is
  await click("Nuova conversazione");
  await waitUntil(async () => (await tabs()) === 2, "the second tab");
  // back to the first conversation: the empty one goes away
  await mouseClick(p, "[data-titlebar-tab-link]");
  await waitUntil(async () => (await tabs()) === 1, "the empty tab closed");
  expect(await p.evaluate("location.pathname")).not.toBe("/new-session");
}, 60_000);

const get = (route: string, query: Record<string, string>) => fetch(`${env.agent}${route}?${new URLSearchParams(query)}`).then((r) => r.json());

test("the agent says which folders are too broad", async () => {
  expect(await get("/mango/folder", { directory: desktop })).toEqual({ broad: true });
  expect(await get("/mango/folder", { directory: os.homedir() })).toEqual({ broad: true });
  expect(await get("/mango/folder", { directory: path.parse(os.homedir()).root })).toEqual({ broad: true });
  expect(await get("/mango/folder", { directory: oneDrive })).toEqual({ broad: true });
  expect(await get("/mango/folder", { directory: env.project })).toEqual({ broad: false });
  expect(await get("/mango/folder", { directory: defaultFolder })).toEqual({ broad: false });
});

test("the agent makes no conversation and no repository in a folder too broad, whoever asks", async () => {
  const session = await fetch(`${env.agent}/session`, { method: "POST", headers: { "x-opencode-directory": oneDrive, "content-type": "application/json" } });
  expect(session.status).toBe(400);
  expect(fs.existsSync(path.join(oneDrive, ".git"))).toBe(false);
  const ok = await fetch(`${env.agent}/session`, { method: "POST", headers: { "x-opencode-directory": env.project, "content-type": "application/json" } });
  expect(ok.status).toBe(200);
});

async function picker(...args: string[]) {
  const r = await answer(env.app.pid!, ...args);
  expect(r.code, `${r.output}\nPage:\n${r.code ? await text() : ""}`).toBe(0);
}

test("choosing the Desktop as a project is refused, with the way out; cancelling adds nothing", async () => {
  await p.evaluate("history.pushState(null, '', '/'); window.dispatchEvent(new PopStateEvent('popstate'))");
  await click("Apri una cartella esistente");
  await picker("-Path", desktop);
  await waitUntil(async () => (await text()).includes("troppo ampia per essere un progetto: scegli o crea una sottocartella"), "the page says: troppo ampia per essere un progetto: sce");
  await photoAtWidths("folder-too-broad");
  await click("Annulla");
  await waitUntil(async () => !(await text()).includes("troppo ampia"), "the refusal gone");
  expect(await text()).not.toContain("Desktop");
  expect(await get("/project", {}).catch(() => [])).not.toContainEqual(expect.objectContaining({ worktree: desktop }));
}, 120_000);

test("a broad folder becomes a subfolder with the name given, and that is the project", async () => {
  await click("Apri una cartella esistente");
  await picker("-Path", oneDrive);
  await waitUntil(async () => (await text()).includes("troppo ampia"), "the page says: troppo ampia");
  await typeInDialog("shop-site");
  await click("Crea e apri");
  await waitUntil(async () => fs.existsSync(path.join(oneDrive, "shop-site")), "the subfolder made");
  await waitUntil(async () => (await text()).includes("shop-site"), "the page says: shop-site");
  expect(await text()).not.toContain("troppo ampia");
  expect(fs.existsSync(path.join(oneDrive, ".git"))).toBe(false);
}, 120_000);

test("a name that already exists is refused in the dialog, with the reason", async () => {
  await click("Apri una cartella esistente");
  await picker("-Path", oneDrive);
  await waitUntil(async () => (await text()).includes("troppo ampia"), "the page says: troppo ampia");
  await typeInDialog("shop-site");
  await click("Crea e apri");
  await waitUntil(async () => (await text()).includes("esiste già"), "the page says: esiste già");
  await click("Annulla");
}, 120_000);
