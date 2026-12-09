import { describe, expect, test } from "bun:test"
import fs from "node:fs/promises"
import path from "node:path"
import { tmpdir } from "../fixture/fixture"

type Plugin = (input: { directory: string; worktree: string }) => Promise<{
  config: (cfg: { skills?: { paths?: string[] } }) => Promise<void>
}>

const file = path.join(import.meta.dir, "..", "..", "..", "..", "launcher", "opencode-home", "plugin", "mango-project.js")

describe("the project plugin of the app", () => {
  test("gives the .claude/skills folders from the repository down to the working folder: the nearest one's skill is kept", async () => {
    await using repo = await tmpdir({ git: true })
    const inner = path.join(repo.path, "packages", "inner")
    await fs.mkdir(path.join(repo.path, ".claude", "skills"), { recursive: true })
    await fs.mkdir(path.join(inner, ".claude", "skills"), { recursive: true })
    const plugin = ((await import(file)) as { MangoProject: Plugin }).MangoProject
    const cfg: { skills?: { paths?: string[] } } = {}
    await (await plugin({ directory: inner, worktree: repo.path })).config(cfg)
    expect(cfg.skills?.paths).toEqual([path.join(repo.path, ".claude", "skills"), path.join(inner, ".claude", "skills")])
  })
})
