// The Team turned off in one conversation and on again in a new one: the new conversation is the manager's, with the
// manager's model under the box, and stays so. Real window and real agent, fake local engine and fake cloud (see team-world.ts).

import { afterAll, beforeAll, expect, test } from "bun:test";
import { mouseClick, photo, waitUntil } from "./environment";
import { completions, startWorld, stopWorld, textOf, write, type World } from "./team-world";

const START = "ZZ-START-ZZ";
const AGAIN = "ZZ-AGAIN-ZZ";
const SWITCH = '[data-action="prompt-team"] [role="switch"]';
const MODEL = '[data-action="prompt-model"]';

let world: World;

const asked = (log: string, marker: string) => completions(log).some((r) => JSON.stringify(r.body.messages).includes(marker));
const href = () => world.p.evaluate("location.href") as Promise<string>;
const switchState = () => world.p.evaluate(`document.querySelector(${JSON.stringify(SWITCH)})?.getAttribute("aria-checked")`);

async function newConversationWithTeam(text: string) {
  await waitUntil(() => world.p.evaluate(`!!document.querySelector('[aria-label="Nuova conversazione"]')`), "the button of a new conversation");
  const before = await href();
  await mouseClick(world, '[aria-label="Nuova conversazione"]');
  await waitUntil(async () => {
    const now = await href();
    return now !== before && now.includes("/new-session");
  }, "the new conversation");
  await waitUntil(() => world.p.evaluate(`!!document.querySelector('[contenteditable="true"]')`), "the composer");
  await waitUntil(() => world.p.evaluate(`!!document.querySelector(${JSON.stringify(SWITCH)})`), "the Team switch");
  await mouseClick(world, SWITCH);
  await waitUntil(async () => (await switchState()) === "true", "the switch on");
  await waitUntil(async () => (await textOf(world, MODEL)).includes("Cloud fake"), "the manager's model under the box");
  await Bun.sleep(1000);
  expect(await switchState()).toBe("true");
  expect(await textOf(world, MODEL)).toContain("Cloud fake");
  await write(world, text);
}

beforeAll(async () => {
  world = await startWorld([{ summary: "A title" }, { text: "The local model answers." }], [{ summary: "A title" }, { text: "The manager answers." }], { agents: 1 });
}, 300_000);

afterAll(() => stopWorld(world));

test("the Team turned off in a conversation and on in a new one: the new conversation is the manager's", async () => {
  await newConversationWithTeam(START);
  await waitUntil(async () => (await textOf(world, '[data-component="text-part"]')).includes("The manager answers."), "the manager's answer");
  await mouseClick(world, SWITCH);
  await waitUntil(async () => (await switchState()) === "false", "the switch off");

  await newConversationWithTeam(AGAIN);
  await photo(world.p, "team-again");

  await waitUntil(() => asked(world.cloudLog, AGAIN), "the manager asked", 60_000);
  await waitUntil(async () => (await textOf(world, '[data-component="text-part"]')).includes("The manager answers."), "the manager's answer");
  expect(await textOf(world, '[data-component="text-part"]')).not.toContain("The local model answers.");
  expect(asked(world.env.engineLog, AGAIN)).toBe(false);
}, 240_000);
