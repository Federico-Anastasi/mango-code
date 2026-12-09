// Conversations at once on the engine (app/crates/engine, slots.rs), through the real agent and the fake engine: the engine starts
// with one slot and never restarts for a session alone; the agent names the session in every turn it sends, and when a second session
// works together with the first the manager starts the engine again with more slots, gives each session a slot of its own, serves two
// at once and finds a session that goes on where it left it. Run it with `off-screen bun test --cwd integration slots`, after
// `cargo build -p mango-code -p engine` in app/ and `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { MangoCode, find } from "../client/mango-code";
import { start, type Environment } from "./environment";
import { chatRequests, textOf } from "./requests";

let env: Environment;
let mc: MangoCode;

beforeAll(async () => {
  // The fake engine takes a moment to read each token, so that the two sessions are in the engine together, and the pool is
  // big enough for both of them (a turn of the agent weighs a few thousand tokens).
  env = await start([{ text: "Hello." }], { env: { FAKE_ENGINE_READ_MS: "2" }, context: 65536 });
  const s = await find(env.data);
  if (!s) throw new Error("service.json is there but Mango Code does not answer");
  mc = new MangoCode(s);
}, 200_000);

afterAll(() => env?.close());

const reads = () =>
  fs
    .readFileSync(`${env.engineLog}.reads`, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l));

const managerLog = (event: string) =>
  fs
    .readFileSync(path.join(env.data, "logs", "manager.log"), "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l))
    .filter((e) => e.event === event);

const folder = (name: string) => {
  const dir = path.join(env.root, name);
  fs.mkdirSync(dir);
  return dir;
};

async function say(id: string, dir: string, question: string) {
  for await (const _ of mc.turn(id, dir, question, { model: "fake" }));
}

/** The slots the turns of the session in `dir` were served in (once the engine has several): its system prompt ends with its folder. */
const slotsOf = (dir: string) => {
  const mine = chatRequests(env.engineLog).filter((r) => r.body.tools?.length && textOf(r.body.messages[0].content).includes(dir));
  return [...new Set(mine.map((r) => r.body.id_slot).filter(Number.isInteger))];
};

test("a session alone is served by one slot and the engine does not restart", async () => {
  const dir = folder("alone");
  const id = await mc.createSession(dir);
  await say(id, dir, "Say hello.");
  await say(id, dir, "And now say goodbye.");
  expect(managerLog("slots"), "no restart for a session alone").toEqual([]);
  const mine = chatRequests(env.engineLog).filter((r) => r.body.tools?.length && textOf(r.body.messages[0].content).includes(dir));
  expect(mine.length).toBe(2);
  expect(mine.every((r) => r.body.id_slot === undefined), "with one slot the engine picks it").toBe(true);
}, 240_000);

test("a second session at work makes the engine take slots; then two sessions are served together, each in a slot of its own, and a session that goes on does not read its context again", async () => {
  const [one, two] = [folder("one"), folder("two")];
  const [a, b] = [await mc.createSession(one), await mc.createSession(two)];
  // The same words in both: what tells them apart is the session the agent names. The second finds the engine's slot at work for the
  // first: the engine is started again with the slots, once the first is done, and both are answered.
  await Promise.all([say(a, one, "Say hello."), say(b, two, "Say hello.")]);
  expect(managerLog("slots").map((e) => e.action), "the engine took slots once").toEqual(["more"]);

  // From now on both work at the same time: a long message keeps each of them in the engine while the other comes (it reads a
  // token in a couple of milliseconds).
  const long = `Say hello again. ${"More words. ".repeat(1000)}`;
  await Promise.all([say(a, one, long), say(b, two, long)]);
  expect(Math.max(...reads().map((r) => r.concurrent)), "the engine served both at the same time").toBe(2);
  const [first, second] = [slotsOf(one), slotsOf(two)];
  expect(first.length + second.length, "each session has one slot, named in its requests").toBe(2);
  expect(first[0]).not.toBe(second[0]);
  expect([first[0], second[0]].every((id) => Number.isInteger(id))).toBe(true);

  const before = reads().length;
  await say(a, one, "And now say goodbye.");
  const again = reads().slice(before).filter((r) => r.route === "/v1/chat/completions");
  const last = again[again.length - 1];
  expect(last.slot).toBe(first[0]);
  expect(last.reread, "only the new message is read").toBeLessThan(last.prompt_tokens / 4);
  expect(slotsOf(one), "it went back to its slot").toEqual(first);
}, 240_000);
