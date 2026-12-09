import { afterEach, describe, expect, test } from "bun:test"
import { render } from "solid-js/web"
import { LanguageProvider } from "@/context/language"
import { PlatformProvider, type Platform } from "@/context/platform"
import { SessionRevertDock } from "@/pages/session/composer/session-revert-dock"

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

const mount = (notes: string[]) => {
  const host = document.createElement("div")
  document.body.append(host)
  dispose = render(
    () => (
      <PlatformProvider value={{ platform: "web" } as Platform}>
        <LanguageProvider>
          <SessionRevertDock
            items={[{ id: "msg_1", text: "make the page" }]}
            notes={notes}
            onRestore={() => undefined}
          />
        </LanguageProvider>
      </PlatformProvider>
    ),
    host,
  )
  return host.querySelector<HTMLElement>('[data-component="session-revert-dock"]')!
}

describe("the dock of the rolled back messages", () => {
  test("says what the undo did not do, under its title, also while it is collapsed", () => {
    const dock = mount(["Files changed by commands are not restored.", "Left as they are: a.txt"])
    expect(dock.textContent).toContain("Files changed by commands are not restored.")
    expect(dock.textContent).toContain("Left as they are: a.txt")
  })

  test("shows no line when the undo did everything", () => {
    const dock = mount([])
    expect(dock.textContent).not.toContain("not restored")
  })
})
