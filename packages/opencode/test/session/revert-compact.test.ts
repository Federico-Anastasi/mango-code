import { describe, expect } from "bun:test"
import { SessionV1 } from "@opencode-ai/core/v1/session"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { SessionProjector } from "@opencode-ai/core/session/projector"
import fs from "fs/promises"
import path from "path"
import { CrossSpawnSpawner } from "@opencode-ai/core/cross-spawn-spawner"
import { Effect } from "effect"
import { Session } from "@/session/session"

import { SessionRevert } from "../../src/session/revert"
import { MessageV2 } from "../../src/session/message-v2"
import { FileBackup } from "../../src/file-backup"
import { EventV2Bridge } from "../../src/event-v2-bridge"
import { Global } from "@opencode-ai/core/global"
import { MessageID, PartID, SessionID } from "../../src/session/schema"
import { provideTmpdirInstance } from "../fixture/fixture"
import { testEffect } from "../lib/effect"
import { ProviderV2 } from "@opencode-ai/core/provider"
import { ModelV2 } from "@opencode-ai/core/model"

const it = testEffect(
  LayerNode.compile(
    LayerNode.group([
      Session.node,
      SessionRevert.node,
      FileBackup.node,
      EventV2Bridge.node,
      SessionProjector.node,
      CrossSpawnSpawner.node,
    ]),
  ),
)

const user = Effect.fn("test.user")(function* (sessionID: SessionID, agent = "default") {
  const session = yield* Session.Service
  return yield* session.updateMessage({
    id: MessageID.ascending(),
    role: "user" as const,
    sessionID,
    agent,
    model: { providerID: ProviderV2.ID.make("openai"), modelID: ModelV2.ID.make("gpt-4") },
    time: { created: Date.now() },
  })
})

const userAt = Effect.fn("test.userAt")(function* (sessionID: SessionID, id: string, created: number) {
  const session = yield* Session.Service
  return yield* session.updateMessage({
    id: MessageID.make(id),
    role: "user" as const,
    sessionID,
    agent: "default",
    model: { providerID: ProviderV2.ID.make("openai"), modelID: ModelV2.ID.make("gpt-4") },
    time: { created },
  })
})

const assistant = Effect.fn("test.assistant")(function* (sessionID: SessionID, parentID: MessageID, dir: string) {
  const session = yield* Session.Service
  return yield* session.updateMessage({
    id: MessageID.ascending(),
    role: "assistant" as const,
    sessionID,
    mode: "default",
    agent: "default",
    path: { cwd: dir, root: dir },
    cost: 0,
    tokens: { output: 0, input: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    modelID: ModelV2.ID.make("gpt-4"),
    providerID: ProviderV2.ID.make("openai"),
    parentID,
    time: { created: Date.now() },
    finish: "end_turn",
  })
})

const text = Effect.fn("test.text")(function* (sessionID: SessionID, messageID: MessageID, content: string) {
  const session = yield* Session.Service
  return yield* session.updatePart({
    id: PartID.ascending(),
    messageID,
    sessionID,
    type: "text" as const,
    text: content,
  })
})

const tool = Effect.fn("test.tool")(function* (sessionID: SessionID, messageID: MessageID, name = "bash") {
  const session = yield* Session.Service
  return yield* session.updatePart({
    id: PartID.ascending(),
    messageID,
    sessionID,
    type: "tool" as const,
    tool: name,
    callID: "call-1",
    state: {
      status: "completed" as const,
      input: {},
      output: "done",
      title: "",
      metadata: {},
      time: { start: 0, end: 1 },
    },
  })
})

// A write tool of a turn: the file is written, and its part carries the copies as the tools record them.
const changed = Effect.fn("test.changed")(function* (
  sessionID: SessionID,
  messageID: MessageID,
  file: string,
  next: string,
) {
  const session = yield* Session.Service
  const backups = yield* FileBackup.Service
  const kept = yield* backups.keep(file)
  yield* Effect.promise(() => fs.mkdir(path.dirname(file), { recursive: true }))
  yield* Effect.promise(() => fs.writeFile(file, next))
  const backup = yield* backups.record(file, kept)
  return yield* session.updatePart({
    id: PartID.ascending(),
    messageID,
    sessionID,
    type: "tool" as const,
    tool: "write",
    callID: "call-write",
    state: {
      status: "completed" as const,
      input: {},
      output: "done",
      title: "",
      metadata: { backup },
      time: { start: 0, end: 1 },
    },
  })
})

// A write tool whose copies were taken elsewhere: only the part is made.
const recorded = Effect.fn("test.recorded")(function* (
  sessionID: SessionID,
  messageID: MessageID,
  backup: FileBackup.Entry,
) {
  const session = yield* Session.Service
  return yield* session.updatePart({
    id: PartID.ascending(),
    messageID,
    sessionID,
    type: "tool" as const,
    tool: "write",
    callID: "call-recorded",
    state: {
      status: "completed" as const,
      input: {},
      output: "done",
      title: "",
      metadata: { backup },
      time: { start: 0, end: 1 },
    },
  })
})

const blob = (hash: string) => path.join(Global.Path.data, "file-backup", hash.slice(0, 2), hash)

const exists = (file: string) =>
  Effect.promise(() =>
    fs.access(file).then(
      () => true,
      () => false,
    ),
  )
const read = (file: string) => Effect.promise(() => fs.readFile(file, "utf-8"))
const write = (file: string, text: string) => Effect.promise(() => fs.writeFile(file, text))

const tokens = {
  input: 0,
  output: 0,
  reasoning: 0,
  cache: { read: 0, write: 0 },
}

describe("revert + compact workflow", () => {
  it.live(
    "should properly handle compact command after revert",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service

          const info = yield* session.create({})
          const sessionID = info.id

          const userMsg1 = yield* session.updateMessage({
            id: MessageID.ascending(),
            role: "user",
            sessionID,
            agent: "default",
            model: {
              providerID: ProviderV2.ID.make("openai"),
              modelID: ModelV2.ID.make("gpt-4"),
            },
            time: {
              created: Date.now(),
            },
          })

          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: userMsg1.id,
            sessionID,
            type: "text",
            text: "Hello, please help me",
          })

          const assistantMsg1: SessionV1.Assistant = {
            id: MessageID.ascending(),
            role: "assistant",
            sessionID,
            mode: "default",
            agent: "default",
            path: {
              cwd: dir,
              root: dir,
            },
            cost: 0,
            tokens: {
              output: 0,
              input: 0,
              reasoning: 0,
              cache: { read: 0, write: 0 },
            },
            modelID: ModelV2.ID.make("gpt-4"),
            providerID: ProviderV2.ID.make("openai"),
            parentID: userMsg1.id,
            time: {
              created: Date.now(),
            },
            finish: "end_turn",
          }
          yield* session.updateMessage(assistantMsg1)

          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: assistantMsg1.id,
            sessionID,
            type: "text",
            text: "Sure, I'll help you!",
          })

          const userMsg2 = yield* session.updateMessage({
            id: MessageID.ascending(),
            role: "user",
            sessionID,
            agent: "default",
            model: {
              providerID: ProviderV2.ID.make("openai"),
              modelID: ModelV2.ID.make("gpt-4"),
            },
            time: {
              created: Date.now(),
            },
          })

          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: userMsg2.id,
            sessionID,
            type: "text",
            text: "What's the capital of France?",
          })

          const assistantMsg2: SessionV1.Assistant = {
            id: MessageID.ascending(),
            role: "assistant",
            sessionID,
            mode: "default",
            agent: "default",
            path: {
              cwd: dir,
              root: dir,
            },
            cost: 0,
            tokens: {
              output: 0,
              input: 0,
              reasoning: 0,
              cache: { read: 0, write: 0 },
            },
            modelID: ModelV2.ID.make("gpt-4"),
            providerID: ProviderV2.ID.make("openai"),
            parentID: userMsg2.id,
            time: {
              created: Date.now(),
            },
            finish: "end_turn",
          }
          yield* session.updateMessage(assistantMsg2)

          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: assistantMsg2.id,
            sessionID,
            type: "text",
            text: "The capital of France is Paris.",
          })

          let messages = yield* session.messages({ sessionID })
          expect(messages.length).toBe(4)
          const messageIds = messages.map((m) => m.info.id)
          expect(messageIds).toContain(userMsg1.id)
          expect(messageIds).toContain(userMsg2.id)
          expect(messageIds).toContain(assistantMsg1.id)
          expect(messageIds).toContain(assistantMsg2.id)

          yield* revert.revert({
            sessionID,
            messageID: userMsg2.id,
          })

          let sessionInfo = yield* session.get(sessionID)
          expect(sessionInfo.revert).toBeDefined()
          expect(sessionInfo.revert?.messageID).toBeDefined()

          messages = yield* session.messages({ sessionID })
          expect(messages.length).toBe(4)

          yield* revert.cleanup(sessionInfo)

          messages = yield* session.messages({ sessionID })
          const remainingIds = messages.map((m) => m.info.id)
          expect(messages.length).toBeLessThan(4)
          expect(remainingIds).not.toContain(userMsg2.id)
          expect(remainingIds).not.toContain(assistantMsg2.id)

          sessionInfo = yield* session.get(sessionID)
          expect(sessionInfo.revert).toBeUndefined()

          yield* session.remove(sessionID)
        }),
      { git: true },
    ),
  )

  it.live(
    "should properly clean up revert state before creating compaction message",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service

          const info = yield* session.create({})
          const sessionID = info.id

          const userMsg = yield* session.updateMessage({
            id: MessageID.ascending(),
            role: "user",
            sessionID,
            agent: "default",
            model: {
              providerID: ProviderV2.ID.make("openai"),
              modelID: ModelV2.ID.make("gpt-4"),
            },
            time: {
              created: Date.now(),
            },
          })

          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: userMsg.id,
            sessionID,
            type: "text",
            text: "Hello",
          })

          const assistantMsg: SessionV1.Assistant = {
            id: MessageID.ascending(),
            role: "assistant",
            sessionID,
            mode: "default",
            agent: "default",
            path: {
              cwd: dir,
              root: dir,
            },
            cost: 0,
            tokens: {
              output: 0,
              input: 0,
              reasoning: 0,
              cache: { read: 0, write: 0 },
            },
            modelID: ModelV2.ID.make("gpt-4"),
            providerID: ProviderV2.ID.make("openai"),
            parentID: userMsg.id,
            time: {
              created: Date.now(),
            },
            finish: "end_turn",
          }
          yield* session.updateMessage(assistantMsg)

          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: assistantMsg.id,
            sessionID,
            type: "text",
            text: "Hi there!",
          })

          yield* revert.revert({
            sessionID,
            messageID: userMsg.id,
          })

          let sessionInfo = yield* session.get(sessionID)
          expect(sessionInfo.revert).toBeDefined()

          yield* revert.cleanup(sessionInfo)

          sessionInfo = yield* session.get(sessionID)
          expect(sessionInfo.revert).toBeUndefined()

          const messages = yield* session.messages({ sessionID })
          expect(messages.length).toBe(0)

          yield* session.remove(sessionID)
        }),
      { git: true },
    ),
  )

  it.live(
    "cleanup with partID removes parts from the revert point onward",
    provideTmpdirInstance(
      () =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service

          const info = yield* session.create({})
          const sid = info.id

          const u1 = yield* user(sid)
          const p1 = yield* text(sid, u1.id, "first part")
          const p2 = yield* tool(sid, u1.id)
          yield* text(sid, u1.id, "third part")

          yield* session.setRevert({
            sessionID: sid,
            revert: { messageID: u1.id, partID: p2.id },
            summary: { additions: 0, deletions: 0, files: 0 },
          })

          const state = yield* session.get(sid)
          yield* revert.cleanup(state)

          const msgs = yield* session.messages({ sessionID: sid })
          expect(msgs.length).toBe(1)
          expect(msgs[0].parts.length).toBe(1)
          expect(msgs[0].parts[0].id).toBe(p1.id)

          const cleared = yield* session.get(sid)
          expect(cleared.revert).toBeUndefined()
        }),
      { git: true },
    ),
  )

  it.live(
    "cleanup removes messages after revert point but keeps earlier ones",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service

          const info = yield* session.create({})
          const sid = info.id

          const u1 = yield* user(sid)
          yield* text(sid, u1.id, "hello")
          const a1 = yield* assistant(sid, u1.id, dir)
          yield* text(sid, a1.id, "hi back")

          const u2 = yield* user(sid)
          yield* text(sid, u2.id, "second question")
          const a2 = yield* assistant(sid, u2.id, dir)
          yield* text(sid, a2.id, "second answer")

          yield* session.setRevert({
            sessionID: sid,
            revert: { messageID: u2.id },
            summary: { additions: 0, deletions: 0, files: 0 },
          })

          const state = yield* session.get(sid)
          yield* revert.cleanup(state)

          const msgs = yield* session.messages({ sessionID: sid })
          const ids = msgs.map((m) => m.info.id)
          expect(ids).toContain(u1.id)
          expect(ids).toContain(a1.id)
          expect(ids).not.toContain(u2.id)
          expect(ids).not.toContain(a2.id)
        }),
      { git: true },
    ),
  )

  it.live(
    "reverts chronological suffixes on both sides of mixed message ID ordering",
    provideTmpdirInstance(
      () =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          const ids = ["msg_z9-before", "msg_z1-before-wrap", "msg_a0-after-wrap", "msg_a1-after"]

          const run = Effect.fn("test.mixedIDRevert")(function* (target: number) {
            const info = yield* session.create({})
            for (const [index, id] of ids.entries()) {
              const message = yield* userAt(info.id, id, index + 1)
              yield* text(info.id, message.id, id)
            }

            const reverted = yield* revert.revert({
              sessionID: info.id,
              messageID: MessageID.make(ids[target]!),
            })
            yield* revert.cleanup(reverted)
            const remaining = yield* session.messages({ sessionID: info.id })
            yield* session.remove(info.id)
            return remaining.map((msg) => msg.info.time.created)
          })

          expect(yield* run(1)).toEqual([1])
          expect(yield* run(2)).toEqual([1, 2])
        }),
      { git: true },
    ),
  )

  it.live(
    "cleanup is a no-op when session has no revert state",
    provideTmpdirInstance(
      () =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service

          const info = yield* session.create({})
          const sid = info.id

          const u1 = yield* user(sid)
          yield* text(sid, u1.id, "hello")

          const state = yield* session.get(sid)
          expect(state.revert).toBeUndefined()
          yield* revert.cleanup(state)

          const msgs = yield* session.messages({ sessionID: sid })
          expect(msgs.length).toBe(1)
        }),
      { git: true },
    ),
  )

  it.live(
    "restore messages in sequential order",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service

          yield* write(path.join(dir, "a.txt"), "a0")
          yield* write(path.join(dir, "b.txt"), "b0")
          yield* write(path.join(dir, "c.txt"), "c0")

          const info = yield* session.create({})
          const sid = info.id

          const turn = Effect.fn("test.turn")(function* (file: string, next: string) {
            const u = yield* user(sid)
            yield* text(sid, u.id, `${file}:${next}`)
            const a = yield* assistant(sid, u.id, dir)
            yield* changed(sid, a.id, path.join(dir, file), next)
            return u.id
          })

          const first = yield* turn("a.txt", "a1")
          const second = yield* turn("b.txt", "b2")
          const third = yield* turn("c.txt", "c3")

          yield* revert.revert({
            sessionID: sid,
            messageID: first,
          })
          expect((yield* session.get(sid)).revert?.messageID).toBe(first)
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a0")
          expect(yield* read(path.join(dir, "b.txt"))).toBe("b0")
          expect(yield* read(path.join(dir, "c.txt"))).toBe("c0")

          yield* revert.revert({
            sessionID: sid,
            messageID: second,
          })
          expect((yield* session.get(sid)).revert?.messageID).toBe(second)
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a1")
          expect(yield* read(path.join(dir, "b.txt"))).toBe("b0")
          expect(yield* read(path.join(dir, "c.txt"))).toBe("c0")

          yield* revert.revert({
            sessionID: sid,
            messageID: third,
          })
          expect((yield* session.get(sid)).revert?.messageID).toBe(third)
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a1")
          expect(yield* read(path.join(dir, "b.txt"))).toBe("b2")
          expect(yield* read(path.join(dir, "c.txt"))).toBe("c0")

          yield* revert.unrevert({
            sessionID: sid,
          })
          expect((yield* session.get(sid)).revert).toBeUndefined()
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a1")
          expect(yield* read(path.join(dir, "b.txt"))).toBe("b2")
          expect(yield* read(path.join(dir, "c.txt"))).toBe("c3")
        }),
      { git: true },
    ),
  )

  it.live(
    "restore same file in sequential order",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service

          yield* write(path.join(dir, "a.txt"), "a0")

          const info = yield* session.create({})
          const sid = info.id

          const turn = Effect.fn("test.turnSame")(function* (next: string) {
            const u = yield* user(sid)
            yield* text(sid, u.id, `a.txt:${next}`)
            const a = yield* assistant(sid, u.id, dir)
            yield* changed(sid, a.id, path.join(dir, "a.txt"), next)
            return u.id
          })

          const first = yield* turn("a1")
          const second = yield* turn("a2")
          const third = yield* turn("a3")
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a3")

          yield* revert.revert({
            sessionID: sid,
            messageID: first,
          })
          expect((yield* session.get(sid)).revert?.messageID).toBe(first)
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a0")

          yield* revert.revert({
            sessionID: sid,
            messageID: second,
          })
          expect((yield* session.get(sid)).revert?.messageID).toBe(second)
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a1")

          yield* revert.revert({
            sessionID: sid,
            messageID: third,
          })
          expect((yield* session.get(sid)).revert?.messageID).toBe(third)
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a2")

          yield* revert.unrevert({
            sessionID: sid,
          })
          expect((yield* session.get(sid)).revert).toBeUndefined()
          expect(yield* read(path.join(dir, "a.txt"))).toBe("a3")
        }),
      { git: true },
    ),
  )

  it.live(
    "a revert puts back the files a turn changed and removes the ones it created, and an unrevert undoes that",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          yield* write(path.join(dir, "old.txt"), "old")
          const sid = (yield* session.create({})).id

          const u = yield* user(sid)
          yield* text(sid, u.id, "u")
          const a = yield* assistant(sid, u.id, dir)
          yield* changed(sid, a.id, path.join(dir, "old.txt"), "new")
          yield* changed(sid, a.id, path.join(dir, "made", "deep.txt"), "created")
          yield* changed(sid, a.id, path.join(dir, "made", "deep.txt"), "created again")

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })

          expect(yield* read(path.join(dir, "old.txt"))).toBe("old")
          expect(yield* exists(path.join(dir, "made", "deep.txt"))).toBe(false)
          expect(reverted.revert?.changed).toBeUndefined()
          expect(reverted.revert?.commands).toBeUndefined()
          expect(reverted.revert?.oldHistory).toBeUndefined()
          expect(reverted.summary).toMatchObject({ files: 2, additions: 2, deletions: 1 })

          yield* revert.unrevert({ sessionID: sid })

          expect(yield* read(path.join(dir, "old.txt"))).toBe("new")
          expect(yield* read(path.join(dir, "made", "deep.txt"))).toBe("created again")
        }),
      { git: true },
    ),
  )

  it.live(
    "a file changed after the tool wrote it is left as it is and named in the revert",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          yield* write(path.join(dir, "mine.txt"), "m0")
          yield* write(path.join(dir, "other.txt"), "o0")
          const sid = (yield* session.create({})).id

          const u = yield* user(sid)
          yield* text(sid, u.id, "u")
          const a = yield* assistant(sid, u.id, dir)
          yield* changed(sid, a.id, path.join(dir, "mine.txt"), "m1")
          yield* changed(sid, a.id, path.join(dir, "other.txt"), "o1")
          yield* write(path.join(dir, "mine.txt"), "edited by hand")

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })

          expect(yield* read(path.join(dir, "mine.txt"))).toBe("edited by hand")
          expect(yield* read(path.join(dir, "other.txt"))).toBe("o0")
          expect(reverted.revert?.changed).toEqual(["mine.txt"])

          // staged again at the same point: the file is still not the tool's, and still named
          const again = yield* revert.revert({ sessionID: sid, messageID: u.id })
          expect(yield* read(path.join(dir, "mine.txt"))).toBe("edited by hand")
          expect(yield* read(path.join(dir, "other.txt"))).toBe("o0")
          expect(again.revert?.changed).toEqual(["mine.txt"])

          yield* revert.unrevert({ sessionID: sid })
          expect(yield* read(path.join(dir, "mine.txt"))).toBe("edited by hand")
          expect(yield* read(path.join(dir, "other.txt"))).toBe("o1")
        }),
      { git: true },
    ),
  )

  it.live(
    "a range with a command says that the files commands changed are not put back",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          const sid = (yield* session.create({})).id

          const quiet = yield* user(sid)
          yield* text(sid, quiet.id, "quiet")
          const first = yield* assistant(sid, quiet.id, dir)
          yield* changed(sid, first.id, path.join(dir, "a.txt"), "a")
          const noisy = yield* user(sid)
          yield* text(sid, noisy.id, "noisy")
          const second = yield* assistant(sid, noisy.id, dir)
          yield* tool(sid, second.id)

          expect((yield* revert.revert({ sessionID: sid, messageID: noisy.id })).revert?.commands).toBe(true)
          expect((yield* revert.revert({ sessionID: sid, messageID: quiet.id })).revert?.commands).toBe(true)

          yield* revert.unrevert({ sessionID: sid })
          const later = yield* user(sid)
          yield* text(sid, later.id, "later")
          const third = yield* assistant(sid, later.id, dir)
          yield* changed(sid, third.id, path.join(dir, "b.txt"), "b")
          expect((yield* revert.revert({ sessionID: sid, messageID: later.id })).revert?.commands).toBeUndefined()

          yield* revert.unrevert({ sessionID: sid })
          for (const name of ["terminal", "powershell"]) {
            const turn = yield* user(sid)
            yield* text(sid, turn.id, "turn")
            const reply = yield* assistant(sid, turn.id, dir)
            yield* tool(sid, reply.id, name)
            expect((yield* revert.revert({ sessionID: sid, messageID: turn.id })).revert?.commands).toBe(true)
            yield* revert.unrevert({ sessionID: sid })
          }
        }),
      { git: true },
    ),
  )

  it.live(
    "an old conversation, whose turns hold snapshots and patches, is read, and a revert in it removes the messages only and says so",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          yield* write(path.join(dir, "a.txt"), "changed in the old days")
          const sid = (yield* session.create({})).id

          const u = yield* user(sid)
          yield* text(sid, u.id, "u")
          yield* text(sid, u.id, "old question")
          const a = yield* assistant(sid, u.id, dir)
          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: a.id,
            sessionID: sid,
            type: "step-start",
            snapshot: "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
          })
          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: a.id,
            sessionID: sid,
            type: "step-finish",
            reason: "stop",
            snapshot: "5b825dc642cb6eb9a060e54bf8d69288fbee4905",
            cost: 0,
            tokens,
          })
          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: a.id,
            sessionID: sid,
            type: "patch",
            hash: "5b825dc642cb6eb9a060e54bf8d69288fbee4905",
            files: [path.join(dir, "a.txt")],
          })
          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: a.id,
            sessionID: sid,
            type: "tool" as const,
            tool: "edit",
            callID: "old-edit",
            state: {
              status: "completed" as const,
              input: {},
              output: "done",
              title: "",
              metadata: {},
              time: { start: 0, end: 1 },
            },
          })

          const stored = yield* session.messages({ sessionID: sid })
          expect(stored[1].parts.map((part) => part.type)).toEqual(["step-start", "step-finish", "patch", "tool"])

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })
          expect(reverted.revert?.oldHistory).toBe(true)
          expect(yield* read(path.join(dir, "a.txt"))).toBe("changed in the old days")

          yield* revert.cleanup(reverted)
          expect(yield* session.messages({ sessionID: sid })).toEqual([])
          expect(yield* read(path.join(dir, "a.txt"))).toBe("changed in the old days")
        }),
      { git: true },
    ),
  )
})

describe("what an undo does with changes that do not link, fail or are not kept", () => {
  const turn = Effect.fn("test.turnOf")(function* (sid: SessionID, dir: string) {
    const u = yield* user(sid)
    yield* text(sid, u.id, "u")
    return { u, a: yield* assistant(sid, u.id, dir) }
  })

  it.live(
    "a change made by hand between two tool edits is not lost: the undo goes back to the hand's version and says so",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          const file = path.join(dir, "a.txt")
          yield* write(file, "h0")
          const sid = (yield* session.create({})).id
          const { u, a } = yield* turn(sid, dir)
          yield* changed(sid, a.id, file, "h1")
          yield* write(file, "h9 by hand")
          yield* changed(sid, a.id, file, "h2")

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })

          expect(yield* read(file)).toBe("h9 by hand")
          expect(reverted.revert?.changed).toEqual(["a.txt"])
          expect(reverted.summary).toMatchObject({ files: 1, additions: 1, deletions: 1 })

          yield* revert.unrevert({ sessionID: sid })
          expect(yield* read(file)).toBe("h2")
        }),
      { git: true },
    ),
  )

  it.live(
    "two edits of one file whose parts are in the opposite order of their run still undo to the first state",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const backups = yield* FileBackup.Service
          const revert = yield* SessionRevert.Service
          const file = path.join(dir, "a.txt")
          yield* write(file, "h0")
          const sid = (yield* session.create({})).id
          const { u, a } = yield* turn(sid, dir)
          // B ran first (h0 to hB), A second (hB to hA); A's part comes before B's
          const h0 = yield* backups.keep(file)
          yield* write(file, "hB")
          const second = yield* backups.record(file, h0)
          yield* write(file, "hA")
          const first = yield* backups.record(file, second.after)
          yield* recorded(sid, a.id, first)
          yield* recorded(sid, a.id, second)

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })

          expect(yield* read(file)).toBe("h0")
          expect(reverted.revert?.changed).toBeUndefined()
          expect(reverted.summary).toMatchObject({ files: 1 })
          yield* revert.unrevert({ sessionID: sid })
          expect(yield* read(file)).toBe("hA")
        }),
      { git: true },
    ),
  )

  it.live(
    "one file with the paths spelled in two ways is one file",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const backups = yield* FileBackup.Service
          const revert = yield* SessionRevert.Service
          const file = path.join(dir, "a.txt")
          const swapped = file[0] === file[0].toLowerCase() ? file[0].toUpperCase() : file[0].toLowerCase()
          const spelled = `${swapped}${dir.slice(1)}/./a.txt`
          yield* write(file, "h0")
          const sid = (yield* session.create({})).id
          const { u, a } = yield* turn(sid, dir)
          const h0 = yield* backups.keep(file)
          yield* write(file, "h1")
          const one = yield* backups.record(file, h0)
          yield* write(file, "h2")
          const two = yield* backups.record(spelled, one.after)
          yield* recorded(sid, a.id, one)
          yield* recorded(sid, a.id, two)

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })

          expect(yield* read(file)).toBe("h0")
          expect(reverted.revert?.changed).toBeUndefined()
          expect(reverted.summary).toMatchObject({ files: 1 })
        }),
      { git: true },
    ),
  )

  it.live(
    "a path with spaces and non-ASCII characters, and CRLF lines, undo and redo byte for byte",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          const file = path.join(dir, "mia cartella", "città – è già.txt")
          const first = ["uno", "due", ""].join(String.fromCharCode(13, 10))
          const second = ["uno", "tre", "è ✓", ""].join(String.fromCharCode(13, 10))
          yield* Effect.promise(() => fs.mkdir(path.dirname(file), { recursive: true }))
          yield* write(file, first)
          const sid = (yield* session.create({})).id
          const { u, a } = yield* turn(sid, dir)
          yield* changed(sid, a.id, file, second)

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })
          expect(yield* read(file)).toBe(first)
          expect(reverted.summary).toMatchObject({ files: 1 })

          yield* revert.unrevert({ sessionID: sid })
          expect(yield* read(file)).toBe(second)
        }),
      { git: true },
    ),
  )

  it.live(
    "a file that cannot be put back, or whose copy is gone, is named and the others are still put back, and the undo is kept",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          for (const name of ["fine.txt", "folder.txt", "gone.txt"])
            yield* write(path.join(dir, name), `${name} old ${Math.random()}`)
          const sid = (yield* session.create({})).id
          const { u, a } = yield* turn(sid, dir)
          yield* changed(sid, a.id, path.join(dir, "fine.txt"), "fine new")
          yield* changed(sid, a.id, path.join(dir, "folder.txt"), "folder new")
          const gone = yield* changed(sid, a.id, path.join(dir, "gone.txt"), "gone new")
          // one file became a folder, and the copy of another from before the change is removed
          yield* Effect.promise(async () => {
            await fs.rm(path.join(dir, "folder.txt"))
            await fs.mkdir(path.join(dir, "folder.txt"))
            await fs.rm(blob(FileBackup.entries([gone])[0]!.before!))
          })

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })

          expect(yield* read(path.join(dir, "fine.txt"))).toMatch(/^fine.txt old/)
          expect(reverted.revert?.messageID).toBe(u.id)
          expect([...(reverted.revert?.changed ?? [])].sort()).toEqual(["folder.txt", "gone.txt"])
          expect(yield* read(path.join(dir, "gone.txt"))).toBe("gone new")
        }),
      { git: true },
    ),
  )

  it.live(
    "an undo from a part moves the files and counts the diff from that part on, and not from the whole message",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          yield* write(path.join(dir, "one.txt"), "one old")
          yield* write(path.join(dir, "two.txt"), "two old")
          const sid = (yield* session.create({})).id
          const { a } = yield* turn(sid, dir)
          yield* changed(sid, a.id, path.join(dir, "one.txt"), "one new")
          const second = yield* changed(sid, a.id, path.join(dir, "two.txt"), "two new")

          const reverted = yield* revert.revert({ sessionID: sid, messageID: a.id, partID: second.id })

          expect(yield* read(path.join(dir, "one.txt"))).toBe("one new")
          expect(yield* read(path.join(dir, "two.txt"))).toBe("two old")
          expect(reverted.summary).toMatchObject({ files: 1, additions: 1, deletions: 1 })
        }),
      { git: true },
    ),
  )

  it.live(
    "a tool that is not known to leave files alone is said to change files that are not put back, and the reading ones are not",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          const sid = (yield* session.create({})).id
          const run = Effect.fn("test.runOf")(function* (name: string) {
            const { u, a } = yield* turn(sid, dir)
            yield* tool(sid, a.id, name)
            const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })
            yield* revert.unrevert({ sessionID: sid })
            return reverted.revert?.commands
          })

          expect(yield* run("documents_make_docx")).toBe(true)
          expect(yield* run("image_generate")).toBe(true)
          for (const name of [
            "read",
            "glob",
            "grep",
            "webfetch",
            "websearch",
            "todowrite",
            "skill",
            "question",
            "web_open",
            "page_look",
          ])
            expect(yield* run(name)).toBeUndefined()
        }),
      { git: true },
    ),
  )

  it.live(
    "a range of old changes and kept ones puts the kept ones back and says that the old ones stay",
    provideTmpdirInstance(
      (dir) =>
        Effect.gen(function* () {
          const session = yield* Session.Service
          const revert = yield* SessionRevert.Service
          yield* write(path.join(dir, "new.txt"), "new old")
          const sid = (yield* session.create({})).id
          const { u, a } = yield* turn(sid, dir)
          yield* session.updatePart({
            id: PartID.ascending(),
            messageID: a.id,
            sessionID: sid,
            type: "patch",
            hash: "5b825dc642cb6eb9a060e54bf8d69288fbee4905",
            files: [path.join(dir, "old.txt")],
          })
          yield* changed(sid, a.id, path.join(dir, "new.txt"), "new new")

          const reverted = yield* revert.revert({ sessionID: sid, messageID: u.id })

          expect(reverted.revert?.oldHistory).toBe(true)
          expect(yield* read(path.join(dir, "new.txt"))).toBe("new old")
        }),
      { git: true },
    ),
  )

  describe("the redo", () => {
    const said = Effect.fn("test.said")(function* () {
      const events = yield* EventV2Bridge.Service
      const messages: string[] = []
      const off = yield* events.listen((event) => {
        const data = event.data as { error?: { data?: { message?: string } } }
        if (event.type === Session.Event.Error.type && data.error?.data?.message) messages.push(data.error.data.message)
        return Effect.void
      })
      yield* Effect.addFinalizer(() => off)
      return messages
    })

    it.live(
      "tells the user which files it left as they are",
      provideTmpdirInstance(
        (dir) =>
          Effect.gen(function* () {
            const session = yield* Session.Service
            const revert = yield* SessionRevert.Service
            const messages = yield* said()
            yield* write(path.join(dir, "mine.txt"), "m0")
            yield* write(path.join(dir, "other.txt"), "o0")
            const sid = (yield* session.create({})).id
            const { u, a } = yield* turn(sid, dir)
            yield* changed(sid, a.id, path.join(dir, "mine.txt"), "m1")
            yield* changed(sid, a.id, path.join(dir, "other.txt"), "o1")
            yield* revert.revert({ sessionID: sid, messageID: u.id })
            yield* write(path.join(dir, "mine.txt"), "edited after the undo")

            yield* revert.unrevert({ sessionID: sid })

            expect(yield* read(path.join(dir, "mine.txt"))).toBe("edited after the undo")
            expect(yield* read(path.join(dir, "other.txt"))).toBe("o1")
            expect(messages).toHaveLength(1)
            expect(messages[0]).toContain("mine.txt")
            expect(messages[0]).not.toContain("other.txt")
          }),
        { git: true },
      ),
    )

    it.live(
      "says nothing when every file went back",
      provideTmpdirInstance(
        (dir) =>
          Effect.gen(function* () {
            const session = yield* Session.Service
            const revert = yield* SessionRevert.Service
            const messages = yield* said()
            yield* write(path.join(dir, "a.txt"), "a0")
            const sid = (yield* session.create({})).id
            const { u, a } = yield* turn(sid, dir)
            yield* changed(sid, a.id, path.join(dir, "a.txt"), "a1")
            yield* revert.revert({ sessionID: sid, messageID: u.id })

            yield* revert.unrevert({ sessionID: sid })

            expect(messages).toEqual([])
          }),
        { git: true },
      ),
    )

    it.live(
      "tells the user that the files of an undo made by an older version of the app are not put back",
      provideTmpdirInstance(
        (dir) =>
          Effect.gen(function* () {
            const session = yield* Session.Service
            const revert = yield* SessionRevert.Service
            const messages = yield* said()
            const sid = (yield* session.create({})).id
            const { u } = yield* turn(sid, dir)
            yield* session.setRevert({
              sessionID: sid,
              revert: { messageID: u.id, snapshot: "4b825dc642cb6eb9a060e54bf8d69288fbee4904" },
              summary: { additions: 0, deletions: 0, files: 0 },
            })

            const back = yield* revert.unrevert({ sessionID: sid })

            expect(back.revert).toBeUndefined()
            expect(messages).toHaveLength(1)
            expect(messages[0]).toMatch(/older version|versione precedente/)
          }),
        { git: true },
      ),
    )
  })
})
