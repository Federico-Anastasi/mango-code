import { afterEach, describe, expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createStore } from "solid-js/store"
import { createPromptInputV2Controller, PASTE_LIMIT } from "@opencode-ai/session-ui/v2/prompt-input/interaction"
import type { PromptInputV2PersistedState } from "@opencode-ai/session-ui/v2/prompt-input/types"

const original = document.execCommand
afterEach(() => {
  document.execCommand = original
})

function setup() {
  const [state, setState] = createStore<PromptInputV2PersistedState>({
    prompt: [{ type: "text", content: "", start: 0, end: 0 }],
    context: { items: [] },
  })
  const inserted: string[] = []
  const refused: number[] = []
  document.execCommand = (command: string, _ui?: boolean, value?: string) => command === "insertText" && inserted.push(value ?? "") > 0
  const controller = createRoot(() =>
    createPromptInputV2Controller({
      store: [state, setState],
      commands: () => [],
      context: () => [],
      searchContextFiles: () => [],
      view: {
        images: () => true,
        submit: { stopping: () => false, onSubmit: () => undefined, onStop: () => undefined },
        pasteTooLong: (length) => refused.push(length),
      },
    }),
  )
  const paste = (text: string) => {
    const event = {
      clipboardData: { items: [], getData: (type: string) => (type === "text/plain" ? text : "") },
      defaultPrevented: false,
      preventDefault() {
        this.defaultPrevented = true
      },
    }
    controller.onPaste(event as unknown as ClipboardEvent)
    return event
  }
  return { controller, paste, inserted, refused }
}

describe("pasting text into the box", () => {
  test("a few lines go in as the browser types them, so that they can be undone", () => {
    const box = setup()
    box.paste("one\ntwo\nthree")
    expect(box.inserted).toEqual(["one\ntwo\nthree"])
  })

  test("a long text goes into the draft whole, not line by line through the editor", () => {
    const box = setup()
    const text = Array.from({ length: 2_000 }, (_, line) => `line ${line} of a long text`).join("\r\n")
    const event = box.paste(text)
    expect(event.defaultPrevented).toBe(true)
    expect(box.inserted).toEqual([])
    expect(box.controller.value()).toBe(text.replace(/\r\n/g, "\n"))
  })

  test("a text longer than the limit is refused whole, with its length, and the draft stays as it was", () => {
    const box = setup()
    const event = box.paste("a".repeat(PASTE_LIMIT + 1))
    expect(event.defaultPrevented).toBe(true)
    expect(box.refused).toEqual([PASTE_LIMIT + 1])
    expect(box.inserted).toEqual([])
    expect(box.controller.value()).toBe("")
  })

  test("a text of exactly the limit goes in", () => {
    const box = setup()
    box.paste("a".repeat(PASTE_LIMIT))
    expect(box.refused).toEqual([])
    expect(box.controller.value().length).toBe(PASTE_LIMIT)
  })
})
