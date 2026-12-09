// What the user stopped stays stopped. A Team conversation with the real window and the real agent (fake local engine, fake
// cloud, see team-world.ts): the manager starts the dev, which speaks for a long time, and an agent. Then
//  - the user turns the Team switch off: the dev and the agent end at once, nothing more reaches the engines, and the
//    conversation says in one line that the Team was stopped;
//  - the app restarts the agent (the Team's choices are saved) while the dev works: the dev does not go on, and says so;
//  - the user removes the key while the manager is answering: the answer is cut, the dev and the agent end, the app starts
//    again without the Team and the conversation says it.
// Each test has its own app. The pictures go to the folder `MANGO_TEST_SCREENSHOTS` names.

import { afterEach, beforeEach, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { mouseClick, photo, waitUntil } from "./environment";
import { alive, completions, followWindow, hiddenPid, startWorld, stopWorld, textOf, write, type World } from "./team-world";

const START = "ZZ-START-ZZ";
const WORK = "ZZ-WORK-ZZ";
const LONG = "ZZ-LONG-ZZ";
const SWITCH = '[data-action="prompt-team"] [role="switch"]';

let world: World;

const devRequests = () => completions(world.env.engineLog).filter((r) => JSON.stringify(r.body.messages).includes(WORK)).length;
const managerRequests = () => completions(world.cloudLog).filter((r) => JSON.stringify(r.body.messages).includes(START)).length;
const idle = async () => Object.keys(await (await world.api(`/session/status?directory=${encodeURIComponent(world.env.project)}`)).json()).length === 0;
const notices = () => textOf(world, '[data-timeline-row="TeamNotice"]');

/** A new conversation with the Team switch on, the task sent, the manager has started the dev and an agent and the dev is speaking. */
async function teamAtWork() {
  await waitUntil(() => world.p.evaluate(`!!document.querySelector('[aria-label="Nuova conversazione"]')`), "the button of a new conversation");
  await mouseClick(world, '[aria-label="Nuova conversazione"]');
  await waitUntil(() => world.p.evaluate(`!!document.querySelector('[contenteditable="true"]')`), "the composer");
  await waitUntil(() => world.p.evaluate(`!!document.querySelector(${JSON.stringify(SWITCH)})`), "the Team switch");
  await mouseClick(world, SWITCH);
  await waitUntil(() => world.p.evaluate(`document.querySelector(${JSON.stringify(SWITCH)})?.getAttribute("aria-checked") === "true"`), "the switch on");
  await write(world, START);
  const dev = await waitUntil(() => hiddenPid(world, "dev"), "the dev started");
  const agent = await waitUntil(() => hiddenPid(world, "agents/agent-1"), "agent 1 started");
  const before = devRequests();
  await waitUntil(() => devRequests() > before || before > 0, "the dev at work");
  return { dev, agent };
}

beforeEach(async () => {
  world = await startWorld(
    [{ summary: "A title" }, { if: WORK, text: "dev ".repeat(100) }, { text: "ready" }],
    [
      { summary: "A title" },
      { if: "You are AGENT 1", text: "Agent 1 is ready." },
      { if: LONG, text: "manager ".repeat(400) },
      { tool: "ask_dev", arguments: { instruction: WORK }, also: [{ tool: "launch_agent", arguments: { agent: "1" } }] },
      { text: "Both are working." },
    ],
    { agents: 1, chunkMs: 200 },
  );
}, 300_000);

afterEach(() => stopWorld(world));

test("turning the Team off ends the dev and the agent at once, and the conversation says so", async () => {
  const { dev, agent } = await teamAtWork();
  await waitUntil(async () => (await textOf(world, '[data-component="text-part"]')).includes("Both are working."), "the manager's answer");
  // The agent ends its first turn without writing to the manager, so the Team sends the manager its automatic notice: that
  // turn is part of the start, and it is over before the switch is turned off.
  await waitUntil(async () => completions(world.cloudLog).some((r) => JSON.stringify(r.body.messages).includes("[AGENT 1] (automatic")) && (await idle()), "the manager's answer to the agent's notice");
  await photo(world.p, "10-team-working");
  const before = [devRequests(), managerRequests()];

  await mouseClick(world, SWITCH);

  await waitUntil(() => !alive(dev) && !alive(agent), "the dev and the agent ended", 20_000);
  await waitUntil(async () => (await notices()).includes("Team fermato"), "the line in the conversation", 20_000);
  expect(await world.p.evaluate(`document.querySelector(${JSON.stringify(SWITCH)})?.getAttribute("aria-checked")`)).toBe("false");
  await photo(world.p, "11-team-switched-off");
  await Bun.sleep(3000);
  expect(devRequests()).toBeLessThanOrEqual(before[0] + 1);
  expect(managerRequests()).toBe(before[1]);
  expect(fs.existsSync(path.join(world.env.data, "team", "dev.pid"))).toBe(false);
}, 180_000);

test("the app restarting the agent does not leave the dev working, and says it", async () => {
  const { dev, agent } = await teamAtWork();
  await waitUntil(async () => (await textOf(world, '[data-component="text-part"]')).split("Both are working.").length > 2, "the manager's answer");
  const service = path.join(world.env.data, "service.json");
  const written = fs.statSync(service).mtimeMs;

  await world.bridge('save(1, "cloudfake", "cloudfake")');

  await waitUntil(() => fs.existsSync(service) && fs.statSync(service).mtimeMs > written, "the agent restarted", 120_000);
  await followWindow(world);
  await waitUntil(() => !alive(dev) && !alive(agent), "the dev and the agent ended", 20_000);
  await waitUntil(async () => (await notices()).includes("Team fermato"), "the line in the conversation", 60_000);
  await photo(world.p, "12-restart-ends-the-team");
}, 240_000);

test("removing the key while the manager answers cuts the answer, ends the dev and the agent and says it", async () => {
  const { dev, agent } = await teamAtWork();
  await write(world, LONG);
  await waitUntil(() => managerRequests() > 0 && textOf(world, '[data-component="text-part"]').then((t) => t.includes("manager manager")), "the manager's long answer");
  const service = path.join(world.env.data, "service.json");
  const written = fs.statSync(service).mtimeMs;
  const conversation = await world.p.evaluate("location.pathname + location.search");
  await world.p.evaluate(`window.dispatchEvent(new CustomEvent("mango-settings", { detail: { section: "links" } }))`);
  await waitUntil(() => world.p.evaluate(`!!document.querySelector('[data-action="settings-cloud-open"]')`), "the cloud card");
  await mouseClick(world, '[data-action="settings-cloud-open"]');
  await waitUntil(() => world.p.evaluate(`!!document.querySelector('[data-action="settings-team-key"] button')`), "the Team settings");
  await photo(world.p, "13-key-removal-asked");

  await mouseClick(world, '[data-action="settings-team-key"] button');

  await waitUntil(() => !alive(dev) && !alive(agent), "the dev and the agent ended", 20_000);
  await waitUntil(() => fs.existsSync(service) && fs.statSync(service).mtimeMs > written, "the agent restarted", 120_000);
  await followWindow(world);
  await waitUntil(async () => (await world.bridge("info()")).key === false, "the key gone from the Team's settings");
  await world.p.evaluate(`location.href = ${JSON.stringify(world.env.agent + conversation)}`);
  await waitUntil(async () => (await notices()).includes("Team fermato"), "the line in the conversation", 60_000);
  await photo(world.p, "14-key-removed-team-stopped");
}, 300_000);
