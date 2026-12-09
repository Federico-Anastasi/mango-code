// A conversation starts in the project the box shows under it, always: the user makes a project, writes in it, goes back to
// the Home, makes another project and starts a conversation there. In the app's real window with the real mouse and keyboard, fake
// engine. The folder the conversation works in is read from the agent (the session's folder, and where the model's file landed),
// not from the page. Once with the projects folder as a plain folder, once with a git repository around the projects: without
// a repository of their own the two projects would have the same git root.
// `off-screen bun test --cwd integration tests/new-project-conversation.test.ts`.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { windowPage, type Page } from "./cdp";
import { mouseClick, start, waitUntil, type Environment } from "./environment";

setDefaultTimeout(180_000);

const WRITE = [{ tool: "write", arguments: { filePath: "marker.txt", content: "here" } }, { text: "Done." }];

for (const around of [false, true]) {
  describe(around ? "the projects folder is a git repository" : "the projects folder is a plain folder", () => {
    let env: Environment;
    let p: Page;
    let projects: string;

    const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;
    const body = () => p.evaluate("document.body.innerText") as Promise<string>;
    const click = (selector: string, label = "") => mouseClick(p, selector, label);

    /** The conversations the agent holds, with the folder each one works in. */
    const held = async () =>
      ((await (await fetch(`${env.agent}/experimental/session`)).json()) as { id: string; title: string; directory: string }[]).map((s) => ({ ...s, directory: path.normalize(s.directory) }));

    async function newProject(name: string) {
      await click('[data-action="mango-new-project"], [data-action="home-new-project"]');
      await waitUntil(() => exists('[data-component="dialog-v2"] input, [role="dialog"] input'), "the dialog of the new project");
      await click('[role="dialog"] input, [data-component="dialog-v2"] input');
      await p.send("Input.insertText", { text: name });
      await click("button", "Crea progetto");
      await waitUntil(() => fs.existsSync(path.join(projects, name)), `the folder of ${name}`);
      await waitUntil(async () => (await body()).includes(name), `${name} on the Home`);
    }

    /** «Nuova conversazione» from the Home, one line, Enter; resolves when the agent holds the conversation. */
    async function ask(words: string, known: number, model?: string) {
      await click('[data-action="home-new-session"]');
      await waitUntil(async () => ((await p.evaluate("location.pathname")) as string).endsWith("/new-session") && (await exists('[data-component="prompt-input"]')), "the box of a new conversation");
      await Bun.sleep(500);
      if (model) {
        await click('[data-action="prompt-model"]');
        await waitUntil(() => exists(`[data-option-key="mango:${model}"]`), "the model menu");
        await click(`[data-option-key="mango:${model}"]`);
        await waitUntil(async () => ((await p.evaluate(`document.querySelector('[data-action="prompt-model"]')?.innerText`)) as string).includes(`Model ${model}`), "the model chosen");
      }
      const shown = (await p.evaluate(`[...document.querySelectorAll('[data-component="session-new-design"] button')].map((e) => e.innerText.trim()).filter(Boolean)`)) as string[];
      await click('[data-component="prompt-input"]');
      await p.send("Input.insertText", { text: words });
      for (const type of ["keyDown", "keyUp"]) await p.send("Input.dispatchKeyEvent", { type, key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, ...(type === "keyDown" ? { text: "\r" } : {}) });
      await waitUntil(async () => (await held()).length === known + 1, `the conversation «${words}» at the agent`);
      return shown;
    }

    beforeAll(async () => {
      env = await start([...WRITE, ...WRITE], { window: true, otherModels: ["small"] });
      projects = path.join(env.root, "projects");
      if (around) {
        fs.mkdirSync(projects, { recursive: true });
        for (const args of [["init", "-q"], ["-c", "user.name=Test", "-c", "user.email=test@localhost", "commit", "-q", "--allow-empty", "-m", "start"]]) {
          const r = spawnSync("git", args, { cwd: projects, encoding: "utf8" });
          if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
        }
      }
      p = await windowPage(env.cdp!, env.agent, 120_000);
    }, 240_000);

    afterAll(() => {
      p?.close();
      env?.close();
    });

    /** The folder the model is told to work in and the root of its workspace, in each request that reached the engine. */
    const told = () =>
      fs
        .readFileSync(env.engineLog, "utf8")
        .split("\n")
        .filter(Boolean)
        .map((line) => JSON.parse(line) as { route: string; body: { messages: { content: unknown }[] } })
        .filter((request) => request.route.startsWith("/v1/chat/completions"))
        .map((request) => {
          const content = request.body.messages[0].content;
          const system = typeof content === "string" ? content : JSON.stringify(content);
          const line = (label: string) => path.normalize(new RegExp(`${label}: (.+)`).exec(system)?.[1].trim() ?? "");
          return { directory: line("Working directory"), root: line("Workspace root folder") };
        });

    test("the conversation of the second project is made in the second project, and is shown and told so", async () => {
      const [first, second] = ["first-project", "second-project"].map((name) => path.join(projects, name));
      await newProject("first-project");
      await ask("work in the first one", 0);
      await waitUntil(() => fs.existsSync(path.join(first, "marker.txt")), "the file in the first project");
      await waitUntil(async () => (await body()).includes("Done."), "the answer of the first conversation");
      await click("[data-titlebar-entry]", "Home");
      await newProject("second-project");
      const shown = await ask("work in the second one", 1, "small");
      expect(shown.join("|")).toContain("second-project");
      await waitUntil(() => fs.existsSync(path.join(second, "marker.txt")), "the file in the second project");
      await waitUntil(async () => (await body()).includes("Done."), "the answer of the second conversation");

      // the folder of the conversation, from the agent
      expect((await held()).map((s) => s.directory).sort()).toEqual([first, second]);
      // the project the conversation is shown under
      const page = await body();
      expect(page).toContain("second-project");
      expect(page).not.toContain("first-project");
      // what the model is told: its folder, and the root of its workspace, which must not hold the other project
      expect(told().slice(-2)).toEqual([
        { directory: second, root: second },
        { directory: second, root: second },
      ]);
      // each project is a repository of its own, and the folder that holds them is not made one by the app
      expect(fs.existsSync(path.join(first, ".git"))).toBe(true);
      expect(fs.existsSync(path.join(second, ".git"))).toBe(true);
      expect(fs.existsSync(path.join(projects, ".git"))).toBe(around);
    });
  });
}
