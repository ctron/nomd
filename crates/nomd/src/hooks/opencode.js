// nomd: reports opencode (v2) sessions to nomd. Installed by `nomd agent init
// opencode`; rerun that to update it.
//
// opencode v2 has no hook commands: this plugin follows its event stream and
// pipes the events of its sessions (as JSON) into the command in nomd.json
// next to it (`nomd hook opencode`), one at a time per session.

import { readFileSync } from "node:fs";
import { spawn } from "node:child_process";

const TYPES = [
  "session.created",
  "session.renamed",
  "session.archived",
  "session.deleted",
  "session.inbox.enqueued",
  "session.execution.started",
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
  "session.compaction.started",
  "session.text.ended",
  "session.tool.input.started",
  "session.tool.called",
  "session.tool.success",
  "session.tool.failed",
  "permission.asked",
  "permission.replied",
  "form.created",
  "form.replied",
  "form.cancelled",
  "location.shutdown",
];

// The latest assistant text sent along (the server clips it further).
const MAX_TEXT = 64 * 1024;

const CONFIG = new URL("./nomd.json", import.meta.url);

// The hook commands from nomd.json, read for each event: `nomd doctor` may
// repoint them.
function commands() {
  try {
    const groups = JSON.parse(readFileSync(CONFIG, "utf8")).hooks?.event ?? [];
    return groups.flatMap((g) => g.hooks ?? []).filter((h) => h.type === "command" && h.command);
  } catch {
    return [];
  }
}

// The service may have inherited a `nomd start` token from the opencode that
// started it: it doesn't belong to all sessions.
const env = { ...process.env };
delete env.NOMD_START;

function run(hook, payload) {
  return new Promise((resolve) => {
    const [shell, args] =
      process.platform === "win32" ? ["cmd.exe", ["/d", "/s", "/c", hook.command]] : ["/bin/sh", ["-c", hook.command]];
    let child;
    try {
      child = spawn(shell, args, { env, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
    } catch {
      return resolve();
    }
    const timer = setTimeout(() => child.kill(), (hook.timeout ?? 5) * 1000);
    const done = () => {
      clearTimeout(timer);
      resolve();
    };
    child.on("error", done);
    child.on("close", done);
    child.stdin.on("error", () => {});
    child.stdin.end(JSON.stringify(payload));
  });
}

function sessionOf(event) {
  return event.data?.sessionID ?? event.data?.form?.sessionID;
}

export default {
  id: "nomd",
  async setup(ctx) {
    // One instance runs per directory, but each sees the events of all
    // sessions: report only the sessions of this directory.
    const here = ctx.location.directory;
    const ours = new Map(); // session id -> Promise<boolean>
    const tools = new Map(); // tool call id -> tool name
    const texts = new Map(); // session id -> latest assistant text
    const queues = new Map(); // session id -> the previous report

    const isOurs = (sessionID, event) => {
      if (event.type === "session.created") {
        const d = event.data;
        ours.set(sessionID, Promise.resolve(!d.parentID && d.location?.directory === here));
      } else if (!ours.has(sessionID)) {
        ours.set(
          sessionID,
          ctx.session
            .get({ sessionID })
            .then((s) => {
              const info = s?.data ?? s;
              return !!info && !info.parentID && info.location?.directory === here;
            })
            .catch(() => false),
        );
      }
      return ours.get(sessionID);
    };

    const report = (sessionID, payload) => {
      const previous = queues.get(sessionID) ?? Promise.resolve();
      const next = previous.then(async () => {
        for (const hook of commands()) await run(hook, payload);
      });
      queues.set(sessionID, next);
      next.finally(() => queues.get(sessionID) === next && queues.delete(sessionID));
    };

    const handle = async (event) => {
      const sessionID = sessionOf(event);
      if (!sessionID || !(await isOurs(sessionID, event))) return;
      const d = event.data;
      switch (event.type) {
        case "session.text.ended":
          if (d.text?.trim()) texts.set(sessionID, d.text.slice(-MAX_TEXT));
          return;
        case "session.tool.input.started":
          tools.set(d.id, d.name);
          return;
        case "session.inbox.enqueued":
          if (d.item?.type === "user") texts.delete(sessionID);
          break;
        case "session.archived":
        case "session.deleted":
          ours.delete(sessionID);
          texts.delete(sessionID);
          break;
      }
      const payload = { ...event, session_id: sessionID, cwd: here };
      if (event.type.startsWith("session.tool.") && tools.has(d.id)) {
        payload.tool_name = tools.get(d.id);
        if (event.type !== "session.tool.called") tools.delete(d.id);
      }
      if (texts.has(sessionID)) payload.last_assistant_message = texts.get(sessionID);
      report(sessionID, payload);
    };

    (async () => {
      for (let failures = 0; failures < 5; failures++) {
        try {
          for await (const event of ctx.event.subscribe({ types: TYPES })) {
            failures = 0;
            if (event.type === "location.shutdown") {
              if (event.location?.directory === here) return;
              continue;
            }
            await handle(event).catch(() => {});
          }
          return;
        } catch {
          await new Promise((r) => setTimeout(r, 1000 * (failures + 1)));
        }
      }
    })();
  },
};
