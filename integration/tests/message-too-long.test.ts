// A message larger than the context of the model, with the smallest context the app offers (32,768 tokens): the conversation
// shows that this message is too long, with its tokens against the context and the way out, and not a summary of nothing; the
// message is still in the conversation and the next one, a short one, is answered. One message the agent sees is too long
// before asking the engine, one only the engine's refusal tells. Fake engine (which counts a word as a token and refuses what
// does not fit, as llama-server does), the app's real window. `off-screen bun test --cwd integration tests/message-too-long.test.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { MangoCode, find } from "../client/mango-code";
import { openConversation } from "./conversation";
import { type Environment, start, waitUntil } from "./environment";
import { windowPage, type Page } from "./cdp";

let env: Environment;
let mc: MangoCode;
let p: Page;

const text = () => p.evaluate("document.body.innerText") as Promise<string>;

const waitFor = (what: string, ms = 60_000) => waitUntil(async () => (await text()).includes(what), `«${what}» on the page`, ms);

beforeAll(async () => {
  env = await start([{ text: "Short answer." }], { window: true, context: 32768, env: { FAKE_ENGINE_CTX: "32768" } });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

for (const [name, words] of [
  ["the agent sees it is larger than the context", 40_000],
  ["only the engine's refusal says it", 30_000],
] as const) {
  test(`a message too long for the model: ${name}`, async () => {
    const id = await mc.createSession(env.project, { title: `long ${words}` });
    await openConversation(p, env, id);
    for await (const _ of mc.turn(id, env.project, "word ".repeat(words))) void _;
    await waitFor("troppo lungo per il modello");
    const page = await text();
    expect(page).toMatch(/arriva a [\d.]+ token e il contesto è di 32\.768/);
    expect(page).toContain("Impostazioni › Modelli › Contesto");
    expect(page.toLowerCase()).not.toContain("riassunt");
    expect(page).not.toContain("non ci sta più nel contesto");

    for await (const _ of mc.turn(id, env.project, "Say something short.")) void _;
    await waitFor("Short answer.");
  }, 240_000);
}
