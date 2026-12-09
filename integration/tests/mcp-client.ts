// A minimal MCP client over stdio, for the tests of `mango-mcp`: it speaks the protocol as Claude Code does (one JSON message per
// line), keeps the notifications the server pushes, and gives every tool call as text.

import { spawn, type ChildProcess } from "node:child_process";

export interface Notification {
  method: string;
  params: any;
}

export class McpClient {
  private process: ChildProcess;
  private buffer = "";
  private next = 1;
  private pending = new Map<number, (message: any) => void>();
  /** Every notification the server sent, in order. */
  readonly notifications: Notification[] = [];
  readonly errors: string[] = [];

  constructor(exe: string, env: Record<string, string>) {
    this.process = spawn(exe, [], { env, stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
    this.process.stdout!.on("data", (chunk) => this.read(chunk.toString()));
    this.process.stderr!.on("data", (chunk) => this.errors.push(chunk.toString()));
  }

  get pid() {
    return this.process.pid!;
  }

  private read(text: string) {
    this.buffer += text;
    for (let end = this.buffer.indexOf("\n"); end >= 0; end = this.buffer.indexOf("\n")) {
      const line = this.buffer.slice(0, end).trim();
      this.buffer = this.buffer.slice(end + 1);
      if (!line) continue;
      const message = JSON.parse(line);
      if (message.id !== undefined && this.pending.has(message.id)) {
        this.pending.get(message.id)!(message);
        this.pending.delete(message.id);
      } else if (message.method && message.id === undefined) this.notifications.push({ method: message.method, params: message.params });
    }
  }

  private send(message: object) {
    this.process.stdin!.write(JSON.stringify(message) + "\n");
  }

  request(method: string, params: object = {}): Promise<any> {
    const id = this.next++;
    return new Promise((ok, ko) => {
      this.pending.set(id, (message) => (message.error ? ko(new Error(JSON.stringify(message.error))) : ok(message.result)));
      this.send({ jsonrpc: "2.0", id, method, params });
    });
  }

  /** The handshake, asking for `version`; returns the server's answer. */
  async initialize(version: string) {
    const answer = await this.request("initialize", { protocolVersion: version, capabilities: {}, clientInfo: { name: "test-client", version: "1" } });
    this.send({ jsonrpc: "2.0", method: "notifications/initialized" });
    return answer;
  }

  /** A tool call: its text, and whether it is an error. */
  async call(name: string, args: object = {}): Promise<{ text: string; error: boolean }> {
    const result = await this.request("tools/call", { name, arguments: args });
    return { text: result.content.map((c: any) => c.text).join("\n"), error: result.isError === true };
  }

  /** The channel messages that arrived, as `{ content, meta }`. */
  channel() {
    return this.notifications.filter((n) => n.method === "notifications/claude/channel").map((n) => n.params as { content: string; meta: Record<string, string> });
  }

  close() {
    this.process.kill();
  }

  /** Ends the server and returns when its process is gone, as Claude Code closed does. */
  async end() {
    const gone = new Promise<void>((done) => (this.process.exitCode !== null ? done() : this.process.once("exit", () => done())));
    this.process.kill();
    await gone;
  }
}
