import { describe, expect, test } from "bun:test"
import type { Part } from "@opencode-ai/sdk/v2"
import { dict as en } from "@/i18n/en"
import { dict as it } from "@/i18n/it"
import { stoppedText, teamNotice } from "./team-notice"

const filled = (dict: Record<string, string>) => ((key: string, params?: Record<string, string | number>) =>
  Object.entries(params ?? {}).reduce((text, [name, value]) => text.replaceAll(`{{${name}}}`, String(value)), dict[key] ?? key)) as never

const part = (text: string, team: Record<string, unknown>) => [{ id: "prt_1", type: "text", sessionID: "ses_1", messageID: "msg_1", text, metadata: { team } }] as Part[]

describe("the line of the Team", () => {
  test("it carries the message as the dev or the agent wrote it, without the label the plugin puts first", () => {
    expect(teamNotice(part("[DEV]\nThe file is there.\nIt has one line.", { kind: "report" }))).toMatchObject({
      kind: "report",
      text: "The file is there.\nIt has one line.",
    })
    expect(teamNotice(part("[AGENT 2]\nPrices checked.", { kind: "report", agent: "2" }))).toMatchObject({
      agent: "2",
      text: "Prices checked.",
    })
    expect(teamNotice(part("[DEV] (automatic: turn ended without ask_manager)\nI wrote it.", { kind: "automatic" }))).toMatchObject({
      kind: "automatic",
      text: "I wrote it.",
    })
  })

  test("the beginning is one line: the message on one row, cut with an ellipsis when it is long", () => {
    expect(teamNotice(part("[DEV]\nThe file is there.\n\n  It has one line.", { kind: "report" }))?.excerpt).toBe("The file is there. It has one line.")
    const long = teamNotice(part(`[DEV]\n${"word ".repeat(100)}`, { kind: "report" }))!
    expect(long.excerpt).toBe(`${"word ".repeat(23)}word…`)
    expect(long.text).toBe("word ".repeat(100).trim())
  })

  test("the beginning is plain text: the marks of Markdown the model wrote are not in it, the whole text keeps them", () => {
    const written = "## Done\n\n**The file** is there, see [the notes](https://example.com/notes) and `notes.md`.\n\n- first_item stays\n- *second* one\n1. third\n> quoted\n```ts\nconst a = 1\n```"
    const notice = teamNotice(part(`[DEV]\n${written}`, { kind: "report" }))!
    expect(notice.excerpt).toBe("Done The file is there, see the notes and notes.md. first_item stays second one third quoted const a = 1")
    expect(notice.text).toBe(written)
  })

  test("a stopped Team carries what it left half done, and nothing that is not a known worker", () => {
    const team = { kind: "stopped", left: [{ who: "manager" }, { who: "dev", task: "Write the cart page" }, { who: "agent", agent: 2 }, { who: "somebody" }, "dev", { who: "dev", task: 3 }] }
    expect(teamNotice(part("[TEAM] stopped", team))?.left).toEqual([
      { who: "manager" },
      { who: "dev", task: "Write the cart page" },
      { who: "agent", agent: "2" },
      { who: "dev" },
    ])
    expect(teamNotice(part("[TEAM] stopped", { kind: "stopped" }))?.left).toEqual([])
    expect(teamNotice(part("[TEAM] stopped", { kind: "stopped", left: "dev" }))?.left).toEqual([])
  })

  test("the line says what was in progress, in the words of the app", () => {
    const left = [{ who: "manager" as const }, { who: "dev" as const, task: "Write the cart page" }, { who: "agent" as const, agent: "2" }]
    expect(stoppedText(left, filled(en as never))).toBe("Team stopped · unfinished: manager's answer; dev: Write the cart page; agent 2")
    expect(stoppedText(left, filled(it as never))).toBe("Team fermato · a metà: risposta del manager; dev: Write the cart page; agente 2")
    expect(stoppedText([], filled(en as never))).toBe("Team stopped")
  })

  test("a message with nothing after the label has no text to open", () => {
    expect(teamNotice(part("[DEV]", { kind: "report" }))).toMatchObject({ text: "", excerpt: "" })
    expect(teamNotice(part("[DEV]\n  \n", { kind: "report" }))).toMatchObject({ text: "", excerpt: "" })
    expect(teamNotice(part("[TEAM] The user stopped the team.\nThe dev was stopped.", { kind: "stopped" }))).toMatchObject({ kind: "stopped", text: "", excerpt: "" })
  })
})
