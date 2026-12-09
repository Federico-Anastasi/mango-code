import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { PermissionV1 } from "@opencode-ai/core/v1/permission"
import path from "path"
import { SessionV1 } from "@opencode-ai/core/v1/session"
import os from "os"
import { SessionID, MessageID, PartID } from "./schema"
import { MessageV2 } from "./message-v2"
import { SessionRevert } from "./revert"
import { Session } from "./session"
import { Agent } from "../agent/agent"
import { Provider } from "@/provider/provider"

import { type ModelMessage, type Tool as AITool, tool, jsonSchema, asSchema } from "ai"
import type { JSONSchema7 } from "@ai-sdk/provider"
import { SessionCompaction } from "./compaction"
import { windowOf } from "./overflow"
import { isSummary } from "./compacted"
import { SystemPrompt } from "./system"
import { Instruction } from "./instruction"
import { Plugin, pluginNameOf } from "../plugin"
import { ToolRegistry } from "@/tool/registry"
import { MCP } from "../mcp"
import { ulid } from "ulid"
import { ChildProcess, ChildProcessSpawner } from "effect/unstable/process"
import { CrossSpawnSpawner } from "@opencode-ai/core/cross-spawn-spawner"
import * as Stream from "effect/Stream"
import { Command } from "../command"
import { pathToFileURL, fileURLToPath } from "url"
import { Config } from "@/config/config"
import { ConfigMarkdown } from "@/config/markdown"
import { SessionSummary } from "./summary"
import { NamedError } from "@opencode-ai/core/util/error"
import { SessionProcessor } from "./processor"
import { Tool } from "@/tool/tool"
import { Permission } from "@/permission"
import { SessionStatus } from "./status"
import { LLM } from "./llm"
import { resolveTools as toolsForRequest } from "./llm/request"
import { titleFromText } from "./title-text"
import { Shell } from "@opencode-ai/core/shell"
import { ShellID } from "@/tool/shell/id"
import { ImageTool, PictureFormat, PictureSize } from "@/tool/image"
import { ImageTurn } from "./image-turn"
import { Question } from "@/question"
import { errorMessage } from "@/util/error"
import { FSUtil } from "@opencode-ai/core/fs-util"
import { Truncate } from "@/tool/truncate"
import { Image } from "@/image/image"
import { decodeDataUrl, decodeDataUrlBytes } from "@/util/data-url"
import { documentKind, documentToText, MAX_DOCUMENT_CHARS } from "@/util/document-text"
import { MAX_ATTACHMENT_CONVERT_BYTES, saveAttachment } from "./attachment"
import { Process } from "@/util/process"
import { Cause, Effect, Exit, Latch, Layer, Option, Scope, Context, Schema, Semaphore, Types } from "effect"
import { InstanceState } from "@/effect/instance-state"
import { TaskTool, type TaskPromptOps } from "@/tool/task"
import { SessionRunState } from "./run-state"
import { RuntimeFlags } from "@/effect/runtime-flags"
import { EventV2Bridge } from "@/event-v2-bridge"
import { Database } from "@opencode-ai/core/database/database"
import { ModelV2 } from "@opencode-ai/core/model"
import { ProviderV2 } from "@opencode-ai/core/provider"
import { eq } from "drizzle-orm"
import { SessionTable } from "@opencode-ai/core/session/sql"
import { SessionReminders } from "./reminders"
import { SessionTools } from "./tools"
import { Skill } from "@/skill"
import { PromptSettings } from "./settings"
import { Harness } from "./harness"
import { CommandsHarness } from "./commands-harness"
import { FileBackup } from "@/file-backup"
import { versionOf } from "@/mango-harness/version"
import { openHarness } from "@/mango-harness/harness"
import { EffectBridge } from "@/effect/bridge"
import { tr } from "@/util/mango-language"
import { PromptMeasurement } from "./prompt-measurement"

// @ts-ignore
globalThis.AI_SDK_LOG_WARNINGS = false

const decodeMessageInfo = Schema.decodeUnknownExit(SessionV1.Info)
const decodeMessagePart = Schema.decodeUnknownExit(SessionV1.Part)
const MAX_MCP_RESOURCE_BLOB_BYTES = 10 * 1024 * 1024
const SUPPORTED_MCP_RESOURCE_ATTACHMENT_MIMES = new Set([
  "application/pdf",
  "image/gif",
  "image/jpeg",
  "image/png",
  "image/webp",
])

// An answer cut because it went on with blank lines only, or because it wrote the same text again and again, is asked
// again: the model is told what happened. How many times in one turn it is asked, for each kind of cut.
const CUT_RESTARTS = 2
const CUT_WAKES = {
  blank:
    "Your answer stopped: after its last sentence it went on with blank lines only, and it was cut there. Go on from where you were: make the tool call you were about to make, or tell the user what is done and what is left.",
  repeat:
    "Your answer stopped: it kept repeating the same text, and it was cut there; the text is kept once, and a call that was being written was not made. Go on from where you were, without repeating yourself: make the tool call you were about to make, or tell the user what is done and what is left.",
} as const

// An answer cut at the output limit is taken up once in a turn: the model goes on shorter. The interface folds what
// follows into the turn it belongs to by the `resume` mark of the message's text.
const LENGTH_RESUMES = 1
const LENGTH_WAKE =
  "Your answer was cut because it reached the length limit. Go on from where you stopped, with less thinking: make the tool call you were about to make, or tell the user what is done and what is left."

const STRUCTURED_OUTPUT_DESCRIPTION =`Use this tool to return your final response in the requested structured format.

IMPORTANT:
- You MUST call this tool exactly once at the end of your response
- The input must be valid JSON matching the required schema
- Complete all necessary research and tool calls BEFORE calling this tool
- This tool provides your final answer - no further actions are taken after calling it`

const STRUCTURED_OUTPUT_SYSTEM_PROMPT = `IMPORTANT: The user has requested structured output. You MUST use the StructuredOutput tool to provide your final response. Do NOT respond with plain text - you MUST call the StructuredOutput tool with your answer formatted according to the schema.`

function mcpResourceBase64Size(value: string) {
  const trimmed = value.replace(/\s/g, "")
  const padding = trimmed.endsWith("==") ? 2 : trimmed.endsWith("=") ? 1 : 0
  return Math.max(0, Math.floor((trimmed.length * 3) / 4) - padding)
}

function formatMcpResourceBytes(value: number) {
  if (value < 1024) return `${value} B`
  if (value < 1024 * 1024) return `${Math.ceil(value / 1024)} KB`
  return `${Math.ceil(value / (1024 * 1024))} MB`
}

// mango-code: the MCP servers that come with the app: the `commands` harness has its own web, browser and files
const WEB_SEARCH_SERVER = "web-search"
const APP_MCP_SERVERS = new Set([WEB_SEARCH_SERVER, "chrome-devtools", "documents"])

function isOrphanedInterruptedTool(part: SessionV1.ToolPart) {
  // cleanup() marks abandoned tool_use blocks this way after retries/aborts.
  // They are not pending work and must not trigger an assistant-prefill request.
  return part.state.status === "error" && part.state.metadata?.interrupted === true
}

export interface Interface {
  readonly cancel: (sessionID: SessionID) => Effect.Effect<void>
  /** Stops the turn, then takes out of the conversation the messages the user sent that no step of the model has been
   *  given, and returns them with their parts: nothing is answered that the user did not leave there. */
  readonly takeBack: (sessionID: SessionID) => Effect.Effect<SessionV1.WithParts[]>
  readonly prompt: (input: PromptInput) => Effect.Effect<SessionV1.WithParts, Image.Error>
  readonly loop: (input: LoopInput) => Effect.Effect<SessionV1.WithParts>
  readonly shell: (input: ShellInput) => Effect.Effect<SessionV1.WithParts, Session.BusyError>
  /** A picture asked for in the interface: a turn of the conversation, made without the model that writes. */
  readonly image: (input: ImageInput) => Effect.Effect<SessionV1.WithParts, Session.BusyError>
  readonly command: (input: CommandInput) => Effect.Effect<SessionV1.WithParts, Image.Error>
  readonly resolvePromptParts: (template: string) => Effect.Effect<PromptInput["parts"]>
  /** mango-code: the prompt items of a harness (the default one if not given), for the settings page. */
  readonly items: (modelID?: string, harness?: string) => Effect.Effect<PromptItems>
}

/**
 * mango-code: the items that a request of a new conversation in the instance folder can bring into the prompt,
 * with the text of each one: also the ones the settings leave off (the page shows their weight).
 * `model` is the model key of a new conversation: the local model `modelID` when it is given and known (the one whose
 * weights the page shows: the request names it), else the default; `null` while the agent has no model at all, and
 * then there is no request to list.
 */
export type PromptItems = { readonly model: string | null; readonly items: ReadonlyArray<PromptMeasurement.Item> }

export class Service extends Context.Service<Service, Interface>()("@opencode/SessionPrompt") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const status = yield* SessionStatus.Service
    const sessions = yield* Session.Service
    const agents = yield* Agent.Service
    const provider = yield* Provider.Service
    const processor = yield* SessionProcessor.Service
    const compaction = yield* SessionCompaction.Service
    const plugin = yield* Plugin.Service
    const commands = yield* Command.Service
    const config = yield* Config.Service
    const permission = yield* Permission.Service
    const fsys = yield* FSUtil.Service
    const mcp = yield* MCP.Service
    const registry = yield* ToolRegistry.Service
    const truncate = yield* Truncate.Service
    const image = yield* Image.Service
    const spawner = yield* ChildProcessSpawner.ChildProcessSpawner
    const scope = yield* Scope.Scope
    const instruction = yield* Instruction.Service
    const state = yield* SessionRunState.Service
    const revert = yield* SessionRevert.Service
    const summary = yield* SessionSummary.Service
    const sys = yield* SystemPrompt.Service
    const skill = yield* Skill.Service
    const llm = yield* LLM.Service
    const question = yield* Question.Service
    const backups = yield* FileBackup.Service
    const events = yield* EventV2Bridge.Service
    const flags = yield* RuntimeFlags.Service
    const database = yield* Database.Service
    const { db } = database
    const ops = Effect.fn("SessionPrompt.ops")(function* () {
      return {
        cancel: (sessionID: SessionID) => cancel(sessionID),
        resolvePromptParts: (template: string) => resolvePromptParts(template),
        prompt: (input: PromptInput) => prompt(input).pipe(Effect.catch(Effect.die)),
      } satisfies TaskPromptOps
    })

    const cancel = Effect.fn("SessionPrompt.cancel")(function* (sessionID: SessionID) {
      yield* Effect.logInfo("cancel", { "session.id": sessionID })
      yield* state.cancel(sessionID)
    })

    // A message being stored and a take-back of the same conversation go one at a time: a message still being stored
    // when Stop comes is stored first, and then taken back with the others; two Stops give back each message once.
    const storing = new Map<SessionID, Semaphore.Semaphore>()
    const storingOf = (sessionID: SessionID) => {
      const hit = storing.get(sessionID)
      if (hit) return hit
      const next = Semaphore.makeUnsafe(1)
      storing.set(sessionID, next)
      return next
    }

    const takeBack = Effect.fn("SessionPrompt.takeBack")(function* (sessionID: SessionID) {
      return yield* storingOf(sessionID).withPermits(1)(
        Effect.gen(function* () {
          yield* cancel(sessionID)
          const unread = MessageV2.unread(yield* sessions.messages({ sessionID }).pipe(Effect.orDie))
          yield* Effect.forEach(unread, (message) => sessions.removeMessage({ sessionID, messageID: message.info.id }))
          return unread
        }),
      )
    })

    const resolvePromptParts = Effect.fn("SessionPrompt.resolvePromptParts")(function* (template: string) {
      const ctx = yield* InstanceState.context
      const parts: Types.DeepMutable<PromptInput["parts"]> = [{ type: "text", text: template }]
      const files = ConfigMarkdown.files(template)
      const seen = new Set<string>()
      yield* Effect.forEach(
        files,
        Effect.fnUntraced(function* (match) {
          const name = match[1]
          if (!name) return
          if (seen.has(name)) return
          seen.add(name)

          const filepath = name.startsWith("~/")
            ? path.join(os.homedir(), name.slice(2))
            : path.resolve(ctx.worktree, name)

          const info = yield* fsys.stat(filepath).pipe(Effect.option)
          if (Option.isNone(info)) {
            const found = yield* agents.get(name)
            if (found) parts.push({ type: "agent", name: found.name })
            return
          }
          const stat = info.value
          parts.push({
            type: "file",
            url: pathToFileURL(filepath).href,
            filename: name,
            mime: stat.type === "Directory" ? "application/x-directory" : "text/plain",
          })
        }),
        { concurrency: "unbounded", discard: true },
      )
      return parts
    })

    const title = Effect.fn("SessionPrompt.ensureTitle")(function* (input: {
      session: Session.Info
      history: SessionV1.WithParts[]
      providerID: ProviderV2.ID
      modelID: ModelV2.ID
    }) {
      if (input.session.parentID) return
      if (!Session.isDefaultTitle(input.session.title)) return

      const real = (m: SessionV1.WithParts) =>
        m.info.role === "user" && !m.parts.every((p) => "synthetic" in p && p.synthetic)
      const idx = input.history.findIndex(real)
      if (idx === -1) return
      if (input.history.filter(real).length !== 1) return

      // mango-code: the title comes from the first words of the user's message (without the synthetic parts
      // of the plugins), not from a call to the model: the local engine is slow and shared, and a generated
      // title took the answer or an error in place of the topic of the conversation.
      const head = input.history[idx]
      if (head.info.role !== "user") return
      const text = head.parts
        .flatMap((p) => (p.type === "text" && !p.synthetic ? [p.text] : p.type === "subtask" ? [p.prompt] : []))
        .join("\n")
      // a message with only attachments takes its title from the name of the first file (without extension)
      const fileName = head.parts.find((p) => p.type === "file" && p.filename)
      const generated =
        titleFromText(text) ??
        (fileName?.type === "file" ? titleFromText((fileName.filename ?? "").replace(/\.[^.]*$/, "")) : undefined)
      if (!generated) return
      yield* sessions
        .setTitle({ sessionID: input.session.id, title: generated })
        .pipe(Effect.catchCause((cause) => Effect.logError("failed to set title", { error: Cause.squash(cause) })))
    })

    const handleSubtask = Effect.fn("SessionPrompt.handleSubtask")(function* (input: {
      task: SessionV1.SubtaskPart
      model: Provider.Model
      lastUser: SessionV1.User
      sessionID: SessionID
      session: Session.Info
      msgs: SessionV1.WithParts[]
    }) {
      const { task, model, lastUser, sessionID, session, msgs } = input
      const ctx = yield* InstanceState.context
      const promptOps = yield* ops()
      const { task: taskTool } = yield* registry.named()
      const taskModel = task.model ? yield* getModel(task.model.providerID, task.model.modelID, sessionID) : model
      const assistantMessage: SessionV1.Assistant = yield* sessions.updateMessage({
        id: MessageID.ascending(),
        role: "assistant",
        parentID: lastUser.id,
        sessionID,
        mode: task.agent,
        agent: task.agent,
        variant: lastUser.model.variant,
        path: { cwd: ctx.directory, root: ctx.worktree },
        cost: 0,
        tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
        modelID: taskModel.id,
        providerID: taskModel.providerID,
        time: { created: Date.now() },
      })
      let part: SessionV1.ToolPart = yield* sessions.updatePart({
        id: PartID.ascending(),
        messageID: assistantMessage.id,
        sessionID: assistantMessage.sessionID,
        type: "tool",
        callID: ulid(),
        tool: TaskTool.id,
        state: {
          status: "running",
          input: {
            prompt: task.prompt,
            description: task.description,
            subagent_type: task.agent,
            command: task.command,
          },
          time: { start: Date.now() },
        },
      })
      const taskArgs = {
        prompt: task.prompt,
        description: task.description,
        subagent_type: task.agent,
        command: task.command,
      }
      yield* plugin.trigger(
        "tool.execute.before",
        { tool: TaskTool.id, sessionID, callID: part.id },
        { args: taskArgs },
      )

      const taskAgent = yield* agents.get(task.agent)
      if (!taskAgent) {
        const available = (yield* agents.list()).filter((a) => !a.hidden).map((a) => a.name)
        const hint = available.length ? ` Available agents: ${available.join(", ")}` : ""
        const error = new NamedError.Unknown({ message: `Agent not found: "${task.agent}".${hint}` })
        yield* events.publish(Session.Event.Error, { sessionID, error: error.toObject() })
        throw error
      }

      let error: Error | undefined
      const taskAbort = new AbortController()
      const result = yield* taskTool
        .execute(taskArgs, {
          agent: task.agent,
          messageID: assistantMessage.id,
          sessionID,
          abort: taskAbort.signal,
          callID: part.callID,
          extra: { bypassAgentCheck: true, promptOps },
          messages: msgs,
          metadata: (val: { title?: string; metadata?: Record<string, any> }) =>
            Effect.gen(function* () {
              part = yield* sessions.updatePart({
                ...part,
                type: "tool",
                state: { ...part.state, ...val },
              } satisfies SessionV1.ToolPart)
            }),
          ask: (req: any) =>
            permission
              .ask({
                ...req,
                sessionID,
                ruleset: Permission.merge(taskAgent.permission, session.permission ?? []),
              })
              .pipe(Effect.orDie),
        })
        .pipe(
          Effect.catchCause((cause) => {
            const defect = Cause.squash(cause)
            error = defect instanceof Error ? defect : new Error(String(defect))
            return Effect.logError("subtask execution failed", {
              error,
              agent: task.agent,
              description: task.description,
            })
          }),
          Effect.onInterrupt(() =>
            Effect.gen(function* () {
              taskAbort.abort()
              assistantMessage.finish = "tool-calls"
              assistantMessage.time.completed = Date.now()
              yield* sessions.updateMessage(assistantMessage)
              if (part.state.status === "running") {
                yield* sessions.updatePart({
                  ...part,
                  state: {
                    status: "error",
                    error: "Cancelled",
                    time: { start: part.state.time.start, end: Date.now() },
                    metadata: part.state.metadata,
                    input: part.state.input,
                  },
                } satisfies SessionV1.ToolPart)
              }
            }),
          ),
        )

      const attachments = result?.attachments?.map((attachment) => ({
        ...attachment,
        id: PartID.ascending(),
        sessionID,
        messageID: assistantMessage.id,
      }))

      yield* plugin.trigger(
        "tool.execute.after",
        { tool: TaskTool.id, sessionID, callID: part.id, args: taskArgs },
        result,
      )

      assistantMessage.finish = "tool-calls"
      assistantMessage.time.completed = Date.now()
      yield* sessions.updateMessage(assistantMessage)

      if (result && part.state.status === "running") {
        yield* sessions.updatePart({
          ...part,
          state: {
            status: "completed",
            input: part.state.input,
            title: result.title,
            metadata: result.metadata,
            output: result.output,
            attachments,
            time: { ...part.state.time, end: Date.now() },
          },
        } satisfies SessionV1.ToolPart)
      }

      if (!result) {
        yield* sessions.updatePart({
          ...part,
          state: {
            status: "error",
            error: error ? `Tool execution failed: ${error.message}` : "Tool execution failed",
            time: {
              start: part.state.status === "running" ? part.state.time.start : Date.now(),
              end: Date.now(),
            },
            metadata: part.state.status === "pending" ? undefined : part.state.metadata,
            input: part.state.input,
          },
        } satisfies SessionV1.ToolPart)
      }

      if (!task.command) return

      const summaryUserMsg: SessionV1.User = {
        id: MessageID.ascending(),
        sessionID,
        role: "user",
        time: { created: Date.now() },
        agent: lastUser.agent,
        model: lastUser.model,
      }
      yield* sessions.updateMessage(summaryUserMsg)
      yield* sessions.updatePart({
        id: PartID.ascending(),
        messageID: summaryUserMsg.id,
        sessionID,
        type: "text",
        text: "Summarize the task tool output above and continue with your task.",
        synthetic: true,
      } satisfies SessionV1.TextPart)
    })

    const shellImpl = Effect.fn("SessionPrompt.shellImpl")(function* (input: ShellInput, ready?: Latch.Latch) {
      return yield* Effect.uninterruptibleMask((restore) =>
        Effect.gen(function* () {
          const markReady = ready ? ready.open.pipe(Effect.asVoid) : Effect.void
          const { msg, part, cwd } = yield* Effect.gen(function* () {
            const ctx = yield* InstanceState.context
            const session = yield* sessions.get(input.sessionID).pipe(Effect.orDie)
            if (session.revert) {
              yield* revert.cleanup(session)
            }
            const agent = yield* agents.get(input.agent)
            if (!agent) {
              const available = (yield* agents.list()).filter((a) => !a.hidden).map((a) => a.name)
              const hint = available.length ? ` Available agents: ${available.join(", ")}` : ""
              const error = new NamedError.Unknown({ message: `Agent not found: "${input.agent}".${hint}` })
              yield* events.publish(Session.Event.Error, { sessionID: input.sessionID, error: error.toObject() })
              throw error
            }
            const model = input.model ?? agent.model ?? (yield* currentModel(input.sessionID))
            const userMsg: SessionV1.User = {
              id: input.messageID ?? MessageID.ascending(),
              sessionID: input.sessionID,
              time: { created: Date.now() },
              role: "user",
              agent: input.agent,
              model: { providerID: model.providerID, modelID: model.modelID },
            }
            yield* sessions.updateMessage(userMsg)
            const userPart: SessionV1.Part = {
              type: "text",
              id: PartID.ascending(),
              messageID: userMsg.id,
              sessionID: input.sessionID,
              text: "The following tool was executed by the user",
              synthetic: true,
            }
            yield* sessions.updatePart(userPart)

            const msg: SessionV1.Assistant = {
              id: MessageID.ascending(),
              sessionID: input.sessionID,
              parentID: userMsg.id,
              mode: input.agent,
              agent: input.agent,
              cost: 0,
              path: { cwd: ctx.directory, root: ctx.worktree },
              time: { created: Date.now() },
              role: "assistant",
              tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
              modelID: model.modelID,
              providerID: model.providerID,
            }
            yield* sessions.updateMessage(msg)
            const started = Date.now()
            const part: SessionV1.ToolPart = {
              type: "tool",
              id: PartID.ascending(),
              messageID: msg.id,
              sessionID: input.sessionID,
              tool: ShellID.ToolID,
              callID: ulid(),
              state: {
                status: "running",
                time: { start: started },
                input: { command: input.command },
              },
            }
            yield* sessions.updatePart(part)
            return { msg, part, cwd: ctx.directory }
          }).pipe(Effect.ensuring(markReady))

          const cfg = yield* config.get()
          const sh = Shell.preferred(cfg.shell)
          const args = Shell.args(sh, input.command, cwd)
          let output = ""
          let aborted = false

          const finish = Effect.uninterruptible(
            Effect.gen(function* () {
              if (aborted) {
                output += "\n\n" + ["<metadata>", "User aborted the command", "</metadata>"].join("\n")
              }
              const completed = Date.now()
              if (!msg.time.completed) {
                msg.time.completed = completed
                yield* sessions.updateMessage(msg)
              }
              if (part.state.status === "running") {
                part.state = {
                  status: "completed",
                  time: { ...part.state.time, end: completed },
                  input: part.state.input,
                  title: "",
                  metadata: { output },
                  output,
                }
                yield* sessions.updatePart(part)
              }
            }),
          )

          const exit = yield* restore(
            Effect.gen(function* () {
              const shellEnv = yield* plugin.trigger(
                "shell.env",
                { cwd, sessionID: input.sessionID, callID: part.callID },
                { env: {} },
              )
              const cmd = ChildProcess.make(sh, args, {
                cwd,
                extendEnv: true,
                env: { ...shellEnv.env, TERM: "dumb" },
                stdin: "ignore",
                forceKillAfter: "3 seconds",
              })
              const handle = yield* spawner.spawn(cmd)
              yield* Stream.runForEach(Stream.decodeText(handle.all), (chunk) =>
                Effect.gen(function* () {
                  output += chunk
                  if (part.state.status === "running") {
                    part.state.metadata = { output }
                    yield* sessions.updatePart(part)
                  }
                }),
              )
              yield* handle.exitCode
            }).pipe(Effect.scoped, Effect.orDie),
          ).pipe(Effect.exit)

          if (Exit.isFailure(exit) && Cause.hasInterrupts(exit.cause) && !Cause.hasDies(exit.cause)) {
            aborted = true
          }
          yield* finish

          if (Exit.isFailure(exit) && !aborted && !Cause.hasInterruptsOnly(exit.cause)) {
            return yield* Effect.failCause(exit.cause)
          }

          return { info: msg, parts: [part] }
        }),
      )
    })

    // mango-code: a picture that the user asks for is a turn like the shell's: the user's words, then an assistant
    // message with one `image_generate` part that goes from running to completed or error, the session busy meanwhile
    // and the part ended as stopped when the session is aborted. The work itself is in `image-turn.ts`.
    const imageImpl = Effect.fn("SessionPrompt.imageImpl")(function* (input: ImageInput, ready?: Latch.Latch) {
      return yield* Effect.uninterruptibleMask((restore) =>
        Effect.gen(function* () {
          const markReady = ready ? ready.open.pipe(Effect.asVoid) : Effect.void
          const { msg, part, directory } = yield* Effect.gen(function* () {
            const ctx = yield* InstanceState.context
            const session = yield* sessions.get(input.sessionID).pipe(Effect.orDie)
            if (session.revert) {
              yield* revert.cleanup(session)
            }
            const agent = input.agent ? yield* agents.get(input.agent) : yield* agents.defaultInfo()
            if (!agent) {
              const available = (yield* agents.list()).filter((a) => !a.hidden).map((a) => a.name)
              const hint = available.length ? ` Available agents: ${available.join(", ")}` : ""
              const error = new NamedError.Unknown({ message: `Agent not found: "${input.agent}".${hint}` })
              yield* events.publish(Session.Event.Error, { sessionID: input.sessionID, error: error.toObject() })
              throw error
            }
            // A picture needs no model that writes, but the messages of a conversation name one: the agent's, else the
            // conversation's, else the default; with none of them, the name that says there is no model.
            const model =
              agent.model ??
              (yield* rememberedModel(input.sessionID)) ??
              (yield* provider.defaultModel().pipe(Effect.orElseSucceed(() => ImageTurn.NO_MODEL)))
            const userMsg: SessionV1.User = {
              id: input.messageID ?? MessageID.ascending(),
              sessionID: input.sessionID,
              time: { created: Date.now() },
              role: "user",
              agent: agent.name,
              model: { providerID: model.providerID, modelID: model.modelID },
            }
            yield* sessions.updateMessage(userMsg)
            yield* sessions.updatePart({
              type: "text",
              id: PartID.ascending(),
              messageID: userMsg.id,
              sessionID: input.sessionID,
              text: input.request,
            })
            // The first words of a conversation name it; no model is asked afterwards to do it for a picture.
            const title = titleFromText(input.request)
            if (title && !session.parentID && Session.isDefaultTitle(session.title))
              yield* sessions.setTitle({ sessionID: input.sessionID, title })

            const msg: SessionV1.Assistant = {
              id: MessageID.ascending(),
              sessionID: input.sessionID,
              parentID: userMsg.id,
              mode: agent.name,
              agent: agent.name,
              cost: 0,
              path: { cwd: ctx.directory, root: ctx.worktree },
              time: { created: Date.now() },
              role: "assistant",
              tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
              modelID: model.modelID,
              providerID: model.providerID,
            }
            yield* sessions.updateMessage(msg)
            const part: SessionV1.ToolPart = {
              type: "tool",
              id: PartID.ascending(),
              messageID: msg.id,
              sessionID: input.sessionID,
              tool: ImageTool.id,
              callID: ulid(),
              state: {
                status: "running",
                time: { start: Date.now() },
                input: {
                  request: input.request,
                  format: input.format ?? "square",
                  size: input.size ?? "small",
                  ...(input.model ? { model: input.model } : {}),
                },
              },
            }
            yield* sessions.updatePart(part)
            return { msg, part, directory: ctx.directory }
          }).pipe(Effect.ensuring(markReady))

          const show = (shown: ImageTurn.Shown) =>
            Effect.gen(function* () {
              if (part.state.status !== "running") return
              part.state = {
                status: "running",
                time: part.state.time,
                input: shown.input ?? part.state.input,
                title: shown.title,
                metadata: shown.metadata,
              }
              yield* sessions.updatePart(part)
            })

          const exit = yield* restore(
            ImageTurn.run(
              {
                provider,
                llm,
                question,
                fs: fsys,
                tool: { sessionID: input.sessionID, messageID: msg.id, callID: part.callID },
                directory,
                show,
              },
              input,
            ),
          ).pipe(Effect.exit)

          const failure = Exit.isFailure(exit) ? Cause.squash(exit.cause) : undefined
          const stopped = Exit.isFailure(exit) && Cause.hasInterruptsOnly(exit.cause)
          yield* Effect.uninterruptible(
            Effect.gen(function* () {
              const completed = Date.now()
              msg.time.completed = completed
              yield* sessions.updateMessage(msg)
              if (part.state.status !== "running") return
              const base = { input: part.state.input, time: { start: part.state.time.start, end: completed } }
              part.state = Exit.isSuccess(exit)
                ? {
                    ...base,
                    status: "completed",
                    title: exit.value.title,
                    output: exit.value.output,
                    metadata: exit.value.metadata,
                    attachments: [
                      { ...exit.value.attachment, id: PartID.ascending(), sessionID: input.sessionID, messageID: msg.id },
                    ],
                  }
                : {
                    ...base,
                    status: "error",
                    error: stopped ? "The picture was stopped." : errorMessage(failure),
                    metadata: { ...part.state.metadata, ...(stopped ? { stopped: true } : {}) },
                  }
              yield* sessions.updatePart(part)
            }),
          )

          if (Exit.isFailure(exit) && !stopped && Cause.hasDies(exit.cause)) return yield* Effect.die(failure)
          return { info: msg, parts: [part] }
        }),
      )
    })

    const getModel = Effect.fn("SessionPrompt.getModel")(function* (
      providerID: ProviderV2.ID,
      modelID: ModelV2.ID,
      sessionID: SessionID,
    ) {
      const exit = yield* provider.getModel(providerID, modelID).pipe(Effect.exit)
      if (Exit.isSuccess(exit)) return exit.value
      const err = Cause.squash(exit.cause)
      if (Provider.ModelNotFoundError.isInstance(err)) {
        const hint = err.suggestions?.length ? ` Did you mean: ${err.suggestions.join(", ")}?` : ""
        yield* events.publish(Session.Event.Error, {
          sessionID,
          error: new NamedError.Unknown({
            message: `Model not found: ${err.providerID}/${err.modelID}.${hint}`,
          }).toObject(),
        })
      }
      return yield* Effect.die(err)
    })

    // The model a conversation was using: its own, else the one of its last message that names one (a picture turn
    // without a model that writes names none that counts); `undefined` when there is none.
    const rememberedModel = Effect.fnUntraced(function* (sessionID: SessionID) {
      const current = yield* db
        .select({ model: SessionTable.model })
        .from(SessionTable)
        .where(eq(SessionTable.id, sessionID))
        .get()
        .pipe(Effect.orDie)
      if (current?.model) {
        return {
          providerID: ProviderV2.ID.make(current.model.providerID),
          modelID: ModelV2.ID.make(current.model.id),
          ...(current.model.variant && current.model.variant !== "default" ? { variant: current.model.variant } : {}),
        }
      }
      const match = yield* sessions
        .findMessage(
          sessionID,
          (m) => m.info.role === "user" && !!m.info.model && m.info.model.providerID !== ImageTurn.NO_MODEL.providerID,
        )
        .pipe(Effect.orDie)
      if (Option.isSome(match) && match.value.info.role === "user") return match.value.info.model
      return undefined
    })

    const currentModel = Effect.fnUntraced(function* (sessionID: SessionID) {
      return (yield* rememberedModel(sessionID)) ?? (yield* provider.defaultModel().pipe(Effect.orDie))
    })

    const createUserMessage = Effect.fn("SessionPrompt.createUserMessage")(function* (input: PromptInput) {
      const agentName = input.agent
      const ag = agentName ? yield* agents.get(agentName) : yield* agents.defaultInfo()
      if (!ag) {
        const available = (yield* agents.list()).filter((a) => !a.hidden).map((a) => a.name)
        const hint = available.length ? ` Available agents: ${available.join(", ")}` : ""
        const error = new NamedError.Unknown({ message: `Agent not found: "${agentName}".${hint}` })
        yield* events.publish(Session.Event.Error, { sessionID: input.sessionID, error: error.toObject() })
        throw error
      }

      const model = input.model ?? ag.model ?? (yield* currentModel(input.sessionID))
      const same = ag.model && model.providerID === ag.model.providerID && model.modelID === ag.model.modelID
      const full =
        !input.variant && ag.variant && same
          ? yield* provider
              .getModel(model.providerID, model.modelID)
              .pipe(Effect.catchIf(Provider.ModelNotFoundError.isInstance, () => Effect.succeed(undefined)))
          : undefined
      const variant = input.variant ?? (ag.variant && full?.variants?.[ag.variant] ? ag.variant : undefined)

      Harness.bind(input.sessionID, model.modelID, model.providerID)
      const info: SessionV1.User = {
        id: input.messageID ?? MessageID.ascending(),
        role: "user",
        sessionID: input.sessionID,
        time: { created: Date.now() },
        tools: input.tools,
        agent: ag.name,
        model: {
          providerID: model.providerID,
          modelID: model.modelID,
          variant,
        },
        system: input.system,
        format: input.format,
      }

      const current = yield* sessions.get(input.sessionID).pipe(Effect.orDie)
      if (
        current.agent !== info.agent ||
        current.model?.providerID !== info.model.providerID ||
        current.model?.id !== info.model.modelID ||
        (current.model?.variant === "default" ? undefined : current.model?.variant) !== info.model.variant
      ) {
        yield* sessions.setAgentModel({
          sessionID: input.sessionID,
          agent: info.agent,
          model: {
            id: info.model.modelID,
            providerID: info.model.providerID,
            variant: info.model.variant ?? "default",
          },
          time: info.time.created,
        })
      }

      yield* Effect.addFinalizer(() => instruction.clear(info.id))

      type Draft<T> = T extends SessionV1.Part ? Omit<T, "id"> & { id?: string } : never
      const assign = (part: Draft<SessionV1.Part>): SessionV1.Part => ({
        ...part,
        id: part.id ? PartID.make(part.id) : PartID.ascending(),
      })

      type FileInput = Extract<PromptInput["parts"][number], { type: "file" }>

      const note = (text: string): Draft<SessionV1.Part> => ({
        messageID: info.id,
        sessionID: input.sessionID,
        type: "text",
        synthetic: true,
        text,
      })

      // Copies the attachment into <project>/Attachments. An error does not stop the message: the path
      // is missing and the note to the model says the attachment is not in the project.
      const saveUploaded = (part: FileInput, bytes: Uint8Array) =>
        Effect.gen(function* () {
          const instance = yield* InstanceState.context
          return yield* Effect.tryPromise(() => saveAttachment(instance.directory, part.filename, bytes)).pipe(
            Effect.catch((error) =>
              Effect.logWarning("attachment not saved", { error, filename: part.filename }).pipe(Effect.as(undefined)),
            ),
          )
        })

      // mango-code: a `commands` harness shows a picture to its model as the answer of `read`, the form such a model is
      // trained on: the person's message names the file instead of carrying it (the chat still shows it).
      const commands = Harness.forModel(info.model.modelID, info.model.providerID).kind === "commands"
      const project = (yield* InstanceState.context).directory
      const named = (file: string) => {
        const inside = path.relative(project, file)
        return inside.startsWith("..") || path.isAbsolute(inside) ? file : inside.replaceAll("\\", "/")
      }
      const answering = yield* provider.getModel(info.model.providerID, info.model.modelID).pipe(Effect.option)
      const sees = Option.isSome(answering) && answering.value.capabilities.input.image
      // `read` knows a picture by its extension
      const opens = (file: string) => commands && sees && /\.(png|jpe?g|gif|webp)$/i.test(file)
      const pictureNote = (file: string): Draft<SessionV1.Part> => ({
        messageID: info.id,
        sessionID: input.sessionID,
        type: "text",
        synthetic: true,
        text: `Attached picture: ${named(file)}. Look at it with \`read\` before you answer.`,
        metadata: { picture: true },
      })

      // the `read` of a `commands` harness takes `from` and `lines`, and opens no Office file
      const rest = (saved: string | undefined) => {
        if (!saved || (commands && /\.(docx|xlsx|pptx)$/i.test(saved))) return "The rest is not available."
        return commands
          ? `For the rest, read the file ${named(saved)} with \`read\`, in blocks (from and lines).`
          : `For the rest, read the file ${saved} with read, in blocks (offset and limit).`
      }
      const truncateDocument = (text: string, saved: string | undefined) =>
        `${text.slice(0, MAX_DOCUMENT_CHARS)}\n\n[... text cut: ${MAX_DOCUMENT_CHARS} characters out of ${text.length}. ${rest(saved)}]`

      // Binary attachments (documents, images, other): saved in the project and, if it is a document,
      // converted to text for a model that cannot read files.
      const importAttachment = (part: FileInput) =>
        Effect.gen(function* () {
          const bytes = decodeDataUrlBytes(part.url)
          const saved = yield* saveUploaded(part, bytes)
          const name = part.filename ?? "file"
          const where = saved ? `saved in ${saved}` : "not saved in the project"
          const kind = documentKind(part.filename, part.mime)
          const keep = { ...part, messageID: info.id, sessionID: input.sessionID } satisfies Draft<SessionV1.Part>

          if (kind === "pdf" && Option.isSome(answering) && answering.value.capabilities.input.pdf) {
            return [note(`Attachment «${name}» (${where}).`), keep]
          }
          if (kind) {
            if (bytes.length > MAX_ATTACHMENT_CONVERT_BYTES) {
              return [note(`Attachment «${name}» (${where}): too big to be read here.`), keep]
            }
            // the reader's own error, whose sentence (a scan, a damaged file) the model passes on
            const text = yield* Effect.tryPromise({ try: () => documentToText(kind, bytes), catch: (error) => error }).pipe(Effect.exit)
            if (Exit.isFailure(text)) {
              const reason = Cause.squash(text.cause)
              yield* Effect.logWarning("attachment not converted", { error: reason, filename: part.filename })
              const why = reason instanceof Error ? reason.message : String(reason)
              return [note(`Attachment «${name}» (${where}): I could not read it (${why}).`), keep]
            }
            const long = text.value.length > MAX_DOCUMENT_CHARS
            return [
              note(
                `Attachment «${name}» (${where}). Content:\n\n${long ? truncateDocument(text.value, saved) : text.value}`,
              ),
              keep,
            ]
          }
          if (part.mime.startsWith("image/") && !sees) {
            return [
              note(`Attachment «${name}» (${where}). It is an image and you cannot see it: if needed, use the file.`),
              keep,
            ]
          }
          if (part.mime.startsWith("image/") && saved && opens(saved)) return [pictureNote(saved), keep]
          if (part.mime.startsWith("image/") || part.mime === "application/pdf")
            return [note(`Attachment «${name}» (${where}).`), keep]
          return [note(`Attachment «${name}» (${where}). Format not directly readable.`), keep]
        })

      const resolvePart: (part: PromptInput["parts"][number]) => Effect.Effect<Draft<SessionV1.Part>[]> = Effect.fn(
        "SessionPrompt.resolveUserPart",
      )(function* (part) {
        if (part.type === "file") {
          if (part.source?.type === "resource") {
            const { clientName, uri } = part.source
            yield* Effect.logInfo("mcp resource", { clientName, uri, mime: part.mime })
            const pieces: Draft<SessionV1.Part>[] = [
              {
                messageID: info.id,
                sessionID: input.sessionID,
                type: "text",
                synthetic: true,
                text: `Reading MCP resource: ${part.filename} (${uri})`,
              },
            ]
            const exit = yield* mcp.readResource(clientName, uri).pipe(Effect.exit)
            if (Exit.isSuccess(exit)) {
              const content = exit.value
              if (!content) throw new Error(`Resource not found: ${clientName}/${uri}`)
              const items = Array.isArray(content.contents) ? content.contents : [content.contents]
              for (const c of items) {
                if (!c || typeof c !== "object") continue
                if ("text" in c && typeof c.text === "string" && c.text) {
                  pieces.push({
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: c.text,
                  })
                } else if ("blob" in c && typeof c.blob === "string" && c.blob) {
                  const mime = "mimeType" in c && typeof c.mimeType === "string" ? c.mimeType : part.mime
                  const filename = "uri" in c && typeof c.uri === "string" ? c.uri : part.filename
                  const size = mcpResourceBase64Size(c.blob)
                  if (!SUPPORTED_MCP_RESOURCE_ATTACHMENT_MIMES.has(mime)) {
                    pieces.push({
                      messageID: info.id,
                      sessionID: input.sessionID,
                      type: "text",
                      synthetic: true,
                      text: `[Binary MCP resource omitted: ${filename ?? uri} (${mime}, ${formatMcpResourceBytes(size)}) is not a supported attachment type]`,
                    })
                    continue
                  }
                  if (size > MAX_MCP_RESOURCE_BLOB_BYTES) {
                    pieces.push({
                      messageID: info.id,
                      sessionID: input.sessionID,
                      type: "text",
                      synthetic: true,
                      text: `[Binary MCP resource omitted: ${filename ?? uri} (${mime}, ${formatMcpResourceBytes(size)}) exceeds ${formatMcpResourceBytes(MAX_MCP_RESOURCE_BLOB_BYTES)}]`,
                    })
                    continue
                  }
                  pieces.push({
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: `[Binary MCP resource attached: ${filename ?? uri} (${mime})]`,
                  })
                  pieces.push({
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "file",
                    mime,
                    filename,
                    url: `data:${mime};base64,${c.blob}`,
                  })
                }
              }
            } else {
              const error = Cause.squash(exit.cause)
              yield* Effect.logError("failed to read MCP resource", { error, clientName, uri })
              const message = error instanceof Error ? error.message : String(error)
              pieces.push({
                messageID: info.id,
                sessionID: input.sessionID,
                type: "text",
                synthetic: true,
                text: `Failed to read MCP resource ${part.filename}: ${message}`,
              })
            }
            return pieces
          }
          const url = new URL(part.url)
          switch (url.protocol) {
            case "data:":
              if (part.mime === "text/plain") {
                const text = decodeDataUrl(part.url)
                const long = text.length > MAX_DOCUMENT_CHARS
                const saved = long ? yield* saveUploaded(part, Buffer.from(text)) : undefined
                const pieces: Draft<SessionV1.Part>[] = [
                  {
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: `Called the Read tool with the following input: ${JSON.stringify({ filePath: saved ?? part.filename })}`,
                  },
                  {
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: long ? truncateDocument(text, saved) : text,
                  },
                  { ...part, messageID: info.id, sessionID: input.sessionID },
                ]
                return pieces
              }
              return yield* importAttachment(part)
            case "file:": {
              yield* Effect.logInfo("file", { mime: part.mime })
              const filepath = fileURLToPath(part.url)
              const mime = (yield* fsys.isDir(filepath)) ? "application/x-directory" : part.mime

              const { read } = yield* registry.named()
              const execRead = (args: Parameters<typeof read.execute>[0], extra?: Tool.Context["extra"]) => {
                const controller = new AbortController()
                return read
                  .execute(args, {
                    sessionID: input.sessionID,
                    abort: controller.signal,
                    agent: input.agent!,
                    messageID: info.id,
                    extra: { bypassCwdCheck: true, ...extra },
                    messages: [],
                    metadata: () => Effect.void,
                    ask: () => Effect.void,
                  })
                  .pipe(Effect.onInterrupt(() => Effect.sync(() => controller.abort())))
              }

              if (mime === "text/plain") {
                let offset: number | undefined
                let limit: number | undefined
                const range = { start: url.searchParams.get("start"), end: url.searchParams.get("end") }
                if (range.start != null) {
                  const start = parseInt(range.start)
                  const end = range.end ? parseInt(range.end) : undefined
                  offset = Math.max(start, 1)
                  if (end) limit = end - (offset - 1)
                }
                const args = { filePath: filepath, offset, limit }
                const pieces: Draft<SessionV1.Part>[] = [
                  {
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: `Called the Read tool with the following input: ${JSON.stringify(args)}`,
                  },
                ]
                const exit = yield* provider.getModel(info.model.providerID, info.model.modelID).pipe(
                  Effect.flatMap((mdl) => execRead(args, { model: mdl })),
                  Effect.exit,
                )
                if (Exit.isSuccess(exit)) {
                  const result = exit.value
                  pieces.push({
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: result.output,
                  })
                  if (opens(filepath) && result.attachments?.some((a) => a.mime.startsWith("image/"))) {
                    return [
                      pictureNote(filepath),
                      ...result.attachments.map((a) => ({
                        ...a,
                        synthetic: true,
                        filename: a.filename ?? part.filename,
                        messageID: info.id,
                        sessionID: input.sessionID,
                      })),
                    ]
                  }
                  if (result.attachments?.length) {
                    pieces.push(
                      ...result.attachments.map((a) => ({
                        ...a,
                        synthetic: true,
                        filename: a.filename ?? part.filename,
                        messageID: info.id,
                        sessionID: input.sessionID,
                      })),
                    )
                  } else {
                    pieces.push({ ...part, mime, messageID: info.id, sessionID: input.sessionID })
                  }
                } else {
                  const error = Cause.squash(exit.cause)
                  yield* Effect.logError("failed to read file", { error, filepath })
                  const message = error instanceof Error ? error.message : String(error)
                  yield* events.publish(Session.Event.Error, {
                    sessionID: input.sessionID,
                    error: new NamedError.Unknown({ message }).toObject(),
                  })
                  pieces.push({
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: `Read tool failed to read ${filepath} with the following error: ${message}`,
                  })
                }
                return pieces
              }

              if (mime === "application/x-directory") {
                const args = { filePath: filepath }
                const exit = yield* execRead(args).pipe(Effect.exit)
                if (Exit.isFailure(exit)) {
                  const error = Cause.squash(exit.cause)
                  yield* Effect.logError("failed to read directory", { error, filepath })
                  const message = error instanceof Error ? error.message : String(error)
                  yield* events.publish(Session.Event.Error, {
                    sessionID: input.sessionID,
                    error: new NamedError.Unknown({ message }).toObject(),
                  })
                  return [
                    {
                      messageID: info.id,
                      sessionID: input.sessionID,
                      type: "text",
                      synthetic: true,
                      text: `Read tool failed to read ${filepath} with the following error: ${message}`,
                    },
                  ]
                }
                return [
                  {
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: `Called the Read tool with the following input: ${JSON.stringify(args)}`,
                  },
                  {
                    messageID: info.id,
                    sessionID: input.sessionID,
                    type: "text",
                    synthetic: true,
                    text: exit.value.output,
                  },
                  { ...part, mime, messageID: info.id, sessionID: input.sessionID },
                ]
              }

              return [
                mime.startsWith("image/") && opens(filepath)
                  ? pictureNote(filepath)
                  : {
                      messageID: info.id,
                      sessionID: input.sessionID,
                      type: "text",
                      synthetic: true,
                      text: `Called the Read tool with the following input: {"filePath":"${filepath}"}`,
                    },
                {
                  id: part.id,
                  messageID: info.id,
                  sessionID: input.sessionID,
                  type: "file",
                  url:
                    `data:${mime};base64,` +
                    Buffer.from(yield* fsys.readFile(filepath).pipe(Effect.catch(Effect.die))).toString("base64"),
                  mime,
                  filename: part.filename!,
                  source: part.source,
                },
              ]
            }
          }
        }

        if (part.type === "agent") {
          const perm = Permission.evaluate("task", part.name, ag.permission)
          const hint = perm.action === "deny" ? " . Invoked by user; guaranteed to exist." : ""
          return [
            { ...part, messageID: info.id, sessionID: input.sessionID },
            {
              messageID: info.id,
              sessionID: input.sessionID,
              type: "text",
              synthetic: true,
              text:
                " Use the above message and context to generate a prompt and call the task tool with subagent: " +
                part.name +
                hint,
            },
          ]
        }

        return [{ ...part, messageID: info.id, sessionID: input.sessionID }]
      })

      // mango-code: the lines that come from what the person attached or pointed at are marked, so that a `commands`
      // harness, which writes the message itself, takes them along
      const fromPerson = (part: PromptInput["parts"][number], pieces: Draft<SessionV1.Part>[]) => {
        if (part.type !== "file" && !(part.type === "text" && part.metadata?.opencodeComment)) return pieces
        return pieces.map((piece): Draft<SessionV1.Part> => {
          if (piece.type !== "text" || !piece.synthetic) return piece
          // such a harness has no tool of that name: the line gives the attachment's name instead
          const text =
            commands && part.type === "file" && piece.text.startsWith("Called the Read tool")
              ? `Attachment «${part.filename ?? "file"}»:`
              : piece.text
          return { ...piece, text, metadata: { ...piece.metadata, attachment: true } }
        })
      }

      const resolvedParts = yield* Effect.forEach(
        input.parts,
        (part) => resolvePart(part).pipe(Effect.map((pieces) => fromPerson(part, pieces))),
        { concurrency: "unbounded" },
      ).pipe(Effect.map((x) => x.flat().map(assign)))

      yield* plugin.trigger(
        "chat.message",
        {
          sessionID: input.sessionID,
          agent: input.agent,
          model: input.model,
          messageID: input.messageID,
          variant: input.variant,
        },
        { message: info, parts: resolvedParts },
      )

      const parts = yield* Effect.forEach(resolvedParts, (part) =>
        part.type === "file" && part.mime.startsWith("image/")
          ? image.normalize(part).pipe(
              Effect.catchIf(
                (error) => error instanceof Image.ResizerUnavailableError,
                () => Effect.succeed(part),
              ),
            )
          : Effect.succeed(part),
      )

      const parsed = decodeMessageInfo(info, { errors: "all", propertyOrder: "original" })
      if (Exit.isFailure(parsed)) {
        yield* Effect.logError("invalid user message before save", {
          sessionID: input.sessionID,
          messageID: info.id,
          agent: info.agent,
          model: info.model,
          cause: Cause.pretty(parsed.cause),
        })
      }
      for (const [index, part] of parts.entries()) {
        const p = decodeMessagePart(part, { errors: "all", propertyOrder: "original" })
        if (Exit.isSuccess(p)) continue
        yield* Effect.logError("invalid user part before save", {
          sessionID: input.sessionID,
          messageID: info.id,
          partID: part.id,
          partType: part.type,
          index,
          cause: Cause.pretty(p.cause),
          part,
        })
      }

      yield* sessions.updateMessage(info)
      for (const part of parts) yield* sessions.updatePart(part)

      return { info, parts }
    }, Effect.scoped)

    const prompt: (input: PromptInput) => Effect.Effect<SessionV1.WithParts, Image.Error> = Effect.fn(
      "SessionPrompt.prompt",
    )(function* (input: PromptInput) {
      const { session, message } = yield* storingOf(input.sessionID).withPermits(1)(
        Effect.gen(function* () {
          const session = yield* sessions.get(input.sessionID).pipe(Effect.orDie)
          yield* revert.cleanup(session)
          const message = yield* createUserMessage(input)
          yield* sessions.touch(input.sessionID)
          return { session, message }
        }),
      )

      const permissions: PermissionV1.Rule[] = []
      for (const [t, enabled] of Object.entries(input.tools ?? {})) {
        permissions.push({ permission: t, action: enabled ? "allow" : "deny", pattern: "*" })
      }
      if (permissions.length > 0) {
        session.permission = permissions
        yield* sessions.setPermission({ sessionID: session.id, permission: permissions })
      }

      if (input.noReply === true) return message
      return yield* loop({ sessionID: input.sessionID })
    })

    const lastAssistant = Effect.fnUntraced(function* (sessionID: SessionID) {
      const match = yield* sessions.findMessage(sessionID, (m) => m.info.role !== "user").pipe(Effect.orDie)
      if (Option.isSome(match)) return match.value
      const msgs = yield* sessions.messages({ sessionID, limit: 1 }).pipe(Effect.orDie)
      if (msgs.length > 0) return msgs[0]
      throw new Error("Impossible")
    })

    // The tools of a request to the model: the conversation loop and the list of the prompt items both use them, so
    // they are always the same.
    const resolveToolsAll = (input: Parameters<typeof SessionTools.resolve>[0]) =>
      SessionTools.resolve(input).pipe(
        Effect.provideService(Plugin.Service, plugin),
        Effect.provideService(Permission.Service, permission),
        Effect.provideService(ToolRegistry.Service, registry),
        Effect.provideService(MCP.Service, mcp),
        Effect.provideService(Truncate.Service, truncate),
        Effect.provideService(RuntimeFlags.Service, flags),
      )

    // mango-code: for each tool of an MCP server, the name of the server (the tool is called `<server>_<tool>`).
    const serverOfTools = Effect.fn("SessionPrompt.serverOfTools")(function* () {
      const [clients, tools] = yield* Effect.all([mcp.clients(), mcp.tools()])
      const server = new Map<string, string>()
      for (const [key, tool] of Object.entries(tools)) {
        const name = Object.entries(clients).find(([, client]) => client === tool.client)?.[0]
        if (name) server.set(key, name)
      }
      return server
    })

    // mango-code: the tools that the settings leave on (see settings.ts). They are read again at every request.
    const resolveTools = (input: Parameters<typeof SessionTools.resolve>[0]) =>
      Effect.gen(function* () {
        const [all, server, directory] = yield* Effect.all([
          resolveToolsAll(input),
          serverOfTools(),
          InstanceState.directory,
        ])
        const valid = PromptSettings.load(directory, Harness.forModel(input.model.id, input.model.providerID).id)
        return Object.fromEntries(
          Object.entries(all).filter(([key]) => {
            const mcpServer = server.get(key)
            return mcpServer ? PromptSettings.enabled(valid, "mcp", mcpServer) : PromptSettings.enabled(valid, "tools", key)
          }),
        )
      })

    // mango-code: whether a skill is the user's own. The ones built into the agent belong to the default harness: a
    // `commands` harness lists only the user's.
    const usersSkill = (location: string) => location !== Skill.BUILT_IN

    // mango-code: the harness of a conversation whose model uses a `commands` harness, opened when its first request needs it
    const commandsEntry = Effect.fn("SessionPrompt.commandsEntry")(function* (input: {
      sessionID: SessionID
      agent: Agent.Info
      tools: Record<string, AITool>
      /** The model sees pictures. */
      vision: boolean
    }) {
      const directory = yield* InstanceState.directory
      const run = yield* EffectBridge.make()
      const own = Object.entries(yield* mcpToolsOf(input.tools)).map(([name, item]) => ({
        name,
        description: item.description ?? "",
        answers: "",
      }))
      // the switches of the settings page are read when the conversation starts: its harness keeps them to its end
      const defined = Harness.ofSession(input.sessionID)
      const settings = PromptSettings.load(directory, defined.id)
      const switched = Harness.withSwitches(defined, (hook) => PromptSettings.chosen(settings, "hooks", hook))
      return yield* Effect.promise(() =>
        CommandsHarness.entryFor(input.sessionID, switched, async (running) => ({
          project: directory,
          tools: own,
          // `write` runs outside the effect so that its own rejection (no room, no right) reaches the harness as it is.
          backup: async (whole, write) => {
            const kept = await run.promise(backups.keep(whole))
            await write()
            running.backup = await run.promise(backups.record(whole, kept))
          },
          callTool: (name, args) =>
            run.promise(
              Effect.gen(function* () {
                const client = (yield* mcp.clients())[WEB_SEARCH_SERVER]
                if (!client) return yield* Effect.fail(new Error("The web search is not connected."))
                return yield* Effect.promise(() => client.callTool({ name, arguments: args }))
              }),
            ),
          // the user's own skills, as the agent lists them today
          skills: await run.promise(
            Effect.gen(function* () {
              const valid = PromptSettings.load(directory, Harness.ofSession(input.sessionID).id)
              const listed = (yield* skill.listing(input.sessionID, input.agent)).filter(
                (item) =>
                  item.description !== undefined &&
                  usersSkill(item.location) &&
                  PromptSettings.enabled(valid, "skills", item.name),
              )
              return yield* Effect.forEach(listed, (item) =>
                skill.get(item.name).pipe(
                  Effect.map((info) => ({
                    name: item.name,
                    description: item.description ?? "",
                    body: info?.content.trim() ?? "",
                  })),
                ),
              )
            }),
          ),
          user: (text, options) =>
            run.promise(
              question
                .ask({
                  sessionID: input.sessionID,
                  questions: [
                    {
                      question: text,
                      header: tr("Domanda", "Question"),
                      options: options.map((label) => ({ label, description: "" })),
                    },
                  ],
                  tool: running.current,
                })
                .pipe(
                  Effect.map((answers) => (answers[0]?.length ? answers[0].join(", ") : "Unanswered")),
                  Effect.catch(() => Effect.succeed("Unanswered")),
                ),
            ),
        }), {
          skills: Object.keys(switched.skills ?? {}).filter((name) => !PromptSettings.enabled(settings, "skills", name)),
          instructions: !PromptSettings.enabled(settings, "instructions", "CLAUDE.md"),
        }, input.vision),
      )
    })

    // mango-code: the tools of the `commands` harness, then the user's own; they run in the processor's message
    const commandsTools = Effect.fn("SessionPrompt.commandsTools")(function* (input: {
      entry: CommandsHarness.Entry
      processor: SessionProcessor.Handle
      resolved: Record<string, AITool>
    }) {
      // a tool switched off on the settings page is not sent, from the next request
      const settings = PromptSettings.load(yield* InstanceState.directory, input.entry.id)
      return CommandsHarness.tools(input.entry, {
        enabled: (name) => PromptSettings.enabled(settings, "tools", name),
        sessionID: input.processor.message.sessionID,
        messageID: input.processor.message.id,
        own: yield* mcpToolsOf(input.resolved),
      })
    })

    // mango-code: of the tools of a request, the ones of the user's own MCP servers: not those the app brings
    const mcpToolsOf = Effect.fn("SessionPrompt.mcpToolsOf")(function* (all: Record<string, AITool>) {
      const server = yield* serverOfTools()
      return Object.fromEntries(
        Object.entries(all).filter(([name]) => {
          const of = server.get(name)
          return of !== undefined && !APP_MCP_SERVERS.has(of)
        }),
      )
    })

    const systemPrompt = Effect.fn("SessionPrompt.systemPrompt")(function* (
      agent: Agent.Info,
      session: Pick<Session.Info, "id" | "permission">,
      model: Provider.Model,
    ) {
      const directory = yield* InstanceState.directory
      const valid = PromptSettings.load(directory, Harness.forModel(model.id, model.providerID).id)
      const enabled = (kind: PromptSettings.Kind) => (name: string) => PromptSettings.enabled(valid, kind, name)
      const [skills, env, instructions, mcpInstructions] = yield* Effect.all([
        sys.skills(agent, session.id, enabled("skills")),
        sys.environment(model),
        instruction.system().pipe(Effect.orDie),
        sys.mcp(agent, session.permission, enabled("mcp")),
      ])
      // The working folder and the date go apart: the request puts them last (`LLMRequestPrep.prepare`).
      return {
        system: [
          ...instructions.filter((text) => {
            const file = PromptSettings.instructionsFile(text)
            return !file || enabled("instructions")(file)
          }),
          ...(mcpInstructions ? [mcpInstructions] : []),
          ...(skills ? [skills] : []),
        ],
        env,
      }
    })

    // mango-code: the request for a summary: the messages of the next request with the instruction as one more message
    // at their end, and the tools only declared, so that a call of the model is not run.
    const summaryRequest = Effect.fn("SessionPrompt.summaryRequest")(function* (input: {
      sessionID: SessionID
      model: Provider.Model
      messages: ModelMessage[]
      tools: Record<string, AITool>
      prior: boolean
    }) {
      const hooked = yield* plugin.trigger(
        "experimental.session.compacting",
        { sessionID: input.sessionID },
        { context: [] as string[], prompt: undefined as string | undefined },
      )
      const texts = Harness.forModel(input.model.id, input.model.providerID).compaction
      const part = {
        type: "text" as const,
        text: [hooked.prompt ?? SessionCompaction.instruction(texts, input.prior), ...hooked.context].join("\n\n"),
      }
      const last = input.messages.at(-1)
      // The instruction is a message of the user, also after the result of a tool: at the end of a result the model reads
      // it as part of the work and calls the next tool. Some chat templates refuse a message of the user after another:
      // there it joins the last one. A template that refuses one after a result fails the request, and the summary is
      // written without the model (`SessionCompaction.complete`).
      const messages = (): ModelMessage[] =>
        last?.role === "user"
          ? [
              ...input.messages.slice(0, -1),
              { ...last, content: [...(typeof last.content === "string" ? [{ type: "text" as const, text: last.content }] : last.content), part] },
            ]
          : [...input.messages, { role: "user" as const, content: [part] }]
      return {
        messages: messages(),
        tools: Object.fromEntries(Object.entries(input.tools).map(([name, item]) => [name, { ...item, execute: undefined }])),
      }
    })

    const runLoop: (sessionID: SessionID) => Effect.Effect<SessionV1.WithParts> = Effect.fn("SessionPrompt.run")(
      function* (sessionID: SessionID) {
        const ctx = yield* InstanceState.context
        let structured: unknown
        let step = 0
        const cuts = { blank: 0, repeat: 0 }
        let resumes = 0
        const session = yield* sessions.get(sessionID).pipe(Effect.orDie)

        // A message of the user's turn that the loop writes itself, to tell the model what happened and ask it to go on
        // with what the user asked for the turn (format, tools, system text).
        const wake = Effect.fn("SessionPrompt.wake")(function* (
          lastUser: SessionV1.User,
          text: string,
          metadata?: Record<string, unknown>,
        ) {
          const message = yield* sessions.updateMessage({
            id: MessageID.ascending(),
            role: "user",
            sessionID,
            time: { created: Date.now() },
            agent: lastUser.agent,
            model: lastUser.model,
            tools: lastUser.tools,
            system: lastUser.system,
            format: lastUser.format,
          })
          yield* sessions.updatePart({
            id: PartID.ascending(),
            messageID: message.id,
            sessionID,
            type: "text",
            synthetic: true,
            text,
            ...(metadata ? { metadata } : {}),
            time: { start: Date.now(), end: Date.now() },
          })
        })

        // The answers of the model since the latest summary, none without one. When the first request after a summary
        // does not fit, another summary would not make room: the conversation would go from summary to summary.
        const stepsSinceSummary = (messages: SessionV1.WithParts[]) => {
          const at = messages.findLastIndex(isSummary)
          return at < 0 ? undefined : messages.slice(at + 1).filter((item) => item.info.role === "assistant").length
        }
        const tooSmall = Effect.fn("SessionPrompt.tooSmall")(function* (message: SessionV1.Assistant) {
          message.error = new SessionV1.ContextOverflowError({
            message: "The context is too small for this conversation: even after a summary the next step fills it",
          }).toObject()
          yield* sessions.updateMessage(message)
          yield* events.publish(Session.Event.Error, { sessionID, error: message.error })
        })

        const answerOf = Effect.fn("SessionPrompt.answerOf")(function* (
          lastUser: SessionV1.User,
          model: Provider.Model,
          agent: string,
          mode: string,
          summary: boolean,
        ) {
          const window = windowOf(model)
          const message: SessionV1.Assistant = {
            id: MessageID.ascending(),
            parentID: lastUser.id,
            role: "assistant",
            mode,
            agent,
            variant: lastUser.model.variant,
            ...(summary ? { summary: true } : {}),
            path: { cwd: ctx.directory, root: ctx.worktree },
            cost: 0,
            tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            modelID: model.id,
            providerID: model.providerID,
            ...(window ? { context: window } : {}),
            time: { created: Date.now() },
            sessionID,
          }
          yield* sessions.updateMessage(message)
          return message
        })

        // The last message of the user does not fit the context of the model, whatever a summary removes: the turn ends
        // with the sizes, as it is, and the user is told it is this message that is too long (no summary is made of nothing).
        const tooLong = Effect.fn("SessionPrompt.tooLong")(function* (
          message: SessionV1.Assistant,
          size: { tokens: number; context: number },
        ) {
          message.error = new SessionV1.ContextOverflowError({
            message: `The message is too long for the context of the model: ${size.tokens} tokens against ${size.context}`,
            ...size,
          }).toObject()
          message.finish = "error"
          message.time.completed ??= Date.now()
          yield* sessions.updateMessage(message)
          yield* events.publish(Session.Event.Error, { sessionID, error: message.error })
        })

        while (true) {
          yield* status.set(sessionID, { type: "busy" })
          yield* Effect.logInfo("loop", { "session.id": sessionID, step })

          let msgs = yield* MessageV2.filterCompactedEffect(sessionID).pipe(
            Effect.provideService(Database.Service, database),
          )

          const { user: lastUser, assistant: lastAssistant, finished: lastFinished, tasks } = MessageV2.latest(msgs)

          if (!lastUser) throw new Error("No user message found in stream. This should never happen.")

          const lastAssistantMsg = msgs.findLast(
            (msg) => msg.info.role === "assistant" && msg.info.id === lastAssistant?.id,
          )
          // Some providers return "stop" even when the assistant message contains
          // tool calls. Keep the loop running so tool results can be sent back to
          // the model, but ignore cleanup-marked interrupted orphans.
          const hasToolCalls =
            lastAssistantMsg?.parts.some(
              (part) => part.type === "tool" && !part.metadata?.providerExecuted && !isOrphanedInterruptedTool(part),
            ) ?? false

          if (
            lastAssistant?.finish &&
            !["tool-calls", "unknown"].includes(lastAssistant.finish) &&
            !hasToolCalls &&
            lastAssistant.parentID === lastUser.id
          ) {
            const orphan = lastAssistantMsg?.parts.find(
              (part): part is SessionV1.ToolPart => part.type === "tool" && isOrphanedInterruptedTool(part),
            )
            if (orphan) {
              yield* Effect.logWarning("loop exit with orphaned interrupted tool", {
                "session.id": sessionID,
                messageID: lastAssistant.id,
                tool: orphan.tool,
                callID: orphan.callID,
              })
            }
            if (lastAssistant.finish === "length" && !lastAssistant.error && resumes < LENGTH_RESUMES) {
              resumes++
              yield* wake(lastUser, LENGTH_WAKE, { resume: "length" })
              continue
            }
            yield* Effect.logInfo("exiting loop", { "session.id": sessionID })
            break
          }

          step++
          if (step === 1)
            yield* title({
              session,
              modelID: lastUser.model.modelID,
              providerID: lastUser.model.providerID,
              history: msgs,
            }).pipe(Effect.ignore, Effect.forkIn(scope))

          const model = yield* getModel(lastUser.model.providerID, lastUser.model.modelID, sessionID)
          // mango-code: the model's harness brings its own prompt, tools and messages
          const harness = Harness.forModel(model.id, model.providerID)
          const commandsKind = harness.kind === "commands"
          const summaryInstruction = SessionCompaction.instruction(harness.compaction, msgs.some(isSummary))
          const task = tasks.pop()

          if (task?.type === "subtask") {
            yield* handleSubtask({ task, model, lastUser, sessionID, session, msgs })
            continue
          }

          // The request for a summary is the next request of the conversation, with one message more at its end: it is
          // made in the turn below, with the same system prompt, tools and messages, so the engine reads only that message.
          const compacting = task?.type === "compaction"

          // The first request after a summary is the one that has just been measured: another summary would not make room
          // for it, unless the context of the model was lowered since (the summary before was made for a larger one).
          const window = windowOf(model)
          const lowered = !!lastFinished?.context && window > 0 && window < lastFinished.context
          const canSummarize = !((stepsSinceSummary(msgs) ?? Infinity) <= 1 && !lowered)

          // The message of the user alone, with nothing of the conversation before it, does not fit: no summary can help.
          if (!compacting) {
            const alone = yield* compaction.tooLong({ messages: msgs, model })
            if (alone) {
              yield* tooLong(yield* answerOf(lastUser, model, lastUser.agent, lastUser.agent, false), alone)
              break
            }
          }

          // Results of one step larger than what is left of the context: a summary makes room for them when it can be
          // made, otherwise (and when it is not enough) they are cut to fit first (and the step is read again from the
          // database).
          if (
            !compacting &&
            lastFinished &&
            lastFinished.summary !== true &&
            (yield* compaction.fitResults({
              messages: msgs,
              last: lastFinished,
              model,
              instruction: summaryInstruction,
              texts: harness.compaction,
              canSummarize,
            }))
          )
            continue

          // The request of the last step filled the context, or the results that came after it leave no room: a summary,
          // unless the first request after a summary is the one that does not fit.
          const full =
            !compacting && lastFinished && lastFinished.summary !== true
              ? yield* compaction.isOverflow({ tokens: lastFinished.tokens, model })
              : false
          if (
            !compacting &&
            lastFinished &&
            lastFinished.summary !== true &&
            (full ||
              (yield* compaction.noRoom({
                messages: msgs,
                last: lastFinished,
                model,
                instruction: summaryInstruction,
              })))
          ) {
            if (!canSummarize) {
              yield* tooSmall(lastFinished)
              break
            }
            yield* compaction.create({
              sessionID,
              agent: lastUser.agent,
              model: lastUser.model,
              auto: true,
              ...(lowered ? { loweredTo: window } : {}),
            })
            continue
          }

          const agent = yield* agents.get(lastUser.agent)
          if (!agent) {
            const available = (yield* agents.list()).filter((a) => !a.hidden).map((a) => a.name)
            const hint = available.length ? ` Available agents: ${available.join(", ")}` : ""
            const error = new NamedError.Unknown({ message: `Agent not found: "${lastUser.agent}".${hint}` })
            yield* events.publish(Session.Event.Error, { sessionID, error: error.toObject() })
            throw error
          }
          // the request that asks for a summary is not one of the messages the model reads
          if (compacting) msgs = msgs.filter((item) => item.info.id !== lastUser.id)
          // mango-code: the skills put on disk since the conversation began are announced once, in the user's message:
          // the list in the system prompt stays as it was, so the engine keeps its cache of it.
          if (step === 1 && !compacting && !commandsKind && !Permission.disabled(["skill"], agent.permission).has("skill")) {
            const valid = PromptSettings.load(ctx.directory, harness.id)
            const fresh = (yield* skill.added(sessionID, agent)).filter(
              (item) => item.description !== undefined && PromptSettings.enabled(valid, "skills", item.name),
            )
            if (fresh.length > 0) {
              const part = yield* sessions.updatePart({
                id: PartID.ascending(),
                messageID: lastUser.id,
                sessionID,
                type: "text",
                synthetic: true,
                text: [
                  "Skills added since this conversation began:",
                  Skill.fmt(fresh, { verbose: true }),
                  "Use the skill tool to load one when a task matches its description.",
                ].join("\n"),
              })
              msgs.findLast((item) => item.info.id === lastUser.id)?.parts.push(part)
            }
          }
          if (!commandsKind)
            msgs = yield* SessionReminders.apply({ messages: msgs, agent, session }).pipe(
              Effect.provideService(RuntimeFlags.Service, flags),
              Effect.provideService(FSUtil.Service, fsys),
              Effect.provideService(Session.Service, sessions),
            )

          const msg = yield* answerOf(lastUser, model, agent.name, compacting ? "compaction" : agent.name, compacting)

          const finalizeInterruptedAssistant = Effect.gen(function* () {
            if (msg.time.completed) return
            msg.error ??= MessageV2.abortedError(msg.providerID)
            msg.time.completed = Date.now()
            yield* sessions.updateMessage(msg)
          })

          const handle = yield* processor
            .create({
              assistantMessage: msg,
              sessionID,
              model,
            })
            .pipe(Effect.onInterrupt(() => finalizeInterruptedAssistant))

          const outcome: "break" | "continue" = yield* Effect.gen(function* () {
            const lastUserMsg = msgs.findLast((m) => m.info.role === "user")
            const bypassAgentCheck = lastUserMsg?.parts.some((p) => p.type === "agent") ?? false
            const promptOps = yield* ops()

            Harness.bind(sessionID, model.id, model.providerID)
            const resolved = yield* resolveTools({
              agent,
              session,
              model,
              processor: handle,
              bypassAgentCheck,
              messages: msgs,
              promptOps,
            })
            // mango-code: with a `commands` harness the tools are its own, then the user's own MCP tools
            const entry = commandsKind ? yield* commandsEntry({ sessionID, agent, tools: resolved, vision: model.capabilities.input.image }) : undefined
            const tools = entry ? yield* commandsTools({ entry, processor: handle, resolved }) : resolved

            if (lastUser.format?.type === "json_schema") {
              tools["StructuredOutput"] = createStructuredOutputTool({
                schema: lastUser.format.schema,
                onSuccess(output) {
                  structured = output
                },
              })
            }

            if (step === 1)
              yield* summary.summarize({ sessionID, messageID: lastUser.id }).pipe(Effect.ignore, Effect.forkIn(scope))

            if (!entry) yield* plugin.trigger("experimental.chat.messages.transform", {}, { messages: msgs })

            const [{ system, env }, modelMsgs] = yield* Effect.all([
              entry ? Effect.succeed({ system: [] as string[], env: undefined }) : systemPrompt(agent, session, model),
              MessageV2.toModelMessagesEffect(
                entry ? CommandsHarness.messages(entry, msgs) : msgs,
                model,
                entry ? { mediaInToolResult: true } : undefined,
              ),
            ])
            const format = lastUser.format ?? { type: "text" as const }
            if (format.type === "json_schema") system.push(STRUCTURED_OUTPUT_SYSTEM_PROMPT)
            // mango-code: the instruction goes after the last message, and the tools are only declared: a call is not run
            // the newest results are shortened in this request when they would take the room to reason and write the summary
            const roomy =
              compacting && lastFinished
                ? yield* compaction.forSummary({
                    messages: msgs,
                    last: lastFinished,
                    model,
                    instruction: summaryInstruction,
                  })
                : msgs
            const asked = compacting
              ? yield* summaryRequest({
                  sessionID,
                  model,
                  messages:
                    roomy === msgs
                      ? modelMsgs
                      : yield* MessageV2.toModelMessagesEffect(
                          entry ? CommandsHarness.messages(entry, roomy) : roomy,
                          model,
                          entry ? { mediaInToolResult: true } : undefined,
                        ),
                  tools,
                  prior: msgs.some(isSummary),
                })
              : undefined
            const send = (messages: ModelMessage[], toolset: Record<string, AITool>) =>
              handle.process({
                user: lastUser,
                agent,
                permission: session.permission,
                sessionID,
                parentSessionID: session.parentID,
                system,
                env,
                messages,
                tools: toolset,
                model,
                toolChoice: format.type === "json_schema" && !compacting ? "required" : undefined,
                commands: entry && { system: entry.system, stable: entry.stable, retries: entry.retries },
              })
            let result = yield* send(asked?.messages ?? modelMsgs, asked?.tools ?? tools)

            // The engine found the request for a summary too large: once more, with every result cut short and without
            // pictures, the newest ones not longer than in the request refused. The engine reads it again from the start,
            // but a summary that does not come is worse.
            if (compacting && result === "compact") {
              const shorter = yield* MessageV2.toModelMessagesEffect(entry ? CommandsHarness.messages(entry, roomy) : roomy, model, {
                ...(entry ? { mediaInToolResult: true } : {}),
                stripMedia: true,
                toolOutputMaxChars: SessionCompaction.SHORT_RESULT_CHARS,
              })
              const again = yield* summaryRequest({ sessionID, model, messages: shorter, tools, prior: msgs.some(isSummary) })
              result = yield* send(again.messages, again.tools)
            }

            if (compacting) {
              const done = yield* compaction.complete({
                sessionID,
                parentID: lastUser.id,
                message: handle.message,
                result,
                model,
                texts: harness.compaction,
                project: ctx.directory,
              })
              return done === "stop" ? ("break" as const) : ("continue" as const)
            }

            // mango-code: the first request of a conversation measures the token weight of every prompt item, and so
            // does the first request of one taken up again when this folder has no weights for this model. Not in a
            // sub-agent's conversation: its base prompt and tools are its own, not the ones the settings page shows.
            if (step === 1 && model.providerID === "mango" && !session.parentID && !entry) {
              const first = msgs.filter((m) => m.info.role === "user").length === 1
              if (first || PromptMeasurement.measuredModel(yield* InstanceState.directory, harness.id) !== model.id)
                yield* measurePrompt(agent, session, model).pipe(Effect.forkIn(scope))
              // nothing to measure: what the plugins added to this conversation's messages is not kept
              else PromptMeasurement.takePlugins(session.id)
            }
            // mango-code: a `commands` harness measures its own items, kept apart from the default harness's
            if (step === 1 && model.providerID === "mango" && !session.parentID && entry) {
              const directory = yield* InstanceState.directory
              const first = msgs.filter((m) => m.info.role === "user").length === 1
              if (first || PromptMeasurement.measuredModel(directory, entry.id) !== model.id)
                yield* commandsItems(entry.definition, agent, session, model).pipe(
                  Effect.flatMap((items) => Effect.promise(() => PromptMeasurement.measure(directory, model.id, items, entry.id))),
                  Effect.flatMap(({ errors, unsaved }) =>
                    errors.length || unsaved ? Effect.logWarning("prompt: harness items not all measured", { errors, unsaved }) : Effect.void,
                  ),
                  Effect.catchCause((cause) => Effect.logWarning("prompt: measurement failed", { cause: Cause.pretty(cause) })),
                  Effect.forkIn(scope),
                )
            }

            if (structured !== undefined) {
              handle.message.structured = structured
              handle.message.finish = handle.message.finish ?? "stop"
              yield* sessions.updateMessage(handle.message)
              return "break" as const
            }

            const finished = handle.message.finish && !["tool-calls", "unknown"].includes(handle.message.finish)
            if (finished && !handle.message.error) {
              // Surface any content-filter finish (e.g. Anthropic stop_reason:
              // refusal) as an error. These turns may have produced no visible
              // output at all — previously the session went idle silently — or
              // partial text that was cut off by the provider's filter.
              if (handle.message.finish === "content-filter") {
                handle.message.error = new SessionV1.ContentFilterError({
                  message: "The response was blocked by the provider's content filter",
                }).toObject()
                yield* sessions.updateMessage(handle.message)
                yield* events.publish(Session.Event.Error, { sessionID, error: handle.message.error })
                return "break" as const
              }
              if (format.type === "json_schema") {
                handle.message.error = new SessionV1.StructuredOutputError({
                  message: "Model did not produce structured output",
                  retries: 0,
                }).toObject()
                yield* sessions.updateMessage(handle.message)
                return "break" as const
              }
            }

            // mango-code: a final answer the harness holds back is not the user's: its text goes to the model as the
            // next user message, and the answer stays marked as held
            if (entry && result === "continue" && !handle.message.error && handle.message.finish === "stop") {
              const parts = yield* MessageV2.parts(handle.message.id).pipe(Effect.provideService(Database.Service, database))
              const held = parts.some((part) => part.type === "tool") ? undefined : entry.harness.answer()
              if (held !== undefined) {
                yield* Effect.forEach(
                  parts.filter((part): part is SessionV1.TextPart => part.type === "text"),
                  (part) => sessions.updatePart({ ...part, metadata: { ...part.metadata, harness: { held: true } } }),
                )
                yield* wake(lastUser, held, { harness: { held: true } })
              }
            }

            if (result === "stop") return "break" as const
            if (result === "blank" || result === "repeat") {
              if (++cuts[result] > CUT_RESTARTS) {
                handle.message.finish = "stop"
                yield* sessions.updateMessage(handle.message)
                return "break" as const
              }
              // The model is told what happened and asked to go on: it had a call to make.
              yield* wake(lastUser, CUT_WAKES[result], { resume: result })
            }
            if (result === "compact") {
              const alone = yield* compaction.tooLong({ messages: msgs, model, measured: handle.overflow })
              if (alone) {
                yield* tooLong(handle.message, alone)
                return "break" as const
              }
              if (stepsSinceSummary(msgs) === 0) {
                yield* tooSmall(handle.message)
                return "break" as const
              }
              yield* compaction.create({
                sessionID,
                agent: lastUser.agent,
                model: lastUser.model,
                auto: true,
                ...(lowered ? { loweredTo: window } : {}),
              })
            }
            return "continue" as const
          }).pipe(
            Effect.ensuring(instruction.clear(handle.message.id)),
            Effect.onInterrupt(() => finalizeInterruptedAssistant),
          )
          if (outcome === "break") break
          continue
        }

        yield* compaction.prune({ sessionID }).pipe(Effect.ignore, Effect.forkIn(scope))
        return yield* lastAssistant(sessionID)
      },
    )

    const loop: (input: LoopInput) => Effect.Effect<SessionV1.WithParts> = Effect.fn("SessionPrompt.loop")(function* (
      input: LoopInput,
    ) {
      return yield* state.ensureRunning(input.sessionID, lastAssistant(input.sessionID), runLoop(input.sessionID))
    })

    const shell: (input: ShellInput) => Effect.Effect<SessionV1.WithParts, Session.BusyError> = Effect.fn(
      "SessionPrompt.shell",
    )(function* (input: ShellInput) {
      const ready = yield* Latch.make()
      return yield* state.startShell(input.sessionID, lastAssistant(input.sessionID), shellImpl(input, ready), ready)
    })

    const imageTurn: (input: ImageInput) => Effect.Effect<SessionV1.WithParts, Session.BusyError> = Effect.fn(
      "SessionPrompt.image",
    )(function* (input: ImageInput) {
      const ready = yield* Latch.make()
      return yield* state.startShell(input.sessionID, lastAssistant(input.sessionID), imageImpl(input, ready), ready)
    })

    const command = Effect.fn("SessionPrompt.command")(function* (input: CommandInput) {
      yield* Effect.logInfo("command", {
        "session.id": input.sessionID,
        command: input.command,
        agent: input.agent,
      })
      const cmd = yield* commands.get(input.command)
      if (!cmd) {
        const available = (yield* commands.list()).map((c) => c.name)
        const hint = available.length ? ` Available commands: ${available.join(", ")}` : ""
        const error = new NamedError.Unknown({ message: `Command not found: "${input.command}".${hint}` })
        yield* events.publish(Session.Event.Error, { sessionID: input.sessionID, error: error.toObject() })
        throw error
      }
      const agentName = cmd.agent ?? input.agent

      const raw = input.arguments.match(argsRegex) ?? []
      const args = raw.map((arg) => arg.replace(quoteTrimRegex, ""))
      const templateCommand = yield* Effect.promise(async () => cmd.template)

      const placeholders = templateCommand.match(placeholderRegex) ?? []
      let last = 0
      for (const item of placeholders) {
        const value = Number(item.slice(1))
        if (value > last) last = value
      }

      const withArgs = templateCommand.replaceAll(placeholderRegex, (_, index) => {
        const position = Number(index)
        const argIndex = position - 1
        if (argIndex >= args.length) return ""
        if (position === last) return args.slice(argIndex).join(" ")
        return args[argIndex]
      })
      const usesArgumentsPlaceholder = templateCommand.includes("$ARGUMENTS")
      let template = withArgs.replaceAll("$ARGUMENTS", input.arguments)

      if (placeholders.length === 0 && !usesArgumentsPlaceholder && input.arguments.trim()) {
        template = template + "\n\n" + input.arguments
      }

      const shellMatches = ConfigMarkdown.shell(template)
      if (shellMatches.length > 0) {
        const cfg = yield* config.get()
        const sh = Shell.preferred(cfg.shell)
        const results = yield* Effect.promise(() =>
          Promise.all(
            shellMatches.map(async ([, cmd]) => (await Process.text([cmd], { shell: sh, nothrow: true })).text),
          ),
        )
        let index = 0
        template = template.replace(bashRegex, () => results[index++])
      }
      template = template.trim()

      const taskModel = yield* Effect.gen(function* () {
        if (cmd.model) return Provider.parseModel(cmd.model)
        if (cmd.agent) {
          const cmdAgent = yield* agents.get(cmd.agent)
          if (cmdAgent?.model) return cmdAgent.model
        }
        if (input.model) return Provider.parseModel(input.model)
        return yield* currentModel(input.sessionID)
      })

      yield* getModel(taskModel.providerID, taskModel.modelID, input.sessionID)

      const agent = agentName ? yield* agents.get(agentName) : yield* agents.defaultInfo()
      if (!agent) {
        const available = (yield* agents.list()).filter((a) => !a.hidden).map((a) => a.name)
        const hint = available.length ? ` Available agents: ${available.join(", ")}` : ""
        const error = new NamedError.Unknown({ message: `Agent not found: "${agentName}".${hint}` })
        yield* events.publish(Session.Event.Error, { sessionID: input.sessionID, error: error.toObject() })
        throw error
      }

      const templateParts = yield* resolvePromptParts(template)
      const inputFiles = new Set(
        input.parts?.filter((part) => new URL(part.url).protocol === "file:").map((part) => fileURLToPath(part.url)),
      )
      const uniqueTemplateParts = templateParts.filter(
        (part) => part.type !== "file" || !inputFiles.has(fileURLToPath(part.url)),
      )
      const isSubtask = (agent.mode === "subagent" && cmd.subtask !== false) || cmd.subtask === true
      const parts = isSubtask
        ? [
            {
              type: "subtask" as const,
              agent: agent.name,
              description: cmd.description ?? "",
              command: input.command,
              model: { providerID: taskModel.providerID, modelID: taskModel.modelID },
              prompt: templateParts.find((y) => y.type === "text")?.text ?? "",
            },
          ]
        : [...uniqueTemplateParts, ...(input.parts ?? [])]

      const userAgent = isSubtask ? (input.agent ?? (yield* agents.defaultInfo()).name) : agent.name
      const userModel = isSubtask
        ? input.model
          ? Provider.parseModel(input.model)
          : yield* currentModel(input.sessionID)
        : taskModel

      yield* plugin.trigger(
        "command.execute.before",
        { command: input.command, sessionID: input.sessionID, arguments: input.arguments },
        { parts },
      )

      const result = yield* prompt({
        sessionID: input.sessionID,
        messageID: input.messageID,
        model: userModel,
        agent: userAgent,
        parts,
        variant: input.variant,
      })
      yield* events.publish(Command.Event.Executed, {
        name: input.command,
        sessionID: input.sessionID,
        arguments: input.arguments,
        messageID: result.info.id,
      })
      return result
    })

    // mango-code: a fake conversation to build a request without writing anything (the list of the prompt items): a
    // user message and an assistant that no tool answers.
    const probeContext = (agent: Agent.Info, model: Provider.Model, ctx: { directory: string; worktree: string }) => {
      const sessionID = SessionID.make("ses_mangoprobe")
      const created = Date.now()
      const user: SessionV1.User = {
        id: MessageID.ascending(),
        role: "user",
        sessionID,
        time: { created },
        agent: agent.name,
        model: { providerID: model.providerID, modelID: model.id },
      }
      const msgs: SessionV1.WithParts[] = [
        {
          info: user,
          parts: [{ id: PartID.ascending(), messageID: user.id, sessionID, type: "text", text: "Ready?" }],
        },
      ]
      const processor = {
        message: {
          id: MessageID.ascending(),
          parentID: user.id,
          role: "assistant",
          mode: agent.name,
          agent: agent.name,
          path: { cwd: ctx.directory, root: ctx.worktree },
          cost: 0,
          tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
          modelID: model.id,
          providerID: model.providerID,
          time: { created },
          sessionID,
        } satisfies SessionV1.Assistant,
        updateToolCall: () => Effect.die("prompt probe: no tool runs"),
        completeToolCall: () => Effect.die("prompt probe: no tool runs"),
      }
      return { sessionID, session: { id: sessionID, permission: undefined }, user, msgs, processor }
    }

    // mango-code: the items that a request of this folder can bring into the prompt, on or off, each with the text it
    // carries (see settings.ts and prompt-measurement.ts). `perMessage`: what the plugins added to the user message of
    // the conversation being measured (the reminder); without it, the weight of those plugins is unknown.
    const itemsOf = Effect.fn("SessionPrompt.itemsOf")(function* (
      definition: Harness.Definition,
      agent: Agent.Info,
      session: Pick<Session.Info, "id" | "permission">,
      model: Provider.Model,
      perMessage?: ReadonlyMap<string, string>,
    ) {
      const ctx = yield* InstanceState.context
      const probe = probeContext(agent, model, ctx)
      const requestTools = toolsForRequest({
        tools: yield* resolveToolsAll({
          agent,
          session,
          model,
          processor: probe.processor,
          bypassAgentCheck: false,
          messages: probe.msgs,
          promptOps: yield* ops(),
        }),
        agent,
        permission: session.permission,
        user: probe.user,
      })
      const [env, mcpInstructions, instructionTexts, skills, hooks, status, server] = yield* Effect.all([
        sys.environment(model),
        mcp.instructions(),
        instruction.system().pipe(Effect.orDie),
        skill.available(agent),
        plugin.list(),
        mcp.status(),
        serverOfTools(),
      ])
      const items: PromptMeasurement.Item[] = []

      items.push({
        kind: "base",
        name: "base",
        text: [...(agent.prompt ? [agent.prompt] : [Harness.basePrompt(definition)]), ...env].join("\n"),
      })

      const byServer = new Map<string, string[]>()
      for (const [key, tool] of Object.entries(Harness.describe(definition, requestTools))) {
        // "invalid" is the placeholder that the engine never receives (see llm.ts, activeTools).
        if (key === "invalid") continue
        const parameters = yield* Effect.promise(() => Promise.resolve(asSchema(tool.inputSchema).jsonSchema))
        const text = JSON.stringify({ name: key, description: tool.description, parameters })
        const serverName = server.get(key)
        if (serverName) byServer.set(serverName, [...(byServer.get(serverName) ?? []), text])
        else items.push({ kind: "tools", name: key, text })
      }
      for (const name of Object.keys(status)) {
        const texts = byServer.get(name)
        const instructions = mcpInstructions.find((item) => item.name === name)?.instructions
        items.push({
          kind: "mcp",
          name,
          text: texts && [...texts, ...(instructions ? [instructions] : [])].join("\n"),
        })
      }

      for (const s of skills) {
        // A skill without a description is not in the prompt list: it weighs zero.
        const text =
          s.description === undefined ? "" : Skill.fmt([s], { verbose: true }).split("\n").slice(1, -1).join("\n")
        items.push({ kind: "skills", name: s.name, text })
      }

      // The plugins add to the system prompt (here tried empty, without the settings filter: the weight of what is off
      // is needed too): instructions files are instructions items, the rest is the weight of the plugin.
      const pluginWeights = new Map<string, { system: string[]; message: boolean }>()
      for (const hook of hooks) {
        const name = pluginNameOf(hook)
        if (!name) continue
        const weight = pluginWeights.get(name) ?? { system: [], message: false }
        const draft = { system: [] as string[] }
        yield* Effect.promise(async () =>
          hook["experimental.chat.system.transform"]?.({ sessionID: session.id, model }, draft),
        )
        for (const text of draft.system) {
          if (PromptSettings.instructionsFile(text)) instructionTexts.push(text)
          else weight.system.push(text)
        }
        weight.message ||= !!hook["chat.message"]
        pluginWeights.set(name, weight)
      }

      for (const text of instructionTexts) {
        items.push({ kind: "instructions", name: PromptSettings.instructionsFile(text) ?? "", text })
      }
      for (const [name, weight] of pluginWeights) {
        const message = weight.message ? perMessage?.get(name) : ""
        items.push({
          kind: "plugins",
          name,
          text: message === undefined ? undefined : [...weight.system, message].filter(Boolean).join("\n"),
        })
      }
      return items
    })

    // mango-code: with the first request of a new conversation the tokens of every item are counted and written in the
    // agent log (`opencode.log`, line "prompt measured"). Never an error towards the conversation: an item that cannot
    // be measured stays "not measured".
    const measurePrompt = (agent: Agent.Info, session: Pick<Session.Info, "id" | "permission">, model: Provider.Model) =>
      Effect.gen(function* () {
        const directory = yield* InstanceState.directory
        const definition = Harness.forModel(model.id, model.providerID)
        const items = yield* itemsOf(definition, agent, session, model, PromptMeasurement.takePlugins(session.id))
        const { errors, unsaved } = yield* Effect.promise(() => PromptMeasurement.measure(directory, model.id, items, definition.id))
        const valid = PromptSettings.load(directory, definition.id)
        const rows = items.map((item) => {
          const n = PromptMeasurement.tokens(directory, model.id, item, definition.id)
          const on = item.kind === "base" || PromptSettings.enabled(valid, item.kind as PromptSettings.Kind, item.name)
          return { item: `${item.kind}:${item.name}`, n, on }
        })
        yield* Effect.logInfo("prompt measured", {
          directory,
          model: model.id,
          // what the request really carries: the base and the measured items that are on
          total: rows.reduce((sum, r) => sum + (r.on ? (r.n ?? 0) : 0), 0),
          items: rows.map((r) => `${r.item}=${r.n ?? "unmeasured"}${r.on ? "" : " (off)"}`).join(", "),
        })
        if (errors.length > 0)
          yield* Effect.logWarning("prompt: unmeasured items", { directory, errors: errors.join("; ") })
        if (unsaved) yield* Effect.logWarning("prompt: weights not saved", { directory, reason: unsaved })
        const problem = PromptMeasurement.takeProblem()
        if (problem) yield* Effect.logWarning("prompt: weights not read", { reason: problem })
      }).pipe(
        Effect.catchCause((cause) => Effect.logWarning("prompt: measurement failed", { cause: Cause.pretty(cause) })),
      )

    // mango-code: the items of a `commands` harness, as the settings page lists them and the first request of a
    // conversation measures them: its prompt without the skills and the instructions, each of its tools, the user's own
    // MCP servers, each line of the list of skills, the project's instructions.
    const commandsItems = Effect.fn("SessionPrompt.commandsItems")(function* (
      definition: Harness.Definition,
      agent: Agent.Info,
      session: Pick<Session.Info, "id" | "permission">,
      model: Provider.Model,
    ) {
      const ctx = yield* InstanceState.context
      const probe = probeContext(agent, model, ctx)
      const requestTools = toolsForRequest({
        tools: yield* resolveToolsAll({
          agent,
          session,
          model,
          processor: probe.processor,
          bypassAgentCheck: false,
          messages: probe.msgs,
          promptOps: yield* ops(),
        }),
        agent,
        permission: session.permission,
        user: probe.user,
      })
      const [server, status, listed] = yield* Effect.all([serverOfTools(), mcp.status(), skill.listing(session.id, agent)])
      const whole = versionOf(definition)
      const bare = versionOf(definition, { off: { skills: Object.keys(definition.skills ?? {}), instructions: true } })
      const offline = async () => new Error("not used to list the items")
      // the system prompt as a conversation gets it, with the user's own skills in the list
      const full = openHarness({
        project: ctx.directory,
        version: whole,
        web: { search: offline, open: offline },
        browser: { view: offline, act: offline, back: offline, close: async () => {} },
        user: async () => "",
        backup: () => Promise.reject(new Error("not used to list the items")),
        skills: listed
          .filter((item) => item.description !== undefined && usersSkill(item.location))
          .map((item) => ({ name: item.name, description: item.description ?? "", body: "" })),
      }).system()[0]

      const items: PromptMeasurement.Item[] = [{ kind: "base", name: "base", text: bare.system(ctx.directory) }]
      for (const { function: tool } of whole.declarations(whole.startingTools()))
        items.push({ kind: "tools", name: tool.name, text: JSON.stringify(tool) })
      const byServer = new Map<string, string[]>()
      for (const [key, tool] of Object.entries(requestTools)) {
        const of = server.get(key)
        if (!of || APP_MCP_SERVERS.has(of)) continue
        const parameters = yield* Effect.promise(() => Promise.resolve(asSchema(tool.inputSchema).jsonSchema))
        byServer.set(of, [...(byServer.get(of) ?? []), JSON.stringify({ name: key, description: tool.description, parameters })])
      }
      for (const name of Object.keys(status).filter((name) => !APP_MCP_SERVERS.has(name)))
        items.push({ kind: "mcp", name, text: byServer.get(name)?.join("\n") })
      const marker = `- \`${definition.command} `
      for (const line of full.split("\n").filter((line) => line.startsWith(marker)))
        items.push({ kind: "skills", name: line.slice(marker.length).split("`")[0], text: line })
      const instructions = full.indexOf("\n\nInstructions from: CLAUDE.md\n")
      if (instructions >= 0) items.push({ kind: "instructions", name: "CLAUDE.md", text: full.slice(instructions + 2) })
      return items
    })

    // mango-code: the prompt items for the settings page (see shared/mango-settings.ts), of the harness it shows.
    const pageItems = Effect.fn("SessionPrompt.items")(function* (modelID?: string, harness: string = Harness.DEFAULT) {
      const definition = Harness.definition(harness)
      const of = (agent: Agent.Info, session: Pick<Session.Info, "id" | "permission">, model: Provider.Model) =>
        definition.kind === "commands" ? commandsItems(definition, agent, session, model) : itemsOf(definition, agent, session, model)
      const ctx = yield* InstanceState.context
      const agent = yield* agents.defaultInfo()
      // the page lists the skills on disk now, also those added while the agent runs
      yield* skill.refresh()
      const measured = modelID
        ? yield* provider.getModel(ProviderV2.ID.make("mango"), ModelV2.ID.make(modelID)).pipe(Effect.option)
        : Option.none()
      if (Option.isSome(measured)) {
        const { session } = probeContext(agent, measured.value, ctx)
        return { model: measured.value.id, items: yield* of(agent, session, measured.value) }
      }
      const ref = yield* provider.defaultModel().pipe(
        Effect.map(Option.some),
        Effect.catchTags({
          ProviderNoProvidersError: () => Effect.succeedNone,
          ProviderNoModelsError: () => Effect.succeedNone,
        }),
        Effect.orDie,
      )
      if (Option.isNone(ref)) return { model: null, items: [] }
      const model = yield* provider.getModel(ref.value.providerID, ref.value.modelID).pipe(Effect.orDie)
      const { session } = probeContext(agent, model, ctx)
      return { model: model.id, items: yield* of(agent, session, model) }
    })

    return Service.of({
      cancel,
      takeBack,
      prompt,
      loop,
      shell,
      image: imageTurn,
      command,
      resolvePromptParts,
      items: pageItems,
    })
  }),
)

const ModelRef = Schema.Struct({
  providerID: ProviderV2.ID,
  modelID: ModelV2.ID,
})

export const PromptInput = Schema.Struct({
  sessionID: SessionID,
  messageID: Schema.optional(MessageID),
  model: Schema.optional(ModelRef),
  agent: Schema.optional(Schema.String),
  noReply: Schema.optional(Schema.Boolean),
  tools: Schema.optional(Schema.Record(Schema.String, Schema.Boolean)).annotate({
    description:
      "@deprecated tools and permissions have been merged, you can set permissions on the session itself now",
  }),
  format: Schema.optional(SessionV1.Format),
  system: Schema.optional(Schema.String),
  variant: Schema.optional(Schema.String),
  parts: Schema.Array(
    Schema.Union([
      SessionV1.TextPartInput,
      SessionV1.FilePartInput,
      SessionV1.AgentPartInput,
      SessionV1.SubtaskPartInput,
    ]).annotate({ discriminator: "type" }),
  ),
})
export type PromptInput = Schema.Schema.Type<typeof PromptInput>

export class LoopInput extends Schema.Class<LoopInput>("SessionPrompt.LoopInput")({
  sessionID: SessionID,
}) {}

export const ShellInput = Schema.Struct({
  sessionID: SessionID,
  messageID: Schema.optional(MessageID),
  agent: Schema.String,
  model: Schema.optional(ModelRef),
  command: Schema.String,
})
export type ShellInput = Schema.Schema.Type<typeof ShellInput>

export const ImageInput = Schema.Struct({
  sessionID: SessionID,
  messageID: Schema.optional(MessageID),
  agent: Schema.optional(Schema.String),
  /** The user's own words, in any language. */
  request: Schema.String,
  format: Schema.optional(PictureFormat),
  size: Schema.optional(PictureSize),
  /** Key of the image model; without it the control server's default. */
  model: Schema.optional(Schema.String),
  /** Who rewrites the words into the description: absent, Ling if it is on this computer, else the default model; `false`, nobody. */
  rewrite: Schema.optional(Schema.Union([Schema.Literal(false), ModelRef])),
  /** A description already written: nothing rewrites it. */
  prompt: Schema.optional(Schema.String),
  seed: Schema.optional(Schema.Number),
})
export type ImageInput = Schema.Schema.Type<typeof ImageInput>

export const CommandInput = Schema.Struct({
  messageID: Schema.optional(MessageID),
  sessionID: SessionID,
  agent: Schema.optional(Schema.String),
  model: Schema.optional(Schema.String),
  arguments: Schema.String,
  command: Schema.String,
  variant: Schema.optional(Schema.String),
  // Inlined (no identifier annotation) to keep the original SDK output — the
  // PromptInput call site below references FilePartInput by ref via the
  // Schema export in message-v2.ts.
  parts: Schema.optional(
    Schema.Array(
      Schema.Union([
        Schema.Struct({
          id: Schema.optional(PartID),
          type: Schema.Literal("file"),
          mime: Schema.String,
          filename: Schema.optional(Schema.String),
          url: Schema.String,
          source: Schema.optional(SessionV1.FilePartSource),
        }),
      ]).annotate({ discriminator: "type" }),
    ),
  ),
})
export type CommandInput = Schema.Schema.Type<typeof CommandInput>

/** @internal Exported for testing */
export function createStructuredOutputTool(input: {
  schema: Record<string, any>
  onSuccess: (output: unknown) => void
}): AITool {
  // Remove $schema property if present (not needed for tool input)
  const { $schema: _, ...toolSchema } = input.schema

  return tool({
    description: STRUCTURED_OUTPUT_DESCRIPTION,
    inputSchema: jsonSchema(toolSchema as JSONSchema7),
    async execute(args) {
      // AI SDK validates args against inputSchema before calling execute()
      input.onSuccess(args)
      return {
        output: "Structured output captured successfully.",
        title: "Structured Output",
        metadata: { valid: true },
      }
    },
    toModelOutput({ output }) {
      return {
        type: "text",
        value: output.output,
      }
    },
  })
}
const bashRegex = /!`([^`]+)`/g
// Match [Image N] as single token, quoted strings, or non-space sequences
const argsRegex = /(?:\[Image\s+\d+\]|"[^"]*"|'[^']*'|[^\s"']+)/gi
const placeholderRegex = /\$(\d+)/g
const quoteTrimRegex = /^["']|["']$/g

export const node = LayerNode.make({
  service: Service,
  layer: layer,
  deps: [
    SessionStatus.node,
    Session.node,
    Agent.node,
    Provider.node,
    SessionProcessor.node,
    SessionCompaction.node,
    Plugin.node,
    Command.node,
    Config.node,
    Permission.node,
    FSUtil.node,
    MCP.node,
    ToolRegistry.node,
    Truncate.node,
    Image.node,
    CrossSpawnSpawner.node,
    Instruction.node,
    SessionRunState.node,
    SessionRevert.node,
    SessionSummary.node,
    SystemPrompt.node,
    Skill.node,
    LLM.node,
    EventV2Bridge.node,
    RuntimeFlags.node,
    Database.node,
    Question.node,
    FileBackup.node,
  ],
})

export * as SessionPrompt from "./prompt"
