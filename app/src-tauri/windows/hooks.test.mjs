// Test of the installer's hooks: node --test app/src-tauri/windows/hooks.test.mjs
// Two kinds of test, both with the makensis that `tauri build` downloads (pinned below, fetched into the temporary folder
// unless MAKENSIS says where one is):
// - hooks.test.nsi is a small installer and uninstaller of its own that call the hooks; they run on a data folder in a
//   temporary folder, and nothing of an installed app is touched;
// - the real installer.nsi of Tauri's template, rendered with the hooks, is compiled to see that the hooks are wired in
//   (it is never run: that needs a built bundle, and it would act on the PC it runs on).
import assert from "node:assert/strict"
import { createHash } from "node:crypto"
import { spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"
import zlib from "node:zlib"

const here = path.dirname(fileURLToPath(import.meta.url))
const NSIS = { url: "https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip", sha1: "db14f8af2ea346b786c6ae19343f61aaf5e09b8e", folder: "nsis-3.13" }

/** The makensis of the NSIS that the pinned `tauri-cli` uses: downloaded once, checked by hash, kept in the temporary folder. */
async function pinnedNsis() {
  const root = path.join(os.tmpdir(), `mango-${NSIS.folder}`)
  const exe = path.join(root, NSIS.folder, "makensis.exe")
  if (fs.existsSync(exe)) return exe
  const answer = await fetch(NSIS.url)
  assert.ok(answer.ok, `${NSIS.url}: ${answer.status}`)
  const bytes = Buffer.from(await answer.arrayBuffer())
  assert.equal(createHash("sha1").update(bytes).digest("hex"), NSIS.sha1, `${NSIS.url} is not the file that was pinned`)
  const partial = `${root}.${process.pid}`
  fs.mkdirSync(partial, { recursive: true })
  fs.writeFileSync(path.join(partial, "nsis.zip"), bytes)
  const unpacked = spawnSync(path.join(process.env.SystemRoot, "System32", "tar.exe"), ["-xf", "nsis.zip"], { cwd: partial, encoding: "utf8", windowsHide: true })
  assert.equal(unpacked.status, 0, `${unpacked.stdout}${unpacked.stderr}`)
  fs.rmSync(path.join(partial, "nsis.zip"))
  fs.rmSync(root, { recursive: true, force: true })
  fs.renameSync(partial, root)
  return exe
}

const skip = process.platform !== "win32" && !process.env.MAKENSIS && "needs Windows (or MAKENSIS)"
const makensis = skip ? "" : (process.env.MAKENSIS ?? (await pinnedNsis()))

/** A temporary folder with the installer built from hooks.test.nsi in it; `run` starts it or its uninstaller. */
function harness() {
  assert.ok(fs.existsSync(makensis), `no makensis at ${makensis} (set MAKENSIS)`)
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "mango-hooks-"))
  const key = `Software\\MangoCodeHooksTest-${path.basename(work)}`
  const setup = path.join(work, "setup-test.exe")
  const built = spawnSync(makensis, ["/V2", `/DOUT=${setup}`, `/DKEY=${key}`, path.join(here, "hooks.test.nsi")], { encoding: "utf8", windowsHide: true })
  assert.equal(built.status, 0, `${built.stdout}${built.stderr}`)
  const run = (exe, args, env = {}) => {
    const { MANGO_REINSTALL: _, ...clean } = process.env
    const ran = spawnSync(exe, args, { encoding: "utf8", windowsHide: true, timeout: 120_000, env: { ...clean, ...env } })
    assert.equal(ran.status, 0, `${exe} ${args.join(" ")}: ${ran.stdout}${ran.stderr}`)
  }
  return {
    work,
    run: (exe, args, env) => run(path.join(work, exe), args, env),
    runIn: (folder, exe, args, env) => run(path.join(folder, exe), args, env),
    decision: (folder = work) => fs.readFileSync(path.join(folder, "decision.txt"), "utf8"),
    data: path.join(work, "data"),
    /** Says, in the test's own registry key, where the installed version is. */
    installedAt: (folder) => spawnSync("reg", ["add", `HKCU\\${key}`, "/ve", "/d", folder, "/f"], { windowsHide: true }),
    cleanup: () => {
      spawnSync("reg", ["delete", `HKCU\\${key}`, "/f"], { windowsHide: true })
      fs.rmSync(work, { recursive: true, force: true })
    },
  }
}

const put = (root, files) =>
  Object.entries(files).forEach(([name, text]) => {
    fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true })
    fs.writeFileSync(path.join(root, name), text)
  })

/** The files below `root`, sorted, with a link named as such and never entered. */
const listing = (root, at = "") =>
  fs
    .readdirSync(path.join(root, at), { withFileTypes: true })
    .flatMap((e) => {
      const rel = at ? `${at}/${e.name}` : e.name
      return e.isSymbolicLink() ? [`${rel} (link)`] : e.isDirectory() ? listing(root, rel) : [rel]
    })
    .sort()

test("freeing the space deletes engines, engine state and logs, and leaves models, conversations and settings", { skip }, () => {
  const h = harness()
  try {
    put(h.data, {
      "models/whisper/ggml-small.bin": "w",
      "models/model.gguf": "m",
      "engine/llama/llama-server.exe": "e",
      "engine/llama/bin/x.dll": "d",
      "slots/model.bin": "s",
      "memory/model/state": "k",
      "logs/agent.log": "l",
      "agent/data/opencode/opencode.db": "chat",
      "agent/config/c": "c",
      "settings.json": "{}",
      "choices.json": "{}",
      "user-models.json": "[]",
    })
    fs.chmodSync(path.join(h.data, "logs/agent.log"), 0o444)
    h.run("setup-test.exe", ["/S"])
    h.run("uninstall-test.exe", ["/S", "/FREE", `_?=${h.work}`])
    assert.deepEqual(listing(h.data), [
      "agent/config/c",
      "agent/data/opencode/opencode.db",
      "choices.json",
      "models/model.gguf",
      "models/whisper/ggml-small.bin",
      "settings.json",
      "user-models.json",
    ])
  } finally {
    h.cleanup()
  }
})

test("freeing the space removes a link as a link and never enters what it points to", { skip }, () => {
  const h = harness()
  try {
    const outside = path.join(h.work, "outside")
    put(outside, { "model/Qwen4.gguf": "precious", "engine-elsewhere/llama-server.exe": "e", "slots-elsewhere/a.bin": "s", "logs-elsewhere/l.log": "l" })
    put(h.data, { "models/mine.gguf": "m", "engine/own.txt": "x", "memory/own/state": "k", "settings.json": "{}" })
    const link = (at, target) => fs.symlinkSync(path.join(outside, target), path.join(h.data, at), "junction")
    link("models/Qwen4", "model")
    link("engine/elsewhere", "engine-elsewhere")
    link("slots", "slots-elsewhere")
    link("memory/own/link", "model")
    link("logs", "logs-elsewhere")

    h.run("setup-test.exe", ["/S"])
    h.run("uninstall-test.exe", ["/S", "/FREE", `_?=${h.work}`])

    assert.deepEqual(listing(outside), ["engine-elsewhere/llama-server.exe", "logs-elsewhere/l.log", "model/Qwen4.gguf", "slots-elsewhere/a.bin"], "what the links pointed to is whole")
    for (const gone of ["engine", "slots", "memory", "logs"]) assert.ok(!fs.existsSync(path.join(h.data, gone)), `${gone} went, links included`)
    assert.deepEqual(listing(h.data), ["models/Qwen4 (link)", "models/mine.gguf", "settings.json"], "a link in the models folder is left where it is")
  } finally {
    h.cleanup()
  }
})

test("the install section replaces the program files of the previous version without entering a link", { skip }, () => {
  const h = harness()
  try {
    const outside = path.join(h.work, "outside")
    put(outside, { "kept/notes.txt": "mine" })
    put(h.work, { "inst/resources/old-skill.md": "x", "inst/resources/sub/a.js": "x", "inst/mango-code.exe": "app" })
    fs.symlinkSync(path.join(outside, "kept"), path.join(h.work, "inst/resources/sub/link"), "junction")

    h.run("setup-test.exe", ["/S", "/PRE"])

    assert.deepEqual(listing(outside), ["kept/notes.txt"], "what the link pointed to is whole")
    assert.deepEqual(listing(path.join(h.work, "inst")), ["mango-code.exe"], "the resources went, and nothing else of the install folder")
  } finally {
    h.cleanup()
  }
})

test("the install section asks whether the app is running before it removes anything", { skip }, () => {
  const h = harness()
  try {
    put(h.work, { "inst/resources/skill.md": "x", "inst/mango-code.exe": "app" })

    h.run("setup-test.exe", ["/S", "/PRE"])

    assert.equal(fs.readFileSync(path.join(h.work, "check.txt"), "utf8"), "1", "the resources were still there when the check ran")
    assert.ok(!fs.existsSync(path.join(h.work, "inst/resources")), "and they went after it")
  } finally {
    h.cleanup()
  }
})

test("the uninstaller treats only a user's uninstall as one", { skip }, () => {
  const cases = [
    { name: "the user uninstalls", args: [], env: {}, user: true },
    { name: "an update (/UPDATE)", args: ["/UPDATE"], env: {}, user: false },
    { name: "passive mode (/P)", args: ["/P"], env: {}, user: false },
    { name: "passive update", args: ["/P", "/UPDATE"], env: {}, user: false },
    { name: "an installer started it", args: [], env: { MANGO_REINSTALL: "1" }, user: false },
  ]
  const h = harness()
  try {
    h.run("setup-test.exe", ["/S"])
    for (const c of cases) {
      h.run("uninstall-test.exe", ["/S", ...c.args, `_?=${h.work}`], c.env)
      assert.equal(h.decision(), c.user ? "1" : "0", c.name)
    }
  } finally {
    h.cleanup()
  }
})

test("an installer's uninstaller is not a user's uninstall, and the mark does not outlive the install section", { skip }, () => {
  for (const [name, args, user] of [
    ["no installer window: nothing marked", ["/S", "/RUN"], "1"],
    ["the installer window opened", ["/S", "/MARK", "/RUN"], "0"],
    ["the install section ran before the uninstaller", ["/S", "/MARK", "/PRE", "/RUN"], "1"],
  ]) {
    const h = harness()
    try {
      h.run("setup-test.exe", args)
      assert.equal(h.decision(), user, name)
    } finally {
      h.cleanup()
    }
  }
})

test("the installer window replaces the installed uninstaller by one that knows the mark", { skip }, () => {
  const h = harness()
  try {
    const installed = path.join(h.work, "installed")
    put(installed, { "uninstall.exe": "an uninstaller of an older version", "mango-code.exe": "app" })
    assert.equal(h.installedAt(installed).status, 0)

    h.run("setup-test.exe", ["/S", "/MARK"])

    const now = fs.readFileSync(path.join(installed, "uninstall.exe"))
    assert.equal(now.subarray(0, 2).toString(), "MZ", "it is a program now")
    assert.equal(fs.readFileSync(path.join(installed, "mango-code.exe"), "utf8"), "app", "nothing else of the install folder is touched")
    h.runIn(installed, "uninstall.exe", ["/S", `_?=${installed}`], { MANGO_REINSTALL: "1" })
    assert.equal(h.decision(installed), "0", "and as the installer's uninstaller it asks nothing")
  } finally {
    h.cleanup()
  }
})

test("no installed version, or one with no uninstaller, is not an error and nothing is written", { skip }, () => {
  const h = harness()
  try {
    h.run("setup-test.exe", ["/S", "/MARK"])
    const empty = path.join(h.work, "empty")
    fs.mkdirSync(empty)
    assert.equal(h.installedAt(empty).status, 0)
    h.run("setup-test.exe", ["/S", "/MARK"])
    assert.deepEqual(listing(empty), [])
  } finally {
    h.cleanup()
  }
})

// The real template, pinned to the version of `tauri-cli` that .github/workflows/release.yml installs. It is fetched
// once, checked against its hash and kept in the temporary folder.
const TAURI = "tauri-cli-v2.13.0"
// The files of the template as the bundler writes them next to the rendered installer.nsi: the ones under `includes/`
// (not handlebars templates) sit beside it, the language files under `languages/` are the bundler's own copies.
const TEMPLATE = {
  "installer.nsi": "c9de2fe1eb581c8a0b23efb1d9eae010a1b8f5b559db19c93de1abd802b6a551",
  "includes/FileAssociation.nsh": "85ce72519d5461b5777f95123176b5536de163abd9a4742f9235453c4ddf56d8",
  "includes/console.nsh": "b23192c9d18dd0331d7607a09cb3ba6768c597683bbec441c00b0efb652b9091",
  "includes/context.nsh": "618a5c75d89a6e855bb4db747282aef9d6cfe0bc9a6a658aa756b9605938cfc5",
  "includes/dpi.nsh": "3dd5d00b70cad561022bdee8c6afd20e5725af20d1be60ddc0350a0fe85313e4",
  "includes/process.nsh": "b10a1363d8ec5db84d47a7317c1bc854c49cc5e399022fa4b166bca808bee242",
  "includes/shell.nsh": "9d02c01020857e166dd55f16adabcc638a93e03f3c4463ced82cfbe7e946eaaf",
  "includes/shortcuts.nsh": "030b345ba2caf1b4abeba2f5ca06bf6523bdc97cabeb0b8a4856e61b118361e9",
  "includes/utils.nsh": "ca5f29682c83f8ef771cd573aa87c93e85171c1ebde45685413abe42d5b5fd66",
  "includes/webview2.nsh": "10ca68eaca5078fef815856141bdbf39b3a5f09aa8d639b18ea26c7c92847bf7",
  "includes/pages/reinstall.nsh": "ef3ae6ec4837a4683d4ab4dc1d50b7f8edfeae1dbd93f8fa6a1f89879e199248",
  "includes/pages/uninstall-confirm.nsh": "4950a77c9e21a2ea07544516314656749ad8d7d3e78ad04bcdc8816946e22d1c",
  "languages/English.nsh": "cb3883ba3437c0476fc762017a905bdf946e09c852857ad95886c35c91d052e9",
  "languages/Italian.nsh": "7e05097f534f1dd693ee735f294135064a0ef5e3fe2bae6211ea80b6c7288b37",
}
// The bundler downloads the plugin as a zip and checks the DLL of its target; the zip is read in memory because an
// anti-virus may quarantine it once it is written to disk.
const UTILS = {
  url: "https://github.com/tauri-apps/nsis-tauri-utils/releases/download/nsis_tauri_utils-v0.6.1/nsis_tauri_utils.zip",
  zip: "83aede92017ac290a7f2bd606b01950cab2c0e88093d5f2dc9d2ae83bd94db96",
  target: "x86-unicode",
  dll: "fc918620b9b0cf5166bf2d341e961c60a10b27161f668225e6bff41e5371a8b9",
}

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex")

async function download(url, hash) {
  const answer = await fetch(url)
  assert.ok(answer.ok, `${url}: ${answer.status}`)
  const bytes = Buffer.from(await answer.arrayBuffer())
  assert.equal(sha256(bytes), hash, `${url} is not the file that was pinned`)
  return bytes
}

async function fetched(url, hash, into) {
  if (fs.existsSync(into) && sha256(fs.readFileSync(into)) === hash) return
  fs.mkdirSync(path.dirname(into), { recursive: true })
  fs.writeFileSync(into, await download(url, hash))
}

/** One file of a zip, read through its central directory. */
function unzipped(zip, name) {
  const end = zip.lastIndexOf(Buffer.from("PK\x05\x06"))
  let at = zip.readUInt32LE(end + 16)
  for (let entries = zip.readUInt16LE(end + 10); entries > 0; entries--) {
    const nameLength = zip.readUInt16LE(at + 28)
    if (zip.toString("utf8", at + 46, at + 46 + nameLength) === name) {
      const local = zip.readUInt32LE(at + 42)
      const start = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28)
      const raw = zip.subarray(start, start + zip.readUInt32LE(at + 20))
      return zip.readUInt16LE(at + 10) === 8 ? zlib.inflateRawSync(raw) : raw
    }
    at += 46 + nameLength + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32)
  }
  assert.fail(`${name} is not in the zip`)
}

/** The template with the values `tauri build` would give it, and the hooks of this folder. */
function render(source, folder, hooks, out) {
  const values = {
    compression: "lzma", product_name: "Mango Code", version: "0.0.1", version_with_build: "0.0.1.0", install_mode: "currentUser",
    main_binary_name: "mango-code", main_binary_path: path.join(folder, "mango-code.exe"), bundle_id: "dev.mango.code", out_file: out,
    arch: "x64", installer_target: UTILS.target, unicode: "true", tauri_dir: folder, allow_downgrades: "true", display_language_selector: "false",
    manufacturer: "Mango", install_webview2_mode: "skip", estimated_size: "1", installer_hooks: hooks,
  }
  const lists = {
    additional_plugins_paths: [path.join(folder, "plugins", UTILS.target)],
    languages: ["Italian", "English"],
    language_files: ["Italian", "English"].map((l) => path.join(folder, "languages", `${l}.nsh`)),
  }
  const tag = /\{\{\s*(.*?)\s*~?\}\}/gs
  const parse = (text, at) => {
    const nodes = []
    let otherwise
    let branch = nodes
    for (let m; (m = (tag.lastIndex = at, tag.exec(text))); ) {
      branch.push(text.slice(at, m.index))
      at = tag.lastIndex
      if (m[1].startsWith("#")) {
        const inner = parse(text, at)
        branch.push({ open: m[1], nodes: inner.nodes, otherwise: inner.otherwise })
        at = inner.at
      } else if (m[1] === "else") branch = otherwise = []
      else if (m[1].startsWith("/")) return { nodes, otherwise, at }
      else branch.push({ name: m[1] })
    }
    branch.push(text.slice(at))
    return { nodes, otherwise, at: text.length }
  }
  const draw = (nodes, item) =>
    nodes
      .map((n) => {
        if (typeof n === "string") return n
        if (n.name !== undefined) return n.name === "this" ? item : (values[n.name] ?? "")
        const [kind, name] = n.open.slice(1).split(/\s+/)
        return kind === "each" ? (lists[name] ?? []).map((one) => draw(n.nodes, one)).join("") : draw(values[name] ? n.nodes : (n.otherwise ?? []))
      })
      .join("")
  return draw(parse(source, 0).nodes)
}

test("the real template reaches the hooks: the window mark, the install section and the uninstaller's question", { skip, timeout: 300_000 }, async () => {
  const folder = path.join(os.tmpdir(), `mango-tauri-nsis-${TAURI}`)
  const local = (name) => path.join(folder, name.replace(/^includes\//, ""))
  for (const [name, hash] of Object.entries(TEMPLATE)) await fetched(`https://raw.githubusercontent.com/tauri-apps/tauri/${TAURI}/crates/tauri-bundler/src/bundle/windows/nsis/${name}`, hash, local(name))
  const dll = path.join(folder, "plugins", UTILS.target, "nsis_tauri_utils.dll")
  if (!fs.existsSync(dll) || sha256(fs.readFileSync(dll)) !== UTILS.dll) {
    const bytes = unzipped(await download(UTILS.url, UTILS.zip), `Plugins/${UTILS.target}/nsis_tauri_utils.dll`)
    assert.equal(sha256(bytes), UTILS.dll, "the plugin is not the file that was pinned")
    fs.mkdirSync(path.dirname(dll), { recursive: true })
    fs.writeFileSync(dll, bytes)
  }
  fs.writeFileSync(path.join(folder, "mango-code.exe"), "app")
  const read = (name) => fs.readFileSync(local(name), "utf8")
  const source = read("installer.nsi")

  // The only place that starts the uninstaller of an installed version is the function of the page that offers it:
  // a silent installer shows no page, so it never starts one. If a new template changes that, this fails. (The
  // WebView2 installer is started from its own include.)
  const reinstall = read("includes/pages/reinstall.nsh")
  const page = reinstall.slice(reinstall.indexOf("Function PageLeaveReinstall"), reinstall.indexOf("FunctionEnd", reinstall.indexOf("Function PageLeaveReinstall")))
  const starts = Object.keys(TEMPLATE)
    .filter((name) => name.endsWith(".nsi") || (name.startsWith("includes/") && name !== "includes/webview2.nsh"))
    .flatMap((name) => read(name).split("\n").filter((line) => /^\s*(Exec|ExecWait|ExecShell|ExecShellWait|nsExec::\w+)\s/.test(line)).map((line) => ({ name, line })))
  assert.equal(starts.length, 2, "the two places that run an uninstaller: the WiX one and the NSIS one")
  for (const { name, line } of starts) assert.ok(name === "includes/pages/reinstall.nsh" && page.includes(line), `a program started outside the reinstall page (${name}): ${line}`)
  assert.ok(/Page custom PageReinstall PageLeaveReinstall/.test(source), "the reinstall page is a page")

  // The template runs the hook at the top of the install section and its own running-app check after it, so the hook
  // asks first, with the macro's signature in this version (the path of the program), before it stops or removes anything.
  const preinstall = fs.readFileSync(path.join(here, "hooks.nsh"), "utf8").match(/!macro NSIS_HOOK_PREINSTALL([\s\S]*?)!macroend/)[1]
  const check = preinstall.indexOf('!insertmacro CheckIfAppIsRunning "$INSTDIR\\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"')
  assert.ok(check >= 0, "the hook asks whether the app is running")
  assert.ok(check < preinstall.indexOf("MANGO_STOP_MCP") && check < preinstall.indexOf("MangoRemoveTree"), "before it stops or removes anything")
  assert.match(read("includes/process.nsh"), /^!macro CheckIfAppIsRunning executablePath productName$/m)
  const section = source.slice(source.indexOf("Section Install"))
  assert.ok(section.indexOf("NSIS_HOOK_PREINSTALL") < section.indexOf("CheckIfAppIsRunning"), "the template runs the hook before its own check")

  for (const name of ["languages/English.nsh", "languages/Italian.nsh"]) assert.ok(!/(?<!\{)\{product_name\}/.test(read(name)), `${name}: a placeholder with single braces reaches the user as it is`)

  const work = fs.mkdtempSync(path.join(os.tmpdir(), "mango-template-"))
  try {
    const script = path.join(folder, "installer.rendered.nsi")
    fs.writeFileSync(script, `﻿${render(source, folder, path.join(here, "hooks.nsh"), path.join(work, "setup.exe"))}`)
    const built = spawnSync(makensis, ["/V2", script], { encoding: "utf8", windowsHide: true, cwd: folder })
    assert.equal(built.status, 0, `${built.stdout}${built.stderr}`)
    // 6010: a function that nothing calls, which is what a hook that is not wired to the template looks like
    assert.ok(!/warning 6010/.test(built.stdout + built.stderr), `a function of the hooks is not called by the template:\n${built.stdout}`)
    assert.ok(fs.existsSync(path.join(work, "setup.exe")))
  } finally {
    fs.rmSync(work, { recursive: true, force: true })
  }
})
