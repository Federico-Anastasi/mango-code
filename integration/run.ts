// Runs the integration tests, all of them or the files given, in parallel lanes on the hidden desktop (off-screen).
//
//   bun integration/run.ts [--lanes <n>] [--timings <file>] [--logs <folder>] [<file name part> ...]
//
// The Team's files go one after the other in a lane of their own: the app fixes the port its dev listens on (4090), so two of
// them must never run at once. Every other file runs in `--lanes` workers (default 4). `--timings` is a file of per-file
// durations (Bun's own format): the slowest files start first, and the file is updated at the end of the run. Each lane's whole
// output goes to a file in `--logs` (a new temporary folder by default). The exit code is 1 if any lane failed.

import { parseArgs } from "node:util";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { OFF_SCREEN_EXE } from "./tests/environment";

const { values, positionals } = parseArgs({
  args: Bun.argv.slice(2),
  allowPositionals: true,
  options: { lanes: { type: "string", default: "4" }, timings: { type: "string" }, logs: { type: "string" } },
});

const lanes = Number(values.lanes);
if (!Number.isInteger(lanes) || lanes < 1) throw new Error(`--lanes is a whole number of 1 or more, not "${values.lanes}"`);
if (!fs.existsSync(OFF_SCREEN_EXE)) throw new Error(`${OFF_SCREEN_EXE} is missing: cargo build -p engine (in app/)`);

const here = import.meta.dir;
const all = [...new Bun.Glob("tests/**/*.test.ts").scanSync({ cwd: here })].map((file) => `./${file.replaceAll("\\", "/")}`).sort();
const unmatched = positionals.filter((part) => !all.some((file) => file.includes(part)));
if (unmatched.length) throw new Error(`no test file matches: ${unmatched.join(", ")}`);
const chosen = positionals.length ? all.filter((file) => positionals.some((part) => file.includes(part))) : all;
const isTeam = (file: string) => /^\.\/tests\/team(-[^/]*)?\.test\.ts$/.test(file);

const logs = path.resolve(values.logs ?? fs.mkdtempSync(path.join(os.tmpdir(), "mango-integration-run-")));
fs.mkdirSync(logs, { recursive: true });

const plan = [
  { name: "team", files: chosen.filter(isTeam), options: [] as string[] },
  {
    name: "others",
    files: chosen.filter((file) => !isTeam(file)),
    options: [`--parallel=${lanes}`, ...(values.timings ? ["--timings", path.resolve(values.timings), "--update-timings"] : [])],
  },
].filter((lane) => lane.files.length);

console.log(`${chosen.length} files; the output of each lane is in ${logs}`);

const t0 = Date.now();
const running = plan.map((lane) => {
  const log = path.join(logs, `${lane.name}.log`);
  // The Bun that runs this script, which has `--parallel` and `--timings`: `bun` on the PATH may be another one.
  const child = Bun.spawn([OFF_SCREEN_EXE, process.execPath, "test", "--cwd", here, "--timeout", "120000", ...lane.options, ...lane.files], {
    stdout: "pipe",
    stderr: "pipe",
  });
  const copy = async (stream: ReadableStream<Uint8Array>) => {
    const decoder = new TextDecoder();
    for await (const chunk of stream) fs.appendFileSync(log, decoder.decode(chunk, { stream: true }));
    fs.appendFileSync(log, decoder.decode());
  };
  const done = Promise.all([copy(child.stdout), copy(child.stderr), child.exited]).then(([, , code]) => ({ lane, log, code }));
  return { child, done };
});
process.on("SIGINT", () => running.forEach((one) => one.child.kill()));

const results = await Promise.all(running.map((one) => one.done));

/** The `(fail)` lines of a lane's output, each with the test file it belongs to. */
const failures = (text: string) => {
  let file = "";
  return text.split(/\r?\n/).flatMap((line) => {
    file = /^(\S.*\.test\.ts):$/.exec(line)?.[1] ?? file;
    return line.startsWith("(fail)") ? [`${file}  ${line}`] : [];
  });
};

console.log(`\nran ${chosen.length} files in ${Math.round((Date.now() - t0) / 1000)} s`);
for (const result of results) {
  const text = fs.readFileSync(result.log, "utf8");
  const summary = text.split(/\r?\n/).filter((line) => /^\s*\d+ (pass|fail|skip)|^Ran /.test(line));
  const failed = failures(text);
  console.log(`\nlane ${result.lane.name} (${result.lane.files.length} files): exit ${result.code}`);
  summary.forEach((line) => console.log(`  ${line.trim()}`));
  failed.forEach((line) => console.log(`  ${line}`));
  if (result.code !== 0 && !failed.length) console.log(`  no failed test is named: see ${result.log}`);
}
process.exit(results.some((result) => result.code !== 0) ? 1 : 0);
