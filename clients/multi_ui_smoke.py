"""Packaged Windows runtime self-test: real admin/worker HTTP, SQLite and 7 keys.
Not a test of Arena, Cloudflare connectivity or a standard-user desktop.
"""
import base64
import hashlib
import json
import os
from pathlib import Path
import tempfile
import threading
import urllib.error
import urllib.request

import proxtrace_agent as wire


def run():
    from proxtrace_multi_ui import Application, AdminServer
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp) / 'work'
        root.mkdir()
        app = Application(Path(temp) / 'private', test_mode=True)
        # Never start a real tunnel or download in the fixture.
        app.start_tunnel = lambda: None
        admin = AdminServer(app)
        thread = threading.Thread(target=admin.serve_forever, daemon=True)
        thread.start()
        base = 'http://127.0.0.1:%d' % admin.server_port
        def ask(action, data=None):
            req = urllib.request.Request(base + '/api/' + action, data=json.dumps(data or {}).encode(),
                                         headers={'Origin': base, 'X-Proxtrace-Admin': app.token, 'Content-Type': 'application/json'})
            with urllib.request.urlopen(req, timeout=10) as response:
                return json.load(response)['result']
        try:
            assert b'Multi-agents' in urllib.request.urlopen(base, timeout=5).read()
            assert b'--mint' in urllib.request.urlopen(base + '/app.css', timeout=5).read()
            assert b'renderHarness' in urllib.request.urlopen(base + '/app.js', timeout=5).read()
            ask('start', {'folder': str(root), 'consent': True})
            worker = 'http://127.0.0.1:%d' % app.worker.server_port
            app.public_url, app.tunnel_state = worker, 'pret'
            client = urllib.request.urlopen(worker + '/pxm1/client.py', timeout=5).read()
            assert hashlib.sha256(client).hexdigest() == hashlib.sha256(app.client_bytes).hexdigest()
            seeds, agents = [], []
            def call(n, action, data=None, pairing=False):
                status, body = wire.send(worker, seeds[n], 'POST', '/pxm1/' + action,
                                         json.dumps(data or {}).encode(), 'pair' if pairing else app.board.session)
                assert status == 200, body
                return json.loads(body)['result']
            for i in range(7):
                invitation = ask('invite')['invitation']
                assert app.token not in invitation
                assert 'pip install blake3' in invitation
                seeds.append(os.urandom(32))
                assert base64.b64encode(seeds[i]).decode() not in invitation
                ticket = next(reversed(app.board.invitations))
                call(i, 'pair/begin', {'name': 'Agent %d' % (i + 1), 'invitation': ticket}, True)
                public = base64.b64encode(wire.public_key(seeds[i])).decode()
                assert call(i, 'pair/status', pairing=True)['pending']
                admitted = ask('approve', {'public': public, 'caps': ['read', 'write']})
                agents.append(admitted['agent'])
                assert call(i, 'pair/status', pairing=True)['admitted']
                assert call(i, 'hello')['agent'] == agents[i]
                if i == 1:
                    assert len(ask('state')['agents']) == 2
            result = ask('plan', {'plan': {'objective': 'Creer sept vrais livrables', 'tasks': [
                {'id': str(i), 'title': 'Resultat %d' % i, 'agent': a, 'resources': ['file:resultat%d.md' % i], 'outputs': ['resultat%d.md' % i]}
                for i, a in enumerate(agents)]}})
            for i in range(7):
                task = call(i, 'turn')['task']
                old_attempt = task['attempt']
                call(i, 'yield', {'task': task['id'], 'attempt': task['attempt'], 'seq': 1,
                                   'summary': 'Prepared my text', 'next_step': 'Create the assigned output'})
                task = call(i, 'turn')['task']
                assert task['attempt'] != old_attempt and task['checkpoint']['content']['summary'] == 'Prepared my text'
                call(i, 'create', {'task': task['id'], 'attempt': task['attempt'],
                                   'operation': 'create-%d' % i, 'path': 'resultat%d.md' % i, 'text': 'Travail reel %d' % i})
                call(i, 'result', {'task': task['id'], 'attempt': task['attempt'], 'result': 'Livrable %d cree et relu' % i})
            summary = ask('summary', {'mission': result['mission']})
            assert summary['all_tasks_successful'] and len(summary['deliverables']) == 7
            assert all((root / ('resultat%d.md' % i)).read_text() == 'Travail reel %d' % i for i in range(7))
            ask('revoke', {'agent': agents[0]})
            assert call(1, 'hello')['agent'] == agents[1]
            ask('stop')
            assert ask('state')['stopped'] and not ask('state')['locks']
            print('PACKAGED_MULTI_UI_OK: local admin, invitation, 2 then 7 identities, 7 real files/results, revoke, stop')
        finally:
            app.close_session()
            admin.shutdown()
            admin.server_close()
            thread.join()
