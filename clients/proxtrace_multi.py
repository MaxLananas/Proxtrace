#!/usr/bin/env python3
"""Local multi-agent scheduler. No model, shell execution, elevation or desktop bridge.

Run `python clients/proxtrace_multi.py --help`. Uses the reference client's px1
canonical signatures on the separate /pxm1 namespace; never reuses px1 sessions.
"""
import argparse
import base64
import hashlib
import hmac
import json
import os
from pathlib import Path, PurePosixPath
import secrets
import sqlite3
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
from cryptography.exceptions import InvalidSignature
import proxtrace_agent as wire
from proxtrace_harness import HarnessMixin

PREFIX = "/pxm1/"
CAPS = {"read", "write", "coordinate"}
MAX_BODY = 65536


class Refusal(Exception):
    def __init__(self, code, status=409):
        super().__init__(code)
        self.code, self.status = code, status


def require(condition, code, status=409):
    if not condition:
        raise Refusal(code, status)


def text(value, maximum=4096):
    require(isinstance(value, str) and 0 < len(value.encode()) <= maximum
            and all(ord(c) >= 32 or c in '\n\t' for c in value), "invalid_text", 400)
    return value


def uid():
    return secrets.token_hex(12)


def clean_path(value):
    text(value, 240)
    require('\\' not in value and ':' not in value and not value.startswith('/'), "invalid_path", 400)
    parts = PurePosixPath(value).parts
    require(parts and all(p not in {'.', '..'} and not p.endswith((' ', '.'))
                          and p.casefold() != '.git' and '~' not in p
                          and p.split('.')[0].upper() not in
                          {'CON', 'PRN', 'AUX', 'NUL', *('COM%d' % n for n in range(10)),
                           *('LPT%d' % n for n in range(10))}
                          and not any(c in p for c in '<>"|?*') for p in parts), "invalid_path", 400)
    require('/'.join(parts) == value, "noncanonical_path", 400)
    return value


class Board(HarnessMixin):
    _require = staticmethod(require)
    _text = staticmethod(text)
    _clean_path = staticmethod(clean_path)

    """All transitions, expiry, authorization and local file effects share one lock.

    SQLite persists task payloads/results, never private keys, codes or live grants.
    An interrupted attempt is not silently retried. Every boot rotates the session.
    """
    def __init__(self, workspace, state, clock=None):
        self.root = Path(workspace).resolve(strict=True)
        require(self.root.is_dir(), 'workspace_not_directory', 400)
        self.lock = threading.RLock()
        offset = time.time() - time.monotonic()
        self.clock = clock if clock is not None else lambda: time.monotonic() + offset
        self.wall_clock = clock if clock is not None else time.time
        self.session = uid()
        self.pending, self.nonces, self.grants, self.seen = {}, {}, {}, {}
        self.coordinator = None
        self.invitation_required = False
        self.invitations = {}
        self.pairing_notices = True
        self.silence_seconds = 30
        self.attempt_seconds = 120
        self.pairing_seconds = 120
        self.stopped = False
        self.db = sqlite3.connect(str(state), check_same_thread=False, isolation_level=None)
        self.db.row_factory = sqlite3.Row
        self.db.executescript('''
        PRAGMA journal_mode=DELETE;
        PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS agents(id TEXT PRIMARY KEY, name TEXT, public TEXT UNIQUE, revoked INTEGER);
        CREATE TABLE IF NOT EXISTS missions(id TEXT PRIMARY KEY, objective TEXT, context TEXT, status TEXT);
        CREATE TABLE IF NOT EXISTS tasks(id TEXT PRIMARY KEY, mission TEXT, parent TEXT, title TEXT,
          assigned TEXT, deps TEXT, resources TEXT, status TEXT, attempt TEXT, owner TEXT,
          deadline REAL, result TEXT, error TEXT);
        CREATE TABLE IF NOT EXISTS attempts(id TEXT PRIMARY KEY, task TEXT, agent TEXT, status TEXT, result TEXT);
        CREATE TABLE IF NOT EXISTS messages(id INTEGER PRIMARY KEY AUTOINCREMENT, mission TEXT,
          sender TEXT, recipient TEXT, kind TEXT, body TEXT);
        CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY AUTOINCREMENT, at REAL,
          actor TEXT, mission TEXT, task TEXT, kind TEXT);
        CREATE TABLE IF NOT EXISTS receipts(agent TEXT, id TEXT, fingerprint TEXT, response TEXT,
          PRIMARY KEY(agent,id));
        CREATE TABLE IF NOT EXISTS checkpoints(id INTEGER PRIMARY KEY AUTOINCREMENT,
          task TEXT, attempt TEXT, agent TEXT, seq INTEGER, at REAL, body TEXT, UNIQUE(attempt,seq));
        CREATE TABLE IF NOT EXISTS task_contracts(task TEXT PRIMARY KEY, outputs TEXT);
        CREATE TABLE IF NOT EXISTS completion_proofs(attempt TEXT PRIMARY KEY, at REAL, evidence TEXT);
        CREATE TABLE IF NOT EXISTS operations(id TEXT PRIMARY KEY, attempt TEXT, fingerprint TEXT,
          state TEXT, result TEXT);
        ''')
        self.db.execute("INSERT OR IGNORE INTO task_contracts SELECT id,'[]' FROM tasks")
        self.db.execute("UPDATE tasks SET status='interrupted', error='server_restart' WHERE status='running'")
        self.db.execute("UPDATE attempts SET status='interrupted' WHERE status='running'")
        self.event('local', '', '', 'server_started_grants_disabled')
        try:
            os.chmod(state, 0o600)
        except OSError:
            pass

    def rows(self, sql, args=()):
        return [dict(r) for r in self.db.execute(sql, args)]

    def one(self, sql, args=()):
        found = self.rows(sql, args)
        require(bool(found), 'not_found', 404)
        return found[0]

    def event(self, actor, mission, task, kind):
        self.db.execute('INSERT INTO events(at,actor,mission,task,kind) VALUES(?,?,?,?,?)',
                        (self.clock(), actor, mission, task, kind))

    def message(self, sender, recipient, mission, kind, body):
        text(body, 16000)
        require(self.db.execute('SELECT COUNT(*) FROM messages').fetchone()[0] < 20000, 'mailbox_full')
        cursor = self.db.execute('INSERT INTO messages(mission,sender,recipient,kind,body) VALUES(?,?,?,?,?)',
                                 (mission, sender, recipient, kind, body))
        return cursor.lastrowid

    def deliver(self, agent, recipient, mission, kind, body, message_id, fingerprint):
        self.db.execute('BEGIN IMMEDIATE')
        try:
            mid = self.message(agent, recipient, mission, kind, body)
            response = {'proposal': mid, 'applied': False} if kind == 'proposal_requires_local_apply' else {'message': mid}
            self.event(agent, mission, '', kind + ':' + str(mid))
            self.db.execute('INSERT INTO receipts VALUES(?,?,?,?)', (agent, message_id, fingerprint, json.dumps(response)))
            self.db.execute('COMMIT')
            return response
        except Exception:
            self.db.execute('ROLLBACK')
            raise

    def expire(self):
        now = self.clock()
        for task in self.rows("SELECT * FROM tasks WHERE status='running'"):
            grant = self.grants.get(task['owner'])
            reason = ('task_deadline' if task['deadline'] <= now else
                      'permission_expired' if not grant or grant[1] <= now else
                      'agent_unresponsive' if now - self.seen.get(task['owner'], 0) > self.silence_seconds else None)
            if reason:
                self.end(task, 'expired', reason)

    def end(self, task, status, reason):
        self.db.execute('UPDATE tasks SET status=?,error=? WHERE id=?', (status, reason, task['id']))
        if task['attempt']:
            self.db.execute('UPDATE attempts SET status=? WHERE id=?', (status, task['attempt']))
        self.event(task['owner'] or 'local', task['mission'], task['id'], reason)

    def revoke(self, agent):
        self.one('SELECT id FROM agents WHERE id=?', (agent,))
        self.db.execute('UPDATE agents SET revoked=1 WHERE id=?', (agent,))
        self.grants.pop(agent, None)
        for task in self.rows("SELECT * FROM tasks WHERE owner=? AND status='running'", (agent,)):
            self.end(task, 'interrupted', 'agent_revoked')
        self.event('local', '', '', 'revoked:' + agent)

    def admit(self, public):
        candidate = self.pending.get(public)
        require(candidate is not None and candidate[2] > self.clock(), 'pair_expired', 401)
        require(not self.stopped, 'emergency_stopped', 403)
        agent = uid()
        self.db.execute('INSERT INTO agents VALUES(?,?,?,0)', (agent, candidate[0], public))
        self.pending.pop(public)
        self.event(agent, '', '', 'paired_no_permissions')
        return {'agent': agent, 'session': self.session, 'permissions': []}

    def grant(self, agent, caps, seconds):
        require(set(caps) <= CAPS and isinstance(seconds, int) and 1 <= seconds <= 3600, 'invalid_grant', 400)
        self.one('SELECT id FROM agents WHERE id=?', (agent,))
        # A permission change invalidates all running attempts, even when reducing only one permission.
        for task in self.rows("SELECT * FROM tasks WHERE owner=? AND status='running'", (agent,)):
            self.end(task, 'interrupted', 'permission_changed')
        self.db.execute('UPDATE agents SET revoked=0 WHERE id=?', (agent,))
        self.grants[agent] = (set(caps), self.clock() + seconds)
        self.event('local', '', '', 'grant_changed:' + agent + ':' + ','.join(sorted(caps)))

    def stop(self, mission=None):
        if mission:
            self.one('SELECT id FROM missions WHERE id=?', (mission,))
            self.db.execute("UPDATE missions SET status='cancelled' WHERE id=?", (mission,))
            tasks = self.rows("SELECT * FROM tasks WHERE mission=? AND status NOT IN ('done','failed','cancelled')", (mission,))
        else:
            self.stopped = True
            self.grants.clear()
            tasks = self.rows("SELECT * FROM tasks WHERE status NOT IN ('done','failed','cancelled')")
        for task in tasks:
            self.end(task, 'cancelled', 'emergency_stop' if not mission else 'mission_cancelled')
        self.event('local', mission or '', '', 'stop')

    def create_mission(self, plan, event_kind=None):
        require(isinstance(plan, dict), 'invalid_plan', 400)
        objective, context = text(plan.get('objective')), text(plan.get('context', '(none)'), 16000)
        definitions = plan.get('tasks')
        require(isinstance(definitions, list) and 1 <= len(definitions) <= 128 and all(isinstance(d, dict) for d in definitions), 'invalid_tasks', 400)
        require(self.db.execute('SELECT COUNT(*) FROM tasks').fetchone()[0] + len(definitions) <= 2000, 'task_limit')
        ids = [text(d.get('id'), 80) for d in definitions]
        require(len(ids) == len(set(ids)), 'duplicate_task_id', 400)
        checked = []
        contracts = {}
        for d in definitions:
            title = text(d.get('title'))
            assigned = d.get('agent')
            require(assigned is None or isinstance(assigned, str), 'invalid_assignment', 400)
            if assigned:
                self.one('SELECT id FROM agents WHERE id=? AND revoked=0', (assigned,))
            deps = d.get('depends', [])
            require(isinstance(deps, list) and all(x in ids and x != d['id'] for x in deps), 'invalid_dependencies', 400)
            parent = d.get('parent')
            require(parent is None or isinstance(parent, str) and parent in deps, 'parent_must_be_dependency', 400)
            resources = d.get('resources', [])
            require(isinstance(resources, list) and len(resources) <= 32, 'invalid_resources', 400)
            for resource in resources:
                require(isinstance(resource, str) and (resource in {'desktop', 'workspace'} or
                        resource.startswith('file:') or resource.startswith('browser:')), 'invalid_resource', 400)
                if resource.startswith('file:'):
                    clean_path(resource[5:])
                else:
                    text(resource, 100)
            contracts[d['id']] = self.validate_contract(d)
            checked.append((d['id'], title, assigned, deps, parent, sorted(set(r.casefold() for r in resources))))
        visiting, visited = set(), set()
        graph = {d[0]: d[3] for d in checked}
        def visit(node):
            require(node not in visiting, 'dependency_cycle', 400)
            if node in visited:
                return
            visiting.add(node)
            for dep in graph[node]:
                visit(dep)
            visiting.remove(node)
            visited.add(node)
        for node in graph:
            visit(node)
        mission = uid()
        mapped = {key: uid() for key in ids}
        self.db.execute('BEGIN IMMEDIATE')
        try:
            self.db.execute('INSERT INTO missions VALUES(?,?,?,?)', (mission, objective, context, 'open'))
            for key, title, assigned, deps, parent, resources in checked:
                self.db.execute('INSERT INTO tasks VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)',
                                (mapped[key], mission, mapped.get(parent), title, assigned,
                                 json.dumps([mapped[x] for x in deps]), json.dumps(resources), 'pending',
                                 None, None, None, None, None))
                self.db.execute('INSERT INTO task_contracts VALUES(?,?)', (mapped[key], json.dumps(contracts[key])))
            self.event('local', mission, '', 'mission_created')
            if event_kind is not None:
                self.event('local', mission, '', event_kind)
            self.db.execute('COMMIT')
        except Exception:
            self.db.execute('ROLLBACK')
            raise
        return {'mission': mission, 'tasks': mapped}

    @staticmethod
    def conflict(left, right):
        return bool(set(left) & set(right)) or ('workspace' in left and any(r == 'workspace' or r.startswith('file:') for r in right)) or ('workspace' in right and any(r.startswith('file:') for r in left))

    def claim(self, agent):
        require(not self.stopped, 'emergency_stopped', 403)
        require(not self.rows("SELECT id FROM tasks WHERE owner=? AND status='running'", (agent,)), 'already_busy')
        active = self.rows("SELECT resources FROM tasks WHERE status='running'")
        for task in self.rows("SELECT t.* FROM tasks t JOIN missions m ON t.mission=m.id WHERE (t.status='pending' OR (t.status='paused' AND t.owner=?)) AND m.status='open' ORDER BY CASE WHEN t.status='paused' THEN 0 ELSE 1 END,t.rowid", (agent,)):
            if task['assigned'] and task['assigned'] != agent:
                continue
            if any(self.one('SELECT status FROM tasks WHERE id=?', (dep,))['status'] != 'done'
                   for dep in json.loads(task['deps'])):
                continue
            resources = json.loads(task['resources'])
            if any(self.conflict(resources, json.loads(t['resources'])) for t in active):
                continue
            attempt = uid()
            deadline = min(self.clock() + self.attempt_seconds, self.grants[agent][1])
            self.db.execute('BEGIN IMMEDIATE')
            try:
                self.db.execute("UPDATE tasks SET status='running',attempt=?,owner=?,deadline=?,error=NULL WHERE id=?",
                                (attempt, agent, deadline, task['id']))
                self.db.execute('INSERT INTO attempts VALUES(?,?,?,?,NULL)', (attempt, task['id'], agent, 'running'))
                self.event(agent, task['mission'], task['id'], 'claimed:' + attempt)
                self.db.execute('COMMIT')
            except Exception:
                self.db.execute('ROLLBACK')
                raise
            task = self.one('SELECT * FROM tasks WHERE id=?', (task['id'],))
            task['mission_detail'] = self.one('SELECT * FROM missions WHERE id=?', (task['mission'],))
            task['dependency_results'] = [self.one('SELECT id,result FROM tasks WHERE id=?', (dep,)) for dep in json.loads(task['deps'])]
            return {'task': task}
        return {'task': None}

    def attempt(self, agent, payload):
        task = self.one('SELECT * FROM tasks WHERE id=?', (payload.get('task'),))
        require(task['status'] == 'running' and task['owner'] == agent and
                task['attempt'] == payload.get('attempt'), 'stale_attempt')
        require(task['deadline'] > self.clock(), 'attempt_expired')
        return task

    def complete(self, agent, payload):
        result = text(payload.get('result'), 16000)
        status = payload.get('status', 'done')
        require(status in {'done', 'failed'}, 'invalid_status', 400)
        old = self.one('SELECT * FROM attempts WHERE id=?', (payload.get('attempt'),))
        require(old['agent'] == agent and old['task'] == payload.get('task'), 'not_your_attempt', 403)
        encoded = json.dumps({'status': status, 'result': result}, sort_keys=True)
        if old['status'] in {'done', 'failed'}:
            require(old['result'] == encoded, 'conflicting_duplicate')
            return {'recorded': True, 'duplicate': True, 'verified': False}
        task = self.attempt(agent, payload)
        evidence = self.contract_evidence(task) if status == 'done' else []
        self.db.execute('BEGIN IMMEDIATE')
        try:
            self.db.execute('UPDATE attempts SET status=?,result=? WHERE id=?', (status, encoded, task['attempt']))
            self.db.execute('UPDATE tasks SET status=?,result=? WHERE id=?', (status, result, task['id']))
            self.db.execute('INSERT INTO completion_proofs VALUES(?,?,?)', (task['attempt'], self.clock(), json.dumps(evidence)))
            self.event(agent, task['mission'], task['id'], 'result_received:' + status)
            self.db.execute('COMMIT')
        except Exception:
            self.db.execute('ROLLBACK')
            raise
        return {'recorded': True, 'duplicate': False, 'verified': False}

    def reassign(self, task_id, agent):
        task = self.one('SELECT * FROM tasks WHERE id=?', (task_id,))
        if agent:
            self.one('SELECT id FROM agents WHERE id=? AND revoked=0', (agent,))
        require(task['status'] not in {'done', 'cancelled'}, 'terminal_task')
        require(self.one('SELECT status FROM missions WHERE id=?', (task['mission'],))['status'] == 'open', 'mission_cancelled')
        self.end(task, 'interrupted', 'local_reassignment')
        self.db.execute("UPDATE tasks SET status='pending',assigned=?,owner=NULL,attempt=NULL,deadline=NULL,result=NULL WHERE id=?", (agent, task_id))

    def file(self, agent, payload, write=False):
        task = self.attempt(agent, payload)
        require(('write' if write else 'read') in self.grants[agent][0], 'permission_denied', 403)
        relative = clean_path(payload.get('path'))
        require('file:' + relative.casefold() in json.loads(task['resources']) or 'workspace' in json.loads(task['resources']), 'resource_not_owned', 403)
        path = self.resolve_file(relative)
        if not write:
            require(path.is_file() and path.stat().st_size <= 32768, 'not_small_file', 400)
            try:
                with path.open('rb') as handle:
                    data = handle.read(32769)
                require(len(data) <= 32768, 'not_small_file', 400)
                content = data.decode('utf-8')
            except UnicodeError:
                raise Refusal('not_utf8', 400)
            self.event(agent, task['mission'], task['id'], 'file_read')
            return {'text': content, 'sha256': hashlib.sha256(data).hexdigest()}
        content = text(payload.get('text'), 32768)
        operation = text(payload.get('operation'), 100)
        fingerprint = hashlib.sha256(json.dumps([task['attempt'], relative, content]).encode()).hexdigest()
        existing = self.rows('SELECT * FROM operations WHERE id=?', (operation,))
        if existing:
            require(existing[0]['fingerprint'] == fingerprint and existing[0]['attempt'] == task['attempt'], 'operation_collision')
            require(existing[0]['state'] == 'done', 'write_effect_uncertain_do_not_retry')
            return json.loads(existing[0]['result'])
        require(self.db.execute('SELECT COUNT(*) FROM operations').fetchone()[0] < 10000, 'operation_limit')
        require(self.db.execute('SELECT COUNT(*) FROM operations WHERE attempt=?', (task['attempt'],)).fetchone()[0] < 64, 'attempt_write_limit')
        # Persist intent before an irreversible create. Crash => uncertain, never automatic replay.
        self.db.execute('INSERT INTO operations VALUES(?,?,?,?,NULL)', (operation, task['attempt'], fingerprint, 'uncertain'))
        try:
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            with os.fdopen(fd, 'w', encoding='utf-8', newline='') as handle:
                handle.write(content)
                handle.flush()
                os.fsync(handle.fileno())
        except OSError:
            self.event(agent, task['mission'], task['id'], 'file_create_failed_or_uncertain')
            raise Refusal('file_create_failed_or_uncertain')
        with path.open('rb') as handle:
            observed = handle.read(32769)
        require(observed == content.encode('utf-8'), 'file_changed_after_create_effect_uncertain')
        result = {'created': True, 'readback_verified': True, 'sha256': hashlib.sha256(observed).hexdigest(), 'path': relative}
        self.db.execute("UPDATE operations SET state='done',result=? WHERE id=?", (json.dumps(result), operation))
        self.event(agent, task['mission'], task['id'], 'file_created:' + operation)
        return result

    def snapshot(self):
        self.expire()
        agents = self.rows('SELECT id,name,revoked FROM agents')
        for agent in agents:
            grant = self.grants.get(agent['id'])
            age = self.clock() - self.seen.get(agent['id'], 0)
            busy = bool(self.rows("SELECT id FROM tasks WHERE status='running' AND owner=?", (agent['id'],)))
            agent.update(state=('revoked' if agent['revoked'] else 'lease_expired' if not grant or grant[1] <= self.clock()
                                else 'disconnected' if age > self.silence_seconds else 'busy' if busy else 'active' if age < 10 else 'connected'),
                         permissions=sorted(grant[0]) if grant and grant[1] > self.clock() else [],
                         lease_until=grant[1] if grant else None,
                         last_seen=self.seen.get(agent['id']))
        coordinator_state = next((a['state'] for a in agents if a['id'] == self.coordinator), 'not_selected')
        return {'session': self.session, 'stopped': self.stopped, 'coordinator': self.coordinator,
                'coordinator_state': coordinator_state,
                'agents': agents, 'missions': self.rows('SELECT * FROM missions'),
                'tasks': self.rows('SELECT * FROM tasks'),
                'locks': self.rows("SELECT id,owner,attempt,resources,deadline FROM tasks WHERE status='running'"),
                'messages': self.rows('SELECT * FROM messages ORDER BY id DESC LIMIT 100'),
                'timeline': self.rows('SELECT * FROM events ORDER BY id DESC LIMIT 100')}

    def summary(self, mission):
        detail = self.one('SELECT * FROM missions WHERE id=?', (mission,))
        tasks = self.rows('SELECT id,title,owner,status,attempt,result,error FROM tasks WHERE mission=?', (mission,))
        deliveries = self.rows("SELECT a.agent,a.task,o.attempt,o.id,o.state,o.result FROM operations o JOIN attempts a ON o.attempt=a.id JOIN tasks t ON a.task=t.id WHERE t.mission=?", (mission,))
        for delivery in deliveries:
            delivery['receipt'] = json.loads(delivery.pop('result')) if delivery['result'] else None
        return {'mission': detail, 'results': tasks, 'deliverables': deliveries,
                'completion_proofs': self.rows('SELECT p.* FROM completion_proofs p JOIN attempts a ON p.attempt=a.id JOIN tasks t ON a.task=t.id WHERE t.mission=?', (mission,)),
                'deliverable_hashes_are_creation_time_only': True, 'all_results_received': bool(tasks) and all(t['status'] in {'done', 'failed'} and t['result'] is not None for t in tasks),
                'all_tasks_successful': bool(tasks) and all(t['status'] == 'done' for t in tasks),
                'verified': detail['status'] == 'verified',
                'synthesis': 'Deterministic collection of received results; not AI synthesis or independent verification.'}

    def authenticate(self, headers, method, path, body):
        require(headers.get('x-px-proto') == 'px1', 'protocol', 400)
        try:
            public = base64.b64decode(headers['x-px-agent'], validate=True)
            signature = base64.b64decode(headers['x-px-sig'], validate=True)
            ts = int(headers['x-px-ts'])
            nonce, session = headers['x-px-nonce'], headers['x-px-session']
            require(len(public) == 32 and 16 <= len(nonce) <= 128, 'unauthorized', 401)
            require(abs(self.wall_clock() * 1000 - ts) <= 60000, 'unauthorized', 401)
            Ed25519PublicKey.from_public_bytes(public).verify(signature, wire.canonical(method, path, body, ts, nonce, session))
        except (KeyError, ValueError, InvalidSignature, TypeError):
            raise Refusal('unauthorized', 401)
        pairing = path in {PREFIX + 'pair/begin', PREFIX + 'pair/prove', PREFIX + 'pair/resume', PREFIX + 'pair/status'}
        require(session == ('pair' if pairing else self.session), 'session_expired', 401)
        self.nonces = {k: deadline for k, deadline in self.nonces.items() if deadline > self.clock()}
        require(len(self.nonces) < 10000, 'nonce_capacity', 429)
        key = (public, nonce)
        require(key not in self.nonces, 'replayed_request', 401)
        self.nonces[key] = self.clock() + 120
        return base64.b64encode(public).decode()

    def request(self, headers, method, path, body):
        with self.lock:
            require(method == 'POST' and path.startswith(PREFIX), 'route_not_found', 404)
            require(len(body) <= MAX_BODY, 'too_large', 413)
            public = self.authenticate(headers, method, path, body)
            try:
                payload = json.loads(body or b'{}')
            except (ValueError, UnicodeError):
                raise Refusal('invalid_json', 400)
            require(isinstance(payload, dict), 'invalid_json_object', 400)
            self.expire()
            route = path[len(PREFIX):]
            if route == 'pair/status':
                require(not self.stopped, 'emergency_stopped', 403)
                registered = self.rows('SELECT id FROM agents WHERE public=? AND revoked=0', (public,))
                if registered:
                    return {'agent': registered[0]['id'], 'session': self.session, 'admitted': True}
                candidate = self.pending.get(public)
                require(candidate is not None and candidate[2] > self.clock(), 'pair_expired', 401)
                return {'pending': True}
            if route == 'pair/resume':
                agent = self.one('SELECT id FROM agents WHERE public=? AND revoked=0', (public,))['id']
                require(not self.stopped, 'emergency_stopped', 403)
                return {'agent': agent, 'session': self.session, 'grant_not_renewed': True}
            if route == 'pair/begin':
                require(not self.stopped, 'emergency_stopped', 403)
                require(not self.rows('SELECT id FROM agents WHERE public=?', (public,)), 'already_registered_use_hello')
                require(self.db.execute('SELECT COUNT(*) FROM agents').fetchone()[0] < 32, 'agent_limit')
                self.pending = {k: v for k, v in self.pending.items() if v[2] > self.clock()}
                require(len(self.pending) < 32 and public not in self.pending, 'pair_pending', 429)
                name = text(payload.get('name'), 80)
                require('\n' not in name and '\t' not in name, 'invalid_name', 400)
                if self.invitation_required:
                    token = payload.get('invitation')
                    require(isinstance(token, str) and self.invitations.get(token, 0) > self.clock(), 'invitation_expired', 403)
                    self.invitations.pop(token)
                code = secrets.token_hex(6).upper()
                self.pending[public] = [name, code, self.clock() + self.pairing_seconds, 0]
                # Local human only. Never place this notice in shared chat/snapshot/audit/HTTP.
                if self.pairing_notices:
                    print('\nPAIR %s public=%s code=%s (120s; identity is the key, not the name)' % (json.dumps(name, ensure_ascii=True), public, code), flush=True)
                return {'pending': True}
            if route == 'pair/prove':
                candidate = self.pending.get(public)
                require(candidate is not None and candidate[2] > self.clock(), 'pair_expired', 401)
                candidate[3] += 1
                if candidate[3] > 3:
                    self.pending.pop(public)
                    raise Refusal('pair_attempt_limit', 429)
                require(isinstance(payload.get('code'), str) and hmac.compare_digest(candidate[1], payload['code']), 'pair_code', 401)
                return self.admit(public)
            agent = self.one('SELECT * FROM agents WHERE public=? AND revoked=0', (public,))['id']
            require(not self.stopped, 'emergency_stopped', 403)
            self.seen[agent] = self.clock()
            if route == 'hello':
                return {'agent': agent, 'session': self.session, 'grant': sorted(self.grants.get(agent, (set(), 0))[0]) if self.grants.get(agent, (set(), 0))[1] > self.clock() else [],
                        'poll_required_seconds': 10, 'attempt_seconds_max': self.attempt_seconds, 'silence_seconds': self.silence_seconds, 'capabilities': ['tasks', 'messages', 'read', 'create_only', 'arena-turn-v1', 'checkpoint-yield-v1', 'output-contract-v1'],
                        'unsupported': ['exec', 'desktop', 'browser', 'overwrite', 'remote_permission_changes']}
            require(agent in self.grants and self.grants[agent][1] > self.clock(), 'permission_expired', 403)
            if route == 'turn':
                return self.turn(agent, payload)
            if route in {'checkpoint', 'yield'}:
                return self.checkpoint(agent, payload, release=route == 'yield')
            if route == 'dependency':
                return self.dependency(agent, payload)
            if route == 'poll':
                after = payload.get('after', 0)
                maximum = self.db.execute('SELECT COALESCE(MAX(id),0) FROM messages').fetchone()[0]
                require(type(after) is int and 0 <= after <= maximum, 'invalid_cursor', 400)
                tasks = self.rows("SELECT * FROM tasks WHERE owner=? AND status='running'", (agent,))
                return {'messages': self.rows('SELECT * FROM messages WHERE recipient=? AND id>? ORDER BY id LIMIT 100', (agent, after)), 'running': tasks}
            if route == 'claim':
                return self.claim(agent)
            if route == 'result':
                return self.complete(agent, payload)
            if route in {'read', 'create'}:
                return self.file(agent, payload, route == 'create')
            if route in {'message', 'propose'}:
                message_id = text(payload.get('message_id'), 100)
                fingerprint = hashlib.sha256(json.dumps([route, payload], sort_keys=True).encode()).hexdigest()
                existing = self.rows('SELECT * FROM receipts WHERE agent=? AND id=?', (agent, message_id))
                if existing:
                    require(existing[0]['fingerprint'] == fingerprint, 'conflicting_message_duplicate')
                    return json.loads(existing[0]['response'])
                require(self.db.execute('SELECT COUNT(*) FROM receipts').fetchone()[0] < 20000, 'receipt_limit')
            if route == 'message':
                recipient = payload.get('recipient', 'local')
                if recipient != 'local':
                    self.one('SELECT id FROM agents WHERE id=? AND revoked=0', (recipient,))
                mission = payload.get('mission', '')
                if mission:
                    self.one('SELECT id FROM missions WHERE id=?', (mission,))
                return self.deliver(agent, recipient, mission, 'message', payload.get('text'), message_id, fingerprint)
            if route == 'propose':
                require(self.coordinator == agent and 'coordinate' in self.grants[agent][0], 'not_coordinator', 403)
                proposal = payload.get('plan')
                require(isinstance(proposal, dict), 'invalid_plan', 400)
                return self.deliver(agent, 'local', '', 'proposal_requires_local_apply', json.dumps(proposal, ensure_ascii=False), message_id, fingerprint)
            raise Refusal('route_not_found', 404)


class Handler(BaseHTTPRequestHandler):
    # Keep HTTP/1.0: one bounded request per connection; no chunked or persistent input.
    def setup(self):
        super().setup()
        self.connection.settimeout(5)

    def do_GET(self):
        content = getattr(self.server, 'client_bytes', None)
        if self.path != '/pxm1/client.py' or content is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header('Content-Type', 'text/plain; charset=utf-8')
        self.send_header('Content-Length', str(len(content)))
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(content)

    def do_POST(self):
        try:
            for header in ('x-px-agent', 'x-px-ts', 'x-px-nonce', 'x-px-session', 'x-px-sig', 'x-px-proto'):
                require(len(self.headers.get_all(header, [])) == 1, 'ambiguous_auth_headers', 400)
            require(not self.headers.get('Transfer-Encoding'), 'unsupported_transfer', 400)
            require(len(self.headers.get_all('Content-Length', [])) == 1, 'length_required', 411)
            length = int(self.headers['Content-Length'])
            require(0 <= length <= MAX_BODY, 'too_large', 413)
            body = self.rfile.read(length)
            require(len(body) == length, 'truncated_body', 400)
            result = self.server.board.request(self.headers, 'POST', self.path, body)
            status, result = 200, {'ok': True, 'result': result}
        except Refusal as error:
            status, result = error.status, {'ok': False, 'error': error.code}
        except (ValueError, OSError, TypeError):
            status, result = 400, {'ok': False, 'error': 'invalid_request'}
        except Exception:
            status, result = 500, {'ok': False, 'error': 'internal_error_no_success_assumed'}
        output = json.dumps(result, ensure_ascii=True).encode()
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(output)))
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(output)

    def log_message(self, *_):
        pass  # No request URLs, payloads or credentials in access logs.


class HttpServer(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 16

    def __init__(self, address, board):
        self.board = board
        self.slots = threading.BoundedSemaphore(16)
        super().__init__(address, Handler)

    def process_request(self, request, client_address):
        if not self.slots.acquire(blocking=False):
            request.close()
            return
        try:
            super().process_request(request, client_address)
        except Exception:
            self.slots.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.slots.release()


HELP = '''/new                       Guided mission creation (no JSON required)
/agents /tasks /resources /dashboard /agent ID /mission ID /timeline /messages
/plan ABSOLUTE_JSON_FILE     Create manual mission (or reviewed coordinator plan)
/grant AGENT read,write,coordinate SECONDS   Local only; empty set: -
/revoke AGENT               Revoke only this identity, release its attempts
/coordinator AGENT|none     Optional proposer; never grants authority
/reassign TASK AGENT|any    Explicit retry with new attempt; inspect old effects first
/cancel MISSION            Stop this mission, preserve others
/tell RECIPIENT TEXT        Message to agent; agent texts remain untrusted data
/summary MISSION           Deterministic received-results manifest
/verify MISSION            Human accepts completed mission, not an automatic assertion
/stop                      Global emergency stop (latched until restart + fresh grants)
/quit                      Interrupt running attempts and close
'''


def local(board, line):
    command, _, rest = line.strip().partition(' ')
    with board.lock:
        board.expire()
        if command in {'/help', ''}:
            return HELP
        if command in {'/dashboard', '/agents', '/tasks', '/resources', '/timeline', '/messages'}:
            data = board.snapshot()
            return data if command == '/dashboard' else data[{'/resources': 'locks'}.get(command, command[1:])]
        if command == '/agent':
            return {'agent': board.one('SELECT id,name,revoked FROM agents WHERE id=?', (rest,)),
                    'attempts': board.rows('SELECT * FROM attempts WHERE agent=?', (rest,)),
                    'deliverables': board.rows('SELECT o.* FROM operations o JOIN attempts a ON o.attempt=a.id WHERE a.agent=?', (rest,))}
        if command in {'/mission', '/summary'}:
            return board.summary(rest)
        if command == '/plan':
            path = Path(rest)
            require(path.is_absolute() and path.stat().st_size <= MAX_BODY, 'absolute_small_plan_required', 400)
            return board.create_mission(json.loads(path.read_text(encoding='utf-8-sig')))
        if command == '/grant':
            agent, caps, duration = rest.split()
            board.grant(agent, [] if caps == '-' else caps.split(','), int(duration))
        elif command == '/revoke':
            board.revoke(rest)
        elif command == '/coordinator':
            if rest != 'none':
                board.one('SELECT id FROM agents WHERE id=? AND revoked=0', (rest,))
            board.coordinator = None if rest == 'none' else rest
            board.event('local', '', '', 'coordinator_selected:' + rest)
        elif command == '/reassign':
            task, agent = rest.split()
            board.reassign(task, None if agent == 'any' else agent)
        elif command == '/cancel':
            board.stop(rest)
        elif command == '/tell':
            agent, body = rest.split(' ', 1)
            board.one('SELECT id FROM agents WHERE id=? AND revoked=0', (agent,))
            mid = board.message('local', agent, '', 'user', body)
            board.event('local', '', '', 'message:' + str(mid))
            return {'message': mid}
        elif command == '/verify':
            summary = board.summary(rest)
            require(summary['all_tasks_successful'], 'missing_or_failed_results')
            board.db.execute("UPDATE missions SET status='verified' WHERE id=?", (rest,))
            board.event('local', rest, '', 'human_verified')
        elif command == '/stop':
            board.stop()
        else:
            raise Refusal('unknown_command', 400)
        return {'ok': True}


def wizard(board):
    """Human-only wizard; do not hold the server lock while waiting for a keyboard."""
    objective = input('Mission objective: ')
    context = input('Shared context (private, persisted): ') or '(none)'
    count = int(input('Number of tasks (1..16): '))
    require(1 <= count <= 16, 'invalid_task_count', 400)
    with board.lock:
        agents = board.rows('SELECT id,name FROM agents WHERE revoked=0')
    print(json.dumps({'agents': agents}, ensure_ascii=True, indent=2))
    tasks = []
    for index in range(count):
        print('Task %d' % (index + 1))
        title = input('  Work and expected result: ')
        agent = input('  Agent ID (empty = first available): ').strip()
        deps = input('  Depends on earlier task numbers, comma separated (or empty): ').strip()
        depends = [str(int(x.strip())) for x in deps.split(',')] if deps else []
        require(all(1 <= int(x) <= index for x in depends), 'invalid_dependency', 400)
        print('  Resources: file:relative.txt, workspace, desktop or browser:name. Only file effects supported.')
        resources = [x.strip() for x in input('  Exclusive resources (comma separated, or empty): ').split(',') if x.strip()]
        tasks.append({'id': str(index + 1), 'title': title, 'agent': agent or None,
                      'depends': depends, 'resources': resources})
    with board.lock:
        return board.create_mission({'objective': objective, 'context': context, 'tasks': tasks})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', required=True)
    parser.add_argument('--state', required=True, help='absolute new/private SQLite path OUTSIDE workspace')
    parser.add_argument('--port', type=int, default=41010)
    parser.add_argument('--accept-private-state', action='store_true', help='consent to persist mission/context/results/messages locally')
    args = parser.parse_args()
    if os.name == 'nt':
        import ctypes
        require(not ctypes.windll.shell32.IsUserAnAdmin(), 'use_standard_windows_user_not_admin', 403)
    root, state = Path(args.workspace).resolve(), Path(args.state).resolve()
    require(args.accept_private_state, 'explicit_private_persistence_consent_required', 400)
    require(Path(args.state).is_absolute() and not state.is_relative_to(root), 'state_must_be_outside_workspace', 400)
    require(state.parent.is_dir(), 'create_private_state_directory_first', 400)
    # Do not run competing schedulers against the same state. Never remove a live owner's lock.
    lock_path = str(state) + '.lock'
    fd = os.open(lock_path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    os.write(fd, str(os.getpid()).encode())
    board, server = None, None
    try:
        board = Board(root, state)
        server = HttpServer(('0.0.0.0', args.port), board)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        print('Proxtrace multi-agent /pxm1: port=%d workspace=%s' % (server.server_port, root))
        print('Private state=%s; grants OFF. No shell/browser/desktop. Expose only via trusted HTTPS tunnel.' % state)
        print(HELP)
        while True:
            try:
                line = input('multi> ')
                if line.strip() == '/quit':
                    break
                result = wizard(board) if line.strip() == '/new' else local(board, line)
                # JSON escaping prevents remote text from injecting terminal control sequences.
                print(json.dumps(result, ensure_ascii=True, indent=2))
            except (Refusal, ValueError, OSError) as error:
                print('Refused: ' + (error.code if isinstance(error, Refusal) else type(error).__name__))
    except (KeyboardInterrupt, EOFError):
        pass
    finally:
        if board:
            with board.lock:
                board.stop()
        if server:
            server.shutdown()
            server.server_close()
        if board:
            board.db.close()
        os.close(fd)
        os.unlink(lock_path)


if __name__ == '__main__':
    main()
