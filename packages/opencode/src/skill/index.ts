import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import path from "path"
import { Effect, Layer, Context, Schema } from "effect"
import { NamedError } from "@opencode-ai/core/util/error"
import type { Agent } from "@/agent/agent"
import { EventV2Bridge } from "@/event-v2-bridge"
import { InstanceState } from "@/effect/instance-state"
import { Global } from "@opencode-ai/core/global"
import { SkillPlugin } from "@opencode-ai/core/plugin/skill"
import { Permission } from "@/permission"
import { FSUtil } from "@opencode-ai/core/fs-util"
import { Config } from "@/config/config"
import { FrontmatterError } from "@opencode-ai/core/v1/config/error"
import { ConfigMarkdown } from "@/config/markdown"
import { RuntimeFlags } from "@/effect/runtime-flags"
import { Glob } from "@opencode-ai/core/util/glob"
import { Discovery } from "./discovery"
import { isRecord } from "@/util/record"
import { escapeHtml } from "@/util/html"
import { foldersOf } from "@/server/shared/mango-folders"
import { Harness } from "@/session/harness"

const CLAUDE_EXTERNAL_DIR = ".claude"
const AGENTS_EXTERNAL_DIR = ".agents"
const EXTERNAL_SKILL_PATTERN = "skills/**/SKILL.md"
const OPENCODE_SKILL_PATTERN = "{skill,skills}/**/SKILL.md"
const SKILL_PATTERN = "**/SKILL.md"

// Built-in skill that ships with opencode. The model's intuition for what an
// opencode.json should look like is often wrong, and opencode hard-fails on
// invalid config, so users hit cryptic startup errors. Loading this skill
// when the model is asked to touch opencode's own config files gives it the
// actual schemas instead of guesses.
const CUSTOMIZE_OPENCODE_SKILL_NAME = "customize-opencode"
const CUSTOMIZE_OPENCODE_SKILL_DESCRIPTION =
  "Use ONLY when the user is editing or creating opencode's own configuration: opencode.json, opencode.jsonc, files under .opencode/, or files under ~/.config/opencode/. Also use when creating or fixing opencode agents, subagents, skills, plugins, MCP servers, or permission rules. Do not use for the user's own application code, or for any project that is not configuring opencode itself."
const CUSTOMIZE_OPENCODE_SKILL_BODY = SkillPlugin.CustomizeOpencodeContent

// mango-code: the skills of the default harness are built into the agent (`launcher/harness/mango-harness-1/skills/`):
// a `desc:` line, an empty line, the body. They have no file, so the model is shown no place for them.
export const BUILT_IN = "<built-in>"
const harnessSkills = () =>
  Object.entries(Harness.definition(Harness.DEFAULT).skills ?? {}).map(([name, text]): Info => {
    const [first, ...rest] = text.replace(/\r\n/g, "\n").split("\n\n")
    return { name, description: first.replace(/^desc:\s*/, ""), location: BUILT_IN, content: rest.join("\n\n").trim() }
  })

export const Info = Schema.Struct({
  name: Schema.String,
  description: Schema.optional(Schema.String),
  location: Schema.String,
  content: Schema.String,
})
export type Info = Schema.Schema.Type<typeof Info>

const Issue = Schema.StructWithRest(
  Schema.Struct({
    message: Schema.String,
    path: Schema.Array(Schema.String),
  }),
  [Schema.Record(Schema.String, Schema.Unknown)],
)

function isSkillFrontmatter(data: unknown): data is { name: string; description?: string } {
  return (
    isRecord(data) &&
    typeof data.name === "string" &&
    (data.description === undefined || typeof data.description === "string")
  )
}

export class InvalidError extends Schema.TaggedErrorClass<InvalidError>()("SkillInvalidError", {
  path: Schema.String,
  message: Schema.optional(Schema.String),
  issues: Schema.optional(Schema.Array(Issue)),
}) {}

export class NameMismatchError extends Schema.TaggedErrorClass<NameMismatchError>()("SkillNameMismatchError", {
  path: Schema.String,
  expected: Schema.String,
  actual: Schema.String,
}) {}

export class NotFoundError extends Schema.TaggedErrorClass<NotFoundError>()("Skill.NotFoundError", {
  name: Schema.String,
  available: Schema.Array(Schema.String),
}) {
  override get message() {
    return `Skill "${this.name}" not found. Available skills: ${this.available.join(", ") || "none"}`
  }
}

type State = {
  skills: Record<string, Info>
  dirs: Set<string>
}

type DiscoveryState = {
  matches: string[]
  dirs: string[]
}

type ScanState = {
  matches: Set<string>
  dirs: Set<string>
}

/** What the prompt shows of a skill. */
export type Listed = Pick<Info, "name" | "description" | "location">

// How many conversations keep the list they started with (see `listing`).
const MAX_LISTINGS = 64

export interface Interface {
  readonly get: (name: string) => Effect.Effect<Info | undefined>
  readonly require: (name: string) => Effect.Effect<Info, NotFoundError>
  readonly all: () => Effect.Effect<Info[]>
  readonly dirs: () => Effect.Effect<string[]>
  readonly available: (agent?: Agent.Info) => Effect.Effect<Info[]>
  /**
   * The skills the prompt of a conversation lists. The first turn of a conversation reads the skills from disk again;
   * the following turns return that same list, so the prompt does not change inside the conversation (the engine keeps
   * its cache only for an identical prefix).
   */
  readonly listing: (sessionID: string, agent?: Agent.Info) => Effect.Effect<Listed[]>
  /**
   * The skills on disk now that the prompt of the conversation does not list and that were not announced yet; each is
   * returned once. Empty for a conversation whose list is not kept: its next request lists the current skills.
   */
  readonly added: (sessionID: string, agent?: Agent.Info) => Effect.Effect<Listed[]>
  /** Reads the skills from disk again. */
  readonly refresh: () => Effect.Effect<void>
}

const read = Effect.fnUntraced(function* (match: string, events: EventV2Bridge.Service["Service"]) {
  const md = yield* Effect.tryPromise({
    try: () => ConfigMarkdown.parse(match),
    catch: (err) => err,
  }).pipe(
    Effect.catch(
      Effect.fnUntraced(function* (err) {
        const message = FrontmatterError.isInstance(err) ? err.data.message : `Failed to parse skill ${match}`
        const { Session } = yield* Effect.promise(() => import("@/session/session"))
        yield* events.publish(Session.Event.Error, { error: new NamedError.Unknown({ message }).toObject() })
        yield* Effect.logError("failed to load skill", { skill: match, error: err })
        return undefined
      }),
    ),
  )

  if (!md) return

  if (!isSkillFrontmatter(md.data)) return
  return { name: md.data.name, description: md.data.description, location: match, content: md.content } satisfies Info
})

/**
 * Reads the skills of `matches` and puts them in `state` in the order of `matches`: of two with the same name the later
 * one is kept, whichever file was read first, so the list the prompt shows is the same at every read.
 */
const load = Effect.fnUntraced(function* (state: State, matches: string[], events: EventV2Bridge.Service["Service"]) {
  const skills = yield* Effect.forEach(matches, (match) => read(match, events), { concurrency: "unbounded" })
  yield* Effect.forEach(
    skills.filter((skill) => skill !== undefined),
    (skill) =>
      Effect.gen(function* () {
        if (state.skills[skill.name])
          yield* Effect.logWarning("duplicate skill name", {
            name: skill.name,
            existing: state.skills[skill.name].location,
            duplicate: skill.location,
          })
        state.dirs.add(path.dirname(skill.location))
        state.skills[skill.name] = skill
      }),
    { discard: true },
  )
})

const scan = Effect.fnUntraced(function* (
  state: ScanState,
  root: string,
  pattern: string,
  opts?: { scope?: string },
) {
  const matches = yield* Effect.tryPromise({
    try: () =>
      Glob.scan(pattern, {
        cwd: root,
        absolute: true,
        include: "file",
        symlink: true,
      }),
    catch: (error) => error,
  }).pipe(
    Effect.catch((error) => {
      if (!opts?.scope) return Effect.die(error)
      return Effect.logError(`failed to scan ${opts.scope} skills`, { dir: root, error: error }).pipe(
        Effect.as([] as string[]),
      )
    }),
  )

  // glob gives the files in no fixed order: by path, so that of two skills with the same name the same one is kept
  for (const match of matches.toSorted()) {
    state.matches.add(match)
    state.dirs.add(path.dirname(match))
  }
})

const discoverSkills = Effect.fnUntraced(function* (
  config: Config.Interface,
  discovery: Discovery.Interface,
  fsys: FSUtil.Interface,
  global: Global.Interface,
  disableExternalSkills: boolean,
  disableClaudeCodeSkills: boolean,
  directory: string,
  worktree: string,
) {
  const state: ScanState = { matches: new Set(), dirs: new Set() }

  const externalDirs: string[] = []
  if (!disableExternalSkills) {
    if (!disableClaudeCodeSkills) externalDirs.push(CLAUDE_EXTERNAL_DIR)
    externalDirs.push(AGENTS_EXTERNAL_DIR)

    for (const dir of externalDirs) {
      const root = path.join(global.home, dir)
      if (!(yield* fsys.isDir(root))) continue
      yield* scan(state, root, EXTERNAL_SKILL_PATTERN, { scope: "global" })
    }

    const upDirs = yield* fsys
      .up({ targets: externalDirs, start: directory, stop: worktree })
      .pipe(Effect.catch(() => Effect.succeed([] as string[])))

    // from the farthest folder to the working one: the nearest skill of a name is the one kept
    for (const root of upDirs.toReversed()) {
      yield* scan(state, root, EXTERNAL_SKILL_PATTERN, { scope: "project" })
    }
  }

  const configDirs = yield* config.directories()
  for (const dir of configDirs) {
    yield* scan(state, dir, OPENCODE_SKILL_PATTERN)
  }

  const cfg = yield* config.get()
  for (const item of cfg.skills?.paths ?? []) {
    const expanded = item.startsWith("~/") ? path.join(global.home, item.slice(2)) : item
    const dir = path.isAbsolute(expanded) ? expanded : path.join(directory, expanded)
    if (!(yield* fsys.isDir(dir))) {
      yield* Effect.logWarning("skill path not found", { path: dir })
      continue
    }

    yield* scan(state, dir, SKILL_PATTERN)
  }

  for (const url of cfg.skills?.urls ?? []) {
    const pulledDirs = yield* discovery.pull(url)
    for (const dir of pulledDirs) {
      yield* scan(state, dir, SKILL_PATTERN)
    }
  }

  return {
    matches: Array.from(state.matches),
    dirs: Array.from(state.dirs),
  }
})

const loadSkills = Effect.fnUntraced(function* (
  state: State,
  discovered: DiscoveryState,
  events: EventV2Bridge.Service["Service"],
) {
  yield* load(state, discovered.matches, events)

  yield* Effect.logInfo("init", { count: Object.keys(state.skills).length })
})

export class Service extends Context.Service<Service, Interface>()("@opencode/Skill") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const discovery = yield* Discovery.Service
    const config = yield* Config.Service
    const events = yield* EventV2Bridge.Service
    const fsys = yield* FSUtil.Service
    const global = yield* Global.Service
    const flags = yield* RuntimeFlags.Service
    const discovered = yield* InstanceState.make(
      Effect.fn("Skill.discovery")(function* (ctx) {
        return yield* discoverSkills(
          config,
          discovery,
          fsys,
          global,
          flags.disableExternalSkills,
          flags.disableClaudeCodeSkills,
          ctx.directory,
          ctx.worktree,
        )
      }),
    )
    const state = yield* InstanceState.make(
      Effect.fn("Skill.state")(function* () {
        const s: State = { skills: {}, dirs: new Set() }
        for (const item of harnessSkills()) s.skills[item.name] = item
        // Register the built-in skill BEFORE disk discovery so a user-disk
        // skill with the same name can override it.
        if (!flags.disableBuiltinCommands) {
          s.skills[CUSTOMIZE_OPENCODE_SKILL_NAME] = {
            name: CUSTOMIZE_OPENCODE_SKILL_NAME,
            description: CUSTOMIZE_OPENCODE_SKILL_DESCRIPTION,
            location: "<built-in>",
            content: CUSTOMIZE_OPENCODE_SKILL_BODY,
          }
        }
        yield* loadSkills(s, yield* InstanceState.get(discovered), events)
        return s
      }),
    )

    // mango-code: the skills of the extra folders declared by an app (shared/mango-folders.ts). They are read at every
    // use, so they apply also to an instance already loaded; a skill of the working folder takes precedence.
    const fromExtraFolders = Effect.fn("Skill.extraFolders")(function* () {
      const ctx = yield* InstanceState.context
      const found: ScanState = { matches: new Set(), dirs: new Set() }
      for (const dir of foldersOf(ctx.directory)) {
        const skills = path.join(dir, ".claude", "skills")
        if (yield* fsys.isDir(skills)) yield* scan(found, skills, SKILL_PATTERN)
      }
      const extra: State = { skills: {}, dirs: new Set() }
      yield* load(extra, [...found.matches], events)
      return extra
    })

    const skills = Effect.fn("Skill.skills")(function* () {
      const s = yield* InstanceState.get(state)
      const extra = yield* fromExtraFolders()
      return { ...extra.skills, ...s.skills }
    })

    const get = Effect.fn("Skill.get")(function* (name: string) {
      return (yield* skills())[name]
    })

    const require = Effect.fn("Skill.require")(function* (name: string) {
      const all = yield* skills()
      const info = all[name]
      if (info) return info
      return yield* new NotFoundError({ name, available: Object.keys(all).toSorted() })
    })

    const all = Effect.fn("Skill.all")(function* () {
      return Object.values(yield* skills())
    })

    const dirs = Effect.fn("Skill.dirs")(function* () {
      const extra = yield* fromExtraFolders()
      return [...(yield* InstanceState.get(discovered)).dirs, ...extra.dirs]
    })

    const permitted = <T extends Listed>(list: T[], agent?: Agent.Info) => {
      const sorted = list.toSorted((a, b) => a.name.localeCompare(b.name))
      if (!agent) return sorted
      return sorted.filter((skill) => Permission.evaluate("skill", skill.name, agent.permission).action !== "deny")
    }

    const available = Effect.fn("Skill.available")(function* (agent?: Agent.Info) {
      return permitted(Object.values(yield* skills()), agent)
    })

    // mango-code: the list of each conversation, kept in memory for as long as the instance lives (until the project
    // is closed or the agent restarts) and for the last MAX_LISTINGS conversations: the oldest is let go when another
    // begins. A conversation whose list is gone (restart, let go) reads the current skills, like a new one.
    // `known`: the names the conversation has been told of, in its prompt or announced later.
    const listings = yield* InstanceState.make(() =>
      Effect.sync(() => new Map<string, { list: Listed[]; known: Set<string> }>()),
    )

    const refresh = Effect.fn("Skill.refresh")(function* () {
      yield* InstanceState.invalidate(discovered)
      yield* InstanceState.invalidate(state)
    })

    // Without the content of the skills: only what the prompt shows is kept.
    const current = Effect.fn("Skill.current")(function* () {
      return Object.values(yield* skills()).map((item) => ({
        name: item.name,
        description: item.description,
        location: item.location,
      }))
    })

    const listing = Effect.fn("Skill.listing")(function* (sessionID: string, agent?: Agent.Info) {
      const kept = yield* InstanceState.get(listings)
      const entry =
        kept.get(sessionID) ??
        (yield* Effect.gen(function* () {
          yield* refresh()
          const list = yield* current()
          return { list, known: new Set(list.map((item) => item.name)) }
        }))
      kept.delete(sessionID)
      kept.set(sessionID, entry)
      if (kept.size > MAX_LISTINGS) kept.delete(kept.keys().next().value!)
      return permitted(entry.list, agent)
    })

    const added = Effect.fn("Skill.added")(function* (sessionID: string, agent?: Agent.Info) {
      const entry = (yield* InstanceState.get(listings)).get(sessionID)
      if (!entry) return []
      yield* refresh()
      const fresh = permitted(yield* current(), agent).filter((item) => !entry.known.has(item.name))
      for (const item of fresh) entry.known.add(item.name)
      return fresh
    })

    return Service.of({ get, require, all, dirs, available, listing, added, refresh })
  }),
)

export function fmt(list: Listed[], opts: { verbose: boolean }) {
  const described = list.filter((skill) => skill.description !== undefined)
  if (described.length === 0) return "No skills are currently available."
  if (opts.verbose) {
    return [
      "<available_skills>",
      ...described
        .toSorted((a, b) => a.name.localeCompare(b.name))
        .flatMap((skill) => [
          "  <skill>",
          `    <name>${skill.name}</name>`,
          `    <description>${skill.description}</description>`,
          ...(skill.location === BUILT_IN ? [] : [`    <location>${escapeHtml(skill.location)}</location>`]),
          "  </skill>",
        ]),
      "</available_skills>",
    ].join("\n")
  }

  return [
    "## Available Skills",
    ...described
      .toSorted((a, b) => a.name.localeCompare(b.name))
      .map((skill) => `- **${skill.name}**: ${skill.description}`),
  ].join("\n")
}

export const node = LayerNode.make({
  service: Service,
  layer: layer,
  deps: [Discovery.node, Config.node, EventV2Bridge.node, FSUtil.node, Global.node, RuntimeFlags.node],
})

export * as Skill from "."
