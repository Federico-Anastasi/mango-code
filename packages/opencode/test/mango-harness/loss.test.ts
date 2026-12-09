// What the harness keeps of a project to see what a command loses: it reads at most a fixed amount of it, whatever the
// size of the folder, and says when the project was too large to be covered.
import { afterAll, expect, setDefaultTimeout, test } from "bun:test"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { keep, MOST_BYTES, MOST_ENTRIES } from "@/mango-harness/loss"

setDefaultTimeout(120_000)

const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), "harness-loss-"))
afterAll(() => fs.rmSync(ROOT, { recursive: true, force: true }), 120_000)

const folder = (name: string) => {
  const made = path.join(ROOT, name)
  fs.mkdirSync(made)
  return made
}

test("a small project is kept whole and is covered", async () => {
  const project = folder("small")
  fs.mkdirSync(path.join(project, "docs"))
  fs.writeFileSync(path.join(project, "a.txt"), "uno\n")
  fs.writeFileSync(path.join(project, "docs", "b.txt"), "due\n")
  const kept = await keep(project)
  expect(kept.over).toBe(false)
  expect([...kept.files.keys()].sort()).toEqual(["a.txt", "docs/b.txt"])
  expect([...kept.folders.keys()]).toEqual(["docs"])
})

test("a project over the cap is not walked to its end: the walk stops at the cap and says it did not cover it", async () => {
  const project = folder("many")
  for (let part = 0; part < 6; part++) {
    const inner = path.join(project, `part-${part}`)
    fs.mkdirSync(inner)
    for (let i = 0; i < 1000; i++) fs.writeFileSync(path.join(inner, `f${i}.txt`), `line ${part}-${i}`)
  }
  const kept = await keep(project)
  expect(kept.over).toBe(true)
  expect(kept.files.size + kept.folders.size).toBeLessThanOrEqual(MOST_ENTRIES)
})

test("what is read in all stays under the cap of bytes", async () => {
  const project = folder("heavy")
  const body = Buffer.alloc(1 << 20, "x")
  for (let i = 0; i < Math.ceil(MOST_BYTES / body.length) + 6; i++) fs.writeFileSync(path.join(project, `f${i}.txt`), body)
  const kept = await keep(project)
  expect(kept.over).toBe(true)
  expect([...kept.files.values()].reduce((sum, file) => sum + file.bytes.length, 0)).toBeLessThanOrEqual(MOST_BYTES)
})

test("a project with the folders of a repository and of packages is covered by what is left", async () => {
  const project = folder("repo")
  for (const skipped of [".git", "node_modules"]) {
    fs.mkdirSync(path.join(project, skipped))
    for (let i = 0; i < MOST_ENTRIES + 10; i++) fs.writeFileSync(path.join(project, skipped, `f${i}`), "x")
  }
  fs.writeFileSync(path.join(project, "a.txt"), "uno\n")
  const kept = await keep(project)
  expect(kept.over).toBe(false)
  expect([...kept.files.keys()]).toEqual(["a.txt"])
})
