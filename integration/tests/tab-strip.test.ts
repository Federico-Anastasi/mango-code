// The strip of tabs in the title bar, in the app's real window, with more tabs than fit: the wheel scrolls it, a tab never goes
// under «Home» (the strip is clipped at its own edge), and a button at an end says there are tabs out of sight and shows them.
// Each conversation is opened by its address: an empty draft is replaced by the next, so only conversations make tabs. Fake engine, no GPU. The photos are kept in the folder
// `MANGO_TEST_SCREENSHOTS` names, if it is set.
// `off-screen bun test --cwd integration tests/tab-strip.test.ts`, after `cargo build -p mango-code -p engine` in app/ and
// `app\scripts\build-agent.ps1`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { MangoCode, find } from "../client/mango-code";
import { windowPage, type Page } from "./cdp";
import { b64, mouseClick, photo, start, waitUntil, type Environment } from "./environment";
import { colourScheme, resizeWindow } from "./window";

let env: Environment;
let p: Page;
let mc: MangoCode;

const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;
const STRIP = '[data-slot="titlebar-tabs-scroll"]';
const BEFORE = '[data-slot="titlebar-tabs-more-before"]';
const AFTER = '[data-slot="titlebar-tabs-more-after"]';
const left = () => p.evaluate(`document.querySelector(${JSON.stringify(STRIP)}).scrollLeft`) as Promise<number>;
const tabCount = () => p.evaluate(`document.querySelectorAll('[data-titlebar-tab-slot]').length`) as Promise<number>;

/** The wheel over the strip, as a mouse gives it: a vertical turn. */
async function wheel(deltaY: number) {
  const at = (await p.evaluate(`(() => { const r = document.querySelector(${JSON.stringify(STRIP)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`)) as { x: number; y: number };
  await p.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: at.x, y: at.y, deltaX: 0, deltaY });
}

beforeAll(async () => {
  env = await start([{ text: "Here I am." }], { window: true });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent, 120_000);
  await waitUntil(() => p.evaluate(`location.href === ${JSON.stringify(env.agent + "/")}`), "the window on the home");
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
});

test("with tabs that fit there is no button at the ends, with many there is, and the wheel and the buttons move the strip", async () => {
  await resizeWindow(env.app.pid!, p, 1100, 800);
  const open = async (number: number) => {
    const id = await mc.createSession(env.project, { title: `Conversation number ${number} about something` });
    await p.send("Page.navigate", { url: `${env.agent}/${b64(env.project)}/session/${id}` });
    await waitUntil(async () => (await tabCount()) === number, `${number} tabs`);
  };
  await open(1);
  expect(await exists(BEFORE)).toBe(false);
  expect(await exists(AFTER)).toBe(false);

  for (let number = 2; number <= 14; number++) await open(number);
  const fit = (await p.evaluate(`(() => { const s = document.querySelector(${JSON.stringify(STRIP)}); return s.scrollWidth - s.clientWidth; })()`)) as number;
  expect(fit, "the tabs do not fit").toBeGreaterThan(0);

  // the new tab is at the end of the strip: the older ones are out of sight at its start
  await waitUntil(async () => (await exists(BEFORE)) && !(await exists(AFTER)), "the strip at its end: a button for the tabs before and none after");
  await photo(p, "tab-strip-end-1100");

  // a tab never goes under «Home»: the strip ends where its own edge is, and what is at the point of «Home» is «Home»
  const edges = (await p.evaluate(`(() => {
    const home = [...document.querySelectorAll('[data-titlebar-entry]')][0].getBoundingClientRect();
    const strip = document.querySelector(${JSON.stringify(STRIP)}).getBoundingClientRect();
    const top = document.elementFromPoint(home.x + home.width / 2, home.y + home.height / 2);
    // the sign of the hidden tabs is beside the strip, not over a tab
    const edge = document.elementFromPoint(strip.left - 4, strip.y + strip.height / 2);
    return { homeRight: home.right, stripLeft: strip.left, homeHit: !!top?.closest('[data-titlebar-entry]'), edgeIsSign: !!edge?.closest(${JSON.stringify(BEFORE)}) };
  })()`)) as { homeRight: number; stripLeft: number; homeHit: boolean; edgeIsSign: boolean };
  expect(edges.stripLeft, "the strip starts after Home").toBeGreaterThanOrEqual(edges.homeRight);
  expect(edges.homeHit, "what is over Home is Home").toBe(true);
  expect(edges.edgeIsSign, "before the start of the strip the hidden tabs are signalled").toBe(true);

  // the wheel turns vertically and moves the strip sideways, both ways
  const atEnd = await left();
  await wheel(-300);
  await waitUntil(async () => (await left()) < atEnd, "the wheel moved the strip back");
  await wheel(100);
  await waitUntil(async () => (await left()) > 0, "the wheel moves it on again");

  // the buttons move it a stretch, and each is there only when there is something that way
  for (let clicks = 0; await exists(BEFORE); clicks++) {
    expect(clicks, "the button brings the strip to its start in a few clicks").toBeLessThan(20);
    const was = await left();
    await mouseClick(p, BEFORE + " button");
    await waitUntil(async () => (await left()) < was, "the button moved the strip back");
    await Bun.sleep(500);
  }
  expect(await exists(AFTER)).toBe(true);
  expect(await left()).toBeLessThanOrEqual(1);
  await photo(p, "tab-strip-start-1100");
  await mouseClick(p, AFTER + " button");
  await waitUntil(async () => (await left()) > 100, "the button moved the strip on");

  // the tab in use is in view: choosing the first brings the strip to it
  await mouseClick(p, "[data-titlebar-tab-slot] a");
  await waitUntil(async () => (await left()) <= 1, "the first tab in view");
}, 240_000);

test("a narrow window keeps the strip, the buttons and the wheel", async () => {
  await resizeWindow(env.app.pid!, p, 800, 800);
  await waitUntil(() => exists(AFTER), "the button for the tabs after, with the window narrow");
  const before = await left();
  await wheel(200);
  await waitUntil(async () => (await left()) > before, "the wheel moved the strip");
  await photo(p, "tab-strip-800");
  const edges = (await p.evaluate(`(() => {
    const home = [...document.querySelectorAll('[data-titlebar-entry]')][0].getBoundingClientRect();
    return { homeRight: home.right, stripLeft: document.querySelector(${JSON.stringify(STRIP)}).getBoundingClientRect().left };
  })()`)) as { homeRight: number; stripLeft: number };
  expect(edges.stripLeft).toBeGreaterThanOrEqual(edges.homeRight);
});

test("pictures: light and dark, wide and narrow, the strip at its start, in the middle and at its end", async () => {
  for (const scheme of ["light", "dark"] as const) {
    await colourScheme(p, scheme);
    for (const width of [1360, 800]) {
      await resizeWindow(env.app.pid!, p, width, 800);
      for (const [where, fraction] of [["start", 0], ["middle", 0.5], ["end", 1]] as const) {
        await p.evaluate(`(() => { const s = document.querySelector(${JSON.stringify(STRIP)}); s.style.scrollBehavior = "auto"; s.scrollLeft = (s.scrollWidth - s.clientWidth) * ${fraction}; })()`);
        await Bun.sleep(300);
        await photo(p, `tab-strip-${scheme}-${width}-${where}`);
      }
    }
  }
});
