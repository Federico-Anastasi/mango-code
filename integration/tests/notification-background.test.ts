// A finished answer and a question of the model, with the window behind another: the page asks the app for a notification of
// Windows (the app's own, with its name and icon), and a click on it leads back to that conversation. The app is asked to
// write the notifications to a file instead of showing them (`MANGO_NOTIFICATIONS_FILE`); what a toast looks like and that
// it shows is for the installed app on a real screen. Fake engine, the app's real window. `off-screen bun test --cwd integration tests/notification-background.test.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { MangoCode, find } from "../client/mango-code";
import { b64, start, waitUntil, type Environment } from "./environment";
import { windowPage, type Page } from "./cdp";

const SCRIPT = [
  { tool: "question", arguments: { questions: [{ question: "What is the file called?", header: "Name", options: [{ label: "notes", description: "a text" }, { label: "plan", description: "a plan" }] }] } },
  { text: "Saved as notes." },
];

const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "mango-toasts-")), "notifications.jsonl");
let env: Environment;
let mc: MangoCode;
let p: Page;

beforeAll(async () => {
  env = await start(SCRIPT, { window: true, env: { MANGO_NOTIFICATIONS_FILE: file } });
  mc = new MangoCode((await find(env.data))!);
  p = await windowPage(env.cdp!, env.agent);
}, 200_000);

afterAll(() => {
  p?.close();
  env?.close();
  fs.rmSync(path.dirname(file), { recursive: true, force: true });
});

type Toast = { id: string; title: string; body: string };
const toasts = () =>
  (fs.existsSync(file) ? fs.readFileSync(file, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line)) : []) as Toast[];

test("a question and a finished answer behind another window are notifications of the app, and the click returns to the conversation", async () => {
  const id = await mc.createSession(env.project, { title: "Notes" });
  const conversation = `/${b64(env.project)}/session/${id}`;
  await p.send("Page.navigate", { url: `${env.agent}${conversation}` });
  await waitUntil(() => p.evaluate(`!!document.querySelector('[data-component="prompt-input"]')`), "the box");
  expect(await p.evaluate("document.hasFocus()")).toBe(false);

  await mc.send(id, env.project, "Save my notes", { model: "fake" });
  await waitUntil(() => toasts().length >= 1, "the notification of the question").catch(async (error) => {
    throw new Error(`${error.message}; the page said: ${p.console.slice(-10).join(" | ")}; ${await p.evaluate("document.body.innerText.slice(-300)")}`);
  });
  const question = toasts()[0]!;
  expect(question.title).toBe("Domanda");
  expect(question.body).toContain("Notes");

  // the user answers from the dialog and comes back later: the answer is ready
  await p.evaluate(`[...document.querySelectorAll("button")].find((b) => b.innerText.trim().split("\\n")[0].trim() === "notes")?.click()`);
  await Bun.sleep(500);
  await p.evaluate(`[...document.querySelectorAll("button")].find((b) => ["Avanti", "Invia"].includes(b.innerText.trim().split("\\n")[0].trim()))?.click()`);
  await waitUntil(() => toasts().some((toast) => toast.title === "Risposta pronta"), "the notification of the finished answer");
  const ready = toasts().find((toast) => toast.title === "Risposta pronta")!;
  expect(ready.body).toBe("Notes");

  // another page of the app is in front when the notification is clicked: the click leads to the conversation
  await p.evaluate(`(() => { history.pushState(null, "", ${JSON.stringify(`/${b64(env.project)}`)}); dispatchEvent(new PopStateEvent("popstate")); })()`);
  await waitUntil(() => p.evaluate(`!location.pathname.includes("/session/")`), "the project's page");
  await p.evaluate(`dispatchEvent(new CustomEvent("mango-notification-click", { detail: { id: ${JSON.stringify(ready.id)} } }))`);
  await waitUntil(() => p.evaluate(`location.pathname.endsWith(${JSON.stringify(`/session/${id}`)})`), "the conversation after the click");
}, 120_000);
