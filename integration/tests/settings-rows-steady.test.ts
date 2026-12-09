// A row of Settings that has appeared stays: while the page is read, while a model downloads and while it loads, none of
// the rows that name a model, a card, a connection or a switch goes away and comes back, and the buttons of the connections
// are never shown for a state the app has not yet told. Each section is opened by itself and watched through a whole cycle:
// a download held halfway, let go, the model on the computer, loaded. In the app's real window, fake engine, no GPU.
// `off-screen bun test --cwd integration tests/settings-rows-steady.test.ts`, after `cargo build` in app/ and `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { windowPage, type Page } from "./cdp";
import { modelServer, start, waitUntil, type Environment } from "./environment";
import { resizeWindow } from "./window";

const MIB = 1024 * 1024;
const content = (seed: number) => Uint8Array.from({ length: 6 * MIB }, (_, i) => (i * 31 + seed) % 251);
const names = ["fake", "second", "third", "fourth", "fifth", "sixth"];
const models = Object.fromEntries(names.map((name, i) => [name, content(i + 1)]));
const files = Object.fromEntries(Object.entries(models).map(([id, bytes]) => [id, { size: bytes.length, sha256: new Bun.CryptoHasher("sha256").update(bytes).digest("hex") }]));
const site = await modelServer(Object.fromEntries(Object.entries(models).map(([id, bytes]) => [`${id}.gguf`, bytes])));

let env: Environment;
let p: Page;

/** What a section holds that is a row of its own: it is counted at each change of the page. */
const ROWS: Record<string, string> = {
  models: '[data-model-row], [data-slot="settings-models-folder-line"], [data-slot="settings-models-disk"]',
  computer: '[data-action="settings-gpu-used"], [data-component="settings-measure"]',
  agent: '[data-harness], [data-action="settings-use-my-chrome"], [data-action="prompt-scope"]',
  links: "[data-link-card]",
  general: '[data-component="settings-v2-row"]',
  help: '[data-component="settings-v2-row"]',
};
const SECTIONS = Object.keys(ROWS);

const WATCH = (selector: string) => `(() => {
  window.__counts = [];
  let last = -1;
  const look = () => {
    const pane = document.querySelector("[data-pane]");
    if (!pane) return;
    const now = [...pane.querySelectorAll(${JSON.stringify(selector)})].length;
    if (now === last) return;
    last = now;
    window.__counts.push(now);
  };
  new MutationObserver(look).observe(document, { childList: true, subtree: true });
})()`;

const engine = async () => (await (await fetch(`${env.engine}/control/state`)).json()) as { model: { phase: string } };
const present = async (model: string) => ((await (await fetch(`${env.engine}/control/models`)).json()) as { models: { key: string; present: boolean }[] }).models.find((m) => m.key === model)?.present === true;

beforeAll(async () => {
  env = await start([{ text: "Done." }], { window: true, noModels: true, otherModels: names.slice(1), files, env: { MANGO_HF_URL: site.base } });
  p = await windowPage(env.cdp!, env.agent, 120_000);
  await resizeWindow(env.app.pid!, p, 1280, 900);
  await p.send("Page.enable");
}, 300_000);

afterAll(() => {
  p?.close();
  env?.close();
  site.close();
});

for (const [i, section] of SECTIONS.entries()) {
  test(`${section}: no row goes away and comes back while a model downloads and loads`, async () => {
    const model = names[i];
    const added = await p.send("Page.addScriptToEvaluateOnNewDocument", { source: WATCH(ROWS[section]) });
    await p.send("Page.navigate", { url: `${env.agent}/settings?section=${section}` });
    await waitUntil(() => p.evaluate(`!!document.querySelector('[data-pane="${section}"]')`), `the section ${section}`, 60_000);
    await Bun.sleep(1500);
    env.loading.hold();
    site.hold();
    await p.evaluate(`window.__MANGO_DESKTOP__.models.download(["${model}"])`);
    await Bun.sleep(2500);
    site.release();
    await waitUntil(() => present(model), `${model} on the computer`, 60_000);
    await Bun.sleep(1000);
    await fetch(`${env.engine}/control/model/use`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ model }) });
    await waitUntil(() => p.evaluate(`document.querySelector('[data-action="titlebar-model"]')?.dataset.phase === "loading"`), `${model} loading in the window`, 60_000);
    env.loading.release();
    await waitUntil(async () => (await engine()).model.phase === "ready", `${model} ready`, 60_000);
    await Bun.sleep(1000);
    const counts = (await p.evaluate("window.__counts")) as number[];
    await p.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: added.result.identifier });
    // the rows come once, as the data arrives, and then only more of them: a count that goes down is a row that left
    expect(Math.max(0, ...counts), `the rows of ${section} were seen`).toBeGreaterThan(0);
    expect(counts, `the number of rows of ${section} at each change: ${counts.join(" ")}`).toEqual([...counts].sort((a, b) => a - b));
  }, 120_000);
}
