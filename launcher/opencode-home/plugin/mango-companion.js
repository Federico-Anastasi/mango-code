// mango-companion.js - a companion of Claude Code (`mango-mcp`) is a conversation of the agent `MANGO_COMPANION_AGENT` in
// the role of the Team's dev. What it needs is this plugin's: the dev's instructions, and the tool `ask_manager`, through
// which it writes to the one who gave it the task. The tool sends nothing by itself: `mango-mcp` reads the call from the
// conversation (the event stream and the session's messages), so a message is kept even when nobody is listening yet.
// The Team's hidden processes have their own `ask_manager` (mango-team.js) and do not load this plugin.
import { tool } from "@opencode-ai/plugin";
import fs from "node:fs";
import path from "node:path";

const AGENT = process.env.MANGO_COMPANION_AGENT || "";
const HOME = process.env.MANGO_HOME || "";

export const MangoCompanion = async () => {
  if (!AGENT) return {};
  if (!HOME) throw new Error("mango-companion: MANGO_HOME is missing");
  const role = fs.readFileSync(path.join(HOME, "harness", "shared", "team-dev.md"), "utf8");
  const companions = new Set();
  return {
    "chat.message": async (input) => {
      if (input.agent === AGENT) companions.add(input.sessionID);
    },
    "experimental.chat.system.transform": async (input, output) => {
      if (companions.has(input.sessionID)) output.system.push(role);
    },
    tool: {
      ask_manager: tool({
        description:
          "Sends a message to the MANAGER and returns AT ONCE: it does NOT wait. " +
          "ALWAYS call it when you have finished the assigned task, with a dense and verifiable " +
          "summary: what you did, what you checked, the result. Also call it midway if you need a " +
          "decision, a permission or a clarification. It is the ONLY way the manager learns what " +
          "you did: what you do not write here did not happen, as far as it is concerned. Do not " +
          "report intermediate steps, but a complete message that stands on its own.",
        args: {
          message: tool.schema.string().describe("Complete, self-contained summary/request for the manager."),
        },
        async execute() {
          return "Message sent to the manager. Continue with the next task, or stop and wait for theirs.";
        },
      }),
    },
  };
};
