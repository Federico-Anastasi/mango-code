// The state of the model is announced, not polled: the app's window follows the agent's event stream (`mango.state`).
// One app with its window (WebView2 CDP, under off-screen), the fake engine with a slow answer and a slow start, and two
// models. Nothing here clicks in the page: what the user would have to click for is what these tests are about.
//  - The Home goes to ready by itself after a start, and the window asks for the state once, not every few seconds.
//  - A model chosen while another conversation is answering: the conversation that answers keeps the model that answers, the
//    others say that the chosen one starts when the answer ends; the answer ends with the old model; then the new model loads
//    (its real seconds grow), becomes ready, and every conversation shows it.
// `off-screen bun test --cwd integration tests/state-announced.test.ts`, after `cargo build --workspace` in app/ and the agent.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { MangoCode, find } from "../client/mango-code";
import { b64, type Environment, start, waitFor, waitUntil } from "./environment";
import { windowPage, type Page } from "./cdp";

let env: Environment;
let mc: MangoCode;
let p: Page;

beforeAll(async () => {
  env = await start([{ text: Array.from({ length: 70 }, (_, i) => `word${i}`).join(" ") }], {
    window: true,
    loadHeld: true,
    otherModels: ["second"],
    chunkMs: 250,
  });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
}, 60_000);

const bar = `document.querySelector('[data-action="titlebar-model"]')`;
const composer = `(document.querySelector('[data-action="prompt-model"]')?.textContent ?? "")`;
const open = async (id: string) => {
  await p.send("Page.navigate", { url: `${env.agent}/${b64(env.project)}/session/${id}` });
  await waitFor(p, `document.querySelector('[data-action="prompt-model"]') !== null`);
};

test("after the start the window goes to ready by itself, and asks for the state once, not over and over", async () => {
  await waitFor(p, `${bar}?.dataset.phase === "loading"`, 90_000);
  env.loading.release();
  await waitFor(p, `${bar}?.dataset.phase === "ready"`, 90_000);
  expect(await p.evaluate(`document.body.textContent.includes("carico")`)).toBe(false);
  const asked = () => p.evaluate(`performance.getEntriesByType("resource").filter((r) => r.name.includes("/mango/state")).length`) as Promise<number>;
  const before = await asked();
  await Bun.sleep(8000);
  expect(await asked()).toBe(before);
  expect(before).toBeLessThanOrEqual(3);
}, 150_000);

test("a model chosen while a conversation answers: it keeps its model, the others wait, then the new one loads and every tab shows it", async () => {
  const answering = await mc.createSession(env.project, { title: "risponde" });
  const other = await mc.createSession(env.project, { title: "altra" });
  const reply = (async () => {
    let text = "";
    for await (const step of mc.turn(answering, env.project, "Hello", { model: "fake" })) if (step.type === "text") text += step.delta;
    return text;
  })();
  // the answer is in progress: the engine has a request
  for (let t = 0; t < 30_000; t += 100) {
    if (((await (await fetch(`${env.engine}/engine`)).json()) as { requests_in_flight: number }).requests_in_flight > 0) break;
    await Bun.sleep(100);
  }
  // What the interfaces are told, from the moment of the choice: the agent's event stream, the one the window listens to. The
  // test reads no state itself: a read would make the app tell it, and the announcements would not be what is proven.
  const told: Record<string, unknown>[] = [];
  const stream = new AbortController();
  const listening = (async () => {
    const response = await fetch(`${env.agent}/global/event`, { signal: stream.signal });
    const decoder = new TextDecoder();
    let buffer = "";
    for await (const chunk of response.body!) {
      buffer += decoder.decode(chunk, { stream: true });
      const blocks = buffer.split("\n\n");
      buffer = blocks.pop()!;
      for (const line of blocks.flatMap((block) => block.split("\n")).filter((l) => l.startsWith("data:"))) {
        const event = JSON.parse(line.slice(5)) as { type?: string; properties?: { model?: Record<string, unknown> }; payload?: { type?: string; properties?: { model?: Record<string, unknown> } } };
        const said = event.payload ?? event;
        if (said.type === "mango.state" && said.properties?.model) told.push(said.properties.model);
      }
    }
  })().catch(() => {});
  await Bun.sleep(500);

  env.loading.hold();
  const used = await fetch(`${env.agent}/mango/model/use`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ model: "second" }) });
  expect(used.status).toBe(200);

  await waitUntil(() => told.some((model) => model.phase === "switching"), "the switching phase announced", 30_000);
  expect(told.find((model) => model.phase === "switching")).toMatchObject({ phase: "switching", model: "fake", next: "second" });

  // another conversation: the chosen model, and when it starts
  await open(other);
  await waitFor(p, `${composer}.includes("Model second") && ${composer}.includes("parte quando finisce la risposta in corso")`);
  expect(await p.evaluate(composer)).not.toContain("carico");
  // the conversation that answers: the model that answers
  await open(answering);
  await waitFor(p, `${composer}.trim() === "Fake model"`);

  // the answer ends with the model it began with
  const text = await reply;
  expect(text).toContain("word0");
  expect(text).toContain("word69");
  const messages = (await (await fetch(`${env.agent}/session/${answering}/message?directory=${encodeURIComponent(env.project)}`)).json()) as { info: { role: string; modelID: string } }[];
  expect(messages.filter((m) => m.info.role === "assistant").every((m) => m.info.modelID === "fake")).toBe(true);

  // then the new model loads and the bar counts its seconds (the page's own clock from the announced load), and becomes ready
  const loadSeconds = `(() => { const m = /carico, (\\d+) s/.exec(${bar}?.textContent ?? ""); return m ? Number(m[1]) : -1; })()`;
  let most = -1;
  for (let t = 0; t < 60_000 && !told.some((model) => model.phase === "ready" && model.model === "second"); t += 200) {
    most = Math.max(most, (await p.evaluate(loadSeconds)) as number);
    if (most >= 2) env.loading.release();
    await Bun.sleep(200);
  }
  expect(told.some((model) => model.phase === "loading" && model.model === "second")).toBe(true);
  expect(most).toBeGreaterThanOrEqual(2);
  stream.abort();
  await listening;

  // every tab shows it ready, with no click
  await waitFor(p, `${bar}?.dataset.phase === "ready" && ${bar}.textContent.includes("Model second")`);
  await waitFor(p, `${composer}.trim() === "Model second"`);
  await open(other);
  await waitFor(p, `${composer}.trim() === "Model second"`);
}, 240_000);
