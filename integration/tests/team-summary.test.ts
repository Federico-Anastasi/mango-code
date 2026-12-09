// The Team's dev when its conversation fills the context and is summarised: the request that follows the summary still
// holds the manager's task, however long it is. The summary does not repeat what the user said, and a message that does
// not fit in the room for the user's messages is still kept, so the dev never reads only "wait for instructions". Real app and agent against the fake engines (see team-world.ts), a local model of 32,768 tokens.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { completions, startWorld, stopWorld, type World } from "./team-world";
import { waitUntil } from "./environment";

const WORK = "ZZ-WORK-ZZ";
// About 4,000 words, so more than 3,277 tokens however they are counted: over a tenth of the context, the room the
// summary leaves for the user's messages.
const TASK = `${WORK} build the pastry shop page. ${"Every detail of the page is in this instruction. ".repeat(450)}`;
let world: World;

beforeAll(async () => {
  world = await startWorld(
    [
      { summary: "A title" },
      { if: "Create a new anchored summary", text: "FAKE SUMMARY of the work.", token: { prompt: 4000, completion: 50 } },
      { if: "FAKE SUMMARY", text: "Resumed after the summary.", token: { prompt: 900, completion: 30 } },
      { if: WORK, tool: "echo_repeat", arguments: { text: "word ".repeat(1500) }, token: { prompt: 31000, completion: 100 } },
      { text: "ready" },
    ],
    [{ summary: "A title" }, { tool: "ask_dev", arguments: { instruction: TASK } }, { text: "Asked." }],
    { agents: 0, context: 32768 },
  );
}, 300_000);

afterAll(() => stopWorld(world));

test("the dev's task is in the request that follows the summary, before the summary", async () => {
  const q = `directory=${encodeURIComponent(world.env.project)}`;
  const id = (await (await world.api(`/session?${q}`, { method: "POST", headers: { "content-type": "application/json" }, body: "{}" })).json()).id;
  await world.api(`/session/${id}/prompt_async?${q}`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ agent: "team", parts: [{ type: "text", text: "Ask the dev." }] }) });
  const after = await waitUntil(() => completions(world.env.engineLog).find((r) => JSON.stringify(r.body.messages).includes("continues from a summary")), "the dev after the summary", 120_000);
  const seen = JSON.stringify(after.body.messages);
  expect(seen).toContain(TASK);
  expect(seen.indexOf(TASK)).toBeLessThan(seen.indexOf("FAKE SUMMARY"));
  expect(seen).not.toContain("left out here");
}, 200_000);
