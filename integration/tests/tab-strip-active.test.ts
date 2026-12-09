// The strip of tabs in the title bar when the tabs do not fit and conversations are opened one after the other, as a person does
// it: «Home», then a conversation of the list. The tab in use is whole and readable each time (never cut by the edge of the strip
// or covered by the sign of the tabs out of sight), no tab is cut under those signs, «+» and the gear of the settings keep their
// place, and the bar does not move as a whole. The window is sized as a user sizes it, at several widths. Fake engine, no GPU. The
// photos are kept in the folder `MANGO_TEST_SCREENSHOTS` names, if it is set.
// `off-screen bun test --cwd integration tests/tab-strip-active.test.ts`, after `cargo build` in app/ and `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { MangoCode, find } from "../client/mango-code";
import { windowPage, type Page } from "./cdp";
import { mouseClick, photo, start, waitUntil, type Environment } from "./environment";
import { resizeWindow } from "./window";

let env: Environment;
let p: Page;
let mc: MangoCode;

const COUNT = 14;
const title = (number: number) => `Conversation number ${number} about something`;
const SLOT = "[data-titlebar-tab-slot]";
const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;

type Box = { left: number; right: number };
type Bar = {
  strip: Box;
  slots: { title: string; active: boolean; left: number; right: number }[];
  signs: Box[];
  plus: number;
  gear: number;
  barScroll: number;
  strips: number[];
};

/** What the bar shows now, in CSS pixels. */
const bar = () =>
  p.evaluate(`(() => {
    const box = (e) => { const r = e.getBoundingClientRect(); return { left: r.left, right: r.right }; };
    const strip = document.querySelector('[data-slot="titlebar-tabs-scroll"]');
    const header = document.querySelector('[data-slot="titlebar-v2"]');
    return {
      strip: box(strip),
      slots: [...document.querySelectorAll(${JSON.stringify(SLOT)})].map((s) => ({ title: s.querySelector("[data-titlebar-tab-title]").textContent, active: s.dataset.active === "true", ...box(s) })),
      signs: [...document.querySelectorAll('[data-slot="titlebar-tabs-more-before"], [data-slot="titlebar-tabs-more-after"]')].map(box),
      plus: header.querySelector('[aria-label="Nuova conversazione"]').getBoundingClientRect().left,
      gear: header.querySelector('[data-action="titlebar-settings"]').getBoundingClientRect().left,
      barScroll: Math.max(...[...header.querySelectorAll("*")].filter((e) => !strip.contains(e)).map((e) => e.scrollLeft)),
      strips: [strip.scrollLeft, strip.scrollWidth, strip.clientWidth],
    };
  })()`) as Promise<Bar>;

/** Home, then the conversation of that title in its list: a tab opens, or the one that was open is chosen. */
async function open(name: string) {
  await mouseClick(p, "[data-titlebar-entry]");
  await waitUntil(() => exists('[data-component="home-session-row"]'), "the Home list");
  await mouseClick(p, '[data-component="home-session-row"]', name);
  await waitUntil(async () => (await bar()).slots.some((s) => s.active && s.title === name), `«${name}» is the tab in use`);
  // a scroll that was animated has ended
  await Bun.sleep(900);
}


/** The tab in use is whole and readable, no tab is under a sign of the hidden tabs, and the bar itself has not scrolled. */
function whole(now: Bar, where: string) {
  const active = now.slots.find((s) => s.active)!;
  expect(active.left, `${where}: the tab in use starts inside the strip`).toBeGreaterThanOrEqual(now.strip.left - 1);
  expect(active.right, `${where}: the tab in use ends inside the strip`).toBeLessThanOrEqual(now.strip.right + 1);
  expect(active.right - active.left, `${where}: the tab in use is wide enough to read`).toBeGreaterThanOrEqual(143);
  for (const sign of now.signs)
    for (const slot of now.slots) {
      // what shows of a tab is what is inside the strip
      const overlap = Math.min(slot.right, now.strip.right, sign.right) - Math.max(slot.left, now.strip.left, sign.left);
      expect(overlap, `${where}: «${slot.title}» is under a sign of the hidden tabs`).toBeLessThanOrEqual(1);
    }
  expect(now.barScroll, `${where}: the bar itself did not scroll`).toBe(0);
}

beforeAll(async () => {
  env = await start([{ text: "Here I am." }], { window: true });
  mc = new MangoCode((await find(env.data))!);
  for (let number = 1; number <= COUNT; number++) await mc.createSession(env.project, { title: title(number) });
  p = await windowPage(env.cdp!, env.agent, 120_000);
  await waitUntil(() => p.evaluate(`location.href === ${JSON.stringify(env.agent + "/")}`), "the window on the home");
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

for (const width of [1100, 800]) {
  test(`${width} px: each conversation opened leaves its tab whole, no tab under a sign, «+» and the gear where they were`, async () => {
    await resizeWindow(env.app.pid!, p, width, 800);
    const seen: Bar[] = [];
    for (let number = 1; number <= COUNT; number++) {
      await open(title(number));
      const now = await bar();
      seen.push(now);
      whole(now, `${width} px, ${number}`);
    }
    const overflowing = seen.filter((s) => s.strips[1] > s.strips[2]);
    expect(overflowing.length, "the tabs do not fit for some openings").toBeGreaterThan(3);
    for (const now of overflowing) {
      expect(now.plus, "«+» keeps its place").toBeCloseTo(overflowing[0]!.plus, 0);
      expect(now.gear, "the gear keeps its place").toBeCloseTo(overflowing[0]!.gear, 0);
    }
    await photo(p, `tab-strip-active-${width}`);
  }, 480_000);
}

test("a new conversation, the settings and a tab chosen with the pointer: each is the tab in use, whole, and nothing in the bar moves", async () => {
  await resizeWindow(env.app.pid!, p, 800, 800);
  await open(title(COUNT));
  const base = await bar();
  const header = '[data-slot="titlebar-v2"]';
  const steps: [string, () => Promise<void>, string][] = [
    ["«+»", () => mouseClick(p, `${header} [aria-label="Nuova conversazione"]`), "Nuova conversazione"],
    ["the settings", () => mouseClick(p, `${header} [data-action="titlebar-settings"]`), "Impostazioni"],
    ["«+» again", () => mouseClick(p, `${header} [aria-label="Nuova conversazione"]`), "Nuova conversazione"],
    ["the first conversation", () => mouseClick(p, `${SLOT} a`, title(1)), title(1)],
    ["the last conversation", () => mouseClick(p, `${SLOT} a`, title(COUNT)), title(COUNT)],
  ];
  for (const [what, act, name] of steps) {
    await act();
    await waitUntil(async () => (await bar()).slots.some((s) => s.active && s.title === name), `${what}: «${name}» is the tab in use`);
    const at = await bar();
    expect(at.plus, `${what}: «+» is where it was`).toBeCloseTo(base.plus, 0);
    expect(at.gear, `${what}: the gear is where it was`).toBeCloseTo(base.gear, 0);
    expect(at.barScroll, `${what}: the bar did not scroll`).toBe(0);
    await Bun.sleep(900);
    const settled = await bar();
    whole(settled, what);
    expect(settled.plus, `${what} settled: «+» is where it was`).toBeCloseTo(base.plus, 0);
  }
  await photo(p, "tab-strip-active-steps");
}, 240_000);
