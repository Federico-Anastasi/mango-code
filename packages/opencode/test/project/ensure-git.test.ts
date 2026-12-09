import { describe, expect } from "bun:test"
import { Project } from "@/project/project"
import { $ } from "bun"
import fs from "node:fs/promises"
import path from "node:path"
import { Effect } from "effect"
import { Database } from "@opencode-ai/core/database/database"
import type { ProjectV2 } from "@opencode-ai/core/project"
import { SessionTable } from "@opencode-ai/core/session/sql"
import { eq } from "drizzle-orm"
import type { SessionID } from "@/session/schema"
import { CrossSpawnSpawner } from "@opencode-ai/core/cross-spawn-spawner"
import { AppNodeBuilder } from "@opencode-ai/core/effect/app-node-builder"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { tmpdirScoped } from "../fixture/fixture"
import { testEffect } from "../lib/effect"

// mango-code: with MANGO_PROJECTS_GIT the app makes every folder it opens a repository with a first commit.
const it = testEffect(AppNodeBuilder.build(LayerNode.group([Project.node, Database.node, CrossSpawnSpawner.node])))

const withProjectsGit = Effect.acquireRelease(
  Effect.sync(() => {
    const before = process.env.MANGO_PROJECTS_GIT
    process.env.MANGO_PROJECTS_GIT = "1"
    return before
  }),
  (before) =>
    Effect.sync(() => {
      if (before === undefined) delete process.env.MANGO_PROJECTS_GIT
      else process.env.MANGO_PROJECTS_GIT = before
    }),
)

const commits = (directory: string) => $`git rev-list --all`.cwd(directory).quiet().nothrow().text()

describe("Project.fromDirectory with MANGO_PROJECTS_GIT", () => {
  it.live("an empty folder becomes a repository with a first commit", () =>
    Effect.gen(function* () {
      yield* withProjectsGit
      const project = yield* Project.Service
      const tmp = yield* tmpdirScoped()

      yield* project.fromDirectory(tmp)

      expect(yield* Effect.promise(() => fs.stat(path.join(tmp, ".git")))).toBeDefined()
      expect((yield* Effect.promise(() => commits(tmp))).trim().split("\n")).toHaveLength(1)
    }),
  )

  // The project's identity is its first commit: two first commits made in the same second, with the same author,
  // message and empty tree, would be the same commit, and the two folders one project. The clock is held still here.
  it.live("two folders opened in the same second are two projects", () =>
    Effect.gen(function* () {
      yield* withProjectsGit
      yield* Effect.acquireRelease(
        Effect.sync(() => {
          const before = [process.env.GIT_AUTHOR_DATE, process.env.GIT_COMMITTER_DATE]
          process.env.GIT_AUTHOR_DATE = process.env.GIT_COMMITTER_DATE = "2026-11-12T06:00:00+01:00"
          return before
        }),
        (before) =>
          Effect.sync(() => {
            if (before[0] === undefined) delete process.env.GIT_AUTHOR_DATE
            else process.env.GIT_AUTHOR_DATE = before[0]
            if (before[1] === undefined) delete process.env.GIT_COMMITTER_DATE
            else process.env.GIT_COMMITTER_DATE = before[1]
          }),
      )
      const project = yield* Project.Service
      const first = yield* project.fromDirectory(yield* tmpdirScoped())
      const second = yield* project.fromDirectory(yield* tmpdirScoped())

      expect(first.project.id).not.toBe("global")
      expect(second.project.id).not.toBe(first.project.id)
    }),
  )

  it.live("a folder too broad to be a project (here, the OneDrive folder) is never turned into a repository", () =>
    Effect.gen(function* () {
      yield* withProjectsGit
      const project = yield* Project.Service
      const tmp = yield* tmpdirScoped()
      yield* Effect.acquireRelease(
        Effect.sync(() => {
          const before = process.env.OneDrive
          process.env.OneDrive = tmp
          return before
        }),
        (before) =>
          Effect.sync(() => {
            if (before === undefined) delete process.env.OneDrive
            else process.env.OneDrive = before
          }),
      )

      yield* project.fromDirectory(tmp)

      expect(yield* Effect.promise(() => fs.stat(path.join(tmp, ".git")).catch(() => undefined))).toBeUndefined()
    }),
  )

  it.live("a folder that holds repositories is not turned into one around them", () =>
    Effect.gen(function* () {
      yield* withProjectsGit
      const project = yield* Project.Service
      const tmp = yield* tmpdirScoped()
      yield* Effect.promise(() => $`git init -q a`.cwd(tmp).quiet())

      yield* project.fromDirectory(tmp)

      expect(yield* Effect.promise(() => fs.stat(path.join(tmp, ".git")).catch(() => undefined))).toBeUndefined()
    }),
  )
})

const withProjectsFolder = (folder: string) =>
  Effect.acquireRelease(
    Effect.sync(() => {
      const before = process.env.MANGO_PROJECTS_FOLDER
      process.env.MANGO_PROJECTS_FOLDER = folder
      return before
    }),
    (before) =>
      Effect.sync(() => {
        if (before === undefined) delete process.env.MANGO_PROJECTS_FOLDER
        else process.env.MANGO_PROJECTS_FOLDER = before
      }),
  )

const repositoryAround = (folder: string, message = "start") =>
  Effect.promise(async () => {
    await $`git init -q`.cwd(folder).quiet()
    await $`git -c user.name=Test -c user.email=test@localhost commit -q --allow-empty -m ${message}`.cwd(folder).quiet()
  })

const exists = (target: string) => Effect.promise(() => fs.stat(target).then(() => true, () => false))

describe("Project.fromDirectory with the projects folder", () => {
  it.live("the folder that holds the projects is never turned into a repository", () =>
    Effect.gen(function* () {
      yield* withProjectsGit
      const project = yield* Project.Service
      const tmp = yield* tmpdirScoped()
      yield* withProjectsFolder(tmp)

      yield* project.fromDirectory(tmp)

      expect(yield* exists(path.join(tmp, ".git"))).toBe(false)
    }),
  )

  it.live("a project in the projects folder is a repository of its own, also when a repository surrounds the folder", () =>
    Effect.gen(function* () {
      yield* withProjectsGit
      const project = yield* Project.Service
      const tmp = yield* tmpdirScoped()
      yield* withProjectsFolder(tmp)
      yield* repositoryAround(tmp)
      const [a, b] = [path.join(tmp, "a"), path.join(tmp, "b")]
      yield* Effect.promise(() => Promise.all([fs.mkdir(a), fs.mkdir(b)]))

      const first = yield* project.fromDirectory(a)
      const second = yield* project.fromDirectory(b)

      expect(yield* exists(path.join(a, ".git"))).toBe(true)
      expect(yield* exists(path.join(b, ".git"))).toBe(true)
      expect(first.sandbox).toBe(a)
      expect(second.sandbox).toBe(b)
      expect(second.project.id).not.toBe(first.project.id)
    }),
  )

  it.live("the conversations a project already had follow it into its own repository, wherever they were made in it", () =>
    Effect.gen(function* () {
      yield* withProjectsGit
      const project = yield* Project.Service
      const database = yield* Database.Service
      const tmp = yield* tmpdirScoped()
      yield* withProjectsFolder(tmp)
      yield* repositoryAround(tmp)
      const [a, b] = [path.join(tmp, "a"), path.join(tmp, "b")]
      yield* Effect.promise(() => Promise.all([fs.mkdir(a), fs.mkdir(b)]))
      // the conversations are kept under the project of the surrounding repository, the only one there was
      yield* project.fromDirectory(tmp)
      const around = (yield* Effect.promise(() => $`git rev-list --max-parents=0 HEAD`.cwd(tmp).quiet().text())).trim()
      const seed = (directory: string) =>
        Effect.gen(function* () {
          const id = crypto.randomUUID() as SessionID
          const now = Date.now()
          yield* database.db
            .insert(SessionTable)
            .values({ id, project_id: around as ProjectV2.ID, slug: id, directory, title: "old", version: "0.0.0-test", time_created: now, time_updated: now })
            .run()
            .pipe(Effect.orDie)
          return id
        })
      const kept = {
        plain: yield* seed(a),
        // the same folder as another spelling writes it: capitals and slashes
        spelled: yield* seed(a.replaceAll("\\", "/").toUpperCase()),
        inside: yield* seed(path.join(a, "pages")),
        sibling: yield* seed(b),
        around: yield* seed(tmp),
      }

      const opened = yield* project.fromDirectory(a)

      const projectOf = (id: SessionID) =>
        database.db.select().from(SessionTable).where(eq(SessionTable.id, id)).get().pipe(Effect.orDie, Effect.map((row) => row?.project_id))
      expect(opened.project.id).not.toBe(around)
      expect(yield* projectOf(kept.plain)).toBe(opened.project.id)
      expect(yield* projectOf(kept.spelled)).toBe(opened.project.id)
      expect(yield* projectOf(kept.inside)).toBe(opened.project.id)
      expect(yield* projectOf(kept.sibling)).toBe(around as ProjectV2.ID)
      expect(yield* projectOf(kept.around)).toBe(around as ProjectV2.ID)
    }),
  )

  it.live("a folder inside a repository elsewhere stays part of that repository", () =>
    Effect.gen(function* () {
      yield* withProjectsGit
      const project = yield* Project.Service
      const [projects, other] = [yield* tmpdirScoped(), yield* tmpdirScoped()]
      yield* withProjectsFolder(projects)
      yield* repositoryAround(other)
      const inside = path.join(other, "site")
      yield* Effect.promise(() => fs.mkdir(inside))

      yield* project.fromDirectory(inside)

      expect(yield* exists(path.join(inside, ".git"))).toBe(false)
    }),
  )
})
