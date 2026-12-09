// The update, from the window's Settings › Help, against a `latest.json` served on this PC (`MANGO_UPDATE_URL`, which the
// app honours only for 127.0.0.1 and localhost): a manifest of a version that is not newer says the app is up to date; a
// newer one is downloaded and its signature checked against the public key the app trusts (`MANGO_UPDATE_PUBKEY`, which only
// a development build reads, is given a key made up for the test): a signature made with that key is accepted and the
// installation is offered (it is never started here), while a signature of another key, one made for other bytes, or one
// that is not a signature refuses the update with a sentence and offers no installation; a manifest that is not JSON, or a
// missing one, is told as it is.
// Fake engine, no GPU. `off-screen bun test --cwd integration tests/updates.test.ts`, after `cargo build -p mango-code
// -p engine` in app/.

import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { afterAll, beforeAll, expect, test } from "bun:test";
import { start, waitUntil, mouseClick, type Environment } from "./environment";
import { windowPage, type Page } from "./cdp";

type Report = { status: string; version?: string; message?: string; checked_at: number | null };

const b64 = (bytes: Uint8Array | string) => Buffer.from(bytes).toString("base64");

/** A key pair made up for the test, in the form Tauri's signer writes (minisign): the public key as the configuration has it, and what signs. */
function madeUpKey(id: number) {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const keyId = Buffer.alloc(8, id);
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32);
  return {
    pubkey: b64(`untrusted comment: minisign public key: TEST${id}\n${b64(Buffer.concat([Buffer.from("Ed"), keyId, raw]))}\n`),
    /** The `.sig` of `data`: the signature of its BLAKE2b-512 hash. */
    sign(data: Uint8Array) {
      const signature = sign(null, createHash("blake2b512").update(data).digest(), privateKey);
      const comment = "timestamp:1 file:installer.exe";
      const global = sign(null, Buffer.concat([signature, Buffer.from(comment)]), privateKey);
      const body = b64(Buffer.concat([Buffer.from("ED"), keyId, signature]));
      return b64(`untrusted comment: signature from a key of the test\n${body}\ntrusted comment: ${comment}\n${b64(global)}\n`);
    },
  };
}
const trusted = madeUpKey(1);
const stranger = madeUpKey(2);

const installer = new TextEncoder().encode("not an installer: nothing here is ever run");
const requests: string[] = [];
let answer: () => Response = () => new Response("not set", { status: 500 });
const site = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  fetch(request) {
    const route = new URL(request.url).pathname;
    requests.push(route);
    return route === "/latest.json" ? answer() : route === "/installer.exe" ? new Response(installer) : new Response("not there", { status: 404 });
  },
});

const manifest = (version: string, signature: string) =>
  new Response(JSON.stringify({ version, notes: "A test.", pub_date: "2026-01-01T00:00:00Z", platforms: { "windows-x86_64": { signature, url: `http://127.0.0.1:${site.port}/installer.exe` } } }), {
    headers: { "content-type": "application/json" },
  });

let env: Environment;
let p: Page;

beforeAll(async () => {
  env = await start([{ text: "Done." }], { window: true, env: { MANGO_UPDATE_URL: `http://127.0.0.1:${site.port}/latest.json`, MANGO_UPDATE_PUBKEY: trusted.pubkey } });
  p = await windowPage(env.cdp!, env.agent);
  await waitUntil(() => p.evaluate(`!!window.__MANGO_DESKTOP__ && !!document.querySelector('[data-action="titlebar-settings"]')`) as Promise<boolean>, "the window");
  // the app's own check, a minute after the start, would come in the middle of a test
  await p.evaluate("window.__MANGO_DESKTOP__.updates.setAutomatic(false)");
  await mouseClick(p, '[data-action="titlebar-settings"]');
  await mouseClick(p, '[data-component="settings-page"] [data-section="help"]');
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
  site.stop(true);
});

/** What the Settings line under the version says. */
const line = () => p.evaluate(`document.querySelector('[data-pane="help"]').innerText`) as Promise<string>;
const state = () => p.evaluate("window.__MANGO_DESKTOP__.updates.state()") as Promise<Report>;

/** Clicks «Controlla ora» and waits until the check is over (it is on again, and the state is not one of work). */
async function check() {
  requests.length = 0;
  await mouseClick(p, '[data-action="settings-check-update"]');
  // the request is what says that this check began: the state before it is the one of the check before
  await waitUntil(() => requests.length > 0, "the manifest asked for");
  await waitUntil(async () => !["idle", "checking", "downloading"].includes((await state()).status), "the check over");
  // when a version is ready its button replaces «Controlla ora»
  await waitUntil(() => p.evaluate(`(document.querySelector('[data-action="settings-check-update"]')?.disabled ?? false) === false`) as Promise<boolean>, "«Controlla ora» on again, or the installation offered");
}

test("a version that is not newer is up to date, and the installer is never asked for", async () => {
  answer = () => manifest("0.0.1", "unused");
  await check();
  expect((await state()).status).toBe("up-to-date");
  expect(requests).toEqual(["/latest.json"]);
  await waitUntil(async () => (await line()).includes("Aggiornato. Ultimo controllo"), "the line says it is up to date");
  expect(await p.evaluate(`!!document.querySelector('[data-action="settings-install-update"]')`)).toBe(false);
}, 60_000);

test("a signature made with another key refuses the update: it is downloaded, checked, and not offered", async () => {
  answer = () => manifest("99.0.0", stranger.sign(installer));
  await check();
  const report = await state();
  expect(report.status).toBe("error");
  expect(report.message).toStartWith("scaricamento dell'aggiornamento: ");
  expect(requests).toEqual(["/latest.json", "/installer.exe"]);
  await waitUntil(async () => (await line()).includes("Controllo non riuscito: scaricamento dell'aggiornamento"), "the line says the update was refused");
  expect(await p.evaluate(`!!document.querySelector('[data-action="settings-install-update"]')`)).toBe(false);
}, 60_000);

test("a signature that is not one refuses it as well", async () => {
  answer = () => manifest("99.0.0", "this is not a signature");
  await check();
  expect((await state()).status).toBe("error");
  expect(requests).toEqual(["/latest.json", "/installer.exe"]);
  expect(await p.evaluate(`!!document.querySelector('[data-action="settings-install-update"]')`)).toBe(false);
}, 60_000);

test("a manifest that is not JSON says the check failed", async () => {
  answer = () => new Response("<html>not a manifest</html>");
  await check();
  const report = await state();
  expect(report.status).toBe("error");
  expect(report.message).toStartWith("controllo degli aggiornamenti: ");
  await waitUntil(async () => (await line()).includes("Controllo non riuscito: controllo degli aggiornamenti"), "the line says the check failed");
}, 60_000);

test("no manifest at all is not an error: there is nothing newer", async () => {
  answer = () => new Response("not there", { status: 404 });
  await check();
  expect((await state()).status).toBe("up-to-date");
}, 60_000);

test("a signature made with the key the app trusts, but for other bytes, refuses it too", async () => {
  answer = () => manifest("99.0.0", trusted.sign(new TextEncoder().encode("the bytes of another file")));
  await check();
  expect((await state()).status).toBe("error");
  expect(await p.evaluate(`!!document.querySelector('[data-action="settings-install-update"]')`)).toBe(false);
}, 60_000);

// last: a version that is ready is kept, and the checks after it answer with it
test("a signature made with the key the app trusts is accepted: the version is ready and the installation is offered", async () => {
  answer = () => manifest("99.0.0", trusted.sign(installer));
  await check();
  expect(await state()).toMatchObject({ status: "ready", version: "99.0.0" });
  expect(requests).toEqual(["/latest.json", "/installer.exe"]);
  await waitUntil(() => p.evaluate(`!!document.querySelector('[data-action="settings-install-update"]')`) as Promise<boolean>, "the installation offered");
  expect(await line()).toContain("La versione 99.0.0 è pronta");
}, 60_000);
