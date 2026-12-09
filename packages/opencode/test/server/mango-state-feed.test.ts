import { describe, expect, test } from "bun:test"
import { sseData, startMangoStateFeed, STATE_EVENT, STATE_LOST_EVENT } from "../../src/server/shared/mango-state-feed"

// mango-code: the app's announcements of the model state, republished by the agent (shared/mango-state-feed.ts).
const stream = (chunks: string[]) =>
  new ReadableStream<Uint8Array>({
    start(controller) {
      chunks.forEach((chunk) => controller.enqueue(new TextEncoder().encode(chunk)))
      controller.close()
    },
  })

const until = async (done: () => boolean) => {
  for (let i = 0; i < 200 && !done(); i++) await Bun.sleep(10)
  expect(done()).toBe(true)
}

describe("server-sent events", () => {
  test("the data of each event, wherever the chunks are cut; comments and other fields are left out", async () => {
    const data: string[] = []
    for await (const item of sseData(stream([': still here\n\nda', 'ta: {"a":1}\n\nid: 7\ndata: {"b":', '2}\n\n', "event: x\n\n"]))) data.push(item)
    expect(data).toEqual(['{"a":1}', '{"b":2}'])
  })
})

describe("the feed of the state", () => {
  test("each state of the app is announced; a stream that is cut is announced, and opened again", async () => {
    let opened = 0
    const server = Bun.serve({
      port: 0,
      hostname: "127.0.0.1",
      fetch(request) {
        expect(new URL(request.url).pathname).toBe("/control/events")
        opened++
        return new Response(stream([`data: {"revision":${opened}}\n\n`, `data: {"revision":${opened + 10}}\n\n`]), {
          headers: { "content-type": "text/event-stream" },
        })
      },
    })
    const heard: { type: string; properties: unknown }[] = []
    const stop = startMangoStateFeed(`http://127.0.0.1:${server.port}`, (type, properties) => heard.push({ type, properties }))
    try {
      await until(() => heard.filter((item) => item.type === STATE_EVENT).length >= 4)
      expect(heard.slice(0, 4)).toEqual([
        { type: STATE_EVENT, properties: { revision: 1 } },
        { type: STATE_EVENT, properties: { revision: 11 } },
        { type: STATE_LOST_EVENT, properties: {} },
        { type: STATE_EVENT, properties: { revision: 2 } },
      ])
    } finally {
      stop()
      server.stop(true)
    }
  })

  test("an app that does not answer is waited for without a word, and nothing starts without an app", async () => {
    const heard: string[] = []
    const stop = startMangoStateFeed("http://127.0.0.1:1", (type) => heard.push(type))
    await Bun.sleep(700)
    stop()
    expect(heard).toEqual([])
    expect(startMangoStateFeed(undefined, (type) => heard.push(type))).toBeInstanceOf(Function)
    expect(heard).toEqual([])
  })
})
