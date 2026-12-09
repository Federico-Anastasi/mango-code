// How `opencode run` prints a finished tool call: one inline line, or a block with a body.
import path from "path"
import type { ToolPart } from "@opencode-ai/sdk/v2"
import type * as Tool from "@/tool/tool"
import type { ShellTool as BashTool } from "@/tool/shell"
import type { EditTool } from "@/tool/edit"
import type { GlobTool } from "@/tool/glob"
import type { GrepTool } from "@/tool/grep"
import type { InvalidTool } from "@/tool/invalid"
import type { PlanExitTool } from "@/tool/plan"
import type { QuestionTool } from "@/tool/question"
import type { ReadTool } from "@/tool/read"
import type { SkillTool } from "@/tool/skill"
import type { TaskTool } from "@/tool/task"
import type { WebFetchTool } from "@/tool/webfetch"
import { webSearchProviderLabel, type WebSearchTool } from "@/tool/websearch"
import type { WriteTool } from "@/tool/write"
import * as Locale from "@/util/locale"

type Dict = Record<string, unknown>

export type ToolInline = {
  icon: string
  title: string
  description?: string
  mode?: "inline" | "block"
  body?: string
}

type Frame = {
  name: string
  input: Dict
  state: Dict
  status: string
}

type Props<T = Tool.Info> = {
  input: Partial<Tool.InferParameters<T>>
  metadata: Partial<Tool.InferMetadata<T>>
  frame: Frame
}

type Defs = {
  invalid: typeof InvalidTool
  bash: typeof BashTool
  write: typeof WriteTool
  edit: typeof EditTool
  batch: Tool.Info
  task: typeof TaskTool
  todowrite: Tool.Info
  question: typeof QuestionTool
  read: typeof ReadTool
  glob: typeof GlobTool
  grep: typeof GrepTool
  list: Tool.Info
  webfetch: typeof WebFetchTool
  websearch: typeof WebSearchTool
  skill: typeof SkillTool
  plan_exit: typeof PlanExitTool
}

function dict(v: unknown): Dict {
  if (!v || typeof v !== "object" || Array.isArray(v)) return {}
  return { ...v }
}

function text(v: unknown): string {
  return typeof v === "string" ? v : ""
}

function list<T>(v: unknown): T[] {
  return Array.isArray(v) ? v : []
}

function info(data: Dict, skip: string[] = []): string {
  const entries = Object.entries(data).filter(
    ([key, val]) =>
      !skip.includes(key) && (typeof val === "string" || typeof val === "number" || typeof val === "boolean"),
  )
  if (entries.length === 0) return ""
  return `[${entries.map(([key, val]) => `${key}=${String(val)}`).join(", ")}]`
}

function toolPath(input?: string): string {
  if (!input) return ""
  const cwd = process.cwd()
  const abs = path.isAbsolute(input) ? input : path.resolve(cwd, input)
  const rel = path.relative(cwd, abs)
  if (!rel) return "."
  if (!rel.startsWith("..")) return rel.replaceAll("\\", "/")
  return abs.replaceAll("\\", "/")
}

function count(n: number, label: string): string {
  return `${n} ${label}${n === 1 ? "" : "es"}`
}

function finished(p: { frame: Frame }): string | undefined {
  return p.frame.status === "completed" ? text(p.frame.state.output) : undefined
}

function search(label: string, root: string, pattern: string | undefined, matches: number | undefined): ToolInline {
  const suffix = root ? `in ${toolPath(root)}` : ""
  const description = matches === undefined ? suffix : `${suffix}${suffix ? " · " : ""}${count(matches, "match")}`
  return {
    icon: "✱",
    title: `${label} "${pattern ?? ""}"`,
    ...(description && { description }),
  }
}

const RULES: { [K in keyof Defs]: (props: Props<Defs[K]>) => ToolInline } = {
  invalid: (p) => ({
    icon: "✗",
    title: text(p.frame.state.title) || "Invalid Tool",
    mode: "block",
    body: finished(p),
  }),
  bash: (p) => ({
    icon: "$",
    title: p.input.command || "",
    mode: "block",
    body: p.frame.status === "completed" ? text(p.frame.state.output).trim() : undefined,
  }),
  write: (p) => ({ icon: "←", title: `Write ${toolPath(p.input.filePath)}`, mode: "block", body: finished(p) }),
  edit: (p) => ({ icon: "←", title: `Edit ${toolPath(p.input.filePath)}`, mode: "block", body: p.metadata.diff }),
  batch: (p) => {
    const calls = list(dict(p.input).tool_calls).length
    return {
      icon: "#",
      title: text(p.frame.state.title) || (calls > 0 ? `Batch ${calls} tool${calls === 1 ? "" : "s"}` : "Batch"),
      mode: "block",
      body: finished(p),
    }
  },
  task: (p) => {
    const kind = Locale.titlecase(p.input.subagent_type || "unknown")
    const desc = p.input.description
    return {
      icon: p.frame.status === "error" ? "✗" : p.frame.status === "running" ? "•" : "✓",
      title: desc || `${kind} Task`,
      description: desc ? `${kind} Agent` : undefined,
    }
  },
  todowrite: (p) => ({
    icon: "#",
    title: "Todos",
    mode: "block",
    body: list<{ status?: string; content?: string }>(p.frame.input.todos)
      .flatMap((item) => {
        const body = typeof item?.content === "string" ? item.content : ""
        if (!body) return []
        const mark = item.status === "completed" ? "[✓]" : item.status === "in_progress" ? "[•]" : "[ ]"
        return [`${mark} ${body}`]
      })
      .join("\n"),
  }),
  question: (p) => {
    const total = list(p.frame.input.questions).length
    return { icon: "→", title: `Asked ${total} question${total === 1 ? "" : "s"}` }
  },
  read: (p) => {
    const description = info(p.frame.input, ["filePath"]) || undefined
    return { icon: "→", title: `Read ${toolPath(p.input.filePath)}`, ...(description && { description }) }
  },
  glob: (p) => search("Glob", p.input.path ?? "", p.input.pattern, p.metadata.count),
  grep: (p) => search("Grep", p.input.path ?? "", p.input.pattern, p.metadata.matches),
  list: (p) => {
    const dir = text(dict(p.input).path)
    return { icon: "→", title: dir ? `List ${toolPath(dir)}` : "List" }
  },
  webfetch: (p) => ({ icon: "%", title: p.input.url ? `WebFetch ${p.input.url}` : "WebFetch" }),
  websearch: (p) => {
    const title = webSearchProviderLabel(p.metadata.provider)
    return { icon: "◈", title: p.input.query ? `${title} "${p.input.query}"` : title }
  },
  skill: (p) => ({ icon: "→", title: `Skill "${p.input.name ?? ""}"` }),
  plan_exit: (p) => ({
    icon: "→",
    title: text(p.frame.state.title) || "Switching to build agent",
    mode: "block",
    body: finished(p),
  }),
}

export function toolInlineInfo(part: ToolPart): ToolInline {
  const state = dict(part.state)
  const frame: Frame = { name: part.tool, input: dict(state.input), state, status: text(state.status) }
  const fallback = (): ToolInline => ({
    icon: "⚙",
    title: `${frame.name} ${text(state.title) || (Object.keys(frame.input).length > 0 ? JSON.stringify(frame.input) : "Unknown")}`,
  })
  if (!Object.prototype.hasOwnProperty.call(RULES, part.tool)) return fallback()
  const props = {
    input: Object.assign(Object.create(null), frame.input),
    metadata: Object.assign(Object.create(null), "metadata" in part.state ? dict(part.state.metadata) : {}),
    frame,
  }
  try {
    const render: (props: Props) => ToolInline = RULES[part.tool as keyof Defs]
    return render(props)
  } catch {
    return fallback()
  }
}
