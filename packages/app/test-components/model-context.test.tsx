import { afterEach, describe, expect, test } from "bun:test"
import { createStore } from "solid-js/store"
import { render } from "solid-js/web"
import { LanguageProvider } from "@/context/language"
import { PlatformProvider, type Platform } from "@/context/platform"
import { ContextField } from "@/components/settings-page/model-choices"
import type { CatalogEntry } from "@/utils/mango-state"

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

const model = (context: number[], where = "auto") =>
  ({
    key: "big",
    label: "Big",
    limits: { where: [], context, reasoning: [] },
    choices: { where, gpus: [], context: null, style: "recommended", reasoning: null, sampling: {} },
    verdict: { fits: context.length > 0, where: null, reason: "" },
  }) as unknown as CatalogEntry

function mount(context: number[], where?: string) {
  const host = document.createElement("div")
  document.body.append(host)
  dispose = render(
    () => (
      <PlatformProvider value={{ platform: "web" } as Platform}>
        <LanguageProvider>
          <ContextField model={model(context, where)} disabled={false} checking={false} choose={() => undefined} />
        </LanguageProvider>
      </PlatformProvider>
    ),
    host,
  )
  return host
}

describe("the context of a model in Models", () => {
  test("a model that fits nowhere with the cards in use offers no step, and the row says so", () => {
    const host = mount([])
    expect(host.querySelector('[data-action="settings-model-context"]')).toBeNull()
    expect(host.querySelector('[data-slot="settings-field-title"]')?.textContent).toBe("Context")
    expect(host.querySelector('[data-slot="settings-model-context-none"]')?.textContent).toContain("No context to choose with this choice")
  })

  // the reason above is the one of the moment (a check under way, the engine's refusal): this line asserts no verdict of its own
  test.each(["pick", "one", "all"])("with «%s» the row says there is no context where it was put, and points to the reason above", (where) => {
    const text = mount([], where).querySelector('[data-slot="settings-model-context-none"]')?.textContent
    expect(text).toBe("No context to choose where you chose: the reason is above.")
  })

  test("a choice that leaves the open model nowhere to fit takes its steps away, and the page stays up", () => {
    const [entry, setEntry] = createStore(model([32_768, 65_536]))
    const host = document.createElement("div")
    document.body.append(host)
    dispose = render(
      () => (
        <PlatformProvider value={{ platform: "web" } as Platform}>
          <LanguageProvider>
            <ContextField model={entry} disabled={false} checking={false} choose={() => undefined} />
          </LanguageProvider>
        </PlatformProvider>
      ),
      host,
    )
    expect(host.querySelector('[data-action="settings-model-context"]')).not.toBeNull()
    setEntry("limits", "context", [])
    expect(host.querySelector('[data-action="settings-model-context"]')).toBeNull()
    expect(host.querySelector('[data-slot="settings-model-context-none"]')).not.toBeNull()
    setEntry("limits", "context", [32_768])
    expect(host.querySelector('[data-action="settings-model-context"]')).not.toBeNull()
    expect(host.querySelector('[data-slot="settings-model-context-none"]')).toBeNull()
  })

  test("a model that fits offers its steps", () => {
    const host = mount([32_768, 65_536])
    expect(host.querySelector('[data-action="settings-model-context"]')).not.toBeNull()
    expect(host.querySelector('[data-slot="settings-model-context-none"]')).toBeNull()
  })
})
