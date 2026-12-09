import { expect, test } from "bun:test"
import { createEffect, createRoot } from "solid-js"
import { createReader } from "@/context/mango"

// An effect that throws while the state is shown must not stop the announcements that follow: the interface would stay on
// the state it had until someone clicked. (Effects run only in the browser build, hence this folder.)
test("a state shown by an effect that throws does not stop the announcements that follow", async () => {
  let announce: ((type: string, properties: unknown) => void) | undefined
  const errors: unknown[] = []
  const log = console.error
  console.error = (...args: unknown[]) => void errors.push(args)
  try {
    await createRoot(async (dispose) => {
      // nothing listens at this address: the first read fails, and the states come only as announced
      const reader = createReader(
        () => ({ url: "http://127.0.0.1:9/", http: {} }),
        (handler) => {
          announce = handler
          return () => {}
        },
      )
      createEffect(() => {
        if (reader.state()?.revision === 21) throw new Error("an effect failed")
      })
      await Bun.sleep(0)
      const at = (revision: number) => ({ revision, catalog_revision: 0, model: { phase: "none" }, downloads: [] })
      announce?.("mango.state", at(21))
      announce?.("mango.state", at(22))
      expect(reader.state()?.revision).toBe(22)
      dispose()
    })
  } finally {
    console.error = log
  }
  expect(errors.length).toBeGreaterThan(0)
})
