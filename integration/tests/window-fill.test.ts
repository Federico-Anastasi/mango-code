// The web page fills the window: measured on the real window (Windows) at the app's own page, the Home and a conversation,
// then after the app's zoom (Ctrl +) and after maximizing. The window's client area, the widest webview child window and the
// page's viewport (innerWidth x devicePixelRatio) must be the same width, in physical pixels: a strip that the page does not
// reach would show the window's own background. (The photos that set the viewport width through remote debugging, without
// resizing the window, do leave such a strip while they last; they are not the app.)
// Fake engine, no GPU. `bun test --cwd integration tests/window-fill.test.ts`.

import { afterAll, test } from "bun:test";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { b64, start, waitUntil, type Environment } from "./environment";
import { page, windowPage, type Page } from "./cdp";

const envs: Environment[] = [];

afterAll(() => {
  for (const e of envs) e.close();
});

/** The window's client width and the widest child window (the webviews), in physical pixels, and what the page says. */
function native(pid: number, action = "") {
  const script = `
Add-Type -TypeDefinition @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices;
public struct RECT { public int L, T, R, B; }
public struct PT { public int X, Y; }
public class N {
  public delegate bool Cb(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr p, Cb cb, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref PT p);
  public static string Rects(IntPtr p) {
    PT o = new PT(); ClientToScreen(p, ref o);
    var list = new List<string>();
    EnumChildWindows(p, (h, l) => { RECT r; if (IsWindowVisible(h) && GetWindowRect(h, out r)) list.Add((r.L - o.X) + "," + (r.T - o.Y) + "," + (r.R - r.L) + "," + (r.B - r.T)); return true; }, IntPtr.Zero);
    return string.Join(";", list);
  }
  public static int Widest(IntPtr p) { int best = 0; EnumChildWindows(p, (h, l) => { RECT r; if (IsWindowVisible(h) && GetWindowRect(h, out r)) best = Math.Max(best, r.R - r.L); return true; }, IntPtr.Zero); return best; }
}
'@
[N]::SetProcessDPIAware() | Out-Null
$h = (Get-Process -Id ${pid}).MainWindowHandle
${action}
$r = New-Object RECT
[N]::GetClientRect($h, [ref]$r) | Out-Null
"$($r.R - $r.L) $([N]::Widest($h)) $([N]::Rects($h))"`;
  const out = spawnSync("powershell", ["-NoProfile", "-Command", script]).stdout.toString().trim().split(/\s+/);
  // every visible child window: left, top, width, height in physical pixels from the client area's corner
  const rects = (out[2] ?? "").split(";").filter(Boolean).map((r) => r.split(",").map(Number));
  return { client: Number(out[0]), child: Number(out[1]), rects };
}

async function measure(env: Environment, p: Page, label: string, action = "") {
  native(env.app.pid!, action);
  // the window is measured until it fills: a child window can be wider than the client area (WebView2 keeps an offscreen
  // one), what matters is that none is narrower and that the page is as wide as the window
  const filled = async () => {
    const now = native(env.app.pid!);
    const viewport = Math.round(await p.evaluate("window.innerWidth * window.devicePixelRatio"));
    return now.child - now.client >= -2 && Math.abs(viewport - now.client) <= 2;
  };
  // the keys and the window take a moment to act: full before that moment says nothing, it has to stay full past it
  const since = { at: 0 };
  const stayedFull = async () => {
    since.at = (await filled()) ? since.at || Date.now() : 0;
    return since.at > 0 && Date.now() - since.at >= 1500;
  };
  await waitUntil(stayedFull, `${label}: the webview and the page fill the window`, 20_000);
  const again = native(env.app.pid!);
  console.log(`${label}: window ${again.client}  webview ${again.child}`);
}

const key = (name: string) => `$s = New-Object -ComObject WScript.Shell; [N]::SetForegroundWindow($h) | Out-Null; ${name}`;

test("the app's own page, the Home and a conversation fill the window, also after zoom and maximizing", async () => {
  // The page of the app itself (not the agent's): it stays in the window when the start fails, here on the engine's port,
  // which another program holds.
  const busy = net.createServer();
  await new Promise<void>((ok) => busy.listen(0, "127.0.0.1", ok));
  const first = await start([{ text: "ok" }], {
    window: true,
    noModels: true,
    env: { MANGO_ENGINE_PORT: String((busy.address() as net.AddressInfo).port) },
  });
  envs.push(first);
  let p = await page(first.cdp!, (t) => t.url.includes("tauri.localhost"), 90_000);
  await waitUntil(() => p.evaluate(`!document.getElementById('error').hidden`), "the error of the start");
  await measure(first, p, "the app's page");
  await measure(first, p, "the app's page, maximized", key("[N]::ShowWindow($h, 3) | Out-Null"));
  p.close();
  busy.close();
  first.close();
  envs.pop();

  const env = await start([{ text: "ok" }], {
    window: true,
  });
  envs.push(env);
  p = await windowPage(env.cdp!, env.agent, 90_000);
  await waitUntil(() => p.evaluate(`!!document.querySelector('[data-action="titlebar-settings"]')`) as Promise<boolean>, "the Home");
  await measure(env, p, "home");
  await measure(env, p, "home, zoom in", key("$s.SendKeys('^{+}'); $s.SendKeys('^{+}'); $s.SendKeys('^{+}'); $s.SendKeys('^{+}')"));
  await measure(env, p, "home, maximized", key("[N]::ShowWindow($h, 3) | Out-Null"));
  const { MangoCode, find } = await import("../client/mango-code");
  const mc = new MangoCode((await find(env.data))!);
  const id = await mc.createSession(env.project, { title: "misura" });
  for await (const _ of mc.turn(id, env.project, "Hello", { model: "fake" }));
  await p.send("Page.navigate", { url: `${env.agent}/${b64(env.project)}/session/${id}` });
  await waitUntil(() => p.evaluate(`!!document.querySelector('[contenteditable="true"]')`) as Promise<boolean>, "the conversation");
  await measure(env, p, "conversation");
  await measure(env, p, "conversation, zoom out", key("$s.SendKeys('^{-}'); $s.SendKeys('^{-}'); $s.SendKeys('^{-}')"));
  p.close();
  env.close();
  envs.pop();
}, 400_000);

// The app's zoom (Ctrl +, Ctrl -, Ctrl 0) is the zoom of the window's webview, which `zoom.rs` keeps in `<data>/zoom.txt` and `lib.rs` applies at the
// start with the same call (`set_zoom`). The keys can't be simulated reliably, so each level is written where the app reads it and the app is started
// again: the page must still fill the window, and the native Preview panel must sit on its placeholder (the page's rectangle, in physical pixels).
for (const level of [1.25, 1.5, 1.75]) {
  test(`at ${level * 100}% the page fills the window and the Preview panel sits on its place`, async () => {
    const env = await start([{ text: "ok" }], {
      window: true,
    });
    envs.push(env);
    const { MangoCode, find } = await import("../client/mango-code");
    const mc = new MangoCode((await find(env.data))!);
    const id = await mc.createSession(env.project, { title: "zoom" });
    for await (const _ of mc.turn(id, env.project, "Hello", { model: "fake" }));
    fs.writeFileSync(path.join(env.data, "zoom.txt"), String(level));
    await env.restart();
    const p = await windowPage(env.cdp!, env.agent, 90_000);
    await p.send("Page.navigate", { url: `${env.agent}/${b64(env.project)}/session/${id}` });
    await waitUntil(() => p.evaluate(`!!document.querySelector('[contenteditable="true"]')`) as Promise<boolean>, "the conversation");
    await measure(env, p, `zoom ${level * 100}%`);
    // a page in the panel: it opens by itself, and the web page places the native panel on its placeholder
    await p.evaluate(`window.__MANGO_DESKTOP__.preview.go("data:text/html,<body style='background:%23234;color:white'>zoom")`);
    await p.evaluate(`new Promise((ok) => { const t = setInterval(() => document.querySelector('aside[aria-label="Anteprima"]') && (clearInterval(t), ok(1)), 200) })`);
    const ratio = (await p.evaluate("window.devicePixelRatio")) as number;
    // the native panel is placed on the placeholder a moment after the page has it: read both until they agree
    const sitting = async () => {
      const box = (await p.evaluate(`(() => { const r = document.querySelector('aside[aria-label="Anteprima"] [data-slot="preview-page"]').getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()`)) as number[];
      const expected = box.map((v) => v * ratio);
      const { rects } = native(env.app.pid!);
      console.log(`zoom ${level * 100}%: scale ${ratio}, placeholder ${expected.map(Math.round)} physical px; child windows ${JSON.stringify(rects)}`);
      return rects.some((r) => r.every((v, i) => Math.abs(v - expected[i]!) <= 3));
    };
    await waitUntil(sitting, `the native panel sits on the placeholder at ${level * 100}%`, 20_000);
    p.close();
    env.close();
    envs.pop();
  }, 300_000);
}
