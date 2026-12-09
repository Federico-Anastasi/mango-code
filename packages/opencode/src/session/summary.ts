import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { Effect, Layer, Context, Schema } from "effect"
import { SessionV1 } from "@opencode-ai/core/v1/session"
import { EventV2Bridge } from "@/event-v2-bridge"
import { FileBackup } from "@/file-backup"
import { FileDiff } from "@opencode-ai/schema/file-diff"
import { InstanceState } from "@/effect/instance-state"
import { formatPatch, structuredPatch } from "diff"
import { Session } from "./session"
import { SessionID, MessageID } from "./schema"
import { isResume } from "./compacted"

export interface Interface {
  readonly summarize: (input: { sessionID: SessionID; messageID: MessageID }) => Effect.Effect<void>
  readonly diff: (input: { sessionID: SessionID; messageID?: MessageID }) => Effect.Effect<FileDiff.Info[]>
  readonly computeDiff: (input: { messages: SessionV1.WithParts[] }) => Effect.Effect<FileDiff.Info[]>
}

export class Service extends Context.Service<Service, Interface>()("@opencode/SessionSummary") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const backups = yield* FileBackup.Service
    const events = yield* EventV2Bridge.Service

    const computeDiff = Effect.fn("SessionSummary.computeDiff")(function* (input: { messages: SessionV1.WithParts[] }) {
      const directory = yield* InstanceState.directory
      const changed = FileBackup.changes(FileBackup.entries(input.messages.flatMap((message) => message.parts)))
      const text = new TextDecoder()
      const diffs = yield* Effect.forEach(changed, (change) =>
        Effect.gen(function* () {
          const [before, after] = yield* Effect.all([
            change.before === null ? Effect.succeed(new Uint8Array()) : backups.read(change.before),
            backups.read(change.after),
          ])
          if (!before || !after) {
            yield* Effect.logWarning("a copy of a changed file is gone: it is left out of the turn's diff", {
              file: change.file,
            })
            return []
          }
          const shown = FileBackup.shown(directory, change.file)
          const status = change.before === null ? ("added" as const) : ("modified" as const)
          if (before.subarray(0, 8000).includes(0) || after.subarray(0, 8000).includes(0))
            return [{ file: shown, patch: "", additions: 0, deletions: 0, status }]
          const lines = structuredPatch(shown, shown, text.decode(before), text.decode(after), "", "", {
            context: Number.MAX_SAFE_INTEGER,
          })
          const body = lines.hunks.flatMap((hunk) => hunk.lines)
          return [
            {
              file: shown,
              patch: formatPatch(lines),
              additions: body.filter((line) => line.startsWith("+")).length,
              deletions: body.filter((line) => line.startsWith("-")).length,
              status,
            },
          ]
        }),
      )
      return diffs.flat()
    })

    const summarize = Effect.fn("SessionSummary.summarize")(function* (input: {
      sessionID: SessionID
      messageID: MessageID
    }) {
      yield* sessions.setSummary({
        sessionID: input.sessionID,
        summary: {
          additions: 0,
          deletions: 0,
          files: 0,
        },
      })
      yield* events.publish(Session.Event.Diff, { sessionID: input.sessionID, diff: [] })
      const all = yield* sessions.messages({ sessionID: input.sessionID }).pipe(Effect.orDie)
      if (!all.length) return

      const turn = turnOf(all, input.messageID)
      if (!turn) return
      const { target, messages } = turn
      const msgDiffs = yield* computeDiff({ messages })
      target.summary = { ...target.summary, diffs: msgDiffs }
      yield* sessions.updateMessage(target)
    })

    const diff = Effect.fn("SessionSummary.diff")(function* (input: { sessionID: SessionID; messageID?: MessageID }) {
      if (!input.messageID) return []
      const message = (yield* sessions.messages({ sessionID: input.sessionID }).pipe(Effect.orDie)).find(
        (item) => item.info.id === input.messageID,
      )
      if (!message || message.info.role !== "user") return []
      return message.info.summary?.diffs ?? []
    })

    return Service.of({ summarize, diff, computeDiff })
  }),
)

/**
 * The user's message a turn belongs to and the messages of that turn. The resume messages are not turns: they and their
 * answers count for the user's message before.
 */
export function turnOf(all: SessionV1.WithParts[], messageID: string) {
  const index = all.findIndex((message) => message.info.id === messageID)
  if (index < 0 || all[index].info.role !== "user") return
  const start = all.findLastIndex((message, at) => at <= index && message.info.role === "user" && !isResume(message))
  const target = all[start]?.info
  if (target?.role !== "user") return
  const next = all.findIndex((message, at) => at > start && message.info.role === "user" && !isResume(message))
  const ids = new Set(
    all
      .slice(start, next < 0 ? undefined : next)
      .flatMap((message) => (message.info.role === "user" ? [message.info.id] : [])),
  )
  const messages = all.filter(
    (message) => ids.has(message.info.id) || (message.info.role === "assistant" && ids.has(message.info.parentID)),
  )
  return { target, messages }
}

export const DiffInput = Schema.Struct({
  sessionID: SessionID,
  messageID: Schema.optional(MessageID),
})
export type DiffInput = Schema.Schema.Type<typeof DiffInput>

export const node = LayerNode.make({
  service: Service,
  layer: layer,
  deps: [Session.node, FileBackup.node, EventV2Bridge.node],
})

export * as SessionSummary from "./summary"
