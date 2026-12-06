"""Exercise installer scope changes with scratch settings and stub build outputs."""

import json
import os
import pty
import subprocess
import tempfile
import unittest
from pathlib import Path

INSTALLER = Path(__file__).resolve().parents[1] / "scripts/deploy-pi.sh"


class DeployTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.project = root / "project with spaces"
        self.agent = root / "agent"
        self.data = root / "data"
        self.local_settings = self.project / ".pi/settings.json"
        self.global_settings = self.agent / "settings.json"
        self.local_bundle = self.project / ".pi/oly-dictation"
        self.global_bundle = self.data / "oly-dictation"
        self.original = {"defaultProvider": "test", "extensions": ["./other.ts"]}
        for settings in (self.local_settings, self.global_settings):
            settings.parent.mkdir(parents=True)
            settings.write_text(json.dumps(self.original))
        model = root / "models/sherpa-onnx-whisper-small"
        model.mkdir(parents=True)
        for name in ("small-encoder.int8.onnx", "small-decoder.int8.onnx", "small-tokens.txt"):
            (model / name).write_text("stub\n")
        build = root / "build/debug"
        build.mkdir(parents=True)
        (build / "oly-stt").write_text("#!/bin/sh\nexit 0\n")
        for name in ("libsherpa-onnx-c-api.so", "libonnxruntime.so"):
            (build / name).write_text("stub\n")
        cargo = root / "cargo"
        cargo.write_text('#!/bin/sh\nexit "${TEST_BUILD_CODE:-0}"\n')
        cargo.chmod(0o755)
        self.env = {
            **os.environ,
            "PATH": f"{root}:{os.environ['PATH']}",
            "PI_CODING_AGENT_DIR": str(self.agent),
            "XDG_DATA_HOME": str(self.data),
            "OLY_MODELS_DIR": str(model.parent),
            "CARGO_TARGET_DIR": str(build.parent),
        }

    def deploy(self, scope, answer=None, build_code=0):
        command = ["bash", str(INSTALLER), scope]
        kwargs = dict(
            cwd=self.project, env={**self.env, "TEST_BUILD_CODE": str(build_code)},
            capture_output=True, text=True, timeout=10,
        )
        if answer is None:
            return subprocess.run(command, stdin=subprocess.DEVNULL, **kwargs)
        master, slave = pty.openpty()
        try:
            os.write(master, answer.encode())
            return subprocess.run(command, stdin=slave, **kwargs)
        finally:
            os.close(master)
            os.close(slave)

    def assert_success(self, result):
        self.assertEqual(result.returncode, 0, result.stderr)

    def settings(self, path):
        return json.loads(path.read_text())

    def test_switch_both_directions_preserves_other_settings(self):
        self.assert_success(self.deploy("--global"))
        self.assert_success(self.deploy("--global"))  # Same scope needs no confirmation.
        self.assertEqual(len(self.settings(self.global_settings)["extensions"]), 2)
        self.assert_success(self.deploy("--local", "u\n"))
        self.assertFalse(self.global_bundle.exists())
        self.assertEqual(self.settings(self.global_settings), self.original)
        self.assertTrue(self.local_bundle.is_dir())
        self.assertEqual(self.settings(self.local_settings)["extensions"], [
            "./other.ts", "oly-dictation/.pi/extensions/dictate.ts",
        ])
        self.assert_success(self.deploy("--global", "uninstall\n"))
        self.assertFalse(self.local_bundle.exists())
        self.assertEqual(self.settings(self.local_settings), self.original)
        self.assertTrue(self.global_bundle.is_dir())

    def test_cancel_by_default_or_without_a_terminal(self):
        self.assert_success(self.deploy("--global"))
        original_global = self.global_settings.read_bytes()
        for answer in ("\n", None):
            with self.subTest(answer=answer):
                result = self.deploy("--local", answer)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Installation cancelled", result.stderr)
                self.assertEqual(self.global_settings.read_bytes(), original_global)
                self.assertTrue(self.global_bundle.is_dir())
                self.assertFalse(self.local_bundle.exists())
                self.assertEqual(self.settings(self.local_settings), self.original)

    def test_switch_from_legacy_global_registration(self):
        self.assert_success(self.deploy("--global"))
        legacy = self.data / "norsk-dictation"
        self.global_bundle.rename(legacy)
        config = self.settings(self.global_settings)
        config["extensions"][1] = "../data/norsk-dictation/.pi/extensions/dictate.ts"
        self.global_settings.write_text(json.dumps(config))
        self.assert_success(self.deploy("--local", "u\n"))
        self.assertFalse(legacy.exists())
        self.assertEqual(self.settings(self.global_settings), self.original)
        self.assertTrue(self.local_bundle.is_dir())

    def test_failed_replacement_leaves_existing_copy(self):
        self.assert_success(self.deploy("--global"))
        original_global = self.global_settings.read_bytes()
        result = self.deploy("--local", "u\n", build_code=17)
        self.assertEqual(result.returncode, 17, result.stderr)
        self.assertEqual(self.global_settings.read_bytes(), original_global)
        self.assertTrue(self.global_bundle.is_dir())
        self.assertFalse(self.local_bundle.exists())
