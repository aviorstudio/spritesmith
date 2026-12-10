"""CLI acceptance against a local synthetic API; disposable fixtures, no paid requests."""
from contextlib import contextmanager
from email.parser import BytesParser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import base64
import json
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import threading
import unittest
from urllib.parse import parse_qs, urlsplit

BINARY = Path(os.environ.get('AKROS_TEST_BINARY', 'target/debug/spritesmith' + ('.exe' if os.name == 'nt' else ''))).resolve()
PNG = b'\x89PNG\r\n\x1a\n' + b'fixture'


@contextmanager
def api(responder):
    calls = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def respond(self):
            body = self.rfile.read(int(self.headers.get('Content-Length', '0')))
            calls.append((self.command, self.path, self.headers, body))
            responder(self, calls)

        do_GET = do_POST = do_PUT = do_DELETE = respond

    server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield f'http://127.0.0.1:{server.server_port}', calls
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


def reply(handler, status=200, body=b'{}', content_type='application/json', **headers):
    if isinstance(body, (dict, list)):
        body = json.dumps(body).encode()
    handler.send_response(status)
    handler.send_header('Content-Type', content_type)
    handler.send_header('Content-Length', str(len(body)))
    for name, value in headers.items():
        handler.send_header(name, value)
    handler.end_headers()
    handler.wfile.write(body)


def form(headers, body):
    message = BytesParser().parsebytes(f"Content-Type: {headers['Content-Type']}\r\n\r\n".encode() + body)
    fields = {}
    for part in message.walk():
        name = part.get_param('name', header='content-disposition')
        if name:
            fields.setdefault(name, []).append((part.get_filename(), part.get_payload(decode=True)))
    return fields


class Client(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.env = dict(os.environ, SPRITESMITH_API_TOKEN='', SPRITESMITH_API_BASE='http://127.0.0.1:1',
                        SPRITESMITH_CONFIG_DIR='', HOME=str(self.root), USERPROFILE=str(self.root),
                        XDG_CONFIG_HOME=str(self.root / 'config'), APPDATA=str(self.root / 'config'))

    def run_cli(self, *args, stdin=None, **env):
        return subprocess.run([str(BINARY), *args], cwd=self.root, env=self.env | env, input=stdin,
                              capture_output=True, text=True, timeout=10)

    def ok(self, url, *args, **kw):
        result = self.run_cli('--api', url, *args, **kw)
        self.assertEqual(result.returncode, 0, result.stderr)
        value = json.loads(result.stdout)
        self.assertEqual((value['v'], value['ok']), (1, True))
        return value['result']

    def write(self, name, data):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data if isinstance(data, bytes) else data.encode())
        return name

    # --- reads and JSON writes -------------------------------------------------------------

    def test_library_and_reads_are_json_with_auth(self):
        with api(lambda h, _: reply(h, body={'revision': 4, 'assets': []})) as (url, calls):
            self.assertEqual(self.ok(url, 'library', SPRITESMITH_API_TOKEN='fixture-token')['revision'], 4)
            self.ok(url, 'search', 'big sword')
            self.ok(url, 'changes', '--since', '3')
            self.ok(url, 'reach', 'asset', 'mace')
            self.ok(url, 'anim', 'get', 'hero', 'idle')
            self.ok(url, 'anim', 'baked', 'hero', 'idle')
            self.ok(url, 'sprite', 'get', 'a b')
        self.assertEqual(calls[0][2]['Authorization'], 'Bearer fixture-token')
        self.assertEqual([(m, p) for m, p, _, _ in calls], [
            ('GET', '/v1/library'), ('GET', '/v1/library/search?q=big%20sword'), ('GET', '/v1/library/changes?since=3'),
            ('GET', '/v1/library/reach?kind=asset&id=mace'), ('GET', '/v1/library/sprites/hero/animations/idle'),
            ('GET', '/v1/library/sprites/hero/animations/idle/baked'), ('GET', '/v1/library/sprites/a%20b')])

    def test_writes_are_author_agent_and_read_json_from_file_or_stdin(self):
        with api(lambda h, _: reply(h, body={'id': 'cs1'})) as (url, calls):
            self.write('sprite.json', '{"name":"Hero"}')
            self.ok(url, 'sprite', 'put', 'hero', 'sprite.json')
            self.ok(url, 'sprite', 'put', 'hero', '-', '--base-revision', '9', stdin='{"name":"Stdin"}')
            self.ok(url, 'sprite', 'delete', 'hero')
            self.ok(url, 'anim', 'delete', 'hero', 'idle')
            self.ok(url, 'asset', 'delete', 'mace', '--force')
            self.ok(url, 'rule', 'set', 'mace', '-', stdin='{"x":1}')
            self.ok(url, 'rule', 'delete', 'mace')
            self.ok(url, 'library', 'import', '-', stdin='{"sprites":[]}')
        seen = [(m, urlsplit(p).path, parse_qs(urlsplit(p).query)) for m, p, _, _ in calls]
        for _, _, q in seen:
            self.assertEqual(q['author'], ['agent'])
        self.assertEqual(seen[0][:2], ('PUT', '/v1/library/sprites/hero'))
        self.assertEqual(json.loads(calls[0][3]), {'name': 'Hero'})
        self.assertEqual(seen[1][2]['base_revision'], ['9'])
        self.assertEqual(json.loads(calls[1][3]), {'name': 'Stdin'})
        self.assertEqual(seen[2][:2], ('DELETE', '/v1/library/sprites/hero'))
        self.assertEqual(seen[4][2]['force'], ['true'])
        self.assertEqual(seen[7][:2], ('POST', '/v1/library/import'))

    def test_invalid_json_input_never_reaches_the_server(self):
        with api(lambda h, _: reply(h)) as (url, calls):
            self.write('bad.json', '{nope')
            for args in (('sprite', 'put', 'x', 'bad.json'), ('sprite', 'put', 'x', 'missing.json'), ('library', 'import', 'bad.json')):
                result = self.run_cli('--api', url, *args)
                self.assertEqual(result.returncode, 1)
                self.assertFalse(json.loads(result.stdout)['ok'])
            self.assertEqual(calls, [])

    def test_anim_source_sends_only_the_source_and_passes_compile_errors_verbatim(self):
        error = "rig.ts:3:7 error TS2304: Cannot find name 'arm'.\n  at line 3"
        def responder(handler, calls):
            if b'bad' in calls[-1][3]:
                reply(handler, 400, {'error': {'code': 'invalid', 'message': error}})
            else:
                reply(handler, body={'id': 'cs'})
        with api(responder) as (url, calls):
            self.write('good.ts', 'export const rig = 1\n')
            self.write('bad.ts', 'bad\n')
            self.ok(url, 'anim', 'source', 'hero', 'idle', 'good.ts')
            self.assertEqual(calls[0][0:2], ('PUT', '/v1/library/sprites/hero/animations/idle?author=agent'))
            self.assertEqual(json.loads(calls[0][3]), {'source': 'export const rig = 1\n'})
            result = self.run_cli('--api', url, 'anim', 'source', 'hero', 'idle', 'bad.ts')
            self.assertEqual(result.returncode, 1)
            self.assertIn(error, result.stderr)
            value = json.loads(result.stdout)
            self.assertEqual((value['ok'], value['error']['message'], value['error']['status']), (False, error, 400))

    def test_asset_upload_encodes_the_png_and_options(self):
        with api(lambda h, _: reply(h, body={'id': 'cs'})) as (url, calls):
            self.write('head.png', PNG)
            self.ok(url, 'asset', 'upload', 'head.png', '--id', 'head', '--name', 'Head', '--sprite', 'hero',
                    '--grip', '0.5,0.9', '--hull', '[[0,0],[1,0],[1,1]]')
            method, path, _, body = calls[0]
            self.assertEqual((method, path), ('PUT', '/v1/library/assets/head?author=agent'))
            value = json.loads(body)
            self.assertEqual(base64.b64decode(value.pop('png')), PNG)
            self.assertEqual(value, {'name': 'Head', 'sprite': 'hero', 'grip': [0.5, 0.9], 'hull': [[0, 0], [1, 0], [1, 1]]})
            self.write('notpng.png', 'text')
            self.assertEqual(self.run_cli('--api', url, 'asset', 'upload', 'notpng.png', '--id', 'a', '--name', 'A').returncode, 1)
            self.assertEqual(self.run_cli('--api', url, 'asset', 'upload', 'head.png', '--name', 'A').returncode, 2)
            self.assertEqual(len(calls), 1)

    def test_asset_list_filters_and_changeset_fills_revision_and_author(self):
        def responder(handler, calls):
            if handler.command == 'GET':
                reply(handler, body={'revision': 12, 'assets': [{'id': 'a', 'sprite': 'hero'}, {'id': 'b', 'sprite': None}], 'rules': [1]})
            else:
                reply(handler, body={'id': 'cs'})
        with api(responder) as (url, calls):
            self.assertEqual(self.ok(url, 'asset', 'list', '--sprite', 'hero')['assets'], [{'id': 'a', 'sprite': 'hero'}])
            self.assertEqual(self.ok(url, 'rule', 'list')['rules'], [1])
            self.ok(url, 'changeset', '-', stdin='{"summary":"s","ops":[]}')
            sent = json.loads(calls[-1][3])
            self.assertEqual((calls[-1][0], calls[-1][1]), ('POST', '/v1/library/changesets'))
            self.assertEqual((sent['author'], sent['base_revision'], sent['ops']), ('agent', 12, []))

    # --- images -----------------------------------------------------------------------------

    def test_cut_sends_sheet_and_parts_and_saves_returned_pngs(self):
        encoded = base64.b64encode(PNG).decode()
        def responder(handler, calls):
            reply(handler, body={'pieces': [{'piece': 1, 'name': 'head', 'png': encoded}], 'overlay': encoded})
        with api(responder) as (url, calls):
            self.write('sheet.png', PNG)
            result = self.ok(url, 'cut', 'sheet.png', '--parts', '[{"piece":1,"name":"head"}]', '--out', 'cut')
            fields = form(calls[0][2], calls[0][3])
            self.assertEqual(calls[0][0:2], ('POST', '/v1/images/cut'))
            self.assertEqual(fields['sheet'][0], ('sheet.png', PNG))
            self.assertEqual(json.loads(fields['parts'][0][1]), [{'piece': 1, 'name': 'head'}])
            self.assertEqual(sorted(Path(f['path']).name for f in result['files']), ['head.png', 'overlay.png'])
            self.assertEqual((self.root / 'cut/head.png').read_bytes(), PNG)
            self.assertEqual(result['response']['pieces'][0]['png'], {'saved': str(Path('cut/head.png'))})
            again = self.run_cli('--api', url, 'cut', 'sheet.png', '--out', 'cut')
            self.assertEqual(again.returncode, 1)
            self.assertIn('--force', again.stderr)
            self.assertNotIn('parts', form(calls[1][2], calls[1][3]))
            self.ok(url, 'cut', 'sheet.png', '--out', 'cut', '--force')

    def test_fit_sends_original_parts_and_height(self):
        with api(lambda h, _: reply(h, body=PNG, content_type='image/png')) as (url, calls):
            for name in ('o.png', 'a.png', 'b.png'):
                self.write(name, PNG)
            result = self.ok(url, 'fit', 'o.png', 'a.png', 'b.png', '--height', '64', '--out', 'fit')
            fields = form(calls[0][2], calls[0][3])
            self.assertEqual(calls[0][1], '/v1/images/fit')
            self.assertEqual([n for n, _ in fields['parts']], ['a.png', 'b.png'])
            self.assertEqual(fields['original'][0][0], 'o.png')
            self.assertEqual(fields['height'][0][1], b'64')
            self.assertEqual(len(result['files']), 1)

    def test_render_frames_export_and_pose_save_binary_without_clobbering(self):
        def responder(handler, calls):
            kind = 'application/zip' if handler.path.endswith('/export') else 'image/png'
            reply(handler, body=PNG, content_type=kind)
        with api(responder) as (url, calls):
            self.ok(url, 'render', 'hero', 'walk', '--out', 'out/strip.png')
            result = self.ok(url, 'render', 'hero', 'walk', '--frame', '2', '--out', 'frame.png')
            self.assertEqual((result['frame'], result['bytes']), (2, len(PNG)))
            self.assertEqual(calls[1][1], '/v1/library/sprites/hero/animations/walk/render?frame=2')
            self.ok(url, 'export', 'hero', '--out', 'hero.zip')
            self.ok(url, 'pose', 'hero', '--out', 'pose.png')
            count = len(calls)
            again = self.run_cli('--api', url, 'render', 'hero', 'walk', '--out', 'frame.png')
            self.assertEqual(again.returncode, 1)
            self.assertEqual(len(calls), count)
            self.assertEqual(self.run_cli('--api', url, 'render', 'hero', 'walk', '--frame', '0', '--out', 'z.png').returncode, 2)
            self.ok(url, 'render', 'hero', 'walk', '--out', 'frame.png', '--force')
            self.ok(url, 'library', 'export', 'bundle.json')

    # --- manual and skill ---------------------------------------------------------------------

    def test_manual_topics_and_query(self):
        def responder(handler, _):
            if handler.path.startswith('/v1/manual/rigs'):
                reply(handler, body=b'rig guidance\n', content_type='text/plain')
            else:
                reply(handler, body={'topics': ['rigs']})
        with api(responder) as (url, calls):
            self.assertEqual(self.ok(url, 'manual')['topics'], ['rigs'])
            self.assertEqual(self.ok(url, 'manual', 'rigs', '--query', 'arm leg')['text'], 'rig guidance\n')
            self.assertEqual(calls[1][1], '/v1/manual/rigs?q=arm%20leg')
            self.assertEqual(self.run_cli('--api', url, 'manual', '../x').returncode, 2)

    def test_skill_install_writes_skill_md_and_keeps_existing(self):
        with api(lambda h, _: reply(h, body=b'# Spritesmith skill\n', content_type='text/markdown')) as (url, calls):
            result = self.ok(url, 'skill', 'install')
            path = self.root / '.claude/skills/spritesmith/SKILL.md'
            self.assertEqual(result['path'], str(path))
            self.assertEqual(path.read_text(), '# Spritesmith skill\n')
            self.assertEqual(calls[0][1], '/v1/manual/skill')
            path.write_text('mine')
            self.assertEqual(self.run_cli('--api', url, 'skill', 'install').returncode, 1)
            self.assertEqual(path.read_text(), 'mine')
            self.ok(url, 'skill', 'install', '--dir', 'elsewhere')
            self.assertTrue((self.root / 'elsewhere/SKILL.md').exists())
            self.ok(url, 'skill', 'install', '--force')
            self.assertEqual(path.read_text(), '# Spritesmith skill\n')

    # --- syntax, help, credentials -------------------------------------------------------------

    def test_syntax_errors_exit_2_with_json_and_never_connect(self):
        with api(lambda h, _: reply(h)) as (url, calls):
            for args in [('prompt', 'a duck'), ('sprite',), ('sprite', 'put', 'x'), ('library', '--out', 'x'), ('--token', 's'),
                         ('search',), ('render', 'a', 'b'), ('nonsense',), ()]:
                result = self.run_cli('--api', url, *args)
                self.assertEqual(result.returncode, 2, args)
                self.assertEqual(json.loads(result.stdout)['error']['code'], 'invalid_usage')
                self.assertTrue(result.stderr)
            self.assertEqual(calls, [])

    def test_help_teaches_every_command(self):
        text = self.run_cli('--help').stdout
        for term in ('api.spritesmith.ai', 'SPRITESMITH_API_TOKEN', 'Clerk API key', 'install -D', 'never overwritten',
                     'skill install', 'sprite put', 'anim source', 'asset upload', 'cut SHEET.png', 'fit ORIGINAL.png', 'render SPRITE CLIP'):
            self.assertIn(term, text)
        self.assertNotIn('prompt', text.replace('manual', ''))
        for command in (['anim', 'source'], ['cut'], ['skill', 'install'], ['asset', 'upload'], ['render']):
            detail = self.run_cli(*command, '--help')
            self.assertEqual(detail.returncode, 0)
            self.assertIn('usage: spritesmith ' + ' '.join(command), detail.stdout)
        self.assertIn('help', json.loads(self.run_cli('--json', 'help').stdout)['result'])
        self.assertRegex(self.run_cli('--version').stdout, r'^spritesmith \S+ \(\S+\)\n$')
        self.assertTrue(json.loads(self.run_cli('version').stdout)['ok'])

    def test_explicit_config_directory_and_environment_token_precedence(self):
        config = self.root / 'explicit-config'
        config.mkdir()
        (config / 'token').write_text('file-fixture-token')
        with api(lambda h, _: reply(h)) as (url, calls):
            self.ok(url, 'library', SPRITESMITH_CONFIG_DIR=str(config))
            self.assertEqual(calls[0][2]['Authorization'], 'Bearer file-fixture-token')
            self.ok(url, 'library', SPRITESMITH_CONFIG_DIR=str(config), SPRITESMITH_API_TOKEN='env-fixture-token')
            self.assertEqual(calls[1][2]['Authorization'], 'Bearer env-fixture-token')

    def test_environment_api_base_and_no_token_means_no_header(self):
        with api(lambda h, _: reply(h)) as (url, calls):
            result = self.run_cli('library', SPRITESMITH_API_BASE=url)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn('Authorization', calls[0][2])

    def test_unauthorized_explains_the_fix_without_leaking_the_token(self):
        with api(lambda h, _: reply(h, 401, {})) as (url, _):
            result = self.run_cli('--api', url, 'library')
            self.assertEqual(result.returncode, 1)
            for term in ('none is configured', 'chmod 600', 'SPRITESMITH_API_TOKEN'):
                self.assertIn(term, result.stderr)
            result = self.run_cli('--api', url, 'library', SPRITESMITH_API_TOKEN='fixture-secret')
            self.assertIn('rejected', result.stderr)
            self.assertNotIn('fixture-secret', result.stderr + result.stdout)

    def test_error_statuses_keep_the_server_message(self):
        for status, body, media in [(409, {'error': {'message': 'revision moved'}}, 'application/json'), (500, b'plain failure', 'text/plain'), (404, b'', 'text/plain')]:
            with self.subTest(status=status), api(lambda h, _: reply(h, status, body, media)) as (url, _):
                result = self.run_cli('--api', url, 'library')
                self.assertEqual(result.returncode, 1)
                error = json.loads(result.stdout)['error']
                self.assertEqual(error['status'], status)
                self.assertEqual(error['message'], {409: 'revision moved', 500: 'plain failure', 404: 'API returned status 404'}[status])

    def test_redirects_are_checked_on_every_hop(self):
        for location, allowed in [('/next', True), ('http://remote.invalid/x', False), ('http://localhost:2/x', False)]:
            def responder(handler, _):
                if handler.path == '/v1/library':
                    reply(handler, 307, b'', Location=location)
                else:
                    reply(handler)
            with self.subTest(location=location), api(responder) as (url, calls):
                result = self.run_cli('--api', url, 'library', SPRITESMITH_API_TOKEN='fixture-secret')
                self.assertEqual(result.returncode == 0, allowed, result.stderr)
                self.assertNotIn('fixture-secret', result.stderr)
                if allowed:
                    self.assertEqual(calls[1][2]['Authorization'], 'Bearer fixture-secret')

    def test_redirect_loop_stops(self):
        with api(lambda h, _: reply(h, 307, b'', Location='/loop')) as (url, calls):
            self.assertEqual(self.run_cli('--api', url, 'library').returncode, 1)
            self.assertLessEqual(len(calls), 11)

    def test_cleartext_remote_token_is_refused_before_any_request(self):
        result = self.run_cli('--api', 'http://remote.invalid', 'library', SPRITESMITH_API_TOKEN='fixture-secret')
        self.assertEqual(result.returncode, 1)
        self.assertIn('refusing to send', result.stderr)
        self.assertNotIn('fixture-secret', result.stderr)

    def test_token_file_fallback_permissions_and_environment_precedence(self):
        config = self.root / 'Library/Application Support' if platform.system() == 'Darwin' else self.root / 'config'
        path = config / 'spritesmith/token'
        path.parent.mkdir(parents=True)
        path.write_text(' file-credential \n')
        if os.name != 'nt':
            path.chmod(0o644)
        with api(lambda h, _: reply(h)) as (url, calls):
            for env, expected in [({}, 'file-credential'), ({'SPRITESMITH_API_TOKEN': '  env-credential \n'}, 'env-credential')]:
                result = self.run_cli('--api', url, 'library', **env)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(calls[-1][2]['Authorization'], 'Bearer ' + expected)
                self.assertNotIn(expected, result.stderr)
                if env:
                    self.assertIn('being ignored', result.stderr)
                elif os.name != 'nt':
                    self.assertIn('chmod 600', result.stderr)
            path.write_text('not\na\ntoken')
            count = len(calls)
            self.assertEqual(self.run_cli('--api', url, 'library').returncode, 1)
            self.assertEqual(len(calls), count)


if __name__ == '__main__':
    unittest.main(verbosity=2)
