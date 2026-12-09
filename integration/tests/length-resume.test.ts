// An answer cut by the length limit goes on once by itself, in the app's real window: the conversation shows the first
// half, the line that says it is taken up, the second half, and the answers of the turns after it. The message the agent
// writes to take up the answer is not one of the user's: it is no point where the conversation stops being shown.
// Fake engine, no GPU. `bun test --cwd integration tests/length-resume.test.ts`, after `cargo build -p mango-code -p
// engine` in app/.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import { MangoCode, find } from "../client/mango-code";
import { openConversation } from "./conversation";
import { type Environment, start, waitUntil } from "./environment";
import { windowPage, type Page } from "./cdp";

let env: Environment;
let mc: MangoCode;
let p: Page;

const text = () => p.evaluate("document.body.innerText") as Promise<string>;

const waitFor = (what: string, ms = 30_000) => waitUntil(async () => (await text()).includes(what), `«${what}» on the page`, ms);

beforeAll(async () => {
  // The steps outside the numbering are tried in order: the later question first, then the request that takes the cut
  // answer up (it carries the agent's text about the length limit).
  env = await start(
    [
      { if: "What comes next?", text: "Third answer here." },
      { if: "reached the length limit", text: "Second half here." },
      { text: "First half here,", finish: "length" },
    ],
    { window: true },
  );
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("the cut answer, its taking up and the next turn are all in the conversation", async () => {
  const id = await mc.createSession(env.project, { title: "long" });
  await openConversation(p, env, id);
  for await (const _ of mc.turn(id, env.project, "Write a long answer.")) void _;
  await waitFor("Second half here.");
  expect(await text()).toContain("First half here,");
  expect(await text()).toContain("La risposta era troppo lunga: riprendo da dove si è fermata.");
  expect(await text()).not.toContain("Continua");

  for await (const _ of mc.turn(id, env.project, "What comes next?")) void _;
  await waitFor("Third answer here.");
  const page = await text();
  expect(page).toContain("Second half here.");
  expect(page).toContain("What comes next?");
  // the message that took the answer up is the agent's, not shown as one of the user's
  expect(page).not.toContain("Your answer was cut");
}, 180_000);
