import { afterAll, afterEach, describe, expect, mock, test } from "bun:test"
import { render } from "solid-js/web"
import { LanguageProvider } from "@/context/language"
import { PlatformProvider, type Platform } from "@/context/platform"
import type { CatalogEntry } from "@/utils/mango-state"

// What reads the agent and the page's tabs is left out: the row is given the list of the harnesses.
const realHarnesses = await import("@/components/settings-page/harnesses")
const realOpen = await import("@/components/settings-page/open")
const list = {
  default: "mango-harness-1",
  harnesses: [
    { id: "mango-harness-1", name: "Mango Harness 1", fixed: true },
    { id: "mango-harness-2", name: "Mango Harness 2", fixed: true },
  ],
}
mock.module("@/components/settings-page/harnesses", () => ({ ...realHarnesses, createHarnessList: () => [() => list, { failed: () => undefined }] }))
mock.module("@/components/settings-page/open", () => ({ ...realOpen, useOpenSettings: () => () => undefined }))
const { HarnessField } = await import("@/components/settings-page/model-choices")

afterAll(() => {
  mock.module("@/components/settings-page/harnesses", () => realHarnesses)
  mock.module("@/components/settings-page/open", () => realOpen)
})

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

const choices = { where: "auto", gpus: [], context: null, style: "recommended", reasoning: null, sampling: {}, harness: null }
const mount = (model: Partial<CatalogEntry>) => {
  const host = document.createElement("div")
  document.body.append(host)
  dispose = render(
    () => (
      <PlatformProvider value={{ platform: "web" } as Platform}>
        <LanguageProvider>
          <HarnessField model={{ key: "m", choices, harness: null, ...model } as unknown as CatalogEntry} disabled={false} choose={() => undefined} />
        </LanguageProvider>
      </PlatformProvider>
    ),
    host,
  )
  return host
}

describe("the harness row of a model", () => {
  test("a model whose catalog gives its harness shows it fixed: its name and no menu", () => {
    const host = mount({ harness: "mango-harness-2" })
    expect(host.querySelector('[data-slot="settings-model-harness-fixed"]')?.textContent).toBe("Mango Harness 2")
    expect(host.querySelector('[data-action="settings-model-harness"]')).toBeNull()
  })

  test("a fixed harness wins over one saved before", () => {
    const host = mount({ harness: "mango-harness-2", choices: { ...choices, harness: "mango-harness-1" } as never })
    expect(host.querySelector('[data-slot="settings-model-harness-fixed"]')?.textContent).toBe("Mango Harness 2")
  })

  test("any other model keeps the menu", () => {
    const host = mount({})
    expect(host.querySelector('[data-action="settings-model-harness"]')).not.toBeNull()
    expect(host.querySelector('[data-slot="settings-model-harness-fixed"]')).toBeNull()
  })
})
