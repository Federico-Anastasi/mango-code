// The CDP client against a fake browser on a free port: no app, no window.
import { afterAll, expect, test } from "bun:test";
import { page } from "./cdp";

const server = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  fetch(request, srv) {
    const url = new URL(request.url);
    if (url.pathname === "/ws") return srv.upgrade(request) ? undefined : new Response("no upgrade", { status: 400 });
    return Response.json([{ id: "one", type: "page", url: "http://fake/", webSocketDebuggerUrl: `ws://127.0.0.1:${srv.port}/ws` }]);
  },
  websocket: {
    message(ws, data) {
      const asked = JSON.parse(String(data));
      if (asked.method === "Runtime.evaluate" && asked.params.expression === "lost") {
        ws.send(JSON.stringify({ id: asked.id, error: { code: -32000, message: "Cannot find context with specified id" } }));
        return;
      }
      ws.send(JSON.stringify({ id: asked.id, result: asked.method === "Runtime.evaluate" ? { result: { value: 42 } } : {} }));
    },
  },
});
afterAll(() => server.stop(true));

test("an answer with a protocol error fails the call with its message, instead of giving undefined", async () => {
  const p = await page(server.port!, () => true, 5_000);
  expect(await p.evaluate("1")).toBe(42);
  await expect(p.evaluate("lost")).rejects.toThrow("Runtime.evaluate: Cannot find context with specified id");
  await expect(p.send("Page.navigate", { url: "x" })).resolves.toEqual({ id: expect.any(Number), result: {} });
  p.close();
});
