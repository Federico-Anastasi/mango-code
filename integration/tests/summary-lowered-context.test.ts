// A model whose context is lowered in the settings, with a conversation that no longer fits the smaller context: the
// next message makes one summary, and the conversation shows one line that says why. The app's real window; fake
// engine, no GPU. `bun test --cwd integration tests/summary-lowered-context.test.ts`, after `cargo build -p mango-code
// -p engine` in app/ and the agent built with `build-agent.ps1`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { MangoCode, find } from "../client/mango-code";
import { openConversation } from "./conversation";
import { start, waitUntil, type Environment } from "./environment";
import { windowPage, type Page } from "./cdp";

let env: Environment;
let mc: MangoCode;
let p: Page;

const text = () => p.evaluate("document.body.innerText") as Promise<string>;
const state = async () => (await fetch(`${env.engine}/control/state`)).json();
/** A command of the bridge, from the window: "ok", or what it was rejected with. */
const ask = (call: string) => p.evaluate(`window.__MANGO_DESKTOP__.${call}.then(() => "ok", (e) => JSON.stringify(e))`) as Promise<string>;

const waitFor = (what: string, ms = 30_000) => waitUntil(async () => (await text()).includes(what), `«${what}» on the page`, ms);

beforeAll(async () => {
  // The first answer reads 30,000 tokens of the 65,536 of the model: no summary yet. With 32,768 tokens, summary starts at 24,576.
  env = await start(
    [
      { if: "Create a new anchored summary", text: "FAKE SUMMARY of the conversation.", token: { prompt: 3000, completion: 50 } },
      { if: "FAKE SUMMARY", text: "Second answer here.", token: { prompt: 900, completion: 30 } },
      { text: "First answer here.", token: { prompt: 30000, completion: 20 } },
    ],
    { window: true, context: 65536 },
  );
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("a context lowered below the conversation: one summary, and its line says the context now", async () => {
  const id = await mc.createSession(env.project, { title: "long" });
  await openConversation(p, env, id);
  for await (const _ of mc.turn(id, env.project, "First question.")) void _;
  await waitFor("First answer here.");
  expect((await text()).toLowerCase()).not.toContain("riassunt");

  expect(await ask(`models.setChoices("fake", { where: "auto", gpus: [], context: 32768, style: "recommended", reasoning: null })`)).toBe("ok");
  await waitUntil(async () => (await state()).model.phase === "ready" && (await state()).model.where.context === 32768, "the model loaded again with the lowered context");
  await waitUntil(async () => {
    const providers = await (await fetch(`${env.agent}/config/providers`)).json();
    return providers.providers.find((x: { id: string }) => x.id === "mango")?.models.fake.limit.context === 32768;
  }, "the agent told about the lowered context");

  for await (const _ of mc.turn(id, env.project, "Second question.")) void _;
  await waitFor("Second answer here.");
  const page = await text();
  expect(page).toContain("Riassunta: il contesto ora è di 32.768 token");
  expect(page.toLowerCase().split("riassunt").length - 1).toBe(1);
  expect(page).toContain("First answer here.");
}, 240_000);
