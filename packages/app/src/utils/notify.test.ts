import { afterEach, describe, expect, test } from "bun:test"
import { notify } from "./notify"

const win = window as unknown as { __MANGO_DESKTOP__?: object }

const background = () => {
  Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true })
  document.hasFocus = () => false
}

afterEach(() => {
  delete win.__MANGO_DESKTOP__
  Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true })
  document.hasFocus = () => true
})

describe("the notification of an answer or a question", () => {
  test("in the desktop app, with the window behind, it is the app's own notification and the click goes to the page's callback", async () => {
    background()
    const calls: [string, string, (() => void) | undefined][] = []
    win.__MANGO_DESKTOP__ = { notify: async (title: string, body: string, onClick?: () => void) => void calls.push([title, body, onClick]) }
    let clicked = 0
    await notify("Answer ready", "My conversation", () => clicked++)
    expect(calls.map(([title, body]) => [title, body])).toEqual([["Answer ready", "My conversation"]])
    calls[0]![2]!()
    expect(clicked).toBe(1)
  })

  test("in the desktop app, with the window in front, nothing is shown", async () => {
    document.hasFocus = () => true
    const calls: string[] = []
    win.__MANGO_DESKTOP__ = { notify: async (title: string) => void calls.push(title) }
    await notify("Answer ready", "My conversation")
    expect(calls).toEqual([])
  })

  test("a notification the app could not show is logged, not thrown at the caller", async () => {
    background()
    win.__MANGO_DESKTOP__ = { notify: async () => Promise.reject({ code: "io", message: "no" }) }
    const logged: unknown[][] = []
    const error = console.error
    console.error = (...args: unknown[]) => void logged.push(args)
    try {
      await notify("Answer ready")
    } finally {
      console.error = error
    }
    expect(logged[0]?.[0]).toBe("notification not shown")
  })
})
