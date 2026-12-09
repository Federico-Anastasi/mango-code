import { describe, expect, test } from "bun:test"
import type { Part } from "@opencode-ai/sdk/v2"
import { extractCommentsFromParts, extractPromptFromParts } from "./prompt"

describe("extractPromptFromParts", () => {
  test("restores multiple uploaded attachments", () => {
    const parts = [
      {
        id: "text_1",
        type: "text",
        text: "check these",
        sessionID: "ses_1",
        messageID: "msg_1",
      },
      {
        id: "file_1",
        type: "file",
        mime: "image/png",
        url: "data:image/png;base64,AAA",
        filename: "a.png",
        sessionID: "ses_1",
        messageID: "msg_1",
      },
      {
        id: "file_2",
        type: "file",
        mime: "application/pdf",
        url: "data:application/pdf;base64,BBB",
        filename: "b.pdf",
        sessionID: "ses_1",
        messageID: "msg_1",
      },
    ] satisfies Part[]

    const result = extractPromptFromParts(parts)

    expect(result).toHaveLength(3)
    expect(result[0]).toMatchObject({ type: "text", content: "check these" })
    expect(result.slice(1)).toMatchObject([
      {
        type: "image",
        filename: "a.png",
        mime: "image/png",
        blob: expect.objectContaining({ id: expect.any(String) }),
      },
      {
        type: "image",
        filename: "b.pdf",
        mime: "application/pdf",
        blob: expect.objectContaining({ id: expect.any(String) }),
      },
    ])
  })
})

describe("extractCommentsFromParts", () => {
  const note = (id: string, comment: string, extra: object = {}) =>
    ({
      id,
      type: "text",
      text: `The user made the following comment regarding line 4 of src/a.ts: ${comment}`,
      synthetic: true,
      metadata: {
        opencodeComment: {
          path: "src/a.ts",
          selection: { startLine: 4, startChar: 0, endLine: 4, endChar: 0 },
          comment,
          origin: "review",
        },
      },
      sessionID: "ses_1",
      messageID: "msg_1",
      ...extra,
    }) satisfies Part

  test("gives back each comment of a message, in order, and nothing else", () => {
    const parts = [
      { id: "text_1", type: "text", text: "see", sessionID: "ses_1", messageID: "msg_1" },
      note("note_1", "first"),
      { id: "file_1", type: "file", mime: "text/plain", url: "file:///p/src/a.ts?start=4&end=4", sessionID: "ses_1", messageID: "msg_1" },
      note("note_2", "second"),
      { id: "text_2", type: "text", text: "read the file", synthetic: true, sessionID: "ses_1", messageID: "msg_1" },
    ] satisfies Part[]

    expect(extractCommentsFromParts(parts)).toEqual([
      {
        key: "note_1",
        type: "file",
        path: "src/a.ts",
        selection: { startLine: 4, startChar: 0, endLine: 4, endChar: 0 },
        comment: "first",
        preview: undefined,
        commentOrigin: "review",
      },
      expect.objectContaining({ key: "note_2", comment: "second" }),
    ])
  })

  test("a message without comments gives none", () => {
    expect(extractCommentsFromParts([{ id: "t", type: "text", text: "hi", sessionID: "s", messageID: "m" }])).toEqual([])
  })
})
