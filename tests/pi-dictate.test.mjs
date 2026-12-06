import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { registerHooks } from "node:module";
import { resolve } from "node:path";
import { PassThrough } from "node:stream";
import { mock, test } from "node:test";

const pulseSocket = "/mnt/wslg/PulseServer";
const wslDefaults = {
  PULSE_SERVER: `unix:${pulseSocket}`,
  ALSA_CONFIG_PATH: resolve(import.meta.dirname, "../config/alsa-wsl.conf"),
};
const overrides = { PULSE_SERVER: "unix:/custom/pulse", ALSA_CONFIG_PATH: "/custom/alsa.conf" };
let socketKind;
let spawned;

mock.module("node:fs", {
  exports: {
    statSync: (path) => {
      assert.equal(path, pulseSocket);
      if (socketKind === "missing") throw Object.assign(new Error("No entry"), { code: "ENOENT" });
      return { isSocket: () => socketKind === "socket" };
    },
  },
});
mock.module("node:child_process", {
  exports: {
    spawn(_executable, _args, options) {
      spawned = options.env;
      return Object.assign(new EventEmitter(), {
        stdin: new PassThrough(),
        stdout: new PassThrough(),
        stderr: new PassThrough(),
        kill() { this.stdout.end(); },
      });
    },
  },
});
// Pi owns this dependency at runtime; the tests do not need a local Pi install.
const hooks = registerHooks({
  resolve(specifier, context, next) {
    if (specifier !== "@earendil-works/pi-tui") return next(specifier, context);
    const source = `
      export const isKeyRelease = () => false;
      export const isKeyRepeat = () => false;
      export const matchesKey = () => false;
      export const truncateToWidth = (text) => text;
    `;
    return { url: `data:text/javascript,${encodeURIComponent(source)}`, shortCircuit: true };
  },
});
const { default: install } = await import("../src/pi/dictate.ts");
hooks.deregister();

for (const [name, kind, audioEnv, expected] of [
  ["native Linux leaves unset audio variables unset", "missing", {}, {}],
  ["native Linux passes audio overrides through", "missing", overrides, overrides],
  ["a regular file at the WSLg path is not a socket", "file", {}, {}],
  ["a WSLg socket supplies helper-only defaults", "socket", {}, wslDefaults],
  ["WSLg preserves a PulseAudio override", "socket", { PULSE_SERVER: overrides.PULSE_SERVER },
    { ...wslDefaults, PULSE_SERVER: overrides.PULSE_SERVER }],
  ["WSLg preserves an ALSA override", "socket", { ALSA_CONFIG_PATH: overrides.ALSA_CONFIG_PATH },
    { ...wslDefaults, ALSA_CONFIG_PATH: overrides.ALSA_CONFIG_PATH }],
]) {
  test(name, async (t) => {
    t.mock.property(process, "platform", "linux");
    const env = { PATH: process.env.PATH, ...audioEnv };
    t.mock.property(process, "env", { ...env });
    socketKind = kind;
    spawned = undefined;
    let dictate;
    let shutdown;
    install({
      registerCommand(_name, command) { dictate = command.handler; },
      registerShortcut() {},
      on(_name, handler) { shutdown = handler; },
    });
    t.after(shutdown);
    await dictate("", {
      mode: "tui",
      ui: {
        custom(factory) {
          return new Promise((done) => {
            const keys = { matches: (_data, action) => action === "tui.select.cancel" };
            factory({}, {}, keys, done).handleInput("\x1b");
          });
        },
        notify(message) { assert.fail(message); },
      },
    });
    assert.deepEqual(spawned, { ...env, ...expected });
    assert.deepEqual(process.env, env);
  });
}
