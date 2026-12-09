import { afterAll, expect, test } from "bun:test"
import http from "node:http"
import type { AddressInfo } from "node:net"
import { createRoot } from "solid-js"
import { createReader } from "./mango"

// A local server stands in for the agent: it answers the state, counts how many times it was read, and can be made to
// answer 503 (the agent up before the app). The announcements come through the stub of the agent's event stream.
let reads = 0
let refusing = false
const stateAt = (revision: number, model: unknown) => ({
  revision,
  catalog_revision: 1,
  model,
  default_model: null,
  downloads: [],
})
const ready = { phase: "ready", model: "a", label: "A", where: { placement: "cpu", gpus: [], context: 4096 }, notice: null }
const server = http.createServer((request, response) => {
  if (request.method === "OPTIONS") {
    response.writeHead(204, { "access-control-allow-origin": "*", "access-control-allow-headers": "*" })
    return response.end()
  }
  const answer = (status: number, body: unknown) => {
    response.writeHead(status, { "content-type": "application/json", "access-control-allow-origin": "*" })
    response.end(JSON.stringify(body))
  }
  const path = new URL(request.url ?? "", "http://localhost").pathname
  if (path === "/mango/state") {
    reads++
    return refusing ? answer(503, { error: { message: "the app is not answering" } }) : answer(200, stateAt(10, ready))
  }
  if (path === "/mango/models") return answer(200, { models: [{ key: "a", label: "A", present: true, bytes: 1, verdict: { fits: true, where: null, reason: "", speed: null, fastest: false }, choices: { where: "auto", gpus: [], context: null, style: "recommended", reasoning: null, sampling: {} }, limits: { where: ["auto"], context: [4096], reasoning: [] } }] })
  if (path === "/mango/computer") return answer(200, { gpus: [], cpu: "cpu", cores: 8, ram_mib: 1024, disk: { path: "C:\\m", used_bytes: 1, free_bytes: 1 }, engine: { label: "llama.cpp", installed: true } })
  answer(404, {})
})
await new Promise<void>((done) => server.listen(0, "127.0.0.1", done))
const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`
afterAll(() => {
  server.closeAllConnections()
  server.close()
})

/** The reader with the stream of the agent in its hands: `say` is an event of the stream. */
function start() {
  let handler: ((type: string, properties: unknown) => void) | undefined
  const { reader, dispose } = createRoot((dispose) => ({
    reader: createReader(
      () => ({ url, http: {} }),
      (next) => {
        handler = next
        return () => {}
      },
    ),
    dispose,
  }))
  return { reader, dispose, say: (type: string, properties?: unknown) => handler?.(type, properties) }
}

const until = async (done: () => boolean) => {
  for (let i = 0; i < 300 && !done(); i++) await Bun.sleep(10)
  expect(done()).toBe(true)
}

test("the state follows what the app announces, with no read of it after the first", async () => {
  reads = 0
  const { reader, dispose, say } = start()
  await until(() => reader.state()?.revision === 10)
  expect(reads).toBe(1)
  say("mango.state", stateAt(11, { phase: "loading", model: "b", label: "B", seconds: 2, where: null }))
  expect(reader.state()?.model).toMatchObject({ phase: "loading", seconds: 2 })
  say("mango.state", stateAt(12, { phase: "loading", model: "b", label: "B", seconds: 3, where: null }))
  say("mango.state", stateAt(13, ready))
  expect(reader.state()?.model.phase).toBe("ready")
  // an announcement older than the one shown is left out
  say("mango.state", stateAt(12, { phase: "none" }))
  expect(reader.state()?.revision).toBe(13)
  await Bun.sleep(1200)
  expect(reads).toBe(1)
  dispose()
})

test("the app up after the agent: the stream that connects reads the state, and nothing waits for a click", async () => {
  refusing = true
  reads = 0
  const { reader, dispose, say } = start()
  await until(() => reads >= 1)
  expect(reader.state()).toBeUndefined()
  refusing = false
  say("server.connected")
  await until(() => reader.state()?.model.phase === "ready")
  dispose()
})

test("a stream to the app that was cut shows nothing until the state comes again, even a lower revision", async () => {
  const { reader, dispose, say } = start()
  await until(() => reader.state() !== undefined)
  say("mango.state.lost")
  expect(reader.state()).toBeUndefined()
  expect(reader.failed()).toBe(true)
  say("mango.state", stateAt(1, ready))
  expect(reader.state()?.revision).toBe(1)
  expect(reader.failed()).toBe(false)
  dispose()
})

test("after the stream connects again the state read is shown even if its revision is lower: the app may have started again", async () => {
  reads = 0
  const { reader, dispose, say } = start()
  await until(() => reader.state()?.revision === 10)
  say("mango.state", stateAt(20, { phase: "none" }))
  expect(reader.state()?.revision).toBe(20)
  say("server.connected")
  await until(() => reader.state()?.revision === 10)
  say("mango.state", stateAt(11, { phase: "loading", model: "b", label: "B", seconds: 0, where: null }))
  expect(reader.state()?.model.phase).toBe("loading")
  dispose()
})

test("the seconds of a load count on in the page between two states, and the next state says them again", async () => {
  const { reader, dispose, say } = start()
  await until(() => reader.state()?.revision === 10)
  say("mango.state", stateAt(11, { phase: "loading", model: "b", label: "B", seconds: 2, where: null }))
  await Bun.sleep(2300)
  const counted = reader.state()?.model
  expect(counted?.phase === "loading" && counted.seconds).toBeGreaterThanOrEqual(4)
  say("mango.state", stateAt(12, { phase: "loading", model: "b", label: "B", seconds: 3, where: null }))
  expect(reader.state()?.model).toMatchObject({ seconds: 3 })
  say("mango.state", stateAt(13, ready))
  await Bun.sleep(1200)
  expect(reader.state()?.model.phase).toBe("ready")
  dispose()
})
