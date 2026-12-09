import { afterEach, describe, expect, test } from "bun:test"
import { onMount } from "solid-js"
import { render } from "solid-js/web"
import { DialogProvider, useDialog } from "@opencode-ai/ui/context/dialog"
import { DialogNewProject } from "@/components/dialog-new-project"
import { LanguageProvider } from "@/context/language"
import { PlatformProvider, type Platform } from "@/context/platform"

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

const SHOWN = "C:\\Users\\ada\\Documents\\Mango Code"

describe("«Change…» of the new project", () => {
  test("the folder picker opens at the folder the dialog shows", async () => {
    const asked: (string | undefined)[] = []
    const created: string[] = []
    const host = document.createElement("div")
    document.body.append(host)
    const Open = () => {
      const dialog = useDialog()
      onMount(() =>
        dialog.show(() => (
          <DialogNewProject
            create={async (name, parent) => {
              created.push(`${parent}\\${name}`)
              return created[0]
            }}
            defaultFolder={async () => SHOWN}
            chooseFolder={async (start) => {
              asked.push(start)
              return null
            }}
            onCreated={() => undefined}
          />
        )),
      )
      return null
    }
    dispose = render(
      () => (
        <PlatformProvider value={{ platform: "web" } as Platform}>
          <LanguageProvider>
            <DialogProvider>
              <Open />
            </DialogProvider>
          </LanguageProvider>
        </PlatformProvider>
      ),
      host,
    )
    await new Promise((resolve) => setTimeout(resolve, 0))
    const change = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "Change…")
    expect(change).toBeDefined()
    change!.click()
    expect(asked).toEqual([SHOWN])
    expect(SHOWN.split("\\").length).toBe(5)
    // the project is made in the folder shown, with a backslash before its name
    const name = document.body.querySelector<HTMLInputElement>("input")!
    name.value = "site"
    name.dispatchEvent(new Event("input", { bubbles: true }))
    document.body.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }))
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(created).toEqual(["C:\\Users\\ada\\Documents\\Mango Code\\site"])
  })

  test("the button is there with no name, and says what is missing instead of doing nothing", async () => {
    const created: string[] = []
    const host = document.createElement("div")
    document.body.append(host)
    const Open = () => {
      const dialog = useDialog()
      onMount(() =>
        dialog.show(() => (
          <DialogNewProject
            create={async (name) => void created.push(name) ?? name}
            defaultFolder={async () => SHOWN}
            chooseFolder={async () => null}
            onCreated={() => undefined}
          />
        )),
      )
      return null
    }
    dispose = render(
      () => (
        <PlatformProvider value={{ platform: "web" } as Platform}>
          <LanguageProvider>
            <DialogProvider>
              <Open />
            </DialogProvider>
          </LanguageProvider>
        </PlatformProvider>
      ),
      host,
    )
    await new Promise((resolve) => setTimeout(resolve, 0))
    const submit = document.body.querySelector<HTMLButtonElement>('button[type="submit"]')!
    expect(submit.disabled).toBe(false)
    document.body.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }))
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(document.body.querySelector('[role="alert"]')?.textContent).toBe("Write a name for the project.")
    expect(created).toEqual([])
  })
})
