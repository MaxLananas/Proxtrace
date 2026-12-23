"""Control plane separation and simple human workflow; no live Arena/tunnel."""
import base64
import contextlib
import io
import json
from pathlib import Path
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from unittest.mock import patch

from multi_ui_smoke import run
from proxtrace_multi_ui import Application, AdminServer, WorkspaceLock
from proxtrace_multi import Refusal
import proxtrace_agent as wire


class GuidedTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name) / 'project'
        self.root.mkdir()
        self.app = Application(Path(self.temp.name) / 'private', test_mode=True)
        self.app.start_tunnel = lambda: None
        self.admin = AdminServer(self.app)
        self.thread = threading.Thread(target=self.admin.serve_forever, daemon=True)
        self.thread.start()
        self.url = 'http://127.0.0.1:%d' % self.admin.server_port

    def tearDown(self):
        self.app.close_session()
        self.admin.shutdown()
        self.admin.server_close()
        self.thread.join()
        self.temp.cleanup()

    def admin_call(self, action, data=None, token=True, origin=True):
        headers = {'Content-Type': 'application/json'}
        if token:
            headers['X-Proxtrace-Admin'] = self.app.token
        if origin:
            headers['Origin'] = self.url
        request = urllib.request.Request(self.url + '/api/' + action, data=json.dumps(data or {}).encode(), headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=10) as response:
                return response.status, json.load(response)
        except urllib.error.HTTPError as error:
            return error.code, json.load(error)

    def start(self):
        self.assertEqual(self.admin_call('start', {'folder': str(self.root), 'consent': True})[0], 200)
        self.worker = 'http://127.0.0.1:%d' % self.app.worker.server_port
        self.app.public_url, self.app.tunnel_state = self.worker, 'pret'

    def client(self, seed, action, data=None, pairing=False):
        status, body = wire.send(self.worker, seed, 'POST', '/pxm1/' + action,
                                 json.dumps(data or {}).encode(), 'pair' if pairing else self.app.board.session)
        return status, json.loads(body)

    def pair(self, n=1, caps=None):
        seed = bytes([n]) * 32
        self.assertEqual(self.admin_call('invite')[0], 200)
        ticket = next(reversed(self.app.board.invitations))
        self.assertEqual(self.client(seed, 'pair/begin', {'name': 'Agent %d' % n, 'invitation': ticket}, True)[0], 200)
        public = base64.b64encode(wire.public_key(seed)).decode()
        answer = self.admin_call('approve', {'public': public, 'caps': caps or ['read', 'write']})
        self.assertEqual(answer[0], 200)
        return seed, answer[1]['result']['agent']

    def test_packaged_runtime_flow_two_then_seven(self):
        with contextlib.redirect_stdout(io.StringIO()) as output:
            run()
        self.assertIn('PACKAGED_MULTI_UI_OK', output.getvalue())

    def test_admin_requires_consent_secret_origin_and_not_exposed_by_tunnel(self):
        self.assertEqual(self.admin_call('state', token=False)[0], 403)
        self.assertEqual(self.admin_call('state', origin=False)[0], 403)
        self.assertEqual(self.admin_call('start', {'folder': str(self.root)})[0], 400)
        self.start()
        # Admin secret must not authorize administration over the PUBLIC worker socket.
        request = urllib.request.Request(self.worker + '/api/state', data=b'{}', headers={
            'Origin': self.url, 'X-Proxtrace-Admin': self.app.token})
        with self.assertRaises(urllib.error.HTTPError) as error:
            urllib.request.urlopen(request, timeout=5)
        self.assertNotEqual(error.exception.code, 200)
        with urllib.request.urlopen(self.url) as response:
            self.assertNotIn(self.app.token.encode(), response.read())
            self.assertEqual(response.headers['X-Frame-Options'], 'DENY')

    def test_invitation_pending_approval_no_secrets_and_individual_revocation(self):
        self.start()
        with contextlib.redirect_stdout(io.StringIO()) as output:
            seed, first = self.pair()
        self.assertEqual(output.getvalue(), '')  # no pairing codes in console or access log
        self.assertEqual(self.client(seed, 'pair/status', pairing=True)[1]['result']['agent'], first)
        second_seed, second = self.pair(2)
        state = self.admin_call('state')[1]['result']
        self.assertNotIn('code', json.dumps(state))
        self.assertEqual(len(state['agents']), 2)
        self.admin_call('revoke', {'agent': first})
        self.assertNotEqual(self.client(seed, 'hello')[0], 200)
        self.assertEqual(self.client(second_seed, 'hello')[0], 200)
        invitation = self.admin_call('invite')[1]['result']['invitation']
        self.assertNotIn(self.app.token, invitation)
        self.assertNotIn(base64.b64encode(seed).decode(), invitation)
        self.assertIn('/pxm1/client.py', invitation)
        self.assertIn('hashlib.sha256', invitation)

    def test_invitation_token_cannot_be_parsed_as_a_cli_option(self):
        self.start()
        with patch('proxtrace_multi_ui.secrets.token_urlsafe', return_value='-leading-dash'):
            invitation = self.admin_call('invite')[1]['result']['invitation']
        self.assertIn('--invitation=pxi_-leading-dash', invitation)
        self.assertIn('pxi_-leading-dash', self.app.board.invitations)
        seed = b'9' * 32
        self.assertEqual(self.client(seed, 'pair/begin', {'name': 'CLI safe', 'invitation': 'pxi_-leading-dash'}, True)[0], 200)

    def test_request_requires_one_use_invitation_and_key_possession(self):
        self.start()
        seed = b'7' * 32
        self.assertEqual(self.client(seed, 'pair/begin', {'name': 'unknown'}, True)[0], 403)
        self.admin_call('invite')
        ticket = next(reversed(self.app.board.invitations))
        self.assertEqual(self.client(seed, 'pair/begin', {'name': 'first', 'invitation': ticket}, True)[0], 200)
        other = b'8' * 32
        self.assertEqual(self.client(other, 'pair/begin', {'name': 'reuse', 'invitation': ticket}, True)[0], 403)
        self.assertNotEqual(self.client(other, 'pair/status', pairing=True)[0], 200)
        public = base64.b64encode(wire.public_key(seed)).decode()
        self.assertNotIn('agent', self.client(seed, 'pair/status', pairing=True)[1]['result'])
        self.admin_call('approve', {'public': public, 'caps': ['read']})
        self.assertEqual(self.client(seed, 'hello')[1]['result']['grant'], ['read'])

    def test_silent_agent_reassignment_recovery_and_storage_lock(self):
        self.start()
        seed, first = self.pair()
        second_seed, second = self.pair(2)
        plan = self.admin_call('plan', {'plan': {'objective': 'Travail en francais', 'tasks': [{'id': 'a', 'title': 'Ecrire le texte', 'agent': first}]}})[1]['result']
        task = self.client(seed, 'claim')[1]['result']['task']
        self.assertEqual(self.app.board.attempt_seconds, 900)
        now = self.app.board.clock()
        self.app.board.clock = lambda: now + 181
        state = self.admin_call('state')[1]['result']
        self.assertEqual(state['tasks'][0]['status'], 'expired')
        self.assertEqual(self.admin_call('resume-task', {'task': task['id'], 'agent': second})[0], 200)
        self.assertNotEqual(self.client(seed, 'result', {'task': task['id'], 'attempt': task['attempt'], 'result': 'late'})[0], 200)
        self.assertEqual(self.client(second_seed, 'claim')[0], 200)
        path = self.app.state_path
        with self.assertRaises(Refusal):
            WorkspaceLock(str(path) + '.lock')
        self.admin_call('close')
        self.start()
        self.assertEqual(path, self.app.state_path)
        self.assertEqual(self.app.board.grants, {})
        self.assertEqual(len(self.app.board.summary(plan['mission'])['results']), 1)

    def test_coordinator_proposal_review_and_apply_is_not_automatic(self):
        self.start()
        seed, agent = self.pair(caps=['read', 'write', 'coordinate'])
        self.assertEqual(self.admin_call('coordinate', {'agent': agent, 'objective': 'Creer un petit site'})[0], 200)
        plan = {'objective': 'Creer un site', 'tasks': [{'id': 'texte', 'title': 'Rediger la page', 'agent': agent, 'resources': ['file:index.html']}]}
        result = self.client(seed, 'propose', {'message_id': 'proposal1', 'plan': plan})
        self.assertEqual(result[0], 200)
        self.assertEqual(self.app.board.rows('SELECT id FROM missions'), [])
        mid = result[1]['result']['proposal']
        self.assertEqual(self.admin_call('apply-proposal', {'message': mid})[0], 200)
        self.assertNotEqual(self.admin_call('apply-proposal', {'message': mid})[0], 200)
        self.assertEqual(len(self.app.board.rows('SELECT id FROM missions')), 1)
        self.assertTrue(next(m for m in self.admin_call('state')[1]['result']['messages'] if m['id'] == mid)['applied'])


if __name__ == '__main__':
    unittest.main()
