import { afterEach, describe, expect, test } from "bun:test"
import { createResource, Suspense } from "solid-js"
import { render } from "solid-js/web"
import { quiet } from "@/utils/quiet-resource"

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

describe("a quiet resource", () => {
  test("never blanks the page it is on: neither while it is first read nor while it is read again", async () => {
    const reads: PromiseWithResolvers<string>[] = []
    let again = () => {}
    const Page = () => {
      const [resource, { refetch }] = createResource(
        () => {
          const read = Promise.withResolvers<string>()
          reads.push(read)
          return read.promise
        },
        { initialValue: undefined as string | undefined },
      )
      again = () => void refetch()
      const value = quiet(resource)
      return (
        <p>
          page {value() ?? "empty"} {value.loading ? "reading" : "read"}
        </p>
      )
    }
    const host = document.body.appendChild(document.createElement("div"))
    dispose = render(
      () => (
        <Suspense fallback="blank">
          <Page />
        </Suspense>
      ),
      host,
    )
    expect(host.textContent).toBe("page empty reading")

    reads[0].resolve("one")
    await settle()
    expect(host.textContent).toBe("page one read")

    again()
    await settle()
    expect(host.textContent).toBe("page one reading")
  })

  test("a read that gives nothing leaves what was shown", async () => {
    const answers: (string | undefined)[] = ["one", undefined]
    let again = () => {}
    const Page = () => {
      const [resource, { refetch }] = createResource(async () => answers.shift(), { initialValue: undefined as string | undefined })
      again = () => void refetch()
      const value = quiet(resource)
      return <p>page {value() ?? "empty"}</p>
    }
    const host = document.body.appendChild(document.createElement("div"))
    dispose = render(() => <Page />, host)
    await settle()
    await settle()
    expect(host.textContent).toBe("page one")

    again()
    await settle()
    await settle()
    expect(host.textContent).toBe("page one")
  })
})
