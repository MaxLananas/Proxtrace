"""Synthetic browser fixture only. No real tunnel, accounts or elevated PC effects."""
import json
from pathlib import Path
import sys
import tempfile
import threading

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'clients'))
from proxtrace_multi_ui import Application, AdminServer

with tempfile.TemporaryDirectory() as temp:
    root = Path(temp) / 'work'
    root.mkdir()
    app = Application(Path(temp) / 'private', test_mode=True)
    def fake_tunnel():
        app.public_url = 'http://127.0.0.1:%d' % app.worker.server_port
        app.tunnel_state = 'pret'
    app.start_tunnel = fake_tunnel
    admin = AdminServer(app)
    threading.Thread(target=admin.serve_forever, daemon=True).start()
    print(json.dumps({'url': 'http://127.0.0.1:%d/#%s' % (admin.server_port, app.token), 'folder': str(root)}), flush=True)
    try:
        app.done.wait()
    finally:
        app.close_session()
        admin.shutdown()
        admin.server_close()
