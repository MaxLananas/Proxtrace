"""Real signed HTTP clients, independent keys; deterministic clock only for expiry.
No model/Arena is simulated as a real model; workers compute ordinary file outputs.
"""
import base64
import concurrent.futures
import contextlib
import io
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import threading
import time
import unittest
from unittest.mock import patch
import urllib.error
import urllib.request
import uuid

import proxtrace_agent as wire
from proxtrace_multi import Board, HttpServer, PREFIX, Refusal, local, wizard


class MultiTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name) / 'work'
        self.root.mkdir()
        self.state = Path(self.tmp.name) / 'private.sqlite'
        self.now = time.time()
        self.board = Board(self.root, self.state, lambda: self.now)
        self.server = HttpServer(('127.0.0.1', 0), self.board)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.url = 'http://127.0.0.1:%d' % self.server.server_port
        self.seeds, self.agents = [], []

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()
        self.board.db.close()
        self.tmp.cleanup()

    def call(self, n, action, payload=None, pairing=False, nonce=None, session=None, tamper=False):
        seed = self.seeds[n]
        body = json.dumps(payload or {}).encode()
        path = PREFIX + action
        session = session or ('pair' if pairing else self.board.session)
        ts = int(self.now * 1000)
        nonce = nonce or uuid.uuid4().hex
        signature = wire.sign(seed, wire.canonical('POST', path, body, ts, nonce, session))
        if tamper:
            body = b'{"tampered":true}'
        req = urllib.request.Request(self.url + path, data=body, headers={
            'x-px-proto': 'px1', 'x-px-agent': base64.b64encode(wire.public_key(seed)).decode(),
            'x-px-ts': str(ts), 'x-px-nonce': nonce, 'x-px-session': session,
            'x-px-sig': base64.b64encode(signature).decode()}, method='POST')
        try:
            with urllib.request.urlopen(req, timeout=5) as response:
                return response.status, json.load(response)['result']
        except urllib.error.HTTPError as error:
            return error.code, json.load(error)['error']

    def pair(self, count, caps=('read', 'write')):
        for n in range(count):
            self.seeds.append(bytes([n + 1]) * 32)
            with contextlib.redirect_stdout(io.StringIO()):
                status, result = self.call(n, 'pair/begin', {'name': 'worker-%d' % n}, True)
            self.assertEqual(status, 200)
            self.assertNotIn('code', result)
            public = base64.b64encode(wire.public_key(self.seeds[n])).decode()
            code = self.board.pending[public][1]
            status, result = self.call(n, 'pair/prove', {'code': code}, True)
            self.assertEqual(status, 200)
            agent = result['agent']
            self.agents.append(agent)
            self.board.grant(agent, list(caps), 600)

    def plan(self, tasks):
        return self.board.create_mission({'objective': 'Real independent outputs', 'context': 'synthetic test', 'tasks': tasks})

    def test_two_then_seven_real_independent_clients(self):
        self.pair(2)
        self.assertEqual(len(self.board.snapshot()['agents']), 2)
        # Continue to seven independently paired identities without sharing keys/codes.
        for n in range(2, 7):
            self.seeds.append(bytes([n + 1]) * 32)
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(self.call(n, 'pair/begin', {'name': 'worker-%d' % n}, True)[0], 200)
            public = base64.b64encode(wire.public_key(self.seeds[n])).decode()
            status, result = self.call(n, 'pair/prove', {'code': self.board.pending[public][1]}, True)
            self.assertEqual(status, 200)
            self.agents.append(result['agent'])
            self.board.grant(result['agent'], ['read', 'write'], 600)
        plan = self.plan([{'id': str(n), 'title': 'Calculate square %d' % n, 'agent': a,
                           'resources': ['file:out%d.txt' % n]} for n, a in enumerate(self.agents)])
        def work(n):
            status, claimed = self.call(n, 'claim')
            self.assertEqual(status, 200)
            task = claimed['task']
            request = {'task': task['id'], 'attempt': task['attempt'], 'path': 'out%d.txt' % n,
                       'operation': uuid.uuid4().hex, 'text': str(n * n)}
            self.assertEqual(self.call(n, 'create', request)[0], 200)
            # Same operation, fresh signed envelope: no second effect.
            self.assertEqual(self.call(n, 'create', request)[0], 200)
            result = {'task': task['id'], 'attempt': task['attempt'], 'result': 'square=%d' % (n * n)}
            self.assertEqual(self.call(n, 'result', result)[0], 200)
            self.assertTrue(self.call(n, 'result', result)[1]['duplicate'])
            return task['id']
        with concurrent.futures.ThreadPoolExecutor(max_workers=7) as pool:
            ids = list(pool.map(work, range(7)))
        self.assertEqual(len(set(ids)), 7)
        self.assertEqual([int((self.root / ('out%d.txt' % n)).read_text()) for n in range(7)], [n*n for n in range(7)])
        summary = self.board.summary(plan['mission'])
        self.assertTrue(summary['all_results_received'])
        self.assertEqual(len(summary['deliverables']), 7)
        self.assertTrue(all(d['receipt']['readback_verified'] for d in summary['deliverables']))
        self.assertFalse(summary['verified'])
        local(self.board, '/verify ' + plan['mission'])
        self.assertTrue(self.board.summary(plan['mission'])['verified'])

    def test_noninteractive_reference_pair_begin_prove_resume_and_no_key_overwrite(self):
        key = Path(self.tmp.name) / 'independent.key'
        script = str(Path(wire.__file__))
        def cli(*words):
            return subprocess.run([sys.executable, script, *words], capture_output=True, text=True, timeout=15)
        self.assertEqual(cli('keygen', '--key', str(key)).returncode, 0)
        original = key.read_bytes()
        self.assertNotEqual(cli('keygen', '--key', str(key)).returncode, 0)
        self.assertEqual(key.read_bytes(), original)
        common = ['--address', self.url, '--key', str(key)]
        with contextlib.redirect_stdout(io.StringIO()):
            begun = cli('multi', 'begin', *common, '--name', 'independent')
        self.assertEqual(begun.returncode, 0, begun.stderr)
        public = base64.b64encode(wire.public_key(wire.load_seed(str(key)))).decode()
        proof = Path(self.tmp.name) / 'proof.json'
        proof.write_text(json.dumps({'code': self.board.pending[public][1]}))
        proved = cli('multi', 'prove', *common, '--json-file', str(proof))
        self.assertEqual(proved.returncode, 0, proved.stderr)
        self.assertEqual(Path(str(key) + '.multi-session').read_text(), self.board.session)
        self.assertFalse(Path(str(key) + '.session').exists())
        self.assertEqual(cli('multi', 'resume', *common).returncode, 0)
        self.assertNotEqual(cli('multi', 'claim', *common).returncode, 0)  # no grants from pairing

    def test_two_reference_client_processes_execute_independent_tasks(self):
        self.pair(2)
        plan = self.plan([{'id': str(n), 'title': 'independent worker', 'agent': self.agents[n]} for n in range(2)])
        def cli(n, action, payload=None):
            key = Path(self.tmp.name) / ('client%d.key' % n)
            key.write_text(base64.b64encode(self.seeds[n]).decode())
            Path(str(key) + '.multi-session').write_text(self.board.session)
            command = [sys.executable, str(Path(wire.__file__)), 'multi', action, '--address', self.url,
                       '--key', str(key), '--json', json.dumps(payload or {})]
            output = subprocess.run(command, capture_output=True, text=True, timeout=15)
            self.assertEqual(output.returncode, 0, output.stderr + output.stdout)
            return json.loads(output.stdout.split('\n', 1)[1])['result']
        for n in range(2):
            self.assertEqual(cli(n, 'hello')['agent'], self.agents[n])
            task = cli(n, 'claim')['task']
            cli(n, 'result', {'task': task['id'], 'attempt': task['attempt'], 'result': 'received from independent CLI %d' % n})
        self.assertTrue(self.board.summary(plan['mission'])['all_results_received'])

    def test_message_retry_and_stale_write_after_reassignment(self):
        self.pair(2)
        payload = {'recipient': self.agents[1], 'text': 'hello', 'message_id': 'stable-message-1'}
        first = self.call(0, 'message', payload)
        self.assertEqual(first, self.call(0, 'message', payload))
        self.assertEqual(self.call(0, 'message', dict(payload, text='changed'))[1], 'conflicting_message_duplicate')
        self.assertEqual(len(self.call(1, 'poll')[1]['messages']), 1)
        self.plan([{'id': 'a', 'title': 'exclusive write', 'resources': ['file:one.txt']}])
        old = self.call(0, 'claim')[1]['task']
        self.board.reassign(old['id'], self.agents[1])
        new = self.call(1, 'claim')[1]['task']
        request = {'task': old['id'], 'attempt': old['attempt'], 'path': 'one.txt', 'text': 'old', 'operation': 'old-write'}
        self.assertEqual(self.call(0, 'create', request)[1], 'stale_attempt')
        self.assertFalse((self.root / 'one.txt').exists())
        request.update(attempt=new['attempt'], text='current', operation='current-write')
        self.assertEqual(self.call(1, 'create', request)[0], 200)

    def test_disconnect_reassignment_late_duplicate_and_isolated_revoke(self):
        self.pair(2)
        plan = self.plan([{'id': 'a', 'title': 'one task', 'resources': ['desktop']}])
        task = self.call(0, 'claim')[1]['task']
        self.now += 31
        self.assertEqual(self.call(1, 'claim')[1]['task'], None)  # expired != silently pending
        self.assertEqual(self.board.one('SELECT status FROM tasks')['status'], 'expired')
        local(self.board, '/reassign %s %s' % (plan['tasks']['a'], self.agents[1]))
        second = self.call(1, 'claim')[1]['task']
        self.assertNotEqual(task['attempt'], second['attempt'])
        old = {'task': task['id'], 'attempt': task['attempt'], 'result': 'late'}
        self.assertEqual(self.call(0, 'result', old), (409, 'stale_attempt'))
        self.board.revoke(self.agents[0])
        self.assertEqual(self.call(0, 'hello')[0], 404)
        self.assertEqual(self.call(1, 'hello')[0], 200)
        self.assertEqual(self.call(1, 'result', {'task': second['id'], 'attempt': second['attempt'], 'result': 'real'})[0], 200)
        changed = {'task': second['id'], 'attempt': second['attempt'], 'result': 'different'}
        self.assertEqual(self.call(1, 'result', changed), (409, 'conflicting_duplicate'))

    def test_shared_file_desktop_and_browser_exclusion(self):
        self.pair(2)
        for resource in ['file:shared.txt', 'desktop', 'browser:shared', 'workspace']:
            plan = self.plan([{'id': 'a', 'title': 'first', 'resources': [resource]},
                              {'id': 'b', 'title': 'second', 'resources': [resource]}])
            first = self.call(0, 'claim')[1]['task']
            self.assertIsNotNone(first)
            self.assertIsNone(self.call(1, 'claim')[1]['task'])
            local(self.board, '/cancel ' + plan['mission'])
        self.assertEqual(self.call(1, 'desktop')[0], 404)  # lock is NOT a hidden desktop implementation

    def test_file_permissions_no_overwrite_paths_and_operation_collision(self):
        self.pair(2)
        self.plan([{'id': 'a', 'title': 'write', 'agent': self.agents[0], 'resources': ['file:a.txt']},
                   {'id': 'b', 'title': 'other', 'agent': self.agents[1], 'resources': ['file:b.txt']}])
        first = self.call(0, 'claim')[1]['task']
        second = self.call(1, 'claim')[1]['task']
        req = {'task': first['id'], 'attempt': first['attempt'], 'path': 'a.txt', 'text': 'private output', 'operation': 'op-one'}
        self.assertEqual(self.call(1, 'create', req)[0], 409)
        self.assertEqual(self.call(0, 'create', dict(req, path='b.txt'))[0], 403)
        self.assertEqual(self.call(0, 'create', dict(req, path='../escape'))[0], 400)
        self.assertEqual(self.call(0, 'create', req)[0], 200)
        self.assertEqual(self.call(0, 'create', dict(req, text='changed'))[1], 'operation_collision')
        self.assertEqual(self.call(0, 'create', dict(req, operation='op-two'))[1], 'file_create_failed_or_uncertain')
        self.assertEqual((self.root / 'a.txt').read_text(), 'private output')
        self.assertEqual(self.call(0, 'read', req)[1]['text'], 'private output')
        (self.root / 'a.txt').write_bytes(b'windows\r\nlines')
        exact = self.call(0, 'read', req)[1]
        self.assertEqual(exact['text'], 'windows\r\nlines')
        import hashlib
        self.assertEqual(exact['sha256'], hashlib.sha256(b'windows\r\nlines').hexdigest())
        self.board.grant(self.agents[1], ['read'], 600)
        self.board.reassign(second['id'], self.agents[1])
        second = self.call(1, 'claim')[1]['task']
        req.update(task=second['id'], attempt=second['attempt'], path='b.txt')
        self.assertEqual(self.call(1, 'create', req)[0], 403)

    def test_dependencies_coordinator_messages_and_final_summary(self):
        self.pair(2, ('coordinate',))
        self.board.coordinator = self.agents[0]
        plan = {'objective': 'Parent then child', 'tasks': [
            {'id': 'a', 'title': 'analysis', 'agent': self.agents[0]},
            {'id': 'b', 'title': 'verify', 'depends': ['a'], 'parent': 'a', 'agent': self.agents[1]}]}
        self.assertEqual(self.call(1, 'propose', {'plan': plan, 'message_id': 'proposal-one'})[0], 403)
        self.assertFalse(self.call(0, 'propose', {'plan': plan, 'message_id': 'proposal-one'})[1]['applied'])
        self.assertEqual(self.board.rows('SELECT * FROM missions'), [])
        mission = self.board.create_mission(plan)
        self.assertIsNone(self.call(1, 'claim')[1]['task'])
        first = self.call(0, 'claim')[1]['task']
        local(self.board, '/tell %s Please inspect' % self.agents[0])
        poll = self.call(0, 'poll')[1]
        self.assertEqual(poll['messages'][0]['body'], 'Please inspect')
        self.assertEqual(self.call(0, 'poll')[1]['messages'], poll['messages'])
        self.assertEqual(self.call(0, 'poll', {'after': poll['messages'][-1]['id']})[1]['messages'], [])
        self.assertEqual(self.call(0, 'result', {'task': first['id'], 'attempt': first['attempt'], 'result': 'analysis received'})[0], 200)
        next_task = self.call(1, 'claim')[1]['task']
        self.assertEqual(next_task['dependency_results'][0]['result'], 'analysis received')
        self.assertFalse(self.board.summary(mission['mission'])['all_results_received'])
        self.assertEqual(self.call(1, 'message', {'recipient': self.agents[0], 'text': 'Need help', 'message_id': 'help-one'})[0], 200)
        self.assertEqual(self.call(1, 'result', {'task': next_task['id'], 'attempt': next_task['attempt'], 'status': 'failed', 'result': 'verification failed'})[0], 200)
        with self.assertRaises(Refusal):
            local(self.board, '/verify ' + mission['mission'])
        with self.assertRaises(Refusal):
            self.plan([{'id': 'a', 'title': 'cycle', 'depends': ['b']}, {'id': 'b', 'title': 'cycle', 'depends': ['a']}])

    def test_guided_terminal_mission_and_malformed_plan_is_atomic(self):
        self.pair(2)
        answers = ['Guided mission', 'Shared context', '2', 'First result', self.agents[0], '',
                   'file:first.txt', 'Check result', self.agents[1], '1', 'file:check.txt']
        with patch('builtins.input', side_effect=answers), contextlib.redirect_stdout(io.StringIO()):
            plan = wizard(self.board)
        self.assertEqual(len(self.board.summary(plan['mission'])['results']), 2)
        self.assertIsNone(self.call(1, 'claim')[1]['task'])
        self.assertIsNotNone(self.call(0, 'claim')[1]['task'])
        before = len(self.board.rows('SELECT id FROM missions'))
        for tasks in [[None], [{'id': 'a', 'title': 'bad agent', 'agent': []}],
                      [{'id': 'a', 'title': 'bad path', 'resources': ['file:.git/config']}]]:
            with self.assertRaises(Refusal):
                self.plan(tasks)
        self.assertEqual(len(self.board.rows('SELECT id FROM missions')), before)

    def test_workspace_file_cross_lock_and_case_insensitive_resources(self):
        self.pair(2)
        self.plan([{'id': 'a', 'title': 'whole workspace', 'resources': ['workspace']},
                   {'id': 'b', 'title': 'one file', 'resources': ['file:A.txt']}])
        self.assertIsNotNone(self.call(0, 'claim')[1]['task'])
        self.assertIsNone(self.call(1, 'claim')[1]['task'])
        self.assertTrue(self.board.conflict(['file:a.txt'], ['file:a.txt']))
        self.assertTrue(self.board.conflict(['file:a.txt'], ['workspace']))
        self.assertFalse(self.board.conflict(['file:a.txt'], ['file:b.txt']))

    def test_uncertain_file_intent_never_replays_after_partial_effect(self):
        self.pair(1)
        self.plan([{'id': 'a', 'title': 'create', 'resources': ['file:a.txt']}])
        task = self.call(0, 'claim')[1]['task']
        payload = {'task': task['id'], 'attempt': task['attempt'], 'path': 'a.txt', 'text': 'content', 'operation': 'uncertain-op'}
        # Model a process death after persistent intent, before confirmed receipt.
        import hashlib
        fingerprint = hashlib.sha256(json.dumps([task['attempt'], 'a.txt', 'content']).encode()).hexdigest()
        self.board.db.execute('INSERT INTO operations VALUES(?,?,?,?,NULL)', ('uncertain-op', task['attempt'], fingerprint, 'uncertain'))
        self.assertEqual(self.call(0, 'create', payload)[1], 'write_effect_uncertain_do_not_retry')
        self.assertFalse((self.root / 'a.txt').exists())

    def test_auth_replay_tamper_wrong_session_pairing_and_permission_expiry(self):
        self.pair(2)
        nonce = uuid.uuid4().hex
        self.assertEqual(self.call(0, 'hello', nonce=nonce)[0], 200)
        self.assertEqual(self.call(0, 'hello', nonce=nonce), (401, 'replayed_request'))
        self.assertEqual(self.call(0, 'hello', tamper=True)[0], 401)
        self.assertEqual(self.call(0, 'hello', session='wrong')[0], 401)
        self.board.grant(self.agents[0], ['read'], 1)
        self.now += 2
        self.assertEqual(self.call(0, 'claim')[0], 403)
        self.assertEqual(self.call(1, 'claim')[0], 200)
        self.seeds.append(bytes([80]) * 32)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(self.call(2, 'pair/begin', {'name': 'wrong-proof'}, True)[0], 200)
        for _ in range(3):
            self.assertEqual(self.call(2, 'pair/prove', {'code': 'WRONG'}, True)[0], 401)
        self.assertEqual(self.call(2, 'pair/prove', {'code': 'WRONG'}, True)[0], 429)

    def test_emergency_stop_and_restart_recovery_without_secret_grants(self):
        self.pair(2)
        mission = self.plan([{'id': 'a', 'title': 'in progress', 'resources': ['desktop']}])
        task = self.call(0, 'claim')[1]['task']
        old_session = self.board.session
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()
        self.board.db.close()
        self.board = Board(self.root, self.state, lambda: self.now)
        self.server = HttpServer(('127.0.0.1', 0), self.board)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.url = 'http://127.0.0.1:%d' % self.server.server_port
        self.assertNotEqual(old_session, self.board.session)
        self.assertEqual(self.board.summary(mission['mission'])['results'][0]['status'], 'interrupted')
        self.assertEqual(self.board.snapshot()['locks'], [])
        self.assertEqual(self.board.grants, {})
        self.assertEqual(self.call(0, 'hello', session=old_session)[0], 401)
        self.assertEqual(self.call(0, 'pair/resume', pairing=True)[0], 200)
        self.assertEqual(self.call(0, 'claim')[0], 403)
        self.board.grant(self.agents[1], ['read'], 600)
        self.board.reassign(task['id'], self.agents[1])
        self.assertIsNotNone(self.call(1, 'claim')[1]['task'])
        local(self.board, '/stop')
        self.assertEqual(self.board.snapshot()['locks'], [])
        self.assertEqual(self.call(1, 'result', {'task': task['id'], 'attempt': task['attempt'], 'result': 'late'})[0], 403)
        self.assertEqual(self.board.summary(mission['mission'])['results'][0]['status'], 'cancelled')
        self.assertEqual(self.board.grants, {})


if __name__ == '__main__':
    unittest.main()
