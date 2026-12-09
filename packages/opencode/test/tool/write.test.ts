import { afterEach, describe, expect } from "bun:test"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { Effect } from "effect"
import path from "path"
import fs from "fs/promises"
import { WriteTool } from "../../src/tool/write"
import { FSUtil } from "@opencode-ai/core/fs-util"
import { Hash } from "@opencode-ai/core/util/hash"
import { Watcher } from "@opencode-ai/core/filesystem/watcher"
import { EventV2Bridge } from "../../src/event-v2-bridge"
import { Format } from "../../src/format"
import { FileBackup } from "../../src/file-backup"
import { Truncate } from "@/tool/truncate"
import { Tool } from "@/tool/tool"
import { Agent } from "../../src/agent/agent"
import { SessionID, MessageID } from "../../src/session/schema"
import { CrossSpawnSpawner } from "@opencode-ai/core/cross-spawn-spawner"
import { disposeAllInstances, TestInstance } from "../fixture/fixture"
import { testEffect } from "../lib/effect"

const ctx = {
  sessionID: SessionID.make("ses_test-write-session"),
  messageID: MessageID.make("msg_test"),
  callID: "",
  agent: "build",
  abort: AbortSignal.any([]),
  messages: [],
  metadata: () => Effect.void,
  ask: () => Effect.void,
}

afterEach(async () => {
  await disposeAllInstances()
})

const it = testEffect(
  LayerNode.compile(
    LayerNode.group([
      FSUtil.node,
      EventV2Bridge.node,
      Format.node,
      CrossSpawnSpawner.node,
      Truncate.node,
      Agent.node,
      FileBackup.node,
    ]),
  ),
)

const init = Effect.fn("WriteToolTest.init")(function* () {
  const info = yield* WriteTool
  return yield* info.init()
})

const run = Effect.fn("WriteToolTest.run")(function* (
  args: Tool.InferParameters<typeof WriteTool>,
  next: Tool.Context = ctx,
) {
  const tool = yield* init()
  return yield* tool.execute(args, next)
})

describe("tool.write", () => {
  describe("the copies for the undo", () => {
    const sha = (text: string) => Hash.sha256(new TextEncoder().encode(text))

    it.instance("a new file has no before", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "made", "new.txt")

        const result = yield* run({ filePath: filepath, content: "fresh" })

        expect(result.metadata.backup).toEqual({ file: filepath, before: null, after: sha("fresh") })
      }),
    )

    it.instance("a file that is written over keeps the bytes it had, even when they are not text", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const backups = yield* FileBackup.Service
        const filepath = path.join(test.directory, "old.bin")
        const old = new Uint8Array([0, 159, 146, 150, 13, 10])
        yield* Effect.promise(() => fs.writeFile(filepath, old))
        const told: unknown[] = []

        const result = yield* run(
          { filePath: filepath, content: "text now" },
          { ...ctx, metadata: (input) => Effect.sync(() => void told.push(input.metadata?.backup)) },
        )

        const before = Hash.sha256(old)
        expect(result.metadata.backup).toEqual({ file: filepath, before, after: sha("text now") })
        expect(told[0]).toEqual(result.metadata.backup)
        expect(yield* backups.read(before)).toEqual(old)
      }),
    )

    it.instance("a write the user refuses keeps nothing", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "refused.txt")
        const told: unknown[] = []

        yield* run(
          { filePath: filepath, content: "no" },
          {
            ...ctx,
            ask: () => Effect.die(new Error("refused")),
            metadata: (input) => Effect.sync(() => void told.push(input.metadata?.backup)),
          },
        ).pipe(Effect.exit)

        expect(told).toEqual([])
        expect(yield* Effect.promise(() => fs.access(filepath).then(() => true, () => false))).toBe(false)
      }),
    )
  })

  describe("new file creation", () => {
    it.instance("writes content to new file", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "newfile.txt")
        const result = yield* run({ filePath: filepath, content: "Hello, World!" })

        expect(result.output).toContain("Wrote file successfully")
        expect(result.metadata.exists).toBe(false)

        const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
        expect(content).toBe("Hello, World!")
      }),
    )

    it.instance("announces the new file for the folder it was written in", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const events = yield* EventV2Bridge.Service
        const seen: { file: string; event: string; directory?: string }[] = []
        const unsubscribe = yield* events.listen((event) => {
          if (event.type === Watcher.Event.Updated.type)
            seen.push({ ...(event.data as { file: string; event: string }), directory: event.location?.directory })
          return Effect.void
        })
        const filepath = path.join(test.directory, "cena-di-pesce.md")
        yield* run({ filePath: filepath, content: "pesce" })
        yield* unsubscribe

        expect(seen).toEqual([{ file: filepath, event: "add", directory: test.directory }])
      }),
    )

    it.instance("creates parent directories if needed", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "nested", "deep", "file.txt")
        yield* run({ filePath: filepath, content: "nested content" })

        const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
        expect(content).toBe("nested content")
      }),
    )

    it.instance("handles relative paths by resolving to instance directory", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        yield* run({ filePath: "relative.txt", content: "relative content" })

        const content = yield* Effect.promise(() => fs.readFile(path.join(test.directory, "relative.txt"), "utf-8"))
        expect(content).toBe("relative content")
      }),
    )

    it.instance("writes a file outside the project and says which folder the project is", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const folder = `${test.directory}-outside`
        const filepath = path.join(folder, "page.html")
        const result = yield* run({ filePath: filepath, content: "outside" })
        const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
        yield* Effect.promise(() => fs.rm(folder, { recursive: true, force: true }))

        expect(content).toBe("outside")
        expect(result.output).toBe(
          `Wrote file successfully, outside the project folder: ${filepath}. The project folder is ${test.directory}.`,
        )
        expect(result.metadata.filepath).toBe(filepath)
      }),
    )

    it.instance("takes a path that starts with a slash from the project's drive, and records it whole", () =>
      Effect.gen(function* () {
        if (process.platform !== "win32") return
        const test = yield* TestInstance
        // the project folder as a model used to Linux writes it: forward slashes, no drive
        const rooted = `${test.directory.slice(2).replaceAll("\\", "/")}/rooted.txt`
        const result = yield* run({ filePath: rooted, content: "rooted" })

        expect(result.metadata.filepath).toBe(path.join(test.directory, "rooted.txt"))
        expect(result.output).toBe("Wrote file successfully.")
        const content = yield* Effect.promise(() => fs.readFile(path.join(test.directory, "rooted.txt"), "utf-8"))
        expect(content).toBe("rooted")
      }),
    )
  })

  describe("existing file overwrite", () => {
    it.instance("overwrites existing file content", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "existing.txt")
        yield* Effect.promise(() => fs.writeFile(filepath, "old content", "utf-8"))
        const result = yield* run({ filePath: filepath, content: "new content" })

        expect(result.output).toContain("Wrote file successfully")
        expect(result.metadata.exists).toBe(true)

        const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
        expect(content).toBe("new content")
      }),
    )

    it.instance("preserves BOM when overwriting existing files", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "existing.cs")
        const bom = String.fromCharCode(0xfeff)
        yield* Effect.promise(() => fs.writeFile(filepath, `${bom}using System;\n`, "utf-8"))

        yield* run({ filePath: filepath, content: "using Up;\n" })

        const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
        expect(content.charCodeAt(0)).toBe(0xfeff)
        expect(content.slice(1)).toBe("using Up;\n")
      }),
    )

    it.instance(
      "restores BOM after formatter strips it",
      () =>
        Effect.gen(function* () {
          const test = yield* TestInstance
          const filepath = path.join(test.directory, "formatted.cs")
          const bom = String.fromCharCode(0xfeff)
          yield* Effect.promise(() => fs.writeFile(filepath, `${bom}using System;\n`, "utf-8"))

          yield* run({ filePath: filepath, content: "using Up;\n" })

          const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
          expect(content.charCodeAt(0)).toBe(0xfeff)
          expect(content.slice(1)).toBe("using Up;\n")
        }),
      {
        config: {
          formatter: {
            stripbom: {
              extensions: [".cs"],
              command: [
                "node",
                "-e",
                "const fs = require('fs'); const file = process.argv[1]; let text = fs.readFileSync(file, 'utf8'); if (text.charCodeAt(0) === 0xfeff) text = text.slice(1); fs.writeFileSync(file, text, 'utf8')",
                "$FILE",
              ],
            },
          },
        },
      },
    )

    it.instance("keeps the CRLF line endings of the file it replaces", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "windows.txt")
        yield* Effect.promise(() => fs.writeFile(filepath, "one\r\ntwo\r\nthree\r\n", "utf-8"))

        const asked: string[] = []
        yield* run(
          { filePath: filepath, content: "one\nTWO\nthree\n" },
          { ...ctx, ask: (input) => Effect.sync(() => void asked.push(String(input.metadata?.diff))) },
        )

        expect(yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))).toBe("one\r\nTWO\r\nthree\r\n")
        expect(asked[0]).toContain("-two")
        expect(asked[0]).toContain("+TWO")
        expect(asked[0]).not.toContain("-one")
      }),
    )

    it.instance("keeps the LF line endings of the file it replaces", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "unix.txt")
        yield* Effect.promise(() => fs.writeFile(filepath, "one\ntwo\n", "utf-8"))

        yield* run({ filePath: filepath, content: "one\r\nTWO\r\n" })

        expect(yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))).toBe("one\nTWO\n")
      }),
    )

    it.instance("leaves the lines it does not touch as they are in a file with mixed line endings", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "mixed.txt")
        yield* Effect.promise(() => fs.writeFile(filepath, "one\ntwo\r\nthree\nfour\n", "utf-8"))

        const asked: string[] = []
        yield* run(
          { filePath: filepath, content: "one\ntwo\nTHREE\nextra\nfour\n" },
          { ...ctx, ask: (input) => Effect.sync(() => void asked.push(String(input.metadata?.diff))) },
        )

        expect(yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))).toBe("one\ntwo\r\nTHREE\nextra\nfour\n")
        expect(asked[0]).toContain("+THREE")
        expect(asked[0]).not.toContain("-two")
      }),
    )

    it.instance("writes as given over a file with no line break", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "single.txt")
        yield* Effect.promise(() => fs.writeFile(filepath, "one", "utf-8"))

        yield* run({ filePath: filepath, content: "one\r\ntwo\r\n" })

        expect(yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))).toBe("one\r\ntwo\r\n")
      }),
    )

    it.instance("returns diff in metadata for existing files", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "file.txt")
        yield* Effect.promise(() => fs.writeFile(filepath, "old", "utf-8"))
        const result = yield* run({ filePath: filepath, content: "new" })

        expect(result.metadata).toHaveProperty("filepath", filepath)
        expect(result.metadata).toHaveProperty("exists", true)
      }),
    )
  })

  describe("file permissions", () => {
    it.instance("sets file permissions when writing sensitive data", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "sensitive.json")
        yield* run({ filePath: filepath, content: JSON.stringify({ secret: "data" }) })

        if (process.platform !== "win32") {
          const stats = yield* Effect.promise(() => fs.stat(filepath))
          expect(stats.mode & 0o777).toBe(0o644)
        }
      }),
    )
  })

  describe("content types", () => {
    it.instance("writes JSON content", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "data.json")
        const data = { key: "value", nested: { array: [1, 2, 3] } }
        yield* run({ filePath: filepath, content: JSON.stringify(data, null, 2) })

        const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
        expect(JSON.parse(content)).toEqual(data)
      }),
    )

    it.instance("writes binary-safe content", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "binary.bin")
        const content = "Hello\x00World\x01\x02\x03"
        yield* run({ filePath: filepath, content })

        const buf = yield* Effect.promise(() => fs.readFile(filepath))
        expect(buf.toString()).toBe(content)
      }),
    )

    it.instance("writes empty content", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "empty.txt")
        yield* run({ filePath: filepath, content: "" })

        const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
        expect(content).toBe("")

        const stats = yield* Effect.promise(() => fs.stat(filepath))
        expect(stats.size).toBe(0)
      }),
    )

    it.instance("writes multi-line content", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "multiline.txt")
        const lines = ["Line 1", "Line 2", "Line 3", ""].join("\n")
        yield* run({ filePath: filepath, content: lines })

        const content = yield* Effect.promise(() => fs.readFile(filepath, "utf-8"))
        expect(content).toBe(lines)
      }),
    )

    it.instance("handles different line endings", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "crlf.txt")
        const content = "Line 1\r\nLine 2\r\nLine 3"
        yield* run({ filePath: filepath, content })

        const buf = yield* Effect.promise(() => fs.readFile(filepath))
        expect(buf.toString()).toBe(content)
      }),
    )
  })

  describe("error handling", () => {
    it.instance("throws error when OS denies write access", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const readonlyPath = path.join(test.directory, "readonly.txt")
        yield* Effect.promise(() => fs.writeFile(readonlyPath, "test", "utf-8"))
        yield* Effect.promise(() => fs.chmod(readonlyPath, 0o444))
        const exit = yield* run({ filePath: readonlyPath, content: "new content" }).pipe(Effect.exit)
        expect(exit._tag).toBe("Failure")
      }),
    )
  })

  describe("title generation", () => {
    it.instance("returns relative path as title", () =>
      Effect.gen(function* () {
        const test = yield* TestInstance
        const filepath = path.join(test.directory, "src", "components", "Button.tsx")
        yield* Effect.promise(() => fs.mkdir(path.dirname(filepath), { recursive: true }))

        const result = yield* run({ filePath: filepath, content: "export const Button = () => {}" })
        expect(result.title).toEndWith(path.join("src", "components", "Button.tsx"))
      }),
    )
  })
})
