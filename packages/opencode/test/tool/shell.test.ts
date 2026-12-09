import { PermissionV1 } from "@opencode-ai/core/v1/permission"
import { describe, expect } from "bun:test"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { Cause, Effect, Exit, Layer } from "effect"
import type * as Scope from "effect/Scope"
import fs from "fs"
import os from "os"
import path from "path"
import { Config } from "@/config/config"
import { Shell } from "@opencode-ai/core/shell"
import { ShellTool } from "../../src/tool/shell"
import { Filesystem } from "@/util/filesystem"
import { provideInstance, testInstanceStoreLayer, tmpdirScoped } from "../fixture/fixture"
import { Agent } from "../../src/agent/agent"
import { Truncate } from "@/tool/truncate"
import { SessionID, MessageID } from "../../src/session/schema"
import { CrossSpawnSpawner } from "@opencode-ai/core/cross-spawn-spawner"
import { FSUtil } from "@opencode-ai/core/fs-util"
import { Plugin } from "../../src/plugin"
import { testEffect } from "../lib/effect"
import { Tool } from "@/tool/tool"
import { RuntimeFlags } from "@/effect/runtime-flags"
import { InstanceStore } from "@/project/instance-store"
import { LeftRunning } from "@/tool/shell/left-running"
import { Session } from "@/session/session"
import { SessionProjector } from "@opencode-ai/core/session/projector"

const shellLayer = Layer.mergeAll(
  LayerNode.compile(
    LayerNode.group([
      CrossSpawnSpawner.node,
      FSUtil.node,
      Plugin.node,
      Truncate.node,
      Config.node,
      Agent.node,
      RuntimeFlags.node,
      Session.node,
      SessionProjector.node,
    ]),
  ),
  testInstanceStoreLayer,
)
const it = testEffect(shellLayer)
type ShellTestServices =
  | (typeof shellLayer extends Layer.Layer<infer ROut, infer _E, infer _RIn> ? ROut : never)
  | InstanceStore.Service
  | Scope.Scope

const initShell = Effect.fn("ShellToolTest.init")(function* () {
  const info = yield* ShellTool
  return yield* info.init()
})

const initBash = initShell

const run = Effect.fn("ShellToolTest.run")(function* (
  args: Tool.InferParameters<typeof ShellTool>,
  next: Tool.Context = ctx,
) {
  const bash = yield* initShell()
  return yield* bash.execute(args, next)
})

const runIn = <A, E, R>(directory: string, self: Effect.Effect<A, E, R>) => self.pipe(provideInstance(directory))

const fail = Effect.fn("ShellToolTest.fail")(function* (
  args: Tool.InferParameters<typeof ShellTool>,
  next: Tool.Context = ctx,
) {
  const exit = yield* run(args, next).pipe(Effect.exit)
  if (Exit.isFailure(exit)) {
    const err = Cause.squash(exit.cause)
    return err instanceof Error ? err : new Error(String(err))
  }
  throw new Error("expected command to fail")
})

const ctx = {
  sessionID: SessionID.make("ses_test"),
  messageID: MessageID.make("msg_test"),
  callID: "",
  agent: "build",
  abort: AbortSignal.any([]),
  messages: [],
  metadata: () => Effect.void,
  ask: () => Effect.void,
}

Shell.acceptable.reset()
const quote = (text: string) => `"${text}"`
const squote = (text: string) => `'${text}'`
const projectRoot = path.join(__dirname, "../..")
const bin = quote(process.execPath.replaceAll("\\", "/"))
const bash = (() => {
  const shell = Shell.acceptable()
  if (Shell.name(shell) === "bash") return shell
  return Shell.gitbash()
})()
// Git Bash mounts /tmp on the process's TEMP or on the user's own temporary folder, and which one is not stable from one
// start of bash to the next on the same computer: the permission is for one of the two, never for a path read literally.
const gitBashTmps = () =>
  [os.tmpdir(), ...(process.env.LOCALAPPDATA ? [path.join(process.env.LOCALAPPDATA, "Temp")] : [])].map((dir) =>
    glob(path.join(dir, "*")),
  )
const shells = (() => {
  if (process.platform !== "win32") {
    const shell = Shell.acceptable()
    return [{ label: Shell.name(shell), shell }]
  }

  const list = [bash, Bun.which("pwsh"), Bun.which("powershell"), process.env.COMSPEC || Bun.which("cmd.exe")]
    .filter((shell): shell is string => Boolean(shell))
    .map((shell) => ({ label: Shell.name(shell), shell }))

  return list.filter(
    (item, i) => list.findIndex((other) => other.shell.toLowerCase() === item.shell.toLowerCase()) === i,
  )
})()
const PS = new Set(["pwsh", "powershell"])
const ps = shells.filter((item) => PS.has(item.label))
const cmdShell = shells.find((item) => item.label === "cmd")

const sh = () => Shell.name(Shell.acceptable())
const evalarg = (text: string) => (sh() === "cmd" ? quote(text) : squote(text))

const fill = (mode: "lines" | "bytes", n: number) => {
  const code =
    mode === "lines"
      ? "console.log(Array.from({length:Number(Bun.argv[1])},(_,i)=>i+1).join(String.fromCharCode(10)))"
      : "process.stdout.write(String.fromCharCode(97).repeat(Number(Bun.argv[1])))"
  const text = `${bin} -e ${evalarg(code)} ${n}`
  if (PS.has(sh())) return `& ${text}`
  return text
}
const glob = (p: string) =>
  process.platform === "win32" ? Filesystem.normalizePathPattern(p) : p.replaceAll("\\", "/")

const forms = (dir: string) => {
  if (process.platform !== "win32") return [dir]
  const full = Filesystem.normalizePath(dir)
  const slash = full.replaceAll("\\", "/")
  const root = slash.replace(/^[A-Za-z]:/, "")
  return Array.from(new Set([full, slash, root, root.toLowerCase()]))
}

const withShell = <A, E, R>(item: { label: string; shell: string }, self: Effect.Effect<A, E, R>) =>
  Effect.acquireUseRelease(
    Effect.sync(() => {
      const prev = process.env.SHELL
      process.env.SHELL = item.shell
      Shell.acceptable.reset()
      Shell.preferred.reset()
      return prev
    }),
    () => self,
    (prev) =>
      Effect.sync(() => {
        if (prev === undefined) delete process.env.SHELL
        else process.env.SHELL = prev
        Shell.acceptable.reset()
        Shell.preferred.reset()
      }),
  )

const each = (
  name: string,
  fn: (item: { label: string; shell: string }) => Effect.Effect<void, unknown, ShellTestServices>,
) => {
  for (const item of shells) {
    it.live(`${name} [${item.label}]`, () => withShell(item, fn(item)))
  }
}

const capture = (requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">>, stop?: Error) => ({
  ...ctx,
  ask: (req: Omit<PermissionV1.Request, "id" | "sessionID" | "tool">) =>
    Effect.sync(() => {
      requests.push(req)
      if (stop) throw stop
    }),
})

const mustTruncate = (result: {
  metadata: { truncated?: boolean; exit?: number | null } & Record<string, unknown>
  output: string
}) => {
  if (result.metadata.truncated) return
  throw new Error(
    [`shell: ${process.env.SHELL || ""}`, `exit: ${String(result.metadata.exit)}`, "output:", result.output].join("\n"),
  )
}

describe("tool.shell", () => {
  each("basic", () =>
    runIn(
      projectRoot,
      Effect.gen(function* () {
        const result = yield* run({
          command: "echo test",
        })
        expect(result.metadata.exit).toBe(0)
        expect(result.metadata.output).toContain("test")
      }),
    ),
  )

  for (const item of ps) {
    it.live(`runs a bash chain written for PowerShell [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const both = yield* run({ command: "cd . && echo chained" })
            expect(both.metadata.exit).toBe(0)
            expect(both.output).toContain("chained")
            expect(both.output).not.toContain("shell_metadata")
            const stopped = yield* run({ command: "cmd /c exit 2 && echo second" })
            expect(stopped.metadata.exit).not.toBe(0)
            expect(stopped.output).not.toContain("second")
          }),
        ),
      ),
    )

    it.live(`runs a heredoc as a here-string: a file in UTF-8 and the text of a program's input [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const file = path.join(projectRoot, `heredoc-written-${item.label}.txt`)
            const written = yield* run({ command: `cat > ${path.basename(file)} << 'EOF'\nhéllo don't\n\nlast\nEOF\ncat >> ${path.basename(file)} <<-EOF\n\tmore\n\tEOF` })
            const bytes = yield* Effect.promise(() => Bun.file(file).bytes())
            yield* Effect.promise(() => Bun.file(file).delete())
            expect(written.metadata.exit).toBe(0)
            expect(new TextDecoder().decode(bytes)).toBe("héllo don't\n\nlast\nmore\n")
            expect(bytes[0]).not.toBe(0xef)
            const piped = yield* run({ command: `& ${bin} -e "console.log((await Bun.stdin.text()).trim())" << 'EOF'\nàèéìòù\nEOF` })
            expect(piped.output).toContain("àèéìòù")
            expect(piped.output).not.toContain("shell_metadata")
          }),
        ),
      ),
    )

    it.live(`says what to use instead of a heredoc that PowerShell cannot have [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const result = yield* run({ command: "cat > heredoc-probe.txt << EOF\nhello $USER\nEOF" })
            expect(result.metadata.exit).not.toBe(0)
            expect(result.output).toContain("<shell_metadata>")
            expect(result.output).toContain("no heredoc")
            expect(result.output).toContain("Write tool")
            expect(yield* Effect.promise(() => Bun.file(path.join(projectRoot, "heredoc-probe.txt")).exists())).toBe(false)
          }),
        ),
      ),
    )

    it.live(`gives the model an error without colour codes [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const result = yield* run({ command: "Write-Item -Path nothing.txt" })
            expect(result.output).toContain("Write-Item")
            expect(result.output).not.toContain("\u001b[")
          }),
        ),
      ),
    )

    // What a command leaves in the background is listed for its conversation (the side panel) and can be stopped.
    it.live(`lists a program a command leaves running, for its conversation [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const sessionID = SessionID.make(`ses_left_${item.label}`)
            const command = "Start-Process ping -ArgumentList '-n','120','127.0.0.1' -WindowStyle Hidden"
            yield* run({ command }, { ...ctx, sessionID })
            const left = yield* Effect.promise(() => LeftRunning.list(sessionID))
            const stopped = yield* Effect.promise(() =>
              Promise.all(
                left.map((program) => LeftRunning.stop({ sessionID, pid: program.pid, started: program.started })),
              ),
            )
            expect(left.map((program) => [program.name.toLowerCase(), program.asked])).toEqual([["ping.exe", command]])
            expect(stopped).toEqual(["stopped"])
            expect(yield* Effect.promise(() => LeftRunning.list(sessionID))).toEqual([])
          }),
        ),
      ),
      30_000,
    )

    // The side panel shows the conversation the user opened: what a subagent starts is listed there, not in the
    // subagent's own conversation.
    it.live(`lists what a subagent leaves running in the conversation that started it [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const sessions = yield* Session.Service
            const parent = yield* sessions.create({ title: "parent" })
            const child = yield* sessions.create({ parentID: parent.id, title: "subagent" })
            const command = "Start-Process ping -ArgumentList '-n','120','127.0.0.1' -WindowStyle Hidden"
            yield* run({ command }, { ...ctx, sessionID: child.id })
            const left = yield* Effect.promise(() => LeftRunning.list(parent.id))
            const stopped = yield* Effect.promise(() =>
              Promise.all(
                left.map((program) =>
                  LeftRunning.stop({ sessionID: parent.id, pid: program.pid, started: program.started }),
                ),
              ),
            )
            expect(left.map((program) => [program.name.toLowerCase(), program.asked])).toEqual([["ping.exe", command]])
            expect(stopped).toEqual(["stopped"])
            expect(yield* Effect.promise(() => LeftRunning.list(child.id))).toEqual([])
          }),
        ),
      ),
      30_000,
    )

    // The shell writes in the code page of its console (850 on an Italian Windows), not in UTF-8.
    it.live(`gives the model accented letters whole, from stdout, stderr and a program [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const result = yield* run({
              command: `Write-Output 'out àèéìòù'; [Console]::Error.WriteLine('err àèéìòù'); & ${bin} -e "console.log('bun àèéìòù')"`,
            })
            expect(result.output).toContain("out àèéìòù")
            expect(result.output).toContain("err àèéìòù")
            expect(result.output).toContain("bun àèéìòù")
            expect(result.output).not.toContain("\ufffd")
          }),
        ),
      ),
    )

    // PowerShell 5.1 quotes the line of an error, and the line has the encoding prefix in it. There the command starts on
    // the line after the prefix: the second line of the command is line 3, as the PowerShell notes of the prompt say.
    it.live(`quotes only the model's command in an error [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const one = yield* run({ command: "Write-Item -Path nothing.txt" })
            expect(one.metadata.exit).toBe(1)
            expect(one.output).toContain("Write-Item")
            expect(one.output).not.toContain("OutputEncoding")

            const two = yield* run({ command: "Write-Output first\nWrite-Item -Path nothing.txt" })
            expect(two.metadata.exit).toBe(1)
            expect(two.output).toContain("first")
            expect(two.output).toContain("Write-Item")
            expect(two.output).not.toContain("OutputEncoding")
            if (item.label === "powershell") expect(two.output).toMatch(/:3 \S+:1\b/)
          }),
        ),
      ),
    )

    // On a Windows in another language PowerShell writes its errors in that language; the model reads them in English,
    // without the escape codes of the colours.
    it.live(`gives the model PowerShell's errors in English and without colours [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const result = yield* run({ command: "Write-Item -Path nothing.txt; Get-Item missing-file.txt; Get-ChildItem -la" })
            expect(result.output).toContain("is not recognized")
            expect(result.output).toContain("Cannot find path")
            expect(result.output).toContain("A parameter cannot be found")
            expect(result.output).not.toContain("\x1b")
          }),
        ),
      ),
    )
  }

  // What a command leaves running in Git Bash or cmd keeps the command's output open after the shell has ended, and its
  // parent has ended too: the command still returns, says so to the model, and the program is listed for its
  // conversation and stopped. A ping the list missed is found by its own `-w` value and the variable of the shell tool,
  // created during the test, and stopped by PID and creation time.
  const leftBehind = (
    label: string,
    item: { label: string; shell: string } | undefined,
    command: (ping: string) => string,
    wait: number,
    stop?: { timeout?: number; abortAfter?: number },
  ) =>
    it.live(
      `lists ${label} [${item?.label}]`,
      () => {
        if (process.platform !== "win32" || !item) return Effect.void
        const ping = `ping -n 120 -w ${wait} 127.0.0.1`
        const started = Date.now()
        const strays = Effect.promise(async () =>
          (await LeftRunning.readTable(started))
            .filter((proc) => proc.mark && proc.command.includes(`-w ${wait} `))
            .forEach(LeftRunning.terminate),
        )
        return withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const sessionID = SessionID.make(`ses_left_${item.label}_${label.replaceAll(" ", "_")}`)
              const abort = new AbortController()
              if (stop?.abortAfter) setTimeout(() => abort.abort(), stop.abortAfter)
              const result = yield* run(
                { command: command(ping), timeout: stop?.timeout ?? 60_000 },
                { ...ctx, sessionID, abort: abort.signal },
              )
              const took = Date.now() - started
              const left = yield* Effect.promise(() => LeftRunning.list(sessionID))
              const stopped = yield* Effect.promise(() =>
                Promise.all(
                  left.map((program) => LeftRunning.stop({ sessionID, pid: program.pid, started: program.started })),
                ),
              )
              expect(took).toBeLessThan(15_000)
              expect(result.output).toContain("still running in the background")
              expect(left.map((program) => [program.name.toLowerCase(), program.asked])).toEqual([
                ["ping.exe", command(ping)],
              ])
              expect(stopped).toEqual(["stopped"])
              expect(yield* Effect.promise(() => LeftRunning.list(sessionID))).toEqual([])
            }).pipe(Effect.ensuring(strays)),
          ),
        )
      },
      60_000,
    )
  const gitBash = shells.find((item) => item.label === "bash")
  leftBehind("a program started with &", gitBash, (ping) => `${ping} &`, 3001)
  leftBehind(
    "a program left running by a command that timed out",
    gitBash,
    (ping) => `(${ping} &); sleep 60`,
    3002,
    { timeout: 3_000 },
  )
  leftBehind(
    "a program left running by an interrupted command",
    gitBash,
    (ping) => `(${ping} &); sleep 60`,
    3003,
    { abortAfter: 3_000 },
  )
  leftBehind("a program started with start /b", cmdShell, (ping) => `start /b ${ping}`, 3004)

  if (cmdShell) {
    // A command started without a window gets a console in the code page of the computer (850 on an Italian Windows).
    // A program that writes UTF-8 itself is not touched by that, a program that writes raw bytes of the page is not
    // converted: only what cmd and the console programs write follows the page. cmd's message for a missing program
    // quotes its name in every language of Windows, so the name carries the accents of the message.
    it.live("gives the model accented letters whole, from cmd's own output and messages and from a program [cmd]", () =>
      withShell(
        cmdShell,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const result = yield* run({
              command: `echo out \u00e0\u00e8\u00e9\u00ec\u00f2\u00f9 & notaprogram_\u00e0\u00e8\u00e9\u00ec\u00f2\u00f9 & ${bin} -e "console.log('bun \u00e0\u00e8\u00e9\u00ec\u00f2\u00f9')"`,
            })
            expect(result.output).toContain("out \u00e0\u00e8\u00e9\u00ec\u00f2\u00f9")
            expect(result.output).toContain("notaprogram_\u00e0\u00e8\u00e9\u00ec\u00f2\u00f9")
            expect(result.output).toContain("bun \u00e0\u00e8\u00e9\u00ec\u00f2\u00f9")
            expect(result.output).not.toContain("\ufffd")
          }),
        ),
      ),
    )

    // The command goes through two cmd: it must reach the second one exactly as written.
    it.live("runs the command as written, with its quotes, operators, variables and exit code [cmd]", () =>
      withShell(
        cmdShell,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const result = yield* run({ command: `echo "a & b" & echo %CD:~0,1%x ^& !y! ^^ & exit /b 3` })
            expect(result.metadata.exit).toBe(3)
            expect(result.output).toContain('"a & b"')
            expect(result.output).toMatch(/[A-Za-z]x & !y! \^/)

            // cmd runs only the first line of a command, as it did when the command was its own line.
            const lines = yield* run({ command: "echo [%OS%] [%NOT_DEFINED_XYZ%] a^!b ^^!\necho second" })
            expect(lines.metadata.exit).toBe(0)
            expect(lines.output).toContain("[Windows_NT] [%NOT_DEFINED_XYZ%] a!b ^!")
            expect(lines.output).not.toContain("second")
          }),
        ),
      ),
    )

    // Past the longest line cmd reads, the second cmd runs nothing and says nothing: the tool says it instead.
    it.live("runs a command as long as cmd takes and refuses a longer one with the reason [cmd]", () =>
      withShell(
        cmdShell,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const longest = yield* run({ command: "echo " + "x".repeat(8170) })
            expect(longest.metadata.exit).toBe(0)
            expect(longest.output.trim()).toBe("x".repeat(8170))

            const err = yield* fail({ command: "echo " + "x".repeat(9000) })
            expect(err.message).toContain("9005 characters long and cmd runs at most 8175")
          }),
        ),
      ),
    )

    // cmd reads a batch file in the code page of the console: in 65001 a file saved in UTF-8, the default of Notepad,
    // gives the right names to what it creates. Labels, jumps and calls after multi-byte letters still land right.
    it.live("runs a batch file saved in UTF-8 with accented letters, labels and calls [cmd]", () =>
      withShell(
        cmdShell,
        Effect.gen(function* () {
          const tmp = yield* tmpdirScoped()
          yield* Effect.promise(() =>
            Bun.write(
              path.join(tmp, "prova.bat"),
              [
                "@echo off",
                "echo bat \u00e0\u00e8\u00e9\u00ec\u00f2\u00f9",
                "mkdir citt\u00e0",
                "goto :avanti",
                "echo never",
                ":indietro",
                "echo indietro \u00e0\u00e8",
                "goto :fine",
                ":avanti",
                "call :sub \u00f2\u00f2",
                "goto :indietro",
                ":sub",
                "echo sub %1",
                "exit /b 0",
                ":fine",
                "echo fine",
                "",
              ].join("\r\n"),
            ),
          )
          yield* runIn(
            tmp,
            Effect.gen(function* () {
              const result = yield* run({ command: ".\\prova.bat" })
              expect(result.metadata.exit).toBe(0)
              expect(result.output.split("\r\n")).toEqual([
                "bat \u00e0\u00e8\u00e9\u00ec\u00f2\u00f9",
                "sub \u00f2\u00f2",
                "indietro \u00e0\u00e8",
                "fine",
                "",
              ])
              expect(yield* Effect.promise(() => Filesystem.isDir(path.join(tmp, "citt\u00e0")))).toBe(true)
            }),
          )
        }),
      ),
    )
  }

  it.live("falls back from terminal-only configured shell", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped({ config: { shell: "fish" } })
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const bash = yield* initBash()
          const fallback = Shell.name(Shell.acceptable("fish"))
          expect(fallback).not.toBe("fish")
          expect(bash.description).toContain(fallback)

          const result = yield* bash.execute(
            {
              command: "echo fallback",
            },
            ctx,
          )
          expect(result.metadata.exit).toBe(0)
          expect(result.output).toContain("fallback")
        }),
      )
    }),
  )
})

describe("tool.shell permissions", () => {
  each("asks for bash permission with correct pattern", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          yield* run(
            {
              command: "echo hello",
            },
            capture(requests),
          )
          expect(requests.length).toBe(1)
          expect(requests[0].permission).toBe("bash")
          expect(requests[0].patterns).toContain("echo hello")
        }),
      )
    }),
  )

  each("asks for bash permission with multiple commands", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          yield* run(
            {
              command: "echo foo && echo bar",
            },
            capture(requests),
          )
          expect(requests.length).toBe(1)
          expect(requests[0].permission).toBe("bash")
          expect(requests[0].patterns).toContain("echo foo")
          expect(requests[0].patterns).toContain("echo bar")
        }),
      )
    }),
  )

  for (const item of ps) {
    it.live(`parses PowerShell conditionals for permission prompts [${item.label}]`, () =>
      withShell(
        item,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
            yield* run(
              {
                command: "Write-Host foo; if ($?) { Write-Host bar }",
              },
              capture(requests),
            )
            const bashReq = requests.find((r) => r.permission === "bash")
            expect(bashReq).toBeDefined()
            expect(bashReq!.patterns).toContain("Write-Host foo")
            expect(bashReq!.patterns).toContain("Write-Host bar")
            expect(bashReq!.always).toContain("Write-Host *")
          }),
        ),
      ),
    )
  }

  for (const item of ps) {
    it.live(`uses PowerShell cmdlet prefixes for always-allow prompts [${item.label}]`, () =>
      withShell(
        item,
        Effect.gen(function* () {
          const tmp = yield* tmpdirScoped()
          yield* runIn(
            tmp,
            Effect.gen(function* () {
              const err = new Error("stop after permission")
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              expect(
                yield* fail(
                  {
                    command: "Remove-Item -Recurse tmp",
                  },
                  capture(requests, err),
                ),
              ).toMatchObject({ message: err.message })
              const bashReq = requests.find((r) => r.permission === "bash")
              expect(bashReq).toBeDefined()
              expect(bashReq!.always).toContain("Remove-Item *")
              expect(bashReq!.always).not.toContain("Remove-Item -Recurse *")
            }),
          )
        }),
      ),
    )
  }

  each("asks for external_directory permission for wildcard external paths", () =>
    runIn(
      projectRoot,
      Effect.gen(function* () {
        const err = new Error("stop after permission")
        const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
        const file = process.platform === "win32" ? `${process.env.WINDIR!.replaceAll("\\", "/")}/*` : "/etc/*"
        const want = process.platform === "win32" ? glob(path.join(process.env.WINDIR!, "*")) : "/etc/*"
        expect(
          yield* fail(
            {
              command: `cat ${file}`,
            },
            capture(requests, err),
          ),
        ).toMatchObject({ message: err.message })
        const extDirReq = requests.find((r) => r.permission === "external_directory")
        expect(extDirReq).toBeDefined()
        expect(extDirReq!.patterns).toContain(want)
      }),
    ),
  )

  if (process.platform === "win32") {
    if (bash) {
      it.live("asks for nested bash command permissions [bash]", () =>
        withShell(
          { label: "bash", shell: bash },
          Effect.gen(function* () {
            const outerTmp = yield* tmpdirScoped()
            yield* Effect.promise(() => Bun.write(path.join(outerTmp, "outside.txt"), "x"))
            yield* runIn(
              projectRoot,
              Effect.gen(function* () {
                const file = path.join(outerTmp, "outside.txt").replaceAll("\\", "/")
                const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
                yield* run(
                  {
                    command: `echo $(cat "${file}")`,
                  },
                  capture(requests),
                )
                const extDirReq = requests.find((r) => r.permission === "external_directory")
                const bashReq = requests.find((r) => r.permission === "bash")
                expect(extDirReq).toBeDefined()
                expect(extDirReq!.patterns).toContain(glob(path.join(outerTmp, "*")))
                expect(bashReq).toBeDefined()
                expect(bashReq!.patterns).toContain(`cat "${file}"`)
              }),
            )
          }),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for PowerShell paths after switches [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const err = new Error("stop after permission")
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              expect(
                yield* fail(
                  {
                    command: `Copy-Item -PassThru "${process.env.WINDIR!.replaceAll("\\", "/")}/win.ini" ./out`,
                  },
                  capture(requests, err),
                ),
              ).toMatchObject({ message: err.message })
              const extDirReq = requests.find((r) => r.permission === "external_directory")
              expect(extDirReq).toBeDefined()
              expect(extDirReq!.patterns).toContain(glob(path.join(process.env.WINDIR!, "*")))
            }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for nested PowerShell command permissions [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              const file = `${process.env.WINDIR!.replaceAll("\\", "/")}/win.ini`
              yield* run(
                {
                  command: `Write-Output $(Get-Content ${file})`,
                },
                capture(requests),
              )
              const extDirReq = requests.find((r) => r.permission === "external_directory")
              const bashReq = requests.find((r) => r.permission === "bash")
              expect(extDirReq).toBeDefined()
              expect(extDirReq!.patterns).toContain(glob(path.join(process.env.WINDIR!, "*")))
              expect(bashReq).toBeDefined()
              expect(bashReq!.patterns).toContain(`Get-Content ${file}`)
            }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for drive-relative PowerShell paths [${item.label}]`, () =>
        withShell(
          item,
          Effect.gen(function* () {
            const tmp = yield* tmpdirScoped()
            yield* runIn(
              tmp,
              Effect.gen(function* () {
                const err = new Error("stop after permission")
                const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
                expect(
                  yield* fail(
                    {
                      command: `Get-Content "${path.parse(tmp).root.slice(0, 2)}../outside.txt"`,
                    },
                    capture(requests, err),
                  ),
                ).toMatchObject({ message: err.message })
                expect(requests[0]?.permission).toBe("external_directory")
                if (requests[0]?.permission !== "external_directory") return
                expect(requests[0].patterns).toContain(glob(path.join(path.dirname(tmp), "*")))
              }),
            )
          }),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for $HOME PowerShell paths [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const err = new Error("stop after permission")
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              expect(
                yield* fail(
                  {
                    command: 'Get-Content "$HOME/.ssh/config"',
                  },
                  capture(requests, err),
                ),
              ).toMatchObject({ message: err.message })
              expect(requests[0]?.permission).toBe("external_directory")
              if (requests[0]?.permission !== "external_directory") return
              expect(requests[0].patterns).toContain(glob(path.join(os.homedir(), ".ssh", "*")))
            }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for $PWD PowerShell paths [${item.label}]`, () =>
        withShell(
          item,
          Effect.gen(function* () {
            const tmp = yield* tmpdirScoped()
            yield* runIn(
              tmp,
              Effect.gen(function* () {
                const err = new Error("stop after permission")
                const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
                expect(
                  yield* fail(
                    {
                      command: 'Get-Content "$PWD/../outside.txt"',
                    },
                    capture(requests, err),
                  ),
                ).toMatchObject({ message: err.message })
                expect(requests[0]?.permission).toBe("external_directory")
                if (requests[0]?.permission !== "external_directory") return
                expect(requests[0].patterns).toContain(glob(path.join(path.dirname(tmp), "*")))
              }),
            )
          }),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for $PSHOME PowerShell paths [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const err = new Error("stop after permission")
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              expect(
                yield* fail(
                  {
                    command: 'Get-Content "$PSHOME/outside.txt"',
                  },
                  capture(requests, err),
                ),
              ).toMatchObject({ message: err.message })
              expect(requests[0]?.permission).toBe("external_directory")
              if (requests[0]?.permission !== "external_directory") return
              expect(requests[0].patterns).toContain(glob(path.join(path.dirname(item.shell), "*")))
            }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for missing PowerShell env paths [${item.label}]`, () =>
        withShell(
          item,
          Effect.acquireUseRelease(
            Effect.sync(() => {
              const key = "OPENCODE_TEST_MISSING"
              const prev = process.env[key]
              delete process.env[key]
              return { key, prev }
            }),
            ({ key }) =>
              runIn(
                projectRoot,
                Effect.gen(function* () {
                  const err = new Error("stop after permission")
                  const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
                  const root = path.parse(process.env.WINDIR!).root.replace(/[\\/]+$/, "")
                  expect(
                    yield* fail(
                      {
                        command: `Get-Content -Path "${root}$env:${key}\\Windows\\win.ini"`,
                      },
                      capture(requests, err),
                    ),
                  ).toMatchObject({ message: err.message })
                  const extDirReq = requests.find((r) => r.permission === "external_directory")
                  expect(extDirReq).toBeDefined()
                  expect(extDirReq!.patterns).toContain(glob(path.join(process.env.WINDIR!, "*")))
                }),
              ),
            ({ key, prev }) =>
              Effect.sync(() => {
                if (prev === undefined) delete process.env[key]
                else process.env[key] = prev
              }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for PowerShell env paths [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              yield* run(
                {
                  command: "Get-Content $env:WINDIR/win.ini",
                },
                capture(requests),
              )
              const extDirReq = requests.find((r) => r.permission === "external_directory")
              expect(extDirReq).toBeDefined()
              expect(extDirReq!.patterns).toContain(
                Filesystem.normalizePathPattern(path.join(process.env.WINDIR!, "*")),
              )
            }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for PowerShell FileSystem paths [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const err = new Error("stop after permission")
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              expect(
                yield* fail(
                  {
                    command: `Get-Content -Path FileSystem::${process.env.WINDIR!.replaceAll("\\", "/")}/win.ini`,
                  },
                  capture(requests, err),
                ),
              ).toMatchObject({ message: err.message })
              expect(requests[0]?.permission).toBe("external_directory")
              if (requests[0]?.permission !== "external_directory") return
              expect(requests[0].patterns).toContain(
                Filesystem.normalizePathPattern(path.join(process.env.WINDIR!, "*")),
              )
            }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`asks for external_directory permission for braced PowerShell env paths [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const err = new Error("stop after permission")
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              expect(
                yield* fail(
                  {
                    command: "Get-Content ${env:WINDIR}/win.ini",
                  },
                  capture(requests, err),
                ),
              ).toMatchObject({ message: err.message })
              expect(requests[0]?.permission).toBe("external_directory")
              if (requests[0]?.permission !== "external_directory") return
              expect(requests[0].patterns).toContain(
                Filesystem.normalizePathPattern(path.join(process.env.WINDIR!, "*")),
              )
            }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`treats Set-Location like cd for permissions [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              yield* run(
                {
                  command: "Set-Location C:/Windows",
                },
                capture(requests),
              )
              const extDirReq = requests.find((r) => r.permission === "external_directory")
              const bashReq = requests.find((r) => r.permission === "bash")
              expect(extDirReq).toBeDefined()
              expect(extDirReq!.patterns).toContain(
                Filesystem.normalizePathPattern(path.join(process.env.WINDIR!, "*")),
              )
              expect(bashReq).toBeUndefined()
            }),
          ),
        ),
      )
    }

    for (const item of ps) {
      it.live(`does not add nested PowerShell expressions to permission prompts [${item.label}]`, () =>
        withShell(
          item,
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              yield* run(
                {
                  command: "Write-Output ('a' * 3)",
                },
                capture(requests),
              )
              const bashReq = requests.find((r) => r.permission === "bash")
              expect(bashReq).toBeDefined()
              expect(bashReq!.patterns).not.toContain("a * 3")
              expect(bashReq!.always).not.toContain("a *")
            }),
          ),
        ),
      )
    }
  }

  if (process.platform === "win32" && cmdShell) {
    it.live("asks for external_directory permission for cmd file commands [cmd]", () =>
      withShell(
        cmdShell,
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
            yield* run(
              {
                command: `TYPE "${path.join(process.env.WINDIR!, "win.ini")}"`,
              },
              capture(requests),
            )
            const extDirReq = requests.find((r) => r.permission === "external_directory")
            expect(extDirReq).toBeDefined()
            expect(extDirReq!.patterns).toContain(Filesystem.normalizePathPattern(path.join(process.env.WINDIR!, "*")))
          }),
        ),
      ),
    )
  }

  each("asks for external_directory permission when cd to parent", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const err = new Error("stop after permission")
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          expect(
            yield* fail(
              {
                command: "cd ../",
              },
              capture(requests, err),
            ),
          ).toMatchObject({ message: err.message })
          const extDirReq = requests.find((r) => r.permission === "external_directory")
          expect(extDirReq).toBeDefined()
        }),
      )
    }),
  )

  each("asks for external_directory permission when workdir is outside project", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const err = new Error("stop after permission")
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          expect(
            yield* fail(
              {
                command: "echo ok",
                workdir: os.tmpdir(),
              },
              capture(requests, err),
            ),
          ).toMatchObject({ message: err.message })
          const extDirReq = requests.find((r) => r.permission === "external_directory")
          expect(extDirReq).toBeDefined()
          expect(extDirReq!.patterns).toContain(glob(path.join(os.tmpdir(), "*")))
        }),
      )
    }),
  )

  if (process.platform === "win32" && cmdShell) {
    // Under Git Bash a path without a drive letter lives under Git's own root, which another test covers.
    it.live("normalizes external_directory workdir variants on Windows", () =>
      Effect.gen(function* () {
        const err = new Error("stop after permission")
        const outerTmp = yield* tmpdirScoped()
        const tmp = yield* tmpdirScoped()
        yield* withShell(
          cmdShell,
          runIn(
            tmp,
            Effect.gen(function* () {
              const want = Filesystem.normalizePathPattern(path.join(outerTmp, "*"))

              for (const dir of forms(outerTmp)) {
                const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
                expect(
                  yield* fail(
                    {
                      command: "echo ok",
                      workdir: dir,
                    },
                    capture(requests, err),
                  ),
                ).toMatchObject({ message: err.message })

                const extDirReq = requests.find((r) => r.permission === "external_directory")
                expect({ dir, patterns: extDirReq?.patterns, always: extDirReq?.always }).toEqual({
                  dir,
                  patterns: [want],
                  always: [want],
                })
              }
            }),
          ),
        )
      }),
    )

    if (bash) {
      it.live("uses Git Bash /tmp semantics for external workdir", () =>
        withShell(
          { label: "bash", shell: bash },
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const err = new Error("stop after permission")
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              const want = gitBashTmps()
              expect(
                yield* fail(
                  {
                    command: "echo ok",
                    workdir: "/tmp",
                  },
                  capture(requests, err),
                ),
              ).toMatchObject({ message: err.message })
              expect(requests[0]).toMatchObject({ permission: "external_directory" })
              expect(requests[0].patterns).toHaveLength(1)
              expect(want).toContain(requests[0].patterns[0])
              expect(requests[0].always).toEqual(requests[0].patterns)
            }),
          ),
        ),
      )

      it.live("uses Git Bash /tmp semantics for external file paths", () =>
        withShell(
          { label: "bash", shell: bash },
          runIn(
            projectRoot,
            Effect.gen(function* () {
              const err = new Error("stop after permission")
              const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
              const want = gitBashTmps()
              expect(
                yield* fail(
                  {
                    command: "cat /tmp/opencode-does-not-exist",
                  },
                  capture(requests, err),
                ),
              ).toMatchObject({ message: err.message })
              expect(requests[0]).toMatchObject({ permission: "external_directory" })
              expect(requests[0].patterns).toHaveLength(1)
              expect(want).toContain(requests[0].patterns[0])
              expect(requests[0].always).toEqual(requests[0].patterns)
            }),
          ),
        ),
      )
    }
  }

  each("asks for external_directory permission when file arg is outside project", () =>
    Effect.gen(function* () {
      const outerTmp = yield* tmpdirScoped()
      yield* Effect.promise(() => Bun.write(path.join(outerTmp, "outside.txt"), "x"))
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const err = new Error("stop after permission")
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          const filepath = path.join(outerTmp, "outside.txt")
          expect(
            yield* fail(
              {
                command: `cat ${filepath}`,
              },
              capture(requests, err),
            ),
          ).toMatchObject({ message: err.message })
          const extDirReq = requests.find((r) => r.permission === "external_directory")
          const expected = glob(path.join(outerTmp, "*"))
          expect(extDirReq).toBeDefined()
          expect(extDirReq!.patterns).toContain(expected)
          expect(extDirReq!.always).toContain(expected)
          expect(extDirReq!.metadata).toMatchObject({
            command: `cat ${filepath}`,
            directories: [outerTmp],
            patterns: [expected],
          })
        }),
      )
    }),
  )

  each("does not ask for external_directory permission when rm inside project", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* Effect.promise(() => Bun.write(path.join(tmp, "tmpfile"), "x"))
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          yield* run(
            {
              command: `rm -rf ${path.join(tmp, "nested")}`,
            },
            capture(requests),
          )
          const extDirReq = requests.find((r) => r.permission === "external_directory")
          expect(extDirReq).toBeUndefined()
        }),
      )
    }),
  )

  each("includes always patterns for auto-approval", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          yield* run(
            {
              command: "git log --oneline -5",
            },
            capture(requests),
          )
          expect(requests.length).toBe(1)
          expect(requests[0].always.length).toBeGreaterThan(0)
          expect(requests[0].always.some((item) => item.endsWith("*"))).toBe(true)
        }),
      )
    }),
  )

  each("does not ask for bash permission when command is cd only", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          yield* run(
            {
              command: "cd .",
            },
            capture(requests),
          )
          const bashReq = requests.find((r) => r.permission === "bash")
          expect(bashReq).toBeUndefined()
        }),
      )
    }),
  )

  each("matches redirects in permission pattern", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const err = new Error("stop after permission")
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          expect(yield* fail({ command: "echo test > output.txt" }, capture(requests, err))).toMatchObject({
            message: err.message,
          })
          const bashReq = requests.find((r) => r.permission === "bash")
          expect(bashReq).toBeDefined()
          expect(bashReq!.patterns).toContain("echo test > output.txt")
        }),
      )
    }),
  )

  each("always pattern has space before wildcard to not include different commands", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* runIn(
        tmp,
        Effect.gen(function* () {
          const requests: Array<Omit<PermissionV1.Request, "id" | "sessionID" | "tool">> = []
          yield* run({ command: "ls src" }, capture(requests))
          const bashReq = requests.find((r) => r.permission === "bash")
          expect(bashReq).toBeDefined()
          expect(bashReq!.always[0]).toBe("ls *")
        }),
      )
    }),
  )
})

describe("tool.shell abort", () => {
  it.live(
    "preserves output when aborted",
    () =>
      runIn(
        projectRoot,
        Effect.gen(function* () {
          const controller = new AbortController()
          const collected: string[] = []
          const res = yield* run(
            {
              command: `echo before && sleep 30`,
            },
            {
              ...ctx,
              abort: controller.signal,
              metadata: (input) =>
                Effect.sync(() => {
                  const output = (input.metadata as { output?: string })?.output
                  if (output && output.includes("before") && !controller.signal.aborted) {
                    collected.push(output)
                    controller.abort()
                  }
                }),
            },
          )
          expect(res.output).toContain("before")
          expect(res.output).toContain("User aborted the command")
          expect(collected.length).toBeGreaterThan(0)
        }),
      ),
    15_000,
  )

  it.live(
    "stops a command and the programs it runs within seconds when the user stops the turn",
    () =>
      // in Git Bash, and the program it runs is the same bash: `bash` on the PATH can be another one (WSL's)
      withShell(
        { label: "bash", shell: bash! },
        runIn(
          projectRoot,
          Effect.gen(function* () {
            const dir = fs.mkdtempSync(path.join(os.tmpdir(), "shell-stop-"))
            const controller = new AbortController()
            const pidFile = path.join(dir, "hung.pid")
            // the turn is stopped once the command runs: on a busy computer bash can take seconds to start
            let stopped = 0
            const watch = setInterval(() => {
              if (!fs.existsSync(pidFile) || fs.statSync(pidFile).size === 0) return
              clearInterval(watch)
              stopped = Date.now()
              controller.abort()
            }, 50)
            const result = yield* run(
              {
                command: `"$BASH" -c 'cat /proc/$$/winpid > hung.pid; sleep 60; echo done'`,
                workdir: dir,
              },
              { ...ctx, abort: controller.signal },
            )
            clearInterval(watch)
            expect(result.output).toContain("User aborted the command")
            expect(stopped).toBeGreaterThan(0)
            expect(Date.now() - stopped).toBeLessThan(6_000)
            if (process.platform !== "win32") return
            const pid = Number(fs.readFileSync(pidFile, "utf8"))
            yield* Effect.promise(() => Bun.sleep(500))
            expect(() => process.kill(pid, 0)).toThrow()
          }),
        ),
      ),
    20_000,
  )

  it.live(
    "gives a command at most the longest wait of the harness, whatever timeout the model asks, and says so",
    () =>
      runIn(
        projectRoot,
        Effect.gen(function* () {
          const asked = yield* run({ command: "echo hi", timeout: 5_000_000 })
          expect(asked.output).toContain("The time limit is at most 600 seconds; the command was given 600 seconds.")
          const within = yield* run({ command: "echo hi", timeout: 60_000 })
          expect(within.output).not.toContain("time limit")
        }),
      ),
    15_000,
  )

  it.live(
    "terminates command on timeout",
    () =>
      runIn(
        projectRoot,
        Effect.gen(function* () {
          const result = yield* run({
            command: `sleep 60`,
            timeout: 500,
          })
          expect(result.output).toContain("shell tool terminated command after exceeding timeout")
          expect(result.output).toContain("retry with a larger timeout value in milliseconds")
        }),
      ),
    15_000,
  )

  it.live(
    "uses RuntimeFlags bashDefaultTimeoutMs when timeout is omitted",
    () =>
      runIn(
        projectRoot,
        Effect.gen(function* () {
          const tool = yield* initShell()
          expect(tool.description).toMatch(/time out after 500ms|\(default 500\)/)
          const result = yield* tool.execute(
            {
              command: `sleep 60`,
            },
            ctx,
          )
          expect(result.output).toContain("exceeding timeout 500 ms")
        }),
      ).pipe(Effect.provide(RuntimeFlags.layer({ bashDefaultTimeoutMs: 500 }))),
    15_000,
  )

  if (process.platform !== "win32") {
    it.live("captures stderr in output", () =>
      runIn(
        projectRoot,
        Effect.gen(function* () {
          const result = yield* run({
            command: `echo stdout_msg && echo stderr_msg >&2`,
          })
          expect(result.output).toContain("stdout_msg")
          expect(result.output).toContain("stderr_msg")
          expect(result.metadata.exit).toBe(0)
        }),
      ),
    )
  }

  it.live("returns non-zero exit code", () =>
    runIn(
      projectRoot,
      Effect.gen(function* () {
        const result = yield* run({
          command: `exit 42`,
        })
        expect(result.metadata.exit).toBe(42)
      }),
    ),
  )

  it.live("streams metadata updates progressively", () =>
    runIn(
      projectRoot,
      Effect.gen(function* () {
        const updates: string[] = []
        const result = yield* run(
          {
            command: `echo first && sleep 0.1 && echo second`,
          },
          {
            ...ctx,
            metadata: (input) =>
              Effect.sync(() => {
                const output = (input.metadata as { output?: string })?.output
                if (output) updates.push(output)
              }),
          },
        )
        expect(result.output).toContain("first")
        expect(result.output).toContain("second")
        expect(updates.length).toBeGreaterThan(1)
      }),
    ),
  )
})

describe("tool.shell truncation", () => {
  it.live("truncates output exceeding line limit", () =>
    runIn(
      projectRoot,
      Effect.gen(function* () {
        const lineCount = Truncate.MAX_LINES + 500
        const result = yield* run({
          command: fill("lines", lineCount),
        })
        mustTruncate(result)
        expect(result.output).toMatch(/\.\.\.output truncated\.\.\./)
        expect(result.output).toMatch(/Full output saved to:\s+\S+/)
      }),
    ),
  )

  it.live("truncates output exceeding byte limit", () =>
    runIn(
      projectRoot,
      Effect.gen(function* () {
        const byteCount = Truncate.MAX_BYTES + 10000
        const result = yield* run({
          command: fill("bytes", byteCount),
        })
        mustTruncate(result)
        expect(result.output).toMatch(/\.\.\.output truncated\.\.\./)
        expect(result.output).toMatch(/Full output saved to:\s+\S+/)
      }),
    ),
  )

  it.live("does not truncate small output", () =>
    runIn(
      projectRoot,
      Effect.gen(function* () {
        const result = yield* run({
          command: fill("lines", 1),
        })
        expect((result.metadata as { truncated?: boolean }).truncated).toBe(false)
        expect(result.output).toContain("1")
      }),
    ),
  )

  it.live("full output is saved to file when truncated", () =>
    runIn(
      projectRoot,
      Effect.gen(function* () {
        const lineCount = Truncate.MAX_LINES + 100
        const result = yield* run({
          command: fill("lines", lineCount),
        })
        mustTruncate(result)

        const filepath = (result.metadata as { outputPath?: string }).outputPath
        expect(filepath).toBeTruthy()

        const saved = yield* (yield* FSUtil.Service).readFileString(filepath!)
        const lines = saved.trim().split(/\r?\n/)
        expect(lines.length).toBe(lineCount)
        expect(lines[0]).toBe("1")
        expect(lines[lineCount - 1]).toBe(String(lineCount))
      }),
    ),
  )
})
