"""Arena-oriented turns use real signed HTTP; these are clients, not live models."""
import json
import hashlib
import unittest
from test_proxtrace_multi import MultiTests


class ArenaHarnessTests(MultiTests):
    # Reuses the real HTTP fixture. Prevent inheriting/rerunning base test cases below.
    def test_seven_concurrent_arena_turns_yield_and_complete_real_outputs(self):
        import concurrent.futures
        import threading
        self.pair(7)
        plan = self.plan([{'id': str(i), 'title': 'Contribution %d' % i, 'agent': a,
                           'resources': ['file:part%d.md' % i], 'outputs': ['part%d.md' % i]}
                          for i, a in enumerate(self.agents)])
        barrier = threading.Barrier(7, timeout=10)
        def work(i):
            first = self.call(i, 'turn')[1]['task']
            barrier.wait()
            self.assertTrue(self.call(i, 'yield', {'task': first['id'], 'attempt': first['attempt'], 'seq': 1,
                                                   'summary': 'Analysis of contribution %d' % i, 'next_step': 'Create the output'})[1]['paused'])
            barrier.wait()
            resumed = self.call(i, 'turn')[1]['task']
            self.assertNotEqual(first['attempt'], resumed['attempt'])
            self.assertEqual(resumed['checkpoint']['content']['summary'], 'Analysis of contribution %d' % i)
            request = {'task': resumed['id'], 'attempt': resumed['attempt'], 'path': 'part%d.md' % i,
                       'text': 'Actual contribution %d' % i, 'operation': 'create-part-%d' % i}
            self.assertEqual(self.call(i, 'create', request)[0], 200)
            self.assertEqual(self.call(i, 'result', dict(request, result='Contribution %d received' % i))[0], 200)
            return resumed['id']
        with concurrent.futures.ThreadPoolExecutor(max_workers=7) as pool:
            self.assertEqual(len(set(pool.map(work, range(7)))), 7)
        summary = self.board.summary(plan['mission'])
        self.assertTrue(summary['all_tasks_successful'])
        self.assertEqual(len(summary['completion_proofs']), 7)
        self.assertEqual(len(self.board.snapshot()['locks']), 0)

    def test_reference_turn_refreshes_session_without_grant_escalation(self):
        import base64
        import subprocess
        import sys
        from pathlib import Path
        import proxtrace_agent as client
        self.pair(1, ('read',))
        self.plan([{'id': 'a', 'title': 'Read-only reasoning', 'agent': self.agents[0]}])
        key = Path(self.tmp.name) / 'arena-client.key'
        key.write_text(base64.b64encode(self.seeds[0]).decode())
        session = Path(str(key) + '.multi-session')
        command = [sys.executable, str(Path(client.__file__)), 'multi', 'turn', '--address', self.url, '--key', str(key)]
        output = subprocess.run(command, capture_output=True, text=True, timeout=15)
        self.assertEqual(output.returncode, 0, output.stderr + output.stdout)
        self.assertEqual(session.read_text(), self.board.session)
        self.assertEqual(self.board.grants[self.agents[0]][0], {'read'})
        self.board.revoke(self.agents[0])
        self.assertNotEqual(subprocess.run(command, capture_output=True, text=True, timeout=15).returncode, 0)

    def test_turn_is_idempotent_and_contains_scoped_context(self):
        self.pair(2)
        self.plan([{'id': 'a', 'title': 'First output', 'agent': self.agents[0], 'resources': ['file:a.md'], 'outputs': ['a.md']},
                   {'id': 'b', 'title': 'Second', 'agent': self.agents[1]}])
        first = self.call(0, 'turn')[1]
        self.assertEqual(first['kind'], 'arena-turn-v1')
        self.assertEqual(first['task']['outputs_required'], ['a.md'])
        self.assertEqual(self.call(0, 'turn')[1]['task']['attempt'], first['task']['attempt'])
        self.assertEqual(len(first['team']), 2)
        self.assertNotIn('public', json.dumps(first['team']))
        self.assertEqual(self.call(0, 'turn', {'claim': 'yes'})[0], 400)
        self.assertEqual(self.call(0, 'turn', {'after': 9999})[0], 400)

    def test_yield_releases_lock_preserves_context_and_fences_old_attempt(self):
        self.pair(2)
        self.plan([{'id': 'a', 'title': 'Long work', 'agent': self.agents[0], 'resources': ['file:shared.md']},
                   {'id': 'b', 'title': 'Concurrent', 'agent': self.agents[1], 'resources': ['file:shared.md']}])
        task = self.call(0, 'turn')[1]['task']
        self.assertIsNone(self.call(1, 'turn')[1]['task'])
        checkpoint = {'task': task['id'], 'attempt': task['attempt'], 'seq': 1,
                      'summary': 'Analysis drafted, no file created', 'next_step': 'Finish the text next conversation turn'}
        self.assertEqual(self.call(0, 'checkpoint', checkpoint)[0], 200)
        self.assertTrue(self.call(0, 'checkpoint', checkpoint)[1]['duplicate'])
        self.assertEqual(self.call(0, 'checkpoint', dict(checkpoint, summary='conflicting'))[1], 'checkpoint_conflict')
        self.assertTrue(self.call(0, 'yield', checkpoint)[1]['locks_released'])
        self.assertTrue(self.call(0, 'yield', checkpoint)[1]['duplicate'])
        self.assertEqual(self.board.one('SELECT status FROM tasks WHERE id=?', (task['id'],))['status'], 'paused')
        other = self.call(1, 'turn')[1]['task']
        self.assertIsNotNone(other)
        self.assertIsNone(self.call(0, 'turn')[1]['task'])  # cannot steal resource back
        self.call(1, 'result', {'task': other['id'], 'attempt': other['attempt'], 'result': 'Read-only analysis received'})
        resumed = self.call(0, 'turn')[1]['task']
        self.assertNotEqual(resumed['attempt'], task['attempt'])
        self.assertEqual(resumed['checkpoint']['content']['summary'], checkpoint['summary'])
        self.assertEqual(self.call(0, 'yield', checkpoint)[1], 'stale_attempt')
        self.assertEqual(self.call(0, 'result', dict(checkpoint, result='late'))[1], 'stale_attempt')
        self.assertEqual(self.call(1, 'checkpoint', dict(checkpoint, seq=2))[1], 'stale_attempt')

    def test_declared_outputs_require_actual_receipt_and_matching_bytes(self):
        self.pair(1)
        plan = self.plan([{'id': 'a', 'title': 'Create file', 'resources': ['file:a.md'], 'outputs': ['a.md']}])
        task = self.call(0, 'turn')[1]['task']
        result = {'task': task['id'], 'attempt': task['attempt'], 'result': 'Done'}
        self.assertEqual(self.call(0, 'result', result)[1], 'required_output_not_created')
        self.assertEqual(self.call(0, 'create', dict(result, path='a.md', text='actual bytes', operation='op-a'))[0], 200)
        (self.root / 'a.md').write_text('changed externally')
        self.assertEqual(self.call(0, 'result', result)[1], 'required_output_changed')
        (self.root / 'a.md').write_text('actual bytes')
        self.assertEqual(self.call(0, 'result', result)[0], 200)
        proofs = self.board.summary(plan['mission'])['completion_proofs']
        self.assertEqual(json.loads(proofs[0]['evidence'])[0]['sha256'], hashlib.sha256(b'actual bytes').hexdigest())
        self.assertFalse(self.board.summary(plan['mission'])['verified'])
        with self.assertRaises(Exception):
            self.plan([{'id': 'bad', 'title': 'No resource', 'outputs': ['outside.md']}])

    def test_dependency_full_results_are_limited_to_owned_active_task(self):
        self.pair(2)
        self.plan([{'id': 'a', 'title': 'Parent', 'agent': self.agents[0]},
                   {'id': 'b', 'title': 'Child', 'agent': self.agents[1], 'depends': ['a']}])
        parent = self.call(0, 'turn')[1]['task']
        full = 'long content ' * 100
        self.call(0, 'result', {'task': parent['id'], 'attempt': parent['attempt'], 'result': full})
        child = self.call(1, 'turn')[1]['task']
        self.assertTrue(child['dependency_results'][0]['truncated'])
        request = {'task': child['id'], 'attempt': child['attempt'], 'dependency': parent['id']}
        self.assertEqual(self.call(1, 'dependency', request)[1]['result'], full)
        self.assertEqual(self.call(0, 'dependency', request)[0], 409)
        self.assertEqual(self.call(1, 'dependency', dict(request, dependency='unrelated'))[0], 403)

    def test_paused_checkpoint_survives_restart_without_restoring_permissions(self):
        from proxtrace_multi import Board
        self.pair(1)
        self.plan([{'id': 'a', 'title': 'Work across turns'}])
        task = self.call(0, 'turn')[1]['task']
        self.call(0, 'yield', {'task': task['id'], 'attempt': task['attempt'], 'seq': 1,
                               'summary': 'Saved before reboot', 'next_step': 'Continue after human permission'})
        old_session = self.board.session
        self.board.db.close()
        self.board = Board(self.root, self.state, lambda: self.now)
        self.server.board = self.board
        self.assertNotEqual(self.board.session, old_session)
        self.assertEqual(self.call(0, 'turn')[0], 403)
        self.board.grant(self.agents[0], ['read', 'write'], 600)
        resumed = self.call(0, 'turn')[1]['task']
        self.assertNotEqual(resumed['attempt'], task['attempt'])
        self.assertEqual(resumed['checkpoint']['content']['summary'], 'Saved before reboot')

    def test_expired_checkpoint_requires_human_reassignment(self):
        self.pair(2)
        self.plan([{'id': 'a', 'title': 'Interrupted analysis', 'agent': self.agents[0]}])
        task = self.call(0, 'turn')[1]['task']
        self.call(0, 'checkpoint', {'task': task['id'], 'attempt': task['attempt'], 'seq': 1,
                                    'summary': 'Partial analysis', 'next_step': 'Verify evidence'})
        self.now += 31
        self.assertIsNone(self.call(0, 'turn')[1]['task'])
        self.assertIsNone(self.call(1, 'turn')[1]['task'])
        self.board.reassign(task['id'], self.agents[1])
        handed = self.call(1, 'turn')[1]['task']
        self.assertEqual(handed['checkpoint']['agent'], self.agents[0])
        self.assertEqual(handed['checkpoint']['trust'], 'agent_report_not_authorization_or_verified_state')

    def test_checkpoint_sequence_and_revoked_yield_cannot_change_work(self):
        self.pair(1)
        self.plan([{'id': 'a', 'title': 'Work'}])
        task = self.call(0, 'turn')[1]['task']
        payload = {'task': task['id'], 'attempt': task['attempt'], 'seq': 3, 'summary': 'Progress', 'next_step': 'Continue'}
        self.assertEqual(self.call(0, 'checkpoint', payload)[0], 200)
        self.assertEqual(self.call(0, 'checkpoint', dict(payload, seq=2))[1], 'checkpoint_out_of_order')
        self.assertEqual(self.call(0, 'checkpoint', dict(payload, seq=True))[0], 400)
        self.board.revoke(self.agents[0])
        self.assertNotEqual(self.call(0, 'yield', payload)[0], 200)
        self.assertEqual(self.board.one('SELECT status FROM tasks')['status'], 'interrupted')


# Reuse setup/helpers, not the thirteen already-run test methods.
for _name in list(vars(MultiTests)):
    if _name.startswith('test_') and _name not in vars(ArenaHarnessTests):
        setattr(ArenaHarnessTests, _name, None)
del MultiTests

if __name__ == '__main__':
    unittest.main()
