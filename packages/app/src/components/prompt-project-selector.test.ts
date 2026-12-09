import { describe, expect, test } from "bun:test"
import { shownProject } from "./prompt-project-selector"

const first = { id: "same", worktree: "C:/Projects/first" }
const second = { id: "same", worktree: "C:/Projects/second", sandboxes: ["C:/Workspaces/second-2"] }

describe("shownProject", () => {
  test("is the project whose folder the conversation will be made in", () => {
    expect(shownProject({ available: [first, second], directory: "C:/Projects/second" })).toBe(second)
    expect(shownProject({ available: [first, second], directory: "c:/projects/first/" })).toBe(first)
  })

  test("is the project that owns the workspace the conversation will be made in", () => {
    expect(shownProject({ available: [first, second], directory: "C:/Workspaces/second-2" })).toBe(second)
  })

  test("is none, and not another project, when the folder is not among the projects", () => {
    expect(shownProject({ available: [first, second], directory: "C:/Elsewhere" })).toBeUndefined()
  })

  test("is the project of the server the conversation is on", () => {
    const here = { ...first, server: { key: "a", name: "A" } }
    const there = { ...first, server: { key: "b", name: "B" } }
    expect(shownProject({ available: [here, there], directory: first.worktree, server: "b" })).toBe(there)
  })
})
