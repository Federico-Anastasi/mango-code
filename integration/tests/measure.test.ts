// Settings › Computer, «Speed»: a real measure from the window down to `measure.json`, and the cancel half way. Fake engine (the
// speeds it reports are set by `FAKE_ENGINE_PREFILL_TOK_S` and `FAKE_ENGINE_DECODE_TOK_S`, the time a read takes by
// `FAKE_ENGINE_READ_MS`), fake computer. The window is driven with the mouse. The page must stand through every state: an
// exception or an error in its console fails the step. Pictures of each state go to the folder `MANGO_TEST_SCREENSHOTS` names.
// `off-screen bun test --cwd integration tests/measure.test.ts`, after `cargo build` in app/ and `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { mouseClick, photo, start, waitUntil, type Environment } from "./environment";
import { windowPage, type Page } from "./cdp";
import { resizeWindow } from "./window";

setDefaultTimeout(300_000);

const BLOCK = '[data-component="settings-measure"]';
const SIZES = [
  [1400, 900],
  [1000, 800],
  [390, 844],
] as const;

type Rows = { model: string; place: { cards: string[]; threads: number | null }; conditions: { context: number }; outcome: { state: string; read_1k?: { per_s: number }; write?: { per_s: number } } }[];

function world(options: { env?: Record<string, string> | (() => Record<string, string>); others?: string[] }) {
  let env: Environment;
  let p: Page;
  let seen = 0;

  const text = (selector: string) => p.evaluate(`document.querySelector(${JSON.stringify(selector)})?.innerText ?? ""`) as Promise<string>;
  const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;
  const state = () => p.evaluate(`document.querySelector('${BLOCK}')?.getAttribute("data-state") ?? ""`) as Promise<string>;
  const measureFile = () => path.join(env.data, "measure.json");
  const rows = (): Rows => (fs.existsSync(measureFile()) ? JSON.parse(fs.readFileSync(measureFile(), "utf8")).rows : []);

  /** The page stands: no exception and no error in its console since the last look, no section that stopped. */
  async function standing(where: string) {
    const thrown = p.console.slice(seen).filter((line) => line.startsWith("EXCEPTION") || line.startsWith("error:"));
    seen = p.console.length;
    const stopped = (await exists('[data-slot="settings-section-failed"]')) ? await text('[data-slot="settings-section-failed"]') : "";
    if (thrown.length || stopped) throw new Error(`${where}: ${[stopped, ...thrown].filter(Boolean).join("\n")}`);
  }

  async function open() {
    await p.send("Page.navigate", { url: `${env.agent}/settings?section=computer` });
    await waitUntil(() => exists(BLOCK), "the block of the measure", 60_000);
    await waitUntil(async () => (await state()) !== "reading" && (await state()) !== "", "the measure read", 30_000);
    await standing("Settings › Computer");
  }

  /** No scrolling sideways at the sizes of a desktop, a small window and a phone. */
  async function fitsAt(where: string) {
    for (const [width, height] of SIZES) {
      await resizeWindow(env.app.pid!, p, width, height);
      await Bun.sleep(300);
      const over = (await p.evaluate(`(() => {
        const pane = document.querySelector(".settings-page-pane");
        return { page: document.documentElement.scrollWidth - innerWidth, pane: pane ? pane.scrollWidth - pane.clientWidth : 0 };
      })()`)) as { page: number; pane: number };
      expect(over, `${where} at ${width}`).toEqual({ page: 0, pane: 0 });
      await standing(`${where} at ${width}`);
    }
    await resizeWindow(env.app.pid!, p, 1400, 900);
  }

  /** The state, light and dark, wide and narrow, for whoever looks at the pictures. */
  async function pictures(name: string) {
    if (!process.env.MANGO_TEST_SCREENSHOTS) return;
    for (const theme of ["light", "dark"]) {
      await p.evaluate(`document.documentElement.dataset.mangoTheme = ${JSON.stringify(theme)}`);
      for (const [width, height] of [SIZES[0], SIZES[2]]) {
        await resizeWindow(env.app.pid!, p, width, height);
        await Bun.sleep(500);
        await photo(p, `measure-${name}-${theme}-${width}`);
      }
    }
    await p.evaluate(`delete document.documentElement.dataset.mangoTheme`);
    await resizeWindow(env.app.pid!, p, 1400, 900);
  }

  const ready = async () => {
    env = await start([{ text: "Done." }], { window: true, otherModels: options.others, env: typeof options.env === "function" ? options.env() : options.env });
    p = await windowPage(env.cdp!, env.agent);
    await resizeWindow(env.app.pid!, p, 1400, 900);
  };
  return {
    ready,
    close: () => {
      p?.close();
      env?.close();
    },
    get env() {
      return env;
    },
    get p() {
      return p;
    },
    set p(next: Page) {
      p = next;
    },
    text,
    exists,
    state,
    rows,
    standing,
    open,
    fitsAt,
    pictures,
    measureFile,
  };
}

describe("measuring this computer, from the window", () => {
  const w = world({ others: ["second"], env: { FAKE_ENGINE_PREFILL_TOK_S: "800", FAKE_ENGINE_DECODE_TOK_S: "40" } });
  beforeAll(w.ready, 300_000);
  afterAll(w.close);

  test("never measured: every model is chosen, the time is an estimate, and one start measures the models, the cards and the processor", async () => {
    await w.open();
    expect(await w.state()).toBe("never");
    await waitUntil(async () => (await w.p.evaluate(`document.querySelectorAll('${BLOCK} .settings-page-pick input:checked').length`)) === 2, "both models chosen");
    expect(await w.text('[data-slot="settings-measure-total"]')).toMatch(/^Stima: circa \d+ min$/);
    await w.fitsAt("never measured");
    await w.pictures("never");

    await mouseClick(w.p, '[data-action="settings-measure-start"]');
    await waitUntil(async () => (await w.state()) === "busy", "the measure under way");
    await w.standing("the measure under way");
    // the tries that wait are in the table after the one in hand
    await waitUntil(() => w.exists('[data-slot="settings-measure-after"]'), "the tries that wait");
    expect(await w.text('[data-slot="settings-measure-after"]')).toContain("dopo");
    await waitUntil(async () => (await w.state()) === "done", "the measure finished", 180_000);
    await w.standing("the measure finished");

    // the numbers the engine reported are the numbers shown, read and written apart, by model and by place
    const table = await w.text('[data-slot="settings-measure-table"]');
    expect(table).toContain("800 token/s");
    expect(table).toContain("40 token/s");
    const file = JSON.parse(fs.readFileSync(w.measureFile(), "utf8"));
    expect(file.bandwidth.gib_s).toBeGreaterThan(0);
    expect(file.rows.length).toBe(3);
    for (const row of file.rows as Rows) {
      expect(row.outcome.state).toBe("measured");
      expect(row.outcome.read_1k!.per_s).toBe(800);
      expect(row.outcome.write!.per_s).toBe(40);
    }
    // the model of the user is back
    expect((await (await fetch(`${w.env.engine}/engine`)).json()).phase).toBe("running");
    expect(await w.exists('[data-slot="settings-measure-each"]')).toBe(true);
    await w.fitsAt("measured");
    await w.pictures("done");
  });

  test("closed and opened again, the numbers are there; a row taken under other conditions is to measure again, and measuring again takes only it", async () => {
    const edited = JSON.parse(fs.readFileSync(w.measureFile(), "utf8"));
    const stale = edited.rows.find((r: Rows[number]) => r.model !== "second" && r.place.cards.length > 0);
    expect(stale, "a row of the first model on its card").toBeTruthy();
    await w.env.restart(async () => {
      stale.conditions.context = 1;
      fs.writeFileSync(w.measureFile(), JSON.stringify(edited));
    });
    w.p.close();
    w.p = await windowPage(w.env.cdp!, w.env.agent);
    await resizeWindow(w.env.app.pid!, w.p, 1400, 900);
    await w.open();
    expect(await w.state()).toBe("done");
    const rowsText = await w.text('[data-slot="settings-measure-table"]');
    expect(rowsText).toContain("800 token/s");
    expect(rowsText).toContain("da rifare");
    expect(await w.text(BLOCK)).toContain("da rifare");

    await mouseClick(w.p, '[data-action="settings-measure-again"]');
    await waitUntil(async () => (await w.state()) === "busy", "the measure under way");
    await waitUntil(async () => (await w.state()) === "done", "the measure finished", 180_000);
    await waitUntil(async () => !(await w.text('[data-slot="settings-measure-table"]')).includes("da rifare"), "no row to measure again");
    expect(JSON.parse(fs.readFileSync(w.measureFile(), "utf8")).rows.find((r: Rows[number]) => r.model === stale.model && r.place.cards.length)?.conditions.context).not.toBe(1);
    await w.standing("measured again");
  });

  test("the advice of the computer's view shows its two numbers; «Applica» the app refuses is told under it, and the page stands (the advice is made up: the fake engine has no places that differ)", async () => {
    const advice = [
      { id: "threads", kind: { kind: "threads", today: 16, proposed: 8 }, today_tok_s: 11, proposed_tok_s: 13, gain: 0.18, noise: 0.04, already: false, applied: false },
      { id: "small_models", kind: { kind: "small_models", proposed: "one", card: "RTX 3060 Ti" }, today_tok_s: 206, proposed_tok_s: 206, gain: 0.66, noise: 0.04, already: true, applied: false },
      { id: "place:fake", kind: { kind: "place", model: "fake", place: { cards: [], threads: 8 } }, today_tok_s: 40, proposed_tok_s: 52, gain: 0.3, noise: 0.04, already: false, applied: true },
    ];
    const source = `(() => { const real = window.fetch; window.fetch = async (...args) => {
      const response = await real(...args);
      if (!String(args[0]?.url ?? args[0]).includes("/mango/computer")) return response;
      const body = await response.clone().json();
      return new Response(JSON.stringify({ ...body, measure: { advice: ${JSON.stringify(advice)} } }), { status: 200, headers: { "content-type": "application/json" } });
    }; })()`;
    await w.p.send("Page.enable");
    const added = (await w.p.send("Page.addScriptToEvaluateOnNewDocument", { source })).result.identifier;
    try {
      await w.open();
      await waitUntil(() => w.exists('[data-slot="settings-measure-advice"]'), "the advice");
      const shown = await w.text('[data-slot="settings-measure-advice"]');
      expect(shown).toContain("Processore con 8 thread");
      expect(shown).toContain("Scrive 13 token/s, con 16 thread 11.");
      expect(shown).toContain("I modelli piccoli su RTX 3060 Ti da sola");
      expect(shown).toContain("206 token/s contro 124 sulle schede insieme.");
      expect(shown).toContain("È già così");
      expect(shown).toContain("Applicato");
      await w.pictures("done-advice");
      await mouseClick(w.p, '[data-action="settings-advice-apply"]');
      await waitUntil(async () => (await w.text('[data-slot="settings-measure-advice"]')).includes("Questo consiglio non c'è più"), "the refusal under the advice");
      await w.standing("advice refused");
    } finally {
      await w.p.send("Page.removeScriptToEvaluateOnNewDocument", { identifier: added });
    }
  });

  test("the sending is off of itself, and «Cosa inviamo» shows the real lines that would go; turning it on goes through that window (the answer of the switch is stood in for: it would send)", async () => {
    await waitUntil(() => w.exists('[data-slot="settings-measure-send"]'), "the sharing");
    expect(await w.p.evaluate(`document.querySelector('[data-action="settings-measure-send"] input').checked`)).toBe(false);
    await mouseClick(w.p, '[data-action="settings-measure-send-what"]');
    await waitUntil(() => w.exists('[data-slot="settings-measure-send-lines"]'), "the lines of the app");
    const lines = await w.text('[data-slot="settings-measure-send-lines"]');
    // each field by its name, the card by its name and the speeds said for what they are
    expect(lines).toContain("Dove girava	NVIDIA GeForce RTX 3060 · contesto 16.384 token");
    expect(lines).toContain("legge 1000 token a 800 token/s");
    expect(lines).toContain("scrive a 40 token/s");
    expect(lines).not.toContain("tok_s");
    await mouseClick(w.p, '[data-action="settings-measure-send-decline"]');
    await waitUntil(async () => !(await w.exists('[data-slot="settings-measure-send-lines"]')), "the window closed");
    expect(await w.p.evaluate(`document.querySelector('[data-action="settings-measure-send"] input').checked`)).toBe(false);
    // turning it on would send them to the server: the page is given the answers of the switch instead
    await w.p.evaluate(`(() => {
      const state = { on: false, sent: 0, pending: 1, last: null };
      const bridge = window.__MANGO_DESKTOP__;
      window.__MANGO_DESKTOP__ = { ...bridge, computer: { ...bridge.computer,
        measureSendState: async () => state,
        measureSendSet: async (on) => { state.on = on; window.dispatchEvent(new CustomEvent("mango-measure-send", { detail: { ...state } })); return { ...state }; },
        measureSendPreview: async () => ({ items: [{ gpus: [{ name: "RTX 3060", memory_mib: 12288 }], model: { key: "ling" }, place: { gpus: [0], threads: null }, speed: { read: [], write: { tokens: 128, tok_s: 40 } } }] }) } };
    })()`);
    // away and back, so that the section reads the sending again
    await mouseClick(w.p, ".settings-page-section-button", "Modelli");
    await waitUntil(() => w.exists('[data-pane="models"]'), "Models");
    await mouseClick(w.p, ".settings-page-section-button", "Computer");
    await waitUntil(() => w.exists('[data-slot="settings-measure-send"]'), "the sharing");
    expect(await w.p.evaluate(`document.querySelector('[data-action="settings-measure-send"] input').checked`)).toBe(false);
    await w.pictures("done-send-off");
    await mouseClick(w.p, '[data-action="settings-measure-send"]');
    await waitUntil(() => w.exists('[data-slot="settings-measure-send-lines"]'), "the window of what goes");
    expect(await w.text('[data-slot="settings-measure-send-lines"]')).toContain("RTX 3060 · 12 GB");
    expect(await w.text('[data-slot="settings-measure-send-text"]')).toContain("Hetzner");
    expect(await w.p.evaluate(`document.querySelector('[data-action="settings-measure-send"] input').checked`)).toBe(false);
    await w.pictures("send");
    await mouseClick(w.p, '[data-action="settings-measure-send-accept"]');
    await waitUntil(async () => (await w.p.evaluate(`document.querySelector('[data-action="settings-measure-send"] input').checked`)) === true, "the sending on");
    await waitUntil(() => w.exists('[data-slot="settings-measure-send-status"]'), "its line");
    await w.standing("the sending on");
  });
});

describe("cancelling a measure half way", () => {
  // a read of 1,000 tokens takes 20 s: the measure is in the middle of a try for a long while
  const w = world({ env: { FAKE_ENGINE_READ_MS: "20" } });
  beforeAll(w.ready, 300_000);
  afterAll(w.close);

  test("the tries show as they go, «Annulla» says what happens, the model comes back and nothing is left running", async () => {
    await w.open();
    await mouseClick(w.p, '[data-action="settings-measure-start"]');
    await waitUntil(async () => (await w.state()) === "busy", "the measure under way");
    await waitUntil(async () => (await w.text('[data-slot="settings-measure-now"]')).includes("leggo"), "a read in progress", 120_000);
    expect(await w.text('[data-slot="settings-measure-cancel-note"]')).toContain("il tuo modello torna in funzione");
    await w.fitsAt("measuring");
    await w.pictures("busy");

    await mouseClick(w.p, '[data-action="settings-measure-cancel"]');
    await waitUntil(async () => (await w.state()) === "never", "the block back to never measured", 60_000);
    await w.standing("cancelled");
    expect(await w.text(BLOCK)).toContain("Misura annullata");
    expect(w.rows()).toEqual([]);
    await waitUntil(async () => (await (await fetch(`${w.env.engine}/engine`)).json()).phase === "running", "the user's model back", 60_000);

    // every engine that was started has ended but the user's own
    const pids = fs.readFileSync(`${w.env.engineLog}.pids`, "utf8").trim().split("\n").map((line) => JSON.parse(line) as { pid: number; model: string });
    const alive = pids.filter((entry) => {
      try {
        process.kill(entry.pid, 0);
        return true;
      } catch {
        return false;
      }
    });
    expect(alive.length, JSON.stringify(pids)).toBe(1);
  });
});

describe("with the sending on, the rows to measure again are measured by themselves", () => {
  // what the server of the measures received, each request with the moment it came
  const received: { at: number; items: { origin: string; place: { gpus: number[]; threads: number | null }; speed: { write: { tok_s: number } } }[] }[] = [];
  let server: ReturnType<typeof Bun.serve>;
  const w = world({
    env: () => ({
      FAKE_ENGINE_PREFILL_TOK_S: "800",
      FAKE_ENGINE_DECODE_TOK_S: "40",
      // 0.5 s of quiet instead of a minute
      MANGO_MEASURE_AGAIN_QUIET_MS: "500",
      MANGO_MEASURE_SEND_URL: `http://127.0.0.1:${server.port}/api/measures`,
    }),
  });
  beforeAll(async () => {
    server = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      fetch: async (request) => {
        const items = await request.json();
        received.push({ at: Date.now(), items });
        return Response.json({ accepted: items.length });
      },
    });
    await w.ready();
  }, 300_000);
  afterAll(() => {
    w.close();
    server?.stop(true);
  });

  const control = async () => (await (await fetch(`${w.env.engine}/control/measure`)).json()) as { status: string; step: string | null; automatic: boolean; end: { state: string } | null };
  const choicesFile = () => path.join(w.env.data, "choices.json");

  /** The app is closed, a row of the file is made to be measured again, the sending is on, and the app opens again on its page. */
  async function reopenWithAStaleRow(env: Record<string, string>) {
    const file = JSON.parse(fs.readFileSync(w.measureFile(), "utf8"));
    const stale = file.rows.find((r: Rows[number]) => r.place.cards.length > 0);
    expect(stale, "a row on a card").toBeTruthy();
    stale.conditions.context = 1;
    await w.env.restart(async () => {
      fs.writeFileSync(w.measureFile(), JSON.stringify(file));
      const saved = fs.existsSync(choicesFile()) ? JSON.parse(fs.readFileSync(choicesFile(), "utf8")) : {};
      fs.writeFileSync(choicesFile(), JSON.stringify({ ...saved, computer: { ...saved.computer, measure_send: true } }));
      Object.assign(w.env.appEnv, env);
    });
    w.p.close();
    w.p = await windowPage(w.env.cdp!, w.env.agent);
    await resizeWindow(w.env.app.pid!, w.p, 1400, 900);
    await w.open();
    return stale as Rows[number];
  }

  test("the app starts, a row is to measure again and the sending is on: only that row is measured, with no click, it says why, and the numbers go to the server", async () => {
    await w.open();
    await mouseClick(w.p, '[data-action="settings-measure-start"]');
    await waitUntil(async () => (await w.state()) === "busy", "the measure the user started");
    await waitUntil(async () => (await w.state()) === "done", "the measure finished", 180_000);
    const first = JSON.parse(fs.readFileSync(w.measureFile(), "utf8")).rows as (Rows[number] & { at: string })[];
    expect(first.length).toBeGreaterThan(1);
    expect(received, "the sending is off until the user turns it on").toEqual([]);
    expect((await control()).automatic).toBe(false);

    const stale = await reopenWithAStaleRow({ FAKE_ENGINE_READ_MS: "1" });
    // nobody clicked: the page, opened a moment after the app started, finds the measure under way or about to start
    await waitUntil(async () => (await w.state()) === "busy" || (await control()).status !== "idle", "the measure that starts by itself", 60_000);
    await waitUntil(async () => (await w.state()) === "busy", "the page shows it", 30_000);
    expect((await control()).automatic).toBe(true);
    expect(await w.text('[data-slot="settings-measure-automatic"]')).toContain("È partita da sola");
    expect(await w.exists('[data-action="settings-measure-cancel"]')).toBe(true);
    // only the row to measure again is tried
    expect(await w.p.evaluate(`document.querySelectorAll('${BLOCK} [data-slot="settings-measure-now"], ${BLOCK} [data-slot="settings-measure-after"]').length`)).toBe(1);
    await w.standing("the measure that started by itself");
    await w.pictures("automatic");

    await waitUntil(async () => (await w.state()) === "done", "the measure finished", 180_000);
    await w.standing("the measure that started by itself, finished");
    expect(await w.text('[data-slot="settings-measure-table"]')).not.toContain("da rifare");
    const after = JSON.parse(fs.readFileSync(w.measureFile(), "utf8")).rows as (Rows[number] & { at: string })[];
    expect(after.find((r) => r.model === stale.model && r.place.cards.join() === stale.place.cards.join())?.conditions.context).not.toBe(1);
    const same = (row: (typeof first)[number]) => JSON.stringify(row);
    expect(after.filter((r) => r.conditions.context !== 1 && first.some((f) => same(f) === same(r))).length, "the other rows were not touched").toBe(first.length - 1);
    expect(await control()).toMatchObject({ status: "idle", automatic: true, end: { state: "finished" } });
    expect((await (await fetch(`${w.env.engine}/engine`)).json()).phase).toBe("running");

    // the rows that held went when the app started; the new one goes when the measure ends, like any measure's
    await waitUntil(async () => received.flatMap((r) => r.items).length >= first.length, "every row at the server", 60_000);
    const items = received.flatMap((r) => r.items);
    expect(items.length).toBe(first.length);
    expect(items.every((item) => item.origin === "measure" && item.speed.write.tok_s === 40)).toBe(true);
    expect(received.length, "the rows that held at the start, then the new one").toBe(2);
    expect(received[1].items.length).toBe(1);
  });

  test("a request that comes while it measures by itself is answered, the measure stops and says so, and it does not start again at once", async () => {
    await reopenWithAStaleRow({ FAKE_ENGINE_READ_MS: "20", MANGO_MEASURE_AGAIN_QUIET_MS: "3000" });
    await waitUntil(async () => (await control()).status === "measuring" && (await control()).step === "reading", "the measure reading", 90_000);
    expect((await control()).automatic).toBe(true);

    const asked = Date.now();
    const answer = await fetch(`${w.env.engine}/v1/chat/completions`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ model: "fake", stream: false, messages: [{ role: "user", content: "Hello" }] }) });
    expect(answer.status).toBe(200);
    expect(JSON.stringify(await answer.json())).toContain("Done.");
    expect(Date.now() - asked, "the measure gave way within seconds, not after its reads").toBeLessThan(60_000);
    await waitUntil(async () => (await control()).end?.state === "yielded", "the measure that gave way");
    expect((await control()).status).toBe("idle");
    await waitUntil(async () => (await w.state()) === "done" && (await w.exists('[data-slot="settings-measure-ended"]')), "the page says it");
    expect(await w.text('[data-slot="settings-measure-ended"]')).toContain("è servito il modello o una scheda");
    expect(await w.text(BLOCK)).toContain("da rifare");
    await w.standing("the measure that gave way");
    await w.pictures("automatic-yielded");
    expect((await (await fetch(`${w.env.engine}/engine`)).json()).phase).toBe("running");

    // the quiet after giving way is ten times the usual one (30 s here): nothing starts in the next ten seconds
    await Bun.sleep(10_000);
    expect((await control()).status).toBe("idle");
  });
});
