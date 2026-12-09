// The Home at the first start does not jump: the card of what the app found on the computer, if it arrived after the rest,
// would push the recommended model down by its own height. In the app's real window (WebView2
// CDP), on a computer with no model: every frame of the load is sampled, and the recommended card never changes place
// once it is on screen. The reading of the computer is held back on purpose, so that it comes well after the rest. Fake
// engine, no GPU. `off-screen bun test --cwd integration tests/first-start-steady.test.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { windowPage, type Page } from "./cdp";
import { type Environment, start, waitUntil } from "./environment";

let env: Environment;
let p: Page;

beforeAll(async () => {
  env = await start([{ text: "Here I am." }], { window: true, noModels: true });
  p = await windowPage(env.cdp!, env.agent, 120_000);
}, 240_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("the recommended model keeps its place from the frame it appears, and the card of what was found comes with it", async () => {
  // a sampler that runs from the first frame of the next load
  await p.send("Page.addScriptToEvaluateOnNewDocument", {
    source: `(() => {
      window.__frames = [];
      const sample = () => {
        const top = (selector) => document.querySelector(selector)?.getBoundingClientRect().top ?? null;
        window.__frames.push({ recommended: top('[data-component="mango-recommended"]'), found: top('[data-component="mango-found"]') });
        requestAnimationFrame(sample);
      };
      requestAnimationFrame(sample);
    })()`,
  });
  await p.send("Page.enable");
  // the computer answers a second after it is asked: the welcome must wait for it, not come without its card
  let held = 0;
  p.on("Fetch.requestPaused", (e) => {
    held++;
    setTimeout(() => void p.send("Fetch.continueRequest", { requestId: e.requestId }).catch(() => {}), 1000);
  });
  await p.send("Fetch.enable", { patterns: [{ urlPattern: "*/mango/computer*", requestStage: "Request" }] });
  await p.send("Page.navigate", { url: `${env.agent}/` });
  await waitUntil(() => p.evaluate(`!!window.__frames && !!document.querySelector('[data-component="mango-recommended"]')`), "the recommended model on the page", 60_000);
  await Bun.sleep(1500);
  await p.send("Fetch.disable");
  expect(held).toBeGreaterThan(0);

  const frames = (await p.evaluate("window.__frames")) as { recommended: number | null; found: number | null }[];
  const shown = frames.filter((frame) => frame.recommended !== null);
  expect(shown.length).toBeGreaterThan(0);
  // never in a frame without the other, and never in another place
  expect(shown.every((frame) => frame.found !== null)).toBe(true);
  expect(new Set(shown.map((frame) => frame.recommended)).size).toBe(1);
}, 120_000);
