// A long text pasted into the message box, in the app's real window (WebView2): a text of 194,000 characters in thousands of
// lines goes in at once and the page stays as light as it was; one of a million characters goes in too; one of more than a
// million characters is refused with one sentence and the box stays as it was. The page never crashes. Fake engine. The paste is
// the page's own `paste` event with the text in its clipboard, as a Ctrl+V gives it.
// `off-screen bun test --cwd integration tests/paste-long.test.ts`.

import { afterAll, beforeAll, expect, setDefaultTimeout, test } from "bun:test";
import { MangoCode, find } from "../client/mango-code";
import { openConversation } from "./conversation";
import { start, waitUntil, type Environment } from "./environment";
import { windowPage, type Page } from "./cdp";

setDefaultTimeout(240_000);

let env: Environment;
let mc: MangoCode;
let p: Page;
const crashes: string[] = [];

beforeAll(async () => {
  env = await start([{ text: "ok" }], { window: true });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
  p.on("Inspector.targetCrashed", () => crashes.push("crashed"));
  await p.send("Inspector.enable");
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

const BOX = `document.querySelector('[data-component="prompt-input"]')`;
const sentence = "A sentence of some words, about ninety characters long, as a real text has.\n";
const lines = (chars: number) => sentence.repeat(Math.ceil(chars / sentence.length)).slice(0, chars);

async function heapMB() {
  await p.send("HeapProfiler.collectGarbage");
  return (await p.send("Runtime.getHeapUsage")).result.usedSize / 1e6;
}

/** Pastes `text` as Ctrl+V does, and says how long the page took to draw it, how many input events the box saw and what it holds. */
async function paste(text: string) {
  await p.evaluate(`(() => { window.__inputs = 0; ${BOX}.addEventListener("input", () => window.__inputs++); ${BOX}.focus(); return 1; })()`);
  const before = await heapMB();
  const result = await p.evaluate(`(async () => {
    const t = performance.now();
    const data = new DataTransfer();
    data.setData("text/plain", ${JSON.stringify(text)});
    ${BOX}.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    return { ms: performance.now() - t, inputs: window.__inputs, held: ${BOX}.textContent.length };
  })()`);
  return { ...result, growthMB: (await heapMB()) - before } as { ms: number; inputs: number; held: number; growthMB: number };
}

const empty = () => p.evaluate(`(() => { ${BOX}.replaceChildren(); ${BOX}.dispatchEvent(new InputEvent("input", { bubbles: true })); return 1; })()`);
const alive = async () => expect(await p.evaluate("1 + 1")).toBe(2);

test("a paste of 194,000 characters in 2,600 lines is in the box at once and the page stays light", async () => {
  const id = await mc.createSession(env.project, { title: "paste" });
  await openConversation(p, env, id);
  await waitUntil(() => p.evaluate(`!!${BOX}`), "the box");
  const text = lines(194_000);
  const result = await paste(text);
  expect(result.held).toBe(text.length);
  // measured: 52 ms, 0 input events and 0.4 MB of memory, where the editor took 3 s and 700 MB for 70,000 characters and
  // never finished 200,000; the limits are generous on purpose
  expect(result.inputs).toBeLessThanOrEqual(1);
  expect(result.ms).toBeLessThan(1000);
  expect(result.growthMB).toBeLessThan(50);
  expect(crashes).toEqual([]);
  await alive();
});

test("a paste of a million characters goes in too", async () => {
  await empty();
  const text = lines(1_000_000);
  const result = await paste(text);
  expect(result.held).toBe(text.length);
  expect(result.ms).toBeLessThan(3000);
  expect(crashes).toEqual([]);
  await alive();
});

test("a paste of more than a million characters is refused with one sentence and the box stays as it was", async () => {
  await empty();
  await Bun.sleep(500);
  const result = await paste(lines(1_000_001));
  expect(result.held).toBe(0);
  await waitUntil(async () => (await p.evaluate("document.body.innerText")).includes("Testo troppo lungo da incollare"), "the sentence");
  expect(await p.evaluate("document.body.innerText")).toContain("al massimo 1.000.000 caratteri; questo ne ha 1.000.001");
  expect(crashes).toEqual([]);
  await alive();
});
