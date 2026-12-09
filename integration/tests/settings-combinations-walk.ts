// «Nothing that can be clicked ends in an error», walked as a person walks it: on several computers, with the real catalog
// and the real profiles, an external server and a harness of the user's that cannot be read, the settings are opened from
// the menu of the window and every section is clicked through (the sections from the menu, never by reloading the page): Models
// (every model on the computer opened, its place shown as chosen and each of its choices clicked), Computer (each card left out
// in turn and back, the small models, every model opened again after each change), Agent (each harness, the choice of Chrome,
// «Duplicate»), Connections (the switches of the phone and of the sharing, every «Add…» that opens), General (every switch,
// the language, the theme, the zoom, the advanced part) and Help (the check of the update and its switch). Then the way out of
// the settings: the Home, a conversation, its model menu, «+» and «/», and the Preview. Each control is a step of its own: the
// first one that fails does not stop the others, and a step fails on any error of the page (an exception, a console error, a
// section that stopped, the error page). The choices clicked stay saved from one change of Computer to the next, as a user
// leaves them, so a model saved on cards that are then left out is part of the walk.
// Fake engine, fake hardware. Each `settings-combinations-<n>.test.ts` walks two of the computers, so that the walks run in
// different lanes of `integration/run.ts`: `off-screen bun test --cwd integration tests/settings-combinations-1.test.ts`,
// after `cargo build` in app/ and `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { freePort, mouseClick, start, waitUntil, type Environment } from "./environment";
import { windowPage, type Page } from "./cdp";
import { resizeWindow } from "./window";

const nvidia = (index: number, name: string, memory_mib: number, cc: [number, number]) => ({ index, name, vendor: "nvidia", memory_mib, shared_mib: 0, cuda_driver: [12, 6], cc });
const other = (index: number, name: string, vendor: string, memory_mib: number, shared_mib = 0) => ({ index, name, vendor, memory_mib, shared_mib, cuda_driver: null, cc: null });
const cpu = (avx2 = true) => ({ name: "Fake CPU", cores: 8, avx2, avx512: false });

const COMPUTERS = {
  "three cards of different memory": { gpus: [nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, [8, 6]), nvidia(1, "NVIDIA GeForce GTX 1080", 8192, [6, 1]), nvidia(2, "NVIDIA GeForce GTX 1660 SUPER", 6144, [7, 5])], cpu: cpu(), ram_mib: 65_536 },
  "one card of 8 GB": { gpus: [nvidia(0, "NVIDIA GeForce RTX 4060", 8188, [8, 9])], cpu: cpu(), ram_mib: 32_768 },
  "one small card": { gpus: [nvidia(0, "NVIDIA GeForce GTX 1650", 4096, [7, 5])], cpu: cpu(), ram_mib: 16_384 },
  "two identical cards and another": { gpus: [nvidia(0, "NVIDIA GeForce RTX 3060", 12_288, [8, 6]), nvidia(1, "NVIDIA GeForce GTX 1080", 8192, [6, 1]), nvidia(2, "NVIDIA GeForce RTX 3060", 12_288, [8, 6])], cpu: cpu(), ram_mib: 65_536 },
  "a card beside the integrated graphics": { gpus: [nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, [8, 6]), other(1, "Intel(R) UHD Graphics 630", "intel", 128, 32_000)], cpu: cpu(), ram_mib: 32_768 },
  "only the integrated graphics": { gpus: [other(0, "AMD Radeon(TM) Graphics", "amd", 512, 7700)], cpu: cpu(), ram_mib: 15_700 },
  "two cards of another make": { gpus: [other(0, "AMD Radeon RX 7800 XT", "amd", 16_368), other(1, "AMD Radeon RX 6800", "amd", 16_368)], cpu: cpu(), ram_mib: 32_768 },
  "no card, an old processor": { gpus: [], cpu: cpu(false), ram_mib: 16_384 },
} as const;

const SECTIONS = ["computer", "models", "agent", "links", "general", "help"] as const;
const PANE = '[data-component="settings-page"]';

/** Walks the settings on each of the computers, one `describe` for each. */
export function walkSettings(names: (keyof typeof COMPUTERS)[]) {
  /** An external server of the user's (it lists one model) that is also where the update check of the app asks: nothing newer. */
  const outside = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    fetch(request) {
      const route = new URL(request.url).pathname;
      if (route.endsWith("/models")) return Response.json({ object: "list", data: [{ id: "external-model", object: "model" }] });
      return new Response("not there", { status: 404 });
    },
  });
  afterAll(() => outside.stop(true));

  for (const [name, hardware] of names.map((name) => [name, COMPUTERS[name]] as const)) {
    describe(`the settings on a computer with ${name}`, () => {
      let env: Environment;
      let p: Page;
      let seen = 0;
      let failures: string[] = [];

      beforeAll(async () => {
        env = await start([{ text: "Done." }], {
          window: true,
          realCatalog: true,
          hardware,
          servers: [{ url: `http://127.0.0.1:${outside.port}/v1`, model: "external-model", ctx: 8192 }],
          env: {
            MANGO_UPDATE_URL: `http://127.0.0.1:${outside.port}/latest.json`,
            MANGO_PHONE_PC_ONLY: "1",
            MANGO_PHONE_PORT: String(await freePort()),
            MANGO_SHARE_PC_ONLY: "1",
            MANGO_SHARE_PORT: String(await freePort()),
          },
        });
        // a harness of the user's whose harness.json cannot be read, and one chosen for a model and then deleted
        fs.mkdirSync(path.join(env.data, "harness", "broken"), { recursive: true });
        fs.writeFileSync(path.join(env.data, "harness", "broken", "harness.json"), "{ not json");
        const catalog = JSON.parse(fs.readFileSync(path.join(env.root, "dist", "mango-models.json"), "utf8"));
        fs.writeFileSync(path.join(env.data, "choices.json"), JSON.stringify({ models: { [catalog.default]: { harness: "deleted" } } }));
        await env.restart();
        p = await windowPage(env.cdp!, env.agent, 120_000);
        await resizeWindow(env.app.pid!, p, 1280, 900);
        await waitUntil(() => p.evaluate(`!!document.querySelector('[data-action="titlebar-settings"]')`) as Promise<boolean>, "the window", 120_000);
      }, 300_000);

      afterAll(() => {
        p?.close();
        env?.close();
      });

      const count = (selector: string) => p.evaluate(`document.querySelectorAll(${JSON.stringify(selector)}).length`) as Promise<number>;
      const exists = async (selector: string) => (await count(selector)) > 0;

      /** Throws if the page fell since the last look: an exception, an error in its console, a section that stopped, the error page. */
      async function standing(where: string) {
        const fell = (await p.evaluate(`(() => {
          const failed = document.querySelector('[data-slot="settings-section-failed"]');
          if (failed) return "a section stopped: " + failed.textContent;
          if (/Qualcosa è andato storto|Something went wrong/.test(document.body.innerText)) return "the error page: " + document.body.innerText.slice(0, 300);
          return "";
        })()`)) as string;
        const thrown = p.console.slice(seen).filter((line) => line.startsWith("EXCEPTION") || line.startsWith("error:"));
        seen = p.console.length;
        if (fell || thrown.length) throw new Error(`${where}: ${[fell, ...thrown].filter(Boolean).join("\n")}`);
      }

      /** One step: it runs, then the page must be standing; a failure is kept and the walk goes on. */
      async function step(where: string, action: () => Promise<unknown>) {
        try {
          await action();
          await standing(where);
        } catch (error) {
          failures.push(`${name}, ${String(error instanceof Error ? error.message : error)}`);
        }
      }
      const finish = () => {
        const found = failures;
        failures = [];
        expect(found, found.join("\n---\n")).toEqual([]);
      };

      /** The command a click started is over: the controls of `row`, off while it runs, are on again. */
      const answered = (where: string, row = "") =>
        waitUntil(() => p.evaluate(`!document.querySelector('${row} [data-slot="segmented-control-v2-item"]:disabled')`) as Promise<boolean>, `${where}: the page answered`, 30_000);

      async function openSettings() {
        if (!(await exists(PANE))) await mouseClick(p, '[data-action="titlebar-settings"]');
        await waitUntil(() => exists(PANE), "the settings page");
      }

      /** The section, from the menu of the settings as a person does it. */
      async function go(id: string) {
        await openSettings();
        await mouseClick(p, `${PANE} [data-section="${id}"]`);
        await waitUntil(() => exists(`[data-pane="${id}"]`), `the section ${id}`);
        await standing(`section ${id}`);
      }

      /** The elements of `selector` that are on, as `mouseClick` counts them: one that is off is not a click that can be made. */
      const countOn = (selector: string) =>
        p.evaluate(`[...document.querySelectorAll(${JSON.stringify(selector)})].filter((e) => !e.disabled && !e.closest("[disabled], [aria-disabled='true']")).length`) as Promise<number>;

      /** Clicks every control of `selector` that is on in the open section, one step each; a switch twice, to leave it as it was. */
      async function clickAll(where: string, selector: string, twice = false) {
        for (let n = 0; n < (await countOn(selector)); n++) {
          await step(`${where} ${n + 1}`, async () => {
            await mouseClick(p, selector, "", n);
            if (twice) await mouseClick(p, selector, "", n);
            await answered(`${where} ${n + 1}`);
          });
        }
      }

      /** The models on the computer that have choices to open: the ones that make pictures have none until their files are there. */
      async function modelKeys() {
        await waitUntil(() => exists('[data-component="settings-models"] [data-model-row]'), "the models");
        return (await p.evaluate(`[...document.querySelectorAll('[data-component="settings-models"] [data-model-row]')].filter((r) => r.querySelector(":scope > button")).map((r) => r.dataset.modelRow)`)) as string[];
      }

      /** Opens the choices of a model in Models, unless they are open: the place it was saved with is shown as chosen. */
      async function openModel(key: string) {
        const row = `[data-model-row="${key}"]`;
        await go("models");
        if (!(await exists(`${row} [data-slot="settings-model-detail"]`))) await mouseClick(p, `${row} > button`);
        await waitUntil(() => exists(`${row} [data-slot="settings-model-detail"]`), `${key}: the detail`, 10_000);
        if ((await count(`${row} [data-action="settings-model-where"] button`)) > 0)
          expect(await count(`${row} [data-action="settings-model-where"] [data-pressed]`), `${key} shows the place it was saved with`).toBe(1);
      }

      test("every section opens from the menu, and from the menu again on the way back", async () => {
        await openSettings();
        for (const id of [...SECTIONS, ...[...SECTIONS].reverse()]) await step(`section ${id}`, () => go(id));
        finish();
      }, 120_000);

      test("Models: every model on the computer opens, shows its place as chosen, and each of its choices is clicked", async () => {
        await step("Models", () => go("models"));
        const keys = await modelKeys();
        // the last place clicked changes from model to model, so that the saved places are of every kind at the next change
        for (const [index, key] of keys.entries()) {
          const row = `[data-model-row="${key}"]`;
          const where = `${row} [data-action="settings-model-where"] button`;
          await step(`${key} opened`, () => openModel(key));
          if (!(await exists(`${row} [data-slot="settings-model-detail"]`))) continue;
          for (const control of ["settings-model-context", "settings-model-style", "settings-model-reasoning"]) {
            const buttons = `${row} [data-action="${control}"] button`;
            for (let i = 0; i < (await countOn(buttons)); i++) {
              await step(`${key}, ${control} ${i}`, async () => {
                await mouseClick(p, buttons, "", i);
                await answered(`${key}, ${control} ${i}`, row);
              });
            }
          }
          const places = await count(where);
          for (let i = 0; i < places; i++) {
            const place = (index + i + 1) % places;
            await step(`${key}, place ${place}`, async () => {
              await mouseClick(p, where, "", place);
              await answered(`${key}, place ${place}`, row);
            });
            // the cards are listed where they are chosen by hand
            const cards = `${row} .settings-page-cards input`;
            for (let c = 0; c < (await countOn(cards)); c++) {
              await step(`${key}, place ${place}, card ${c}`, async () => {
                await mouseClick(p, cards, "", c);
                await answered(`${key}, place ${place}, card ${c}`, row);
              });
            }
          }
          await step(`${key} closed`, () => mouseClick(p, `${row} > button`));
        }
        finish();
      }, 600_000);

      test("Computer: each card left out in turn and back, every choice for the small models, and every model opened after each change", async () => {
        await step("Computer", () => go("computer"));
        const COMPUTER_CARDS = '[data-component="settings-computer"] [data-action="settings-gpu-used"]';
        const cards = (await p.evaluate(`[...document.querySelectorAll('${COMPUTER_CARDS}')].map((label) => label.dataset.gpu)`)) as string[];
        // each card left out in turn, the ones before it staying out; then each one back
        for (const card of [...cards, ...[...cards].reverse()]) {
          await step(`Computer, card ${card}`, async () => {
            await go("computer");
            const label = `${COMPUTER_CARDS}[data-gpu=${JSON.stringify(card)}]`;
            const state = async () =>
              (await p.evaluate(`(() => {
                const label = document.querySelector(${JSON.stringify(label)});
                if (!label.querySelector("input").disabled) return "on";
                return label.closest('[data-component="settings-v2-row"]').querySelector('[data-slot="settings-v2-row-description"]').textContent.trim() && "off with its reason";
              })()`)) as string;
            await waitUntil(async () => (await state()) !== "", `${card}: a switch that is on, or off with its reason`, 30_000);
            if ((await state()) !== "on") return;
            await mouseClick(p, `${label} input`);
            await answered(`Computer, card ${card}`);
          });
          const small = '[data-action="settings-small-models"] button';
          for (let s = 0; s < (await countOn(small)); s++) {
            await step(`Computer, small models ${s}`, async () => {
              await mouseClick(p, small, "", s);
              await answered(`Computer, small models ${s}`);
            });
          }
          // the models, with the places they were saved with before, on the cards that are left
          await step(`Models after card ${card}`, () => go("models"));
          for (const key of await modelKeys()) await step(`${key} opened after card ${card}`, () => openModel(key));
        }
        finish();
      }, 900_000);

      test("Computer: the models to measure each chosen and left out, then a measure started on one model and cancelled or let end", async () => {
        const BLOCK = '[data-component="settings-measure"]';
        const state = () => p.evaluate(`document.querySelector('${BLOCK}')?.getAttribute("data-state") ?? ""`) as Promise<string>;
        await step("Computer", () => go("computer"));
        await step("the measure is read", () => waitUntil(async () => !["", "reading"].includes(await state()), "the measure read", 60_000));
        await clickAll("Computer, model to measure", `${BLOCK} [data-action="settings-measure-pick"]`, true);
        await clickAll("Computer, only one model", `${BLOCK} [data-action="settings-measure-only"]`);
        await step("Computer, a measure of one model", async () => {
          const start = `${BLOCK} [data-action="settings-measure-start"], ${BLOCK} [data-action="settings-measure-again"]`;
          if (!(await countOn(start))) {
            // the button is off only where no model runs: nothing to choose and no line of speeds
            const models = await count(`${BLOCK} [data-action="settings-measure-pick"], ${BLOCK} [data-slot="settings-measure-table"] tbody tr`);
            if (models) throw new Error(`the measure cannot start with ${models} models to measure`);
            return;
          }
          await mouseClick(p, start);
          await waitUntil(async () => ["busy", "done"].includes(await state()), "the measure under way or over", 60_000);
          if ((await state()) === "busy" && (await exists(`${BLOCK} [data-action="settings-measure-cancel"]:not([disabled])`))) await mouseClick(p, `${BLOCK} [data-action="settings-measure-cancel"]`);
          await waitUntil(async () => (await state()) !== "busy", "the measure over", 180_000);
        });
        finish();
      }, 600_000);

      test("Agent: each harness of the list, the unreadable one too, the choice of Chrome and «Duplicate»", async () => {
        await step("Agent", () => go("agent"));
        await clickAll("Agent, harness", '[data-pane="agent"] .settings-page-harness-pick');
        await clickAll("Agent, Chrome", '[data-pane="agent"] [data-action="settings-use-my-chrome"] button');
        await clickAll("Agent, Duplicate", '[data-pane="agent"] [data-action="settings-harness-duplicate"]');
        finish();
      }, 120_000);

      test("Connections: the switches of the phone and of the sharing, and every «Add…» that opens", async () => {
        await step("Connections", () => go("links"));
        await clickAll("Connections, switch", '[data-pane="links"] [data-action="settings-phone-switch"] input, [data-pane="links"] [data-action="settings-share-switch"] input', true);
        for (const action of ["settings-remote-open", "settings-servers-open", "settings-cloud-open", "settings-token-open"]) {
          await step(`Connections, ${action}`, async () => {
            await go("links");
            await mouseClick(p, `[data-pane="links"] [data-action="${action}"]`);
            await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
          });
        }
        finish();
      }, 120_000);

      test("General: every switch, the language, the theme, the zoom and the advanced part", async () => {
        await step("General", () => go("general"));
        const pane = '[data-pane="general"]';
        await clickAll("General, advanced", `${pane} [data-action="settings-advanced-toggle"]`);
        await clickAll("General, switch", `${pane} input[type="checkbox"]`, true);
        await clickAll("General, theme", `${pane} [data-action="settings-color-scheme"] button`);
        await clickAll("General, zoom", `${pane} [data-action="settings-zoom"] button`);
        // the language last, and Italian at the end: the texts of the other steps are Italian
        await clickAll("General, language", `${pane} [data-action="settings-language"] button`);
        await step("General, back to Italian", async () => {
          await go("general");
          await mouseClick(p, `${pane} [data-action="settings-language"] button`, "Italiano");
          await waitUntil(() => p.evaluate(`document.body.innerText.includes("Generale")`) as Promise<boolean>, "the page in Italian");
        });
        finish();
      }, 180_000);

      test("Help: the check of the update, with nothing newer, and its switch", async () => {
        await step("Help", () => go("help"));
        await step("Help, check", async () => {
          await mouseClick(p, '[data-pane="help"] [data-action="settings-check-update"]');
          await waitUntil(() => p.evaluate(`!document.querySelector('[data-action="settings-check-update"]').disabled`) as Promise<boolean>, "the check over");
        });
        await clickAll("Help, switch", '[data-pane="help"] [data-action="settings-update-automatic"] input', true);
        finish();
      }, 120_000);

      test("the way out of the settings: the Home, a conversation, its model menu, «+», «/» and the Preview", async () => {
        await step("settings open", () => go("models"));
        await step("Home", async () => {
          await mouseClick(p, "button", "Home");
          await waitUntil(() => p.evaluate(`!document.querySelector('${PANE}')`) as Promise<boolean>, "the Home");
        });
        await step("a new conversation", async () => {
          await mouseClick(p, '[aria-label="Nuova conversazione"]');
          await waitUntil(() => exists('[contenteditable="true"]'), "the composer");
        });
        await step("the model menu of the box", async () => {
          await mouseClick(p, '[data-action="prompt-model"]');
          await waitUntil(() => exists('[role="menu"]'), "the model menu");
          await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
          await waitUntil(async () => !(await exists('[role="menu"]')), "the model menu closed");
        });
        await step("«+»", async () => {
          await mouseClick(p, '[data-action="prompt-attach"]');
          await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
        });
        await step("«/»", async () => {
          await p.evaluate(`(() => { const el = document.querySelector('[contenteditable="true"]'); el.focus(); document.execCommand('selectAll'); document.execCommand('delete'); })()`);
          await p.send("Input.insertText", { text: "/" });
          await waitUntil(() => p.evaluate(`document.body.innerText.includes("/")`) as Promise<boolean>, "the slash typed");
          await p.evaluate(`(() => { const el = document.querySelector('[contenteditable="true"]'); document.execCommand('selectAll'); document.execCommand('delete'); el.blur(); })()`);
        });
        await step("the Preview, open and closed", async () => {
          await mouseClick(p, 'button[aria-label*="nteprima"]');
          await mouseClick(p, 'button[aria-label*="nteprima"]');
        });
        await step("the settings again, and out by their tab", async () => {
          await go("computer");
          await mouseClick(p, '[aria-label="Chiudi scheda"]');
          await waitUntil(() => p.evaluate(`!document.querySelector('${PANE}')`) as Promise<boolean>, "the settings closed");
        });
        finish();
      }, 120_000);
    });
  }
}
