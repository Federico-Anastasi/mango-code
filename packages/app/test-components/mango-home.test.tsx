import { afterAll, afterEach, describe, expect, mock, test } from "bun:test"
import { Suspense } from "solid-js"
import { render } from "solid-js/web"
import { LanguageProvider } from "@/context/language"
import { PlatformProvider, type Platform } from "@/context/platform"
import type { MangoServers } from "@/utils/mango-desktop"

// What reads the agent is left out: the panel is given a computer with no model on it and the app's list of servers.
const realMango = await import("@/context/mango")
let servers: Pick<MangoServers, "state">
mock.module("@/context/mango", () => ({
  ...realMango,
  useMango: () => ({
    state: () => ({ model: { phase: "none" }, downloads: [], server_model: null }),
    catalog: () => [{ key: "m", present: false, verdict: { fits: false } }],
    catalogFailed: () => false,
    computerPending: () => false,
    computer: () => undefined,
    bridge: () => ({ servers }),
  }),
}))
const { MangoHomePanel } = await import("@/components/mango-home")

afterAll(() => {
  mock.module("@/context/mango", () => realMango)
})

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

describe("the welcome on the Home", () => {
  test("shows while the app is still reading its servers, and offers their models when they come", async () => {
    const read = Promise.withResolvers<Awaited<ReturnType<MangoServers["state"]>>>()
    servers = { state: () => read.promise }
    const host = document.createElement("div")
    document.body.append(host)
    // the boundary the page layout puts around every page
    dispose = render(
      () => (
        <PlatformProvider value={{ platform: "web" } as Platform}>
          <LanguageProvider>
            <Suspense>
              <MangoHomePanel onOpenFolder={() => undefined}>
                <div />
              </MangoHomePanel>
            </Suspense>
          </LanguageProvider>
        </PlatformProvider>
      ),
      host,
    )
    await settle()
    expect(host.querySelector('[data-component="mango-welcome"]')).not.toBeNull()
    const models = ["a", "b"].map((id) => ({ id, label: id, price: null }))
    read.resolve({ default: null, list: [{ id: "server-1", label: "models.example", models }] } as unknown as Awaited<
      ReturnType<MangoServers["state"]>
    >)
    await settle()
    expect(host.querySelector('[data-component="mango-server-choice"]')).not.toBeNull()
  })
})
