import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { isKeyRelease, isKeyRepeat, matchesKey, truncateToWidth } from "@earendil-works/pi-tui";
import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { statSync } from "node:fs";
import { resolve } from "node:path";
import { createInterface } from "node:readline";

const languages = { auto: "auto", no: "norwegian", en: "english" } as const;
const defaultLanguage = languages.auto;
const toggleKeys = ["ctrl+alt+d", "ctrl+alt+space"] as const;
type Language = (typeof languages)[keyof typeof languages];
type Event =
  | { id: number; type: "recording" | "transcribing" | "cancelled" }
  | { id: number; type: "transcript"; text: string }
  | { id: number; type: "error"; message: string };
type Result = { text: string } | { error: string } | undefined;

function isSocket(path: string): boolean {
  try { return statSync(path).isSocket(); }
  catch { return false; }
}

export default function (pi: ExtensionAPI) {
  let child: ChildProcessWithoutNullStreams | undefined;
  let onEvent: ((event: Event) => void) | undefined;
  let onFailure: ((message: string) => void) | undefined;
  let closeDictation: (() => void) | undefined;
  let nextId = 0;
  let shuttingDown = false;

  function helper(): ChildProcessWithoutNullStreams {
    if (child) return child;
    const executable = process.env.OLY_STT_BIN || resolve(import.meta.dirname,
      "../../target/debug", process.platform === "win32" ? "oly-stt.exe" : "oly-stt");
    const env = { ...process.env };
    const pulseSocket = "/mnt/wslg/PulseServer";
    if (process.platform === "linux" && isSocket(pulseSocket)) {
      env.PULSE_SERVER ||= `unix:${pulseSocket}`;
      env.ALSA_CONFIG_PATH ||= resolve(import.meta.dirname, "../../config/alsa-wsl.conf");
    }
    const proc = spawn(executable, [], { env, windowsHide: true });
    child = proc;
    const lines = createInterface({ input: proc.stdout, crlfDelay: Infinity });
    let stderr = "";
    proc.stderr.setEncoding("utf8").on("data", (chunk: string) => { stderr = (stderr + chunk).slice(-1000); });

    const fail = (message: string) => {
      if (child !== proc) return;
      child = undefined;
      lines.close();
      if (proc.pid && proc.exitCode === null && proc.signalCode === null) proc.kill();
      onFailure?.(message.replace(/[\x00-\x1f\x7f-\x9f]/g, " "));
    };
    proc.on("error", (error) => fail(`Cannot start oly-stt: ${error.message}. Run cargo build --bin oly-stt.`));
    proc.on("close", (code, signal) => fail(`oly-stt stopped (${signal ?? code}). ${stderr.trim()}`));
    proc.stdin.on("error", (error) => fail(`Cannot write to oly-stt: ${error.message}`));
    lines.on("line", (line) => {
      if (child !== proc) return;
      let event: Event;
      try { event = JSON.parse(line); }
      catch { fail("Invalid response from oly-stt."); return; }
      if (event && typeof event.id === "number") onEvent?.(event);
    });
    return proc;
  }

  async function dictate(ctx: ExtensionContext, language: Language) {
    if (ctx.mode !== "tui") {
      ctx.ui.notify("Dictation requires interactive Pi.", "warning");
      return;
    }
    if (shuttingDown || closeDictation) return;
    const id = ++nextId;
    try {
      const result = await ctx.ui.custom<Result>((tui, theme, keys, done) => {
        let proc: ChildProcessWithoutNullStreams | undefined;
        let timeout: ReturnType<typeof setTimeout> | undefined;
        let status = "Opening microphone…";
        let phase: "opening" | "recording" | "stopping" | "transcribing" = "opening";
        let finished = false;
        const send = (type: "start" | "stop" | "cancel") => {
          if (proc && child === proc && proc.stdin.writable) proc.stdin.write(JSON.stringify({ type, id, language }) + "\n");
        };
        const cleanup = () => {
          clearTimeout(timeout);
          onEvent = onFailure = closeDictation = undefined;
        };
        const finish = (result: Result, cancel = false) => {
          if (finished) return;
          finished = true;
          if (cancel) send("cancel");
          cleanup();
          done(result);
        };
        const stop = () => {
          phase = "stopping";
          status = "Stopping microphone…";
          send("stop");
        };
        closeDictation = () => finish(undefined, true);
        onFailure = (error) => finish({ error });
        onEvent = (event) => {
          if (event.id !== id || finished) return;
          if (event.type === "transcript") {
            const text = typeof event.text === "string" ? event.text.replace(/[\x00-\x1f\x7f-\x9f]/g, " ").trim() : "";
            finish(text ? { text } : { error: "No transcript returned." });
          } else if (event.type === "error") {
            finish({ error: event.message });
          } else if (event.type === "cancelled") {
            finish(undefined);
          } else if (event.type === "transcribing") {
            phase = "transcribing";
            status = "Transcribing locally…";
            tui.requestRender();
          } else if (phase === "opening") {
            phase = "recording";
            status = "Recording · Ctrl+Alt+Space, Ctrl+Alt+D, or Enter to transcribe (30 s max)";
            tui.requestRender();
          }
        };
        proc = helper();
        timeout = setTimeout(() => finish({ error: "Dictation timed out." }, true), 345_000);
        send("start");
        return {
          render: (width: number) => [truncateToWidth(theme.fg("accent", `${status} · Esc cancels`), width)],
          handleInput(data: string) {
            if (isKeyRelease(data)) return;
            if (keys.matches(data, "tui.select.cancel")) {
              finish(undefined, true);
            } else if (phase === "recording" && !isKeyRepeat(data) && (
              keys.matches(data, "tui.select.confirm") || toggleKeys.some((key) => matchesKey(data, key))
            )) {
              stop();
              tui.requestRender();
            }
          },
          invalidate() {},
          dispose() {
            if (finished) return;
            finished = true;
            send("cancel");
            cleanup();
          },
        };
      });
      if (!result || shuttingDown) return;
      if ("error" in result) ctx.ui.notify(result.error, "error");
      else {
        const draft = ctx.ui.getEditorText();
        ctx.ui.setEditorText(draft + (draft && !/\s$/.test(draft) ? " " : "") + result.text);
      }
    } catch (error) {
      closeDictation?.();
      if (!shuttingDown) ctx.ui.notify(`Dictation failed: ${String(error)}`, "error");
    }
  }

  pi.on("session_shutdown", () => {
    shuttingDown = true;
    closeDictation?.();
    const proc = child;
    child = undefined;
    proc?.stdin.end();
    proc?.kill();
  });

  pi.registerCommand("dictate", {
    description: "Dictate into the editor locally: /dictate [en|no|auto] (default auto)",
    handler: async (args, ctx) => {
      const lang = args.trim();
      if (lang && lang !== "auto" && lang !== "no" && lang !== "en") {
        ctx.ui.notify("Usage: /dictate [en|no|auto]", "warning");
        return;
      }
      await dictate(ctx, lang ? languages[lang] : defaultLanguage);
    },
  });
  for (const key of toggleKeys) {
    pi.registerShortcut(key, {
      description: "Start or stop local dictation for the current draft (auto-detect English or Norwegian)",
      handler: (ctx) => dictate(ctx, defaultLanguage),
    });
  }
}
