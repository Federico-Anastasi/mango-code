import { afterAll, expect, spyOn, test } from "bun:test"
import http from "node:http"
import type { AddressInfo } from "node:net"
import { createRoot } from "solid-js"
import { createReader } from "./mango"

// A local server stands in for the agent: the computer does not answer until the test cuts the request, as a browser cuts the
// requests of a page that is reloaded or goes to another address.
const held: http.ServerResponse[] = []
const server = http.createServer((request, response) => {
  if (request.method === "OPTIONS") {
    response.writeHead(204, { "access-control-allow-origin": "*", "access-control-allow-headers": "*" })
    return response.end()
  }
  const path = new URL(request.url ?? "", "http://localhost").pathname
  if (path === "/mango/computer") return void held.push(response)
  response.writeHead(200, { "content-type": "application/json", "access-control-allow-origin": "*" })
  if (path === "/mango/models") return response.end(JSON.stringify({ models: [] }))
  response.end(JSON.stringify({ revision: 1, catalog_revision: 1, model: { phase: "none" }, default_model: null, downloads: [] }))
})
await new Promise<void>((ready) => server.listen(0, "127.0.0.1", ready))
const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`
afterAll(() => {
  server.closeAllConnections()
  server.close()
})

/** A reader whose read of the computer is in flight; `cut` ends that request with no answer, and the errors written meanwhile. */
async function inFlight() {
  const errors = spyOn(console, "error").mockImplementation(() => {})
  const { dispose } = createRoot((dispose) => ({ reader: createReader(() => ({ url, http: {} })), dispose }))
  while (held.length === 0) await Bun.sleep(10)
  const cut = async () => {
    held.splice(0).forEach((response) => response.socket?.destroy())
    await Bun.sleep(200)
    // the reader's own lines: the test's fetch writes its own error for a cut request
    const written = errors.mock.calls.map((call) => String(call[0])).filter((line) => line.startsWith("the computer could not be read"))
    errors.mockRestore()
    dispose()
    return written
  }
  return cut
}

test("a read of the computer that fails is told once in the log", async () => {
  const cut = await inFlight()
  expect(await cut()).toHaveLength(1)
})

test("a read cut because the page is leaving is not an error", async () => {
  const cut = await inFlight()
  window.dispatchEvent(new Event("pagehide"))
  expect(await cut()).toEqual([])
})

/** The reader's failure after the agent answers its read of the computer with 503 and an error of `type`. */
async function answered503(type: string) {
  const errors = spyOn(console, "error").mockImplementation(() => {})
  const { reader, dispose } = createRoot((dispose) => ({ reader: createReader(() => ({ url, http: {} })), dispose }))
  while (held.length === 0) await Bun.sleep(10)
  held.splice(0).forEach((response) => {
    response.writeHead(503, { "content-type": "application/json", "access-control-allow-origin": "*" })
    response.end(JSON.stringify({ error: { message: "a sentence", type } }))
  })
  await Bun.sleep(200)
  const failed = reader.computerFailed()
  errors.mockRestore()
  held.splice(0).forEach((response) => response.socket?.destroy())
  dispose()
  return failed
}

test("the app still reading the computer is slow, the app not answering is a failure", async () => {
  expect(await answered503("still_reading")).toBe(false)
  expect(await answered503("mango_control")).toBe(true)
})

test("a read of the computer that does not come in time is slow, not unreachable", async () => {
  const errors = spyOn(console, "error").mockImplementation(() => {})
  const real = AbortSignal.timeout.bind(AbortSignal)
  const shortened = spyOn(AbortSignal, "timeout").mockImplementation(() => real(100))
  const { reader, dispose } = createRoot((dispose) => ({ reader: createReader(() => ({ url, http: {} })), dispose }))
  while (held.length === 0) await Bun.sleep(10)
  await Bun.sleep(400)
  const written = errors.mock.calls.map((call) => String(call[0])).filter((line) => line.startsWith("the computer could not be read"))
  const failed = reader.computerFailed()
  shortened.mockRestore()
  errors.mockRestore()
  held.splice(0).forEach((response) => response.socket?.destroy())
  dispose()
  expect([failed, written]).toEqual([false, []])
})
