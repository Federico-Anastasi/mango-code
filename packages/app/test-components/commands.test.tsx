import { describe, expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createCommands } from "@/components/settings-page/control"

const gate = () => Promise.withResolvers<void>()

describe("the commands of the settings page", () => {
  test("a command waits for the one before it in its row, and the refusal of the first is still there when the second runs", async () => {
    await createRoot(async (dispose) => {
      const commands = createCommands()
      const first = gate()
      const log: string[] = []
      const one = commands.run("row", async () => {
        log.push("one starts")
        await first.promise
        throw new Error("The disk is full.")
      })
      const two = commands.run("row", async () => {
        log.push("two starts")
        return 2
      })
      await Bun.sleep(5)
      expect(log).toEqual(["one starts"])
      first.resolve()
      await one
      expect(await two).toBe(2)
      expect(log).toEqual(["one starts", "two starts"])
      expect(commands.error("row")).toBe("The disk is full.")
      // a new action of the user begins from a clean row
      const three = commands.run("row", async () => 3)
      expect(commands.error("row")).toBeUndefined()
      await three
      dispose()
    })
  })

  test("rows that share a lane go one after another, each with its own busy flag and refusal", async () => {
    await createRoot(async (dispose) => {
      const commands = createCommands()
      const first = gate()
      const log: string[] = []
      const a = commands.run("card a", async () => void (log.push("a"), await first.promise), "cards")
      const b = commands.run("card b", async () => void log.push("b"), "cards")
      await Bun.sleep(5)
      expect(log).toEqual(["a"])
      expect(commands.busy("card a")).toBe(true)
      first.resolve()
      await Promise.all([a, b])
      expect(log).toEqual(["a", "b"])
      expect(commands.busy("card a") || commands.busy("card b")).toBe(false)
      dispose()
    })
  })

  test("a view that cannot be read again after a command does not leave the row busy, and says so", async () => {
    await createRoot(async (dispose) => {
      const commands = createCommands(async () => {
        throw new Error("The app does not answer.")
      })
      await commands.run("row", async () => 1)
      expect(commands.busy("row")).toBe(false)
      expect(commands.error("row")).toBe("The app does not answer.")
      dispose()
    })
  })
})
