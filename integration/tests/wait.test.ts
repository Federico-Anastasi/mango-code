// The GPU loan tied to whoever asks, seen from the web UI inside the app's window (WebView2 CDP): while a process
// holds the GPUs, under the conversation it says the model is waiting for them and who they are lent to; when that
// process exits the engine restarts by itself and the answer arrives. The model is the fake engine.
// `bun test --cwd integration`, after `cargo build -p mango-code -p engine` in app/. The screenshot of the page is kept in
// the folder `MANGO_TEST_SCREENSHOTS` names, if it is set.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { MangoCode, find } from "../client/mango-code";
import { openConversation } from "./conversation";
import { type Environment, photo, start, waitUntil } from "./environment";
import { windowPage, type Page } from "./cdp";

let env: Environment;
let mc: MangoCode;
let p: Page;


beforeAll(async () => {
  env = await start([{ text: "Here I am, the GPUs are back." }], { window: true });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("while the GPUs are lent the page says so, and when the holder exits the answer arrives", async () => {
  const id = await mc.createSession(env.project, { title: "wait" });
  await openConversation(p, env, id);

  // Who takes the GPUs: a process that stays alive until the test closes it.
  const holder = spawn("ping", ["-n", "120", "127.0.0.1"], { stdio: "ignore" });
  const r = await fetch(`${env.engine}/engine/release`, {
    method: "POST",
    headers: { "Content-Type": "application/json", "User-Agent": "Wait test" },
    body: JSON.stringify({ pid: holder.pid }),
  });
  const state = await r.json();
  expect(state.phase).toBe("released");
  expect(state.loans[0].pid).toBe(holder.pid);

  const events: string[] = [];
  const stopListening = mc.listen(env.project, (e) => events.push(e.type));
  await Bun.sleep(300);
  await mc.send(id, env.project, "Are you there?", { model: "fake" });

  let notice = "";
  for (let i = 0; i < 30 && !notice.includes("aspetta le schede"); i++) {
    await Bun.sleep(500);
    notice = await p.evaluate(`document.querySelector('[data-component="engine-speed"]')?.innerText ?? ''`);
  }
  expect(notice).toMatch(/Il modello aspetta le schede video, in prestito dalle \d\d:\d\d \(Wait test\)/);
  // also the turn's line in the conversation, in place of "Sto leggendo la richiesta"
  const row = await p.evaluate(`document.body.innerText`);
  expect(row.split("Il modello aspetta le schede video").length - 1).toBeGreaterThanOrEqual(2);
  expect(row).not.toContain("Sto leggendo la richiesta");
  await photo(p, "mango-wait");
  expect(events).not.toContain("session.idle");

  // The holder exits without resuming: the manager restarts by itself and the conversation continues.
  holder.kill();
  await waitUntil(() => events.includes("session.idle"), "the conversation idle", 20_000);
  stopListening();
  expect(events).toContain("session.idle");
  const messages = await mc.messages(id, env.project);
  const text = messages.filter((m) => m.info.role === "assistant").flatMap((m) => m.parts).filter((x: any) => x.type === "text").map((x: any) => x.text).join("");
  expect(text).toContain("Here I am, the GPUs are back.");
  const log = fs.readFileSync(path.join(env.data, "logs", "manager.log"), "utf8");
  expect(log).toContain('"loan_ended"');
  expect(p.console.filter((c) => c.startsWith("EXCEPTION"))).toEqual([]);
}, 120_000);
