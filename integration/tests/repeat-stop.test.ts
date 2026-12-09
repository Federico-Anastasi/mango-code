// An answer in which the model writes the same text again and again is cut, in the app's real window: the conversation
// shows the text once, the line that says why, and the answer that follows. The message the agent writes to ask the
// model to go on is not one of the user's. Fake engine, no GPU. `bun test --cwd integration tests/repeat-stop.test.ts`,
// after `cargo build -p mango-code -p engine` in app/.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import { MangoCode, find } from "../client/mango-code";
import { openConversation } from "./conversation";
import { type Environment, photo, start, waitUntil } from "./environment";
import { windowPage, type Page } from "./cdp";

let env: Environment;
let mc: MangoCode;
let p: Page;

const text = () => p.evaluate("document.body.innerText") as Promise<string>;
const LINE = "I will open the page and check the title again. ";

const waitFor = (what: string, ms = 60_000) => waitUntil(async () => (await text()).includes(what), `«${what}» on the page`, ms);

beforeAll(async () => {
  // the fake engine says a word every few milliseconds: the loop is long
  env = await start(
    [
      { if: "What comes next?", text: "Third answer here." },
      { if: "kept repeating", text: "Second answer here." },
      { text: `Start of the answer. ${LINE.repeat(260)}` },
    ],
    { window: true, chunkMs: 1 },
  );
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("the repeated text is shown once, with the line that says why, and the turn goes on", async () => {
  const id = await mc.createSession(env.project, { title: "loop" });
  await openConversation(p, env, id);
  for await (const _ of mc.turn(id, env.project, "Check the page.")) void _;
  await waitFor("Second answer here.");
  const shown = await text();
  expect(shown).toContain("Start of the answer.");
  expect(shown.split(LINE.trim()).length - 1).toBe(1);
  expect(shown).toContain("Risposta fermata: ripeteva lo stesso testo.");
  // the message that asks the model to go on is the agent's, not shown as one of the user's
  expect(shown).not.toContain("Your answer stopped");
  await photo(p, "mango-repeat-stop");

  for await (const _ of mc.turn(id, env.project, "What comes next?")) void _;
  await waitFor("Third answer here.");
  const after = await text();
  expect(after).toContain("Second answer here.");
  expect(after).toContain("What comes next?");
}, 180_000);
