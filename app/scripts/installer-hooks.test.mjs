// The installer's hook that frees `resources` for an update must stop the MCP servers of Claude Code's companions that run
// from there, and only those: by the path of the program and by process id, never by name.
// node --test app/scripts/installer-hooks.test.mjs
import assert from "node:assert/strict"
import { spawn, spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"

const hooks = fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "windows", "hooks.nsh"), "utf8")

const preinstall = hooks.match(/!macro NSIS_HOOK_PREINSTALL([\s\S]*?)!macroend/)[1]
const stopLine = hooks.match(/nsExec::Exec `"\$SYSDIR\\WindowsPowerShell\\v1\.0\\powershell\.exe" (.*)`/)?.[1]

test("the update stops the MCP servers before it removes the resources", () => {
  assert.ok(stopLine, "no nsExec of PowerShell in hooks.nsh")
  assert.match(preinstall, /!insertmacro MANGO_STOP_MCP\s+Push "\$INSTDIR\\resources"\s+Call MangoRemoveTree/)
  assert.match(hooks, /SetEnvironmentVariable\(t "MANGO_MCP_EXE", t "\$INSTDIR\\resources\\mango-mcp\.exe"\)/)
})

test("the command stops the program that runs from the installation, not another of the same name", { skip: process.platform !== "win32" }, async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "mcp-hook-"))
  const ping = path.join(process.env.SystemRoot, "System32", "PING.EXE")
  const copy = (name) => {
    const exe = path.join(dir, name, "resources", "mango-mcp.exe")
    fs.mkdirSync(path.dirname(exe), { recursive: true })
    fs.copyFileSync(ping, exe)
    return exe
  }
  const installed = copy("Mango Code")
  const other = copy("elsewhere")
  const run = (exe) => spawn(exe, ["-n", "60", "127.0.0.1"], { stdio: "ignore", windowsHide: true })
  const mine = run(installed)
  const theirs = run(other)
  const exited = (child) => new Promise((done) => (child.exitCode !== null ? done(true) : child.once("exit", () => done(true))))
  try {
    const command = stopLine.replaceAll("$$", "$")
    const stopped = spawnSync("powershell.exe", [command], { env: { ...process.env, MANGO_MCP_EXE: installed }, windowsVerbatimArguments: true, windowsHide: true, encoding: "utf8" })
    assert.equal(stopped.status, 0, stopped.stderr)
    await Promise.race([exited(mine), new Promise((_, no) => setTimeout(() => no(new Error("the server of the installation is still running")), 10_000))])
    assert.equal(theirs.exitCode, null, "the program of another folder was stopped")
  } finally {
    theirs.kill()
    mine.kill()
    await Promise.all([exited(theirs), exited(mine)])
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5 })
  }
})
