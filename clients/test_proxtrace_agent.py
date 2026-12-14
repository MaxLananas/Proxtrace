"""Request-construction tests only: no claim of remote execution or desktop success."""
import contextlib
import io
import json
import unittest
import tempfile
import os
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

    def test_browser_plan_is_submitted_via_existing_signed_execution(self):
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "mission.json")
            with open(path, "w", encoding="utf-8") as target:
                json.dump({"steps": [{"action": "goto", "url": "https://example.invalid"}]}, target)
            method, route, body = self.invoke(["browser", "--node", "C:\\node.exe", "--script", "C:\\mission.mjs", "--cwd", "C:\\work", "--plan", path])
            self.assertEqual((method, route), ("POST", "/px1/host/exec"))
            value = json.loads(body)
            self.assertEqual(value["program"], "C:\\node.exe")
            self.assertEqual(json.loads(value["args"][1])["steps"][0]["action"], "goto")

    def test_wait_checks_job_identity_and_exit_code(self):
        replies = [(200, '{"result":{"job":7}}'), (200, '{"result":{"job":{"id":7,"state":"finished","code":1}}}')]
        words = ["host", "exec", "--wait", "--address", "https://example.invalid", "--key", "unused", "--program", "/bin/false", "--cwd", "/tmp", "--explain", "test"]
        with patch.object(agent, "ask", side_effect=replies) as calls, contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(agent.main(words), 1)
            self.assertEqual(calls.call_count, 2)
        replies[1] = (200, '{"result":{"job":{"id":8,"state":"finished","code":0}}}')
        with patch.object(agent, "ask", side_effect=replies), contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaises(SystemExit):
                agent.main(words)

    def test_interactive_input_is_signed_as_one_private_json_line(self):
        method, path, body = self.invoke(["host", "input", "--job", "7", "--input-json", '{"id":1,"steps":[{"action":"observe"}]}'])
        self.assertEqual((method, path), ("POST", "/px1/host/input"))
        value = json.loads(body)
        self.assertEqual(value["job"], 7)
        self.assertEqual(json.loads(value["text"])["id"], 1)
        self.assertNotIn("\n", value["text"])
        _, _, body = self.invoke(["desktop", "accessibility_invoke", "--window", "123", "--runtime-id", '[42,-1]'])
        self.assertEqual(json.loads(body)["runtime_id"], [42, -1])

    def test_browser_keep_open_is_explicit_interactive_without_a_plan_argument(self):
        _, route, body = self.invoke(["browser", "--keep-open", "--visible", "--node", "C:\\node.exe", "--script", "C:\\mission.mjs", "--cwd", "C:\\work"])
        value = json.loads(body)
        self.assertEqual(route, "/px1/host/exec")
        self.assertTrue(value["interactive"])
        self.assertEqual(value["args"], ["C:\\mission.mjs", "--session", "--visible"])

    def test_missing_parameters_fail_before_transport(self):
        with patch.object(agent, "ask") as transport, contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit):
                agent.main(["desktop", "click", "--address", "https://example.invalid", "--key", "unused"])
            transport.assert_not_called()


if __name__ == "__main__":
    unittest.main()
