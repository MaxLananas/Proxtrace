"""Request-construction tests only: no claim of remote execution or desktop success."""
import contextlib
import io
import json
import unittest
from unittest.mock import patch
import proxtrace_agent as agent


class HostClientTests(unittest.TestCase):
    def invoke(self, words):
        captured = []

        def transport(args):
            captured.append((args.method, args.path, args.body))
            return 200, '{"result":{}}'

        with patch.object(agent, "ask", transport), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(agent.main(words + ["--address", "https://example.invalid", "--key", "unused"]), 0)
        return captured[0]

    def test_status_and_cancel(self):
        self.assertEqual(self.invoke(["host", "status"]), ("GET", "/px1/host/status", b""))
        self.assertEqual(self.invoke(["host", "cancel"]), ("POST", "/px1/host/cancel", b""))

    def test_command_preserves_arguments_without_shell_concatenation(self):
        method, path, body = self.invoke(["host", "exec", "--program", "C:\\Windows\\System32\\cmd.exe", "--cwd", "C:\\work", "--args-json", '["/D","/C","echo hello & exit 7"]', "--explain", "test"])
        self.assertEqual((method, path), ("POST", "/px1/host/exec"))
        value = json.loads(body)
        self.assertEqual(value["args"], ["/D", "/C", "echo hello & exit 7"])
        self.assertEqual(value["privilege"], "user")

    def test_desktop_negative_coordinate_and_unicode(self):
        method, path, body = self.invoke(["desktop", "click", "--x", "-100", "--y", "50"])
        self.assertEqual((method, path), ("POST", "/px1/host/desktop"))
        self.assertEqual(json.loads(body), {"action": "click", "x": -100, "y": 50})
        _, _, body = self.invoke(["desktop", "text", "--text", "Bonjour é !"])
        self.assertEqual(json.loads(body)["text"], "Bonjour é !")

    def test_guarded_window_region_and_shortcut_requests(self):
        _, path, body = self.invoke(["desktop", "shortcut", "--keys", "ctrl+l", "--expected-window", "42"])
        self.assertEqual(path, "/px1/host/desktop")
        self.assertEqual(json.loads(body), {"action": "shortcut", "keys": "ctrl+l", "expected_window": 42})
        _, _, body = self.invoke(["desktop", "region", "--x", "-100", "--y", "0", "--width", "200", "--height", "100"])
        self.assertEqual(json.loads(body)["width"], 200)
        self.assertEqual(self.invoke(["host", "mission"]), ("GET", "/px1/host/mission", b""))

    def test_missing_parameters_fail_before_transport(self):
        with patch.object(agent, "ask") as transport, contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit):
                agent.main(["desktop", "click", "--address", "https://example.invalid", "--key", "unused"])
            transport.assert_not_called()


if __name__ == "__main__":
    unittest.main()
