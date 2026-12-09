/**
 * What a turn leaves for the undo and for the turn's list of changed files comes from the files the agent's own
 * tools changed: nothing depends on how many files the project holds.
 */
import { expect } from "bun:test"
import { Effect, Fiber, Layer } from "effect"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import fs from "fs/promises"
import { SessionRevert } from "../../src/session/revert"
import { FileBackup } from "../../src/file-backup"
import path from "path"
import { Session } from "@/session/session"
import { SessionPrompt } from "../../src/session/prompt"
import { SessionSummary } from "../../src/session/summary"
import { MessageV2 } from "../../src/session/message-v2"
import { SessionV1 } from "@opencode-ai/core/v1/session"
import { Database } from "@opencode-ai/core/database/database"
import { SessionProjector } from "@opencode-ai/core/session/projector"
import { provideInstance, provideTmpdirServer, testInstanceStoreLayer, tmpdirScoped } from "../fixture/fixture"
import { testEffect } from "../lib/effect"
import { TestLLMServer } from "../lib/llm-server"

import { MCP } from "../../src/mcp"
import { CrossSpawnSpawner } from "@opencode-ai/core/cross-spawn-spawner"
import { RuntimeFlags } from "@/effect/runtime-flags"

const mcp = Layer.succeed(
  MCP.Service,
  MCP.Service.of({
    status: () => Effect.succeed({}),
    clients: () => Effect.succeed({}),
    instructions: () => Effect.succeed([]),
    tools: () => Effect.succeed({}),
    prompts: () => Effect.succeed({}),
    resources: () => Effect.succeed({}),
    resourceTemplates: () => Effect.succeed({}),
    add: () => Effect.succeed({ status: { status: "disabled" as const } }),
    connect: () => Effect.void,
    disconnect: () => Effect.void,
    getPrompt: () => Effect.succeed(undefined),
    readResource: () => Effect.succeed(undefined),
    startAuth: () => Effect.die("unexpected MCP auth"),
    authenticate: () => Effect.die("unexpected MCP auth"),
    finishAuth: () => Effect.die("unexpected MCP auth"),
    removeAuth: () => Effect.void,
    supportsOAuth: () => Effect.succeed(false),
    hasStoredTokens: () => Effect.succeed(false),
    getAuthStatus: () => Effect.succeed("not_authenticated" as const),
  }),
)

const root = LayerNode.group([
  SessionPrompt.node,
  Session.node,
  SessionProjector.node,
  SessionSummary.node,
  SessionRevert.node,
  FileBackup.node,
  Database.node,
  CrossSpawnSpawner.node,
  LayerNode.make({ service: TestLLMServer, layer: TestLLMServer.layer, deps: [] }),
])
const it = testEffect(
  LayerNode.compile(root, [
    [MCP.node, mcp],
    [RuntimeFlags.node, RuntimeFlags.layer({ experimentalEventSystem: true })],
  ]),
)

const providerCfg = (url: string) => ({
  provider: {
    test: {
      name: "Test",
      id: "test",
      env: [],
      npm: "@ai-sdk/openai-compatible",
      models: {
        "test-model": {
          id: "test-model",
          name: "Test Model",
          attachment: false,
          reasoning: false,
          temperature: false,
          tool_call: true,
          release_date: "2025-01-01",
          limit: { context: 100000, output: 10000 },
          cost: { input: 0, output: 0 },
          options: {},
        },
      },
      options: {
        apiKey: "test-key",
        baseURL: url,
      },
    },
  },
})

it.live(
  "a turn's list of changed files comes from what the write and edit tools did",
  () =>
    provideTmpdirServer(
      Effect.fnUntraced(function* ({ dir, llm }) {
        const prompt = yield* SessionPrompt.Service
        const sessions = yield* Session.Service
        const summary = yield* SessionSummary.Service
        yield* Effect.promise(() => fs.writeFile(path.join(dir, "kept.txt"), "one\ntwo\nthree\n"))
        yield* Effect.promise(() => fs.writeFile(path.join(dir, "bytes.bin"), new Uint8Array([0, 1, 2])))

        const session = yield* sessions.create({
          title: "turn diff",
          permission: [{ permission: "*", pattern: "*", action: "allow" }],
        })
        yield* llm.tool("write", { filePath: path.join(dir, "made", "new.txt"), content: "alpha\nbeta\n" })
        yield* llm.tool("edit", { filePath: path.join(dir, "kept.txt"), oldString: "two", newString: "2" })
        yield* llm.tool("write", { filePath: path.join(dir, "bytes.bin"), content: "now text" })
        yield* llm.tool("edit", { filePath: path.join(dir, "made", "new.txt"), oldString: "beta", newString: "gamma" })
        yield* llm.text("done")

        yield* prompt.prompt({
          sessionID: session.id,
          agent: "build",
          noReply: true,
          parts: [{ type: "text", text: "change the files" }],
        })
        yield* prompt.loop({ sessionID: session.id })

        const user = (yield* MessageV2.filterCompactedEffect(session.id)).find(
          (msg): msg is SessionV1.WithParts & { info: SessionV1.User } => msg.info.role === "user",
        )
        if (!user) throw new Error("Expected user message")
        const stored = (yield* MessageV2.filterCompactedEffect(session.id)).flatMap((msg) => msg.parts)
        expect(stored.filter((part) => part.type === "patch" || (part.type === "step-start" && part.snapshot))).toEqual(
          [],
        )

        // summarize() is fire-and-forget after each step: the list is whole once it holds the last edit
        let diff = yield* summary.diff({ sessionID: session.id, messageID: user.info.id })
        const whole = () => diff.find((item) => item.file === "made/new.txt")?.patch?.includes("gamma")
        for (let i = 0; i < 50 && !whole(); i++) {
          yield* Effect.sleep("100 millis")
          diff = yield* summary.diff({ sessionID: session.id, messageID: user.info.id })
        }

        const files = Object.fromEntries(diff.map((item) => [item.file, item]))
        expect(Object.keys(files).sort()).toEqual(["bytes.bin", "kept.txt", "made/new.txt"])
        expect(files["made/new.txt"]).toMatchObject({ status: "added", additions: 2, deletions: 0 })
        expect(files["made/new.txt"].patch).toContain("+alpha")
        expect(files["made/new.txt"].patch).toContain("+gamma")
        expect(files["made/new.txt"].patch).not.toContain("beta")
        expect(files["kept.txt"]).toMatchObject({ status: "modified", additions: 1, deletions: 1 })
        expect(files["kept.txt"].patch).toContain("-two")
        expect(files["kept.txt"].patch).toContain("+2")
        expect(files["bytes.bin"]).toMatchObject({ status: "modified", additions: 0, deletions: 0, patch: "" })
      }),
      { git: true, config: providerCfg },
    ),
  30_000,
)

it.live(
  "undoing a turn of the agent's own tools puts the files back, and the redo writes them again",
  () =>
    provideTmpdirServer(
      Effect.fnUntraced(function* ({ dir, llm }) {
        const prompt = yield* SessionPrompt.Service
        const sessions = yield* Session.Service
        const revert = yield* SessionRevert.Service
        yield* Effect.promise(() => fs.writeFile(path.join(dir, "kept.txt"), "before"))

        const session = yield* sessions.create({
          title: "turn undo",
          permission: [{ permission: "*", pattern: "*", action: "allow" }],
        })
        yield* llm.tool("write", { filePath: path.join(dir, "made.txt"), content: "created" })
        yield* llm.tool("edit", { filePath: path.join(dir, "kept.txt"), oldString: "before", newString: "after" })
        yield* llm.text("done")
        const sent = yield* prompt.prompt({
          sessionID: session.id,
          agent: "build",
          parts: [{ type: "text", text: "change the files" }],
        })

        yield* revert.revert({ sessionID: session.id, messageID: sent.info.id })
        expect(yield* Effect.promise(() => fs.readFile(path.join(dir, "kept.txt"), "utf8"))).toBe("before")
        expect(
          yield* Effect.promise(() =>
            fs.access(path.join(dir, "made.txt")).then(
              () => true,
              () => false,
            ),
          ),
        ).toBe(false)

        yield* revert.unrevert({ sessionID: session.id })
        expect(yield* Effect.promise(() => fs.readFile(path.join(dir, "kept.txt"), "utf8"))).toBe("after")
        expect(yield* Effect.promise(() => fs.readFile(path.join(dir, "made.txt"), "utf8"))).toBe("created")
      }),
      { git: true, config: providerCfg },
    ),
  30_000,
)

// An arbitrary bound, far under what a walk of every file of the folder takes.
const FILES = 50_000
const FIRST_REQUEST_MS = 3000

it.live(
  "the first request of a turn leaves at once in a folder of 50,000 files",
  () =>
    Effect.gen(function* () {
      const llm = yield* TestLLMServer
      const dir = yield* tmpdirScoped({
        git: true,
        config: providerCfg(llm.url),
        init: (folder) =>
          Effect.promise(async () => {
            await fs.mkdir(path.join(folder, "many"))
            for (let from = 0; from < FILES; from += 500)
              await Promise.all(
                Array.from({ length: 500 }, (_, i) =>
                  Bun.write(path.join(folder, "many", `f${from + i}.txt`), `file ${from + i}`),
                ),
              )
          }),
      })
      return yield* Effect.gen(function* () {
        const prompt = yield* SessionPrompt.Service
        const sessions = yield* Session.Service
        const session = yield* sessions.create({
          title: "many files",
          permission: [{ permission: "*", pattern: "*", action: "allow" }],
        })
        yield* llm.text("done")
        yield* prompt.prompt({
          sessionID: session.id,
          agent: "build",
          noReply: true,
          parts: [{ type: "text", text: "hello" }],
        })

        const started = performance.now()
        const turn = yield* Effect.forkChild(prompt.loop({ sessionID: session.id }))
        yield* llm.wait(1)
        const elapsed = performance.now() - started
        yield* Fiber.join(turn)

        expect(elapsed).toBeLessThan(FIRST_REQUEST_MS)
      }).pipe(provideInstance(dir))
    }).pipe(Effect.provide(testInstanceStoreLayer)),
  240_000,
)
