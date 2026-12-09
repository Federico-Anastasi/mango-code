import { afterEach, describe, expect, test } from "bun:test"
import { render } from "solid-js/web"
import { createStore } from "solid-js/store"
import { PromptInputV2 } from "@opencode-ai/session-ui/v2/prompt-input"
import { createPromptInputV2Controller } from "@opencode-ai/session-ui/v2/prompt-input/interaction"
import type { PromptInputV2PersistedState } from "@opencode-ai/session-ui/v2/prompt-input/types"

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

function mount(images: boolean) {
  const host = document.createElement("div")
  document.body.append(host)
  dispose = render(() => {
    const controller = createPromptInputV2Controller({
      store: createStore<PromptInputV2PersistedState>({ prompt: [], context: { items: [] } }),
      commands: () => [],
      context: () => [],
      searchContextFiles: () => [],
      view: { images: () => images, submit: { stopping: () => false, onSubmit: () => undefined, onStop: () => undefined } },
      attachments: {
        directory: () => "/project",
        isDialogActive: () => false,
        warn: () => undefined,
        refuseImages: () => undefined,
        duplicate: () => undefined,
        onError: () => undefined,
      },
    })
    return <PromptInputV2 controller={controller} />
  }, host)
  const plus = () => document.querySelector<HTMLButtonElement>('[data-action="prompt-attach"]')
  const accept = () => document.querySelector<HTMLInputElement>('input[type="file"]')?.getAttribute("accept") ?? ""
  const items = () => [...document.querySelectorAll('[role="menuitem"]')].map((item) => item.textContent?.trim())
  const open = async () => {
    plus()?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerType: "mouse" }))
    plus()?.click()
    await new Promise((done) => setTimeout(done, 50))
  }
  return { plus, accept, items, open }
}

describe("the plus menu of the box", () => {
  test("with a model that sees images it offers images and files, and the chooser lists images", async () => {
    const box = mount(true)
    expect(box.plus()?.getAttribute("aria-label")).toBe("Add images and files")
    expect(box.accept()).toContain("image/png")
    await box.open()
    expect(box.items()[0]).toBe("Images and files")
  })

  test("with a model that does not see them it offers files only, and the chooser lists no image", async () => {
    const box = mount(false)
    expect(box.plus()?.getAttribute("aria-label")).toBe("Add files")
    expect(box.accept()).not.toContain("image/")
    expect(box.accept()).toContain("application/pdf")
    expect(box.accept()).toContain(".docx")
    await box.open()
    expect(box.items()[0]).toBe("Files")
  })
})
