// Stop leaves nothing unasked in the conversation: what the user sent and the model has not read goes back into the text
// box, after what is written there, and is never answered by the next turn. And while a command runs the row under the
// answer names it, and Stop ends it. In the app's real window with the real mouse and keyboard, fake engine, no GPU.
// `off-screen bun test --cwd integration tests/stop-takes-back.test.ts`, after `cargo build -p mango-code -p engine` in app/.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { MangoCode, find } from "../client/mango-code";
import { windowPage, type Page } from "./cdp";
import { b64, mouseClick, start, waitUntil, type Environment } from "./environment";
import { chatRequests, textOf } from "./requests";

setDefaultTimeout(240_000);

let env: Environment;
let mc: MangoCode;
let p: Page;

const body = () => p.evaluate("document.body.innerText") as Promise<string>;
const box = () => p.evaluate(`document.querySelector('[data-component="prompt-input"]')?.innerText ?? ""`) as Promise<string>;
const stopShown = () => p.evaluate(`!!document.querySelector('[data-action="prompt-submit"][aria-label="Interrompi"]')`) as Promise<boolean>;

/** The user's words in the box, replacing what is there, and Enter. */
async function send(words: string, replace = false) {
  await mouseClick(p, '[data-component="prompt-input"]');
  if (replace) await p.evaluate(`document.execCommand("selectAll")`);
  await p.send("Input.insertText", { text: words });
  for (const type of ["keyDown", "keyUp"])
    await p.send("Input.dispatchKeyEvent", { type, key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, ...(type === "keyDown" ? { text: "\r" } : {}) });
}

/** The words of the user's messages the agent holds in a conversation. */
const asked = async (id: string) =>
  (await mc.messages(id, env.project))
    .filter((message) => message.info.role === "user")
    .map((message) => message.parts.filter((part: { type: string; synthetic?: boolean }) => part.type === "text" && !part.synthetic).map((part: { text: string }) => part.text).join(""));

async function open(id: string) {
  await p.send("Page.navigate", { url: `${env.agent}/${b64(env.project)}/session/${id}` });
  await waitUntil(async () => !!(await p.evaluate(`!!document.querySelector('[data-component="prompt-input"]')`)), "the box of the conversation");
  await Bun.sleep(1500);
}

describe("Stop takes back what the model has not read", () => {
  beforeAll(async () => {
    // the fake engine says a word every 100 ms: the first answer lasts long enough to write and stop in it
    env = await start(
      [
        { if: "ccc", text: "Answer to the third." },
        { if: "run the long command", tool: "bash", arguments: { command: "sleep 120", description: "wait" } },
        { text: `${"word ".repeat(400)}` },
      ],
      { window: true, otherModels: ["second"], chunkMs: 100 },
    );
    mc = new MangoCode((await find(env.data))!);
    p = await windowPage(env.cdp!, env.agent);
  }, 240_000);

  afterAll(() => {
    p?.close();
    env?.close();
  });

  test("a message sent while the model answers goes back into the box on Stop, and the next message is the one answered", async () => {
    const id = await mc.createSession(env.project, { title: "steer" });
    await open(id);
    await send("aaa first");
    await waitUntil(async () => (await body()).includes("word word"), "the model answering the first");
    await send("bbb second");
    await waitUntil(async () => (await asked(id)).includes("bbb second"), "the second message at the agent");
    await waitUntil(stopShown, "the Stop button");

    await mouseClick(p, '[data-action="prompt-submit"]');
    await waitUntil(async () => !(await asked(id)).includes("bbb second"), "the second message taken out of the conversation");
    expect(await asked(id)).toEqual(["aaa first"]);
    await waitUntil(async () => (await box()).includes("bbb second"), "the second message back in the box");
    // once on the page: in the box, not in the conversation
    expect((await body()).split("bbb second").length - 1).toBe(1);
    const status = (await (await fetch(`${env.agent}/session/status?directory=${encodeURIComponent(env.project)}`)).json()) as Record<string, { type: string }>;
    expect(status[id]?.type ?? "idle").toBe("idle");

    await send("ccc third", true);
    await waitUntil(() => chatRequests(env.engineLog).some((request) => textOf(request.body.messages.at(-1)?.content).includes("ccc third")), "the third message at the engine");
    const seen = chatRequests(env.engineLog).filter((request) => (request.body.tools?.length ?? 0) > 0).at(-1)!.body.messages;
    const users = seen.filter((message) => message.role === "user");
    expect(textOf(users.at(-1)?.content)).toContain("ccc third");
    expect(seen.map((message) => textOf(message.content)).join("\n")).not.toContain("bbb second");
    await waitUntil(async () => (await body()).includes("Answer to the third."), "the answer to the third");
  });

  test("a message that carries a review comment comes back with it, and the comment goes with it when the message is sent again", async () => {
    fs.writeFileSync(path.join(env.project, "notes.txt"), "one\ntwo\nthree\n");
    const id = await mc.createSession(env.project, { title: "comment" });
    await open(id);
    await send("hhh first");
    await waitUntil(async () => (await body()).includes("word word"), "the model answering the first");
    // the message as the page sends it with a comment on lines of a file: the words, the comment's note and its file
    const comment = { path: "notes.txt", selection: { startLine: 2, startChar: 0, endLine: 3, endChar: 0 }, comment: "rename this line", origin: "review" };
    const note = `The user made the following comment regarding lines 2 through 3 of notes.txt: ${comment.comment}`;
    const parts = [
      { type: "text", text: "iii second" },
      { type: "text", text: note, synthetic: true, metadata: { opencodeComment: comment } },
      { type: "file", mime: "text/plain", url: `${pathToFileURL(path.join(env.project, "notes.txt")).href}?start=2&end=3`, filename: "notes.txt" },
    ];
    const sent = await fetch(`${env.agent}/session/${id}/prompt_async?directory=${encodeURIComponent(env.project)}`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ parts }) });
    expect(sent.ok).toBe(true);
    await waitUntil(async () => (await asked(id)).includes("iii second"), "the second message at the agent");
    await waitUntil(stopShown, "the Stop button");

    await mouseClick(p, '[data-action="prompt-submit"]');
    await waitUntil(async () => !(await asked(id)).includes("iii second"), "the second message taken out of the conversation");
    await waitUntil(async () => (await box()).includes("iii second"), "the second message back in the box");

    // sent again from the box: the comment goes with it
    await mouseClick(p, '[data-component="prompt-input"]');
    for (const type of ["keyDown", "keyUp"])
      await p.send("Input.dispatchKeyEvent", { type, key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, ...(type === "keyDown" ? { text: "\r" } : {}) });
    await waitUntil(() => chatRequests(env.engineLog).some((request) => textOf(request.body.messages.at(-1)?.content).includes("iii second")), "the message at the engine again");
    const user = (await mc.messages(id, env.project)).filter((message) => message.info.role === "user").at(-1)!;
    const carried = user.parts.filter((part: { type: string; synthetic?: boolean; metadata?: { opencodeComment?: { comment: string } } }) => part.type === "text" && part.synthetic && part.metadata?.opencodeComment);
    expect(carried.map((part: { metadata: { opencodeComment: { path: string; comment: string } } }) => [part.metadata.opencodeComment.path, part.metadata.opencodeComment.comment])).toEqual([["notes.txt", "rename this line"]]);
    await waitUntil(async () => (await asked(id)).filter((text: string) => text.includes("iii second")).length === 1, "the message once in the conversation");
  });

  test("while a command runs the row says so, and Stop ends it and gives back a message that waits for a loading model", async () => {
    const id = await mc.createSession(env.project, { title: "command" });
    await open(id);
    await send("please run the long command");
    await waitUntil(async () => (await body()).includes("Eseguo un comando…"), "the row naming the command");
    const row = (await p.evaluate(`document.querySelector('[data-component="engine-speed"]')?.innerText ?? ""`)) as string;
    expect(row).toBe("Eseguo un comando…");
    expect(await body()).not.toContain("Legge…");

    // the engine loads another model: the message written now waits for it, in the interface
    env.loading.hold();
    await fetch(`${env.engine}/control/model/use`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ model: "second" }) });
    await waitUntil(async () => ((await (await fetch(`${env.engine}/control/state`)).json()) as { model: { phase: string } }).model.phase === "loading", "the other model loading");
    await waitUntil(async () => /carico/.test((await p.evaluate(`document.querySelector('[data-action="titlebar-model"]')?.innerText ?? ""`)) as string), "the bar saying the model loads");
    await send("ddd waiting");
    await waitUntil(async () => (await body()).includes("ddd waiting") && (await box()).trim() === "", "the message waiting for the model");
    expect(await asked(id)).toEqual(["please run the long command"]);

    const stopped = Date.now();
    await waitUntil(stopShown, "the Stop button");
    await mouseClick(p, '[data-action="prompt-submit"]');
    await waitUntil(async () => (await box()).includes("ddd waiting"), "the waiting message back in the box");
    await waitUntil(async () => {
      const status = (await (await fetch(`${env.agent}/session/status?directory=${encodeURIComponent(env.project)}`)).json()) as Record<string, { type: string }>;
      return (status[id]?.type ?? "idle") === "idle";
    }, "the conversation idle");
    expect(Date.now() - stopped).toBeLessThan(15_000);

    // the model that was loading comes up: nothing waits for it, nothing reaches the engine
    env.loading.release();
    await waitUntil(async () => ((await (await fetch(`${env.engine}/control/state`)).json()) as { model: { phase: string } }).model.phase === "ready", "the other model ready");
    await Bun.sleep(3000);
    expect(await asked(id)).toEqual(["please run the long command"]);
    expect(chatRequests(env.engineLog).some((request) => JSON.stringify(request.body).includes("ddd waiting"))).toBe(false);
    expect(await body()).not.toContain("Legge…");
  });
});
