import { afterAll, afterEach, describe, expect, mock, test } from "bun:test"
import { createSignal } from "solid-js"
import { render } from "solid-js/web"
import { DialogProvider } from "@opencode-ai/ui/context/dialog"
import { LanguageProvider } from "@/context/language"
import { PlatformProvider, type Platform } from "@/context/platform"
import type { MangoState } from "@/utils/mango-state"

const [state, setState] = createSignal<MangoState>()

const realMango = await import("@/context/mango")
mock.module("@/context/mango", () => ({
  ...realMango,
  useMango: () => ({
    state,
    catalog: () => undefined,
    imageModels: () => undefined,
    computer: () => undefined,
    failed: () => false,
    computerFailed: () => false,
    catalogFailed: () => false,
    refresh: async () => undefined,
  }),
}))
afterAll(() => mock.module("@/context/mango", () => realMango))

const { SettingsLinks } = await import("@/components/settings-page/links")
const { ControlProvider } = await import("@/components/settings-page/control")

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
  setState(undefined)
})

const settle = async () => {
  for (const _ of Array(5)) await new Promise((resolve) => setTimeout(resolve, 0))
}

const remote = {
  revision: 1,
  catalog_revision: 1,
  model: { phase: "remote", address: "192.168.1.20:47098", models: ["Qwen"] },
  default_model: null,
  server_model: null,
  server_label: null,
  downloads: [],
  image_loaded: null,
  conversation_model: null,
} as unknown as MangoState

function mount() {
  const host = document.createElement("div")
  document.body.append(host)
  dispose = render(
    () => (
      <PlatformProvider value={{ platform: "web" } as Platform}>
        <LanguageProvider>
          <DialogProvider>
            <ControlProvider>
              <SettingsLinks />
            </ControlProvider>
          </DialogProvider>
        </LanguageProvider>
      </PlatformProvider>
    ),
    host,
  )
  return host
}

describe("the connections page", () => {
  test("the card of another PC's engine says nothing until the state is read, and then what it is", async () => {
    const host = mount()
    await settle()
    const card = host.querySelector('[data-link-card="remote"]')!
    expect(card.querySelector('[data-slot="settings-v2-row-title"]')).not.toBeNull()
    expect(card.querySelector('[data-component="tag"]')).toBeNull()
    expect(card.querySelector('[data-action="settings-remote-open"]')).toBeNull()
    setState(remote)
    await settle()
    expect(card.querySelector('[data-action="settings-remote-open"]')?.textContent).toContain("Details")
    expect(card.querySelector('[data-component="tag"]')?.textContent).toContain("Connected")
  })

  test("the cards that wait for the app show their button once they know, and never the other one first", async () => {
    const answers: Record<string, (value: unknown) => void> = {}
    const asked = (name: string) => new Promise((resolve) => (answers[name] = resolve))
    Object.assign(window, {
      __MANGO_DESKTOP__: {
        token: { status: () => asked("token") },
        servers: { state: () => asked("servers") },
        team: { info: () => asked("team") },
      },
    })
    const host = mount()
    await settle()
    const button = (id: string) => host.querySelector(`[data-action="settings-${id}-open"]`)
    expect(["token", "servers", "cloud"].map((id) => button(id))).toEqual([null, null, null])
    answers.token(true)
    answers.servers({ list: [{ id: "s", label: "lm.example", models: [], key: false }], default: null })
    answers.team({ key: false })
    await settle()
    expect(button("token")?.textContent).toContain("Remove")
    expect(button("servers")?.textContent).toContain("Details")
    expect(button("cloud")?.textContent).toContain("Add")
    delete (window as { __MANGO_DESKTOP__?: unknown }).__MANGO_DESKTOP__
  })
})
