// A model whose card another program holds, in the app's real window: it stays the model of the conversations and on the
// computer, it does not start and does not move to the processor by itself, and the Home says which card and how much is
// in use, with «Riprova» and «Usa il processore». «Usa il processore» with no processor
// engine on the disk: the Home shows its download in place of the failure, and the model starts on the processor when the
// engine arrives, then answers. The card and what holds it are the made-up computer's (`used_mib`). Fake engine, no GPU used.
// `bun test --cwd integration tests/card-taken.test.ts`, after `cargo build -p mango-code -p engine` in app/. With
// `MANGO_TEST_SCREENSHOTS=<folder>` it saves a screenshot per step there.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";
import { MangoCode, find } from "../client/mango-code";
import { windowPage, type Page } from "./cdp";
import { FAKE_COMPUTER, engineCatalog, engineZip, mouseClick, photo, start, waitUntil, type Environment } from "./environment";

let env: Environment;
let mc: MangoCode;
let p: Page;

const text = () => p.evaluate("document.body.innerText") as Promise<string>;
const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;
const barText = () =>
  p.evaluate(`(document.querySelector('[data-action="titlebar-model"]')?.innerText ?? "").replace(/\\s+/g, " ").trim()`) as Promise<string>;
const control = async () => (await fetch(`${env.engine}/control/state`)).json();
const fakeModel = async () =>
  ((await (await fetch(`${env.agent}/mango/models`)).json()).models as { key: string; present: boolean; choices: { where: string } }[]).find(
    (m) => m.key === "fake",
  );

/** `wait`, and when it fails the app's state and the end of its log with the error: the folder goes with the test. */
async function told(wait: () => Promise<unknown>) {
  try {
    await wait();
  } catch (e) {
    const logs = path.join(env.data, "logs");
    const tail = fs.existsSync(logs)
      ? fs.readdirSync(logs).map((f) => `== ${f}\n${fs.readFileSync(path.join(logs, f), "utf8").split("\n").slice(-25).join("\n")}`).join("\n")
      : "";
    throw new Error(`${e}\nstate: ${JSON.stringify(await control())}\n${tail}`);
  }
}

beforeAll(async () => {
  // another program holds 11.5 of the card's 12 GB, and the model weighs 4
  const hardware = { ...FAKE_COMPUTER, gpus: [{ ...FAKE_COMPUTER.gpus[0], used_mib: 11_776 }] };
  env = await start([{ text: "On the processor." }], { window: true, modelLoading: true, hardware, bytes: { fake: 4 * 2 ** 30 } });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent, 120_000);
}, 240_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("the card taken: the model stays on the computer and does not move by itself; the Home says why and offers the processor", async () => {
  await told(() => waitUntil(async () => (await control()).model.phase === "failed", "the start refused", 120_000));
  const failed = (await control()).model;
  expect(failed.model).toBe("fake");
  expect(failed.taken).toContain("Sulla NVIDIA GeForce RTX 3060 un altro programma sta usando");
  expect(await fakeModel()).toMatchObject({ present: true, choices: { where: "auto" } });

  await waitUntil(() => exists('[data-component="mango-failed"]'), "the Home's card of the failed start");
  await waitUntil(() => exists('[data-action="mango-failed-processor"]'), "«Usa il processore» on the Home");
  expect(await exists('[data-action="mango-failed-retry"]')).toBe(true);
  expect(await text()).toContain("un altro programma sta usando");
  await photo(p, "card-taken-1-home");

  // nothing starts by itself meanwhile, on the cards or on the processor
  await Bun.sleep(5000);
  expect((await control()).model.phase).toBe("failed");
  expect(fs.existsSync(env.engineLog) ? fs.readFileSync(env.engineLog, "utf8") : "").not.toContain("/v1/chat/completions");
}, 180_000);

test("«Usa il processore» without its engine: the Home shows the download, the model starts on the processor when it arrives and answers", async () => {
  // the processor's build is not on the disk: it comes from the catalog of the engines, half at once and half when the test says so
  fs.rmSync(path.join(env.enginesDir, "llamacpp", "fake-cpu"), { recursive: true });
  const zip = engineZip(env, "processor-engine");
  let release = () => {};
  const released = new Promise<void>((ok) => (release = ok));
  const server = http.createServer(async (req, res) => {
    if (req.url !== "/engine.zip") return void res.writeHead(404).end();
    res.writeHead(200, { "Content-Length": zip.length });
    res.write(zip.subarray(0, zip.length >> 1));
    await released;
    res.end(zip.subarray(zip.length >> 1));
  });
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  try {
    engineCatalog(env, "fake", `http://127.0.0.1:${(server.address() as net.AddressInfo).port}/engine.zip`, zip);

    await mouseClick(p, '[data-action="mango-failed-processor"]');
    await told(() => waitUntil(() => exists('[data-component="mango-processor-engine"]'), "the download on the Home"));
    expect(await text()).toContain("Scarico il motore per il processore: Fake model parte quando arriva");
    // the bar names the model and the engine coming
    await waitUntil(async () => /^Fake model · scarico il motore \d+%$/.test(await barText()), "the bar during the download");
    expect((await fakeModel())?.choices.where).toBe("cpu");
    // the failure and its buttons give way to the download
    expect(await exists('[data-component="mango-failed"]')).toBe(false);
    expect(await exists('[data-action="mango-failed-retry"]')).toBe(false);
    expect((await control()).model.phase).toBe("failed");
    await photo(p, "card-taken-2-download");

    release();
    await waitUntil(async () => (await control()).model.phase === "ready", "the model ready when the engine arrived", 120_000);
    const ready = (await control()).model;
    expect(ready.model).toBe("fake");
    expect(ready.where.gpus).toEqual([]);
    expect(fs.existsSync(path.join(env.enginesDir, "llamacpp", "fake-cpu", "llama-server.exe"))).toBe(true);
    // what arrived is told as it is: not an update of the engine
    await waitUntil(async () => (await text()).includes("Fake model parte sul processore."), "the arrival told");
    expect(await text()).not.toContain("Il motore è aggiornato");
    await photo(p, "card-taken-3-ready");
  } finally {
    server.close();
  }

  const id = await mc.createSession(env.project, { title: "on the processor" });
  const parts: string[] = [];
  for await (const s of mc.turn(id, env.project, "Hello", { model: "fake" })) if (s.type === "text") parts.push(s.delta);
  expect(parts.join("")).toBe("On the processor.");
}, 240_000);
