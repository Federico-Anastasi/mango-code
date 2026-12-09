// The plugin for Claude Code (integration/claude-code): its JSON files must parse, and agree with each other and with where the
// installer puts mango-mcp.exe:
// node --test app/scripts/claude-plugin.test.mjs
import assert from "node:assert/strict"
import fs from "node:fs"
import path from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..")
const plugin = path.join(root, "integration", "claude-code")

const jsonFiles = (dir) =>
  fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? jsonFiles(path.join(dir, e.name)) : e.name.endsWith(".json") ? [path.join(dir, e.name)] : []))

const read = (file) => JSON.parse(fs.readFileSync(file, "utf8"))

test("every JSON file of the plugin parses", () => {
  const files = jsonFiles(plugin)
  assert.ok(files.length >= 3, files.join("\n"))
  for (const file of files) assert.doesNotThrow(() => read(file), path.relative(root, file))
})

test("the marketplace points at a plugin folder that has its manifest, and the channel names a server that is declared", () => {
  const market = read(path.join(plugin, ".claude-plugin", "marketplace.json"))
  for (const entry of market.plugins) {
    const folder = path.join(plugin, entry.source)
    const manifest = read(path.join(folder, ".claude-plugin", "plugin.json"))
    assert.equal(manifest.name, entry.name)
    const servers = read(path.join(folder, ".mcp.json")).mcpServers
    for (const channel of manifest.channels ?? []) assert.ok(servers[channel.server], `the channel names ${channel.server}, which .mcp.json does not declare`)
  }
})

test("the server is mango-mcp.exe in the resources folder of a per-user installation", () => {
  const { mcpServers } = read(path.join(plugin, "mango-companions", ".mcp.json"))
  const tauri = read(path.join(root, "app", "src-tauri", "tauri.conf.json"))
  assert.equal(tauri.bundle.windows.nsis.installMode, "currentUser")
  assert.equal(mcpServers.mango.command, `\${LOCALAPPDATA}\\${tauri.productName}\\resources\\mango-mcp.exe`)
})
