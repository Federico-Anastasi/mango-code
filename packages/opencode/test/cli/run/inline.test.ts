import { describe, expect, test } from "bun:test"
import type { ToolPart } from "@opencode-ai/sdk/v2"
import { toolInlineInfo } from "@/cli/cmd/run-inline"

function part(tool: string, state: Record<string, unknown>): ToolPart {
  // oxlint-disable-next-line typescript-eslint/no-unsafe-type-assertion -- only the fields the renderer reads
  return { id: "prt_1", sessionID: "ses_1", messageID: "msg_1", type: "tool", callID: "call_1", tool, state } as ToolPart
}

describe("opencode run inline tool lines", () => {
  test("a finished shell command prints the command and its trimmed output as a block", () => {
    const info = toolInlineInfo(part("bash", { status: "completed", input: { command: "echo hi" }, output: "hi\n" }))
    expect(info).toEqual({ icon: "$", title: "echo hi", mode: "block", body: "hi" })
  })

  test("a finished edit prints the file and the diff", () => {
    const info = toolInlineInfo(
      part("edit", { status: "completed", input: { filePath: "notes.txt" }, metadata: { diff: "-a\n+b" } }),
    )
    expect(info).toEqual({ icon: "←", title: "Edit notes.txt", mode: "block", body: "-a\n+b" })
  })

  test("a search names the pattern and counts the matches", () => {
    const one = toolInlineInfo(part("grep", { status: "completed", input: { pattern: "needle" }, metadata: { matches: 1 } }))
    expect(one).toEqual({ icon: "✱", title: 'Grep "needle"', description: "1 match" })
    const many = toolInlineInfo(
      part("glob", { status: "completed", input: { pattern: "*.ts", path: "src" }, metadata: { count: 3 } }),
    )
    expect(many).toEqual({ icon: "✱", title: 'Glob "*.ts"', description: "in src · 3 matches" })
  })

  test("a todo list prints one line per item with its mark", () => {
    const info = toolInlineInfo(
      part("todowrite", {
        status: "completed",
        input: {
          todos: [
            { content: "one", status: "completed" },
            { content: "two", status: "in_progress" },
            { content: "three", status: "pending" },
          ],
        },
      }),
    )
    expect(info.body).toBe("[✓] one\n[•] two\n[ ] three")
  })

  test("a tool without a rule prints its name and what it was given", () => {
    const info = toolInlineInfo(part("mystery", { status: "completed", input: { a: 1 } }))
    expect(info).toEqual({ icon: "⚙", title: 'mystery {"a":1}' })
  })
})
