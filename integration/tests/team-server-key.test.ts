// The OpenRouter key given once, as a server (Settings › Connections › «Use a server»), is the Team's too: the Team
// page does not ask for it again, and the cloud receives it. The fake cloud (team-world.ts) is the server and the Team's
// provider at once, at the address the Team's models use. The key is a made-up string in the test's own service of the
// Credential Manager.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { completions, followWindow, KEY, startWorld, stopWorld, type World } from "./team-world";
import { waitUntil } from "./environment";

let world: World;

beforeAll(async () => {
  world = await startWorld(
    [{ summary: "A title" }, { text: "ready" }],
    [{ summary: "A title" }, { text: "The Team answers." }],
    { agents: 0, withoutKey: true },
  );
}, 300_000);

afterAll(async () => {
  try {
    const state = await world.p.evaluate(`window.__MANGO_DESKTOP__.servers.state()`);
    for (const server of state.list) await world.p.evaluate(`window.__MANGO_DESKTOP__.servers.remove(${JSON.stringify(server.id)})`);
  } catch {}
  await stopWorld(world);
});

test("a key given for the server at the Team's address is the Team's key", async () => {
  const before = await world.bridge("info()");
  expect(before).toMatchObject({ key: false, serverKey: false });

  // the fake cloud does not say the context of its model: the page is asked for it, and gives one
  await world.p.evaluate(`window.__MANGO_DESKTOP__.servers.add("127.0.0.1:${world.cloudPort}/v1", ${JSON.stringify(KEY)}, 32768)`);
  await followWindow(world);
  const after = await world.bridge("info()");
  expect(after).toMatchObject({ key: true, serverKey: true });
  expect(JSON.stringify(after)).not.toContain(KEY);

  const providers = await waitUntil(async () => {
    const list = await (await world.api(`/config/providers?directory=${encodeURIComponent(world.env.project)}`)).json();
    return list.providers.some((one: any) => one.id === "openrouter") && list;
  }, "the Team's provider");
  expect(providers.providers.map((one: any) => one.id)).toContain("openrouter");

  const q = `directory=${encodeURIComponent(world.env.project)}`;
  const id = (await (await world.api(`/session?${q}`, { method: "POST", headers: { "content-type": "application/json" }, body: "{}" })).json()).id;
  await world.api(`/session/${id}/prompt_async?${q}`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ agent: "team", parts: [{ type: "text", text: "Hello, manager." }] }) });
  const asked = await waitUntil(() => completions(world.cloudLog).find((r) => JSON.stringify(r.body.messages).includes("Hello, manager.")), "the manager's request", 60_000);
  expect(asked.headers.authorization).toBe(`Bearer ${KEY}`);
}, 240_000);
