"""CLI acceptance against a local synthetic API; disposable fixtures, no paid requests."""
from contextlib import contextmanager
from email.parser import BytesParser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import base64
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest
from urllib.parse import parse_qs, urlsplit

BINARY = Path(os.environ.get('AKROS_TEST_BINARY', 'target/debug/spritesmith' + ('.exe' if os.name == 'nt' else ''))).resolve()
PNG = b'\x89PNG\r\n\x1a\n' + b'fixture'
SOURCE = Path(__file__).resolve().parents[1] / 'sdk/examples/beacon.sprite.ts'
TOKEN = 'sscli_fixture-session'
DEVICE_CODE = 'fixture-device-private'
USER_CODE = 'ABCD-EFGH'
ORG_ID = '41fd1450-e574-4fcd-92be-ccd512342005'
ACCOUNT = {
    'username': 'fixture-user',
    'organizations': [{'id': ORG_ID, 'name': 'Fixture Studio', 'role': 'owner'}],
    'expires_at': '2027-01-12T20:00:00Z',
}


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


def auth_reply(handler, *, errors=None, address=None, expires_in=30):
    path = handler.path.removeprefix('/api')
    if path == '/v1/cli/device':
        reply(handler, body={
            'device_code': DEVICE_CODE, 'user_code': USER_CODE,
            'verification_uri': address or f'http://{handler.headers["Host"]}/device',
            'expires_in': expires_in, 'interval': 1,
        })
    elif path == '/v1/cli/token':
        if errors:
            reply(handler, 400, {'error': errors.pop(0), 'unused': DEVICE_CODE})
        else:
            reply(handler, body={
                'access_token': TOKEN, 'token_type': 'Bearer', 'expires_in': 2592000,
                'username': ACCOUNT['username'], 'unused': DEVICE_CODE,
            })
    elif path == '/v1/cli/whoami':
        reply(handler, body=ACCOUNT | {'unused': TOKEN})
    elif path == '/v1/cli/logout':
        reply(handler, body={'ok': True, 'unused': TOKEN})
    else:
        return False
    return True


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
                        SPRITESMITH_CONFIG_DIR=str(self.root / 'session-config'), HOME=str(self.root), USERPROFILE=str(self.root),
                        XDG_CONFIG_HOME=str(self.root / 'config'), APPDATA=str(self.root / 'config'))
        self.env.pop('SPRITESMITH_EXPORT_TOKEN', None)
        self.env.pop('SPRITESMITH_EXPORT_TOKEN_API_BASE', None)
        if sys.platform == 'darwin' and 'HOME' in os.environ:
            # The macOS keychain is found through HOME; sessions stay isolated by SPRITESMITH_CONFIG_DIR.
            self.env['HOME'] = os.environ['HOME']
        if os.name == 'posix' and os.uname().sysname == 'Linux':
            self.env['PATH'] = str(self.root)

    def run_cli(self, *args, stdin=None, **env):
        # Send standard input byte for byte: text mode would turn \n into \r\n on Windows.
        result = subprocess.run([str(BINARY), *args], cwd=self.root, env=self.env | env,
                                input=None if stdin is None else stdin.encode(),
                                capture_output=True, timeout=10)
        result.stdout, result.stderr = (stream.decode().replace('\r\n', '\n')
                                        for stream in (result.stdout, result.stderr))
        return result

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
        def responder(handler, _):
            if not auth_reply(handler):
                reply(handler, body={'revision': 4, 'assets': []})
        with api(responder) as (url, calls):
            self.ok(url, 'login', '--no-browser')
            self.assertEqual(self.ok(url, 'library')['revision'], 4)
            self.ok(url, 'search', 'big sword')
            self.ok(url, 'changes', '--since', '3')
            self.ok(url, 'reach', 'asset', 'mace')
            self.ok(url, 'anim', 'get', 'hero', 'idle')
            self.ok(url, 'anim', 'baked', 'hero', 'idle')
            self.ok(url, 'sprite', 'get', 'a b')
        self.assertEqual(calls[2][2]['Authorization'], 'Bearer ' + TOKEN)
        self.assertEqual([(m, p) for m, p, _, _ in calls[2:]], [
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
                reply(handler, body={'revision': 12, 'assets': [{'id': 'a', 'sprite': 'hero'}, {'id': 'b', 'sprite': 'villain'}], 'rules': [1]})
            else:
                reply(handler, body={'id': 'cs'})
        with api(responder) as (url, calls):
            self.assertEqual(self.ok(url, 'asset', 'list', '--sprite', 'hero')['assets'], [{'id': 'a', 'sprite': 'hero'}])
            self.assertEqual(self.ok(url, 'rule', 'list')['rules'], [1])
            self.ok(url, 'changeset', '-', stdin='{"summary":"s","ops":[]}')
            sent = json.loads(calls[-1][3])
            self.assertEqual((calls[-1][0], calls[-1][1]), ('POST', '/v1/library/changesets'))
            self.assertEqual((sent['author'], sent['base_revision'], sent['ops']), ('agent', 12, []))

    def test_asset_copy_commits_with_destination_owner_and_revision(self):
        with api(lambda h, _: reply(h, body={'id': 'cs'})) as (url, calls):
            self.ok(url, 'asset', 'copy', 'hero_head', '--sprite', 'villain', '--id', 'villain_head',
                    '--base-revision', '8', '--session', 'writer')
            self.assertEqual(calls[0][:2], ('POST', '/v1/library/changesets'))
            self.assertEqual(json.loads(calls[0][3]), {
                'author': 'agent', 'base_revision': 8, 'session': 'writer',
                'summary': 'Copy part hero_head to villain as villain_head',
                'ops': [{'op': 'asset.copy', 'from': 'hero_head', 'sprite': 'villain', 'id': 'villain_head'}],
            })
            missing_owner = self.run_cli('--api', url, 'asset', 'copy', 'hero_head', '--id', 'villain_head')
            self.assertEqual(missing_owner.returncode, 2)
            self.assertEqual(len(calls), 1)

    def test_sprite_list_filters_for_exactly_one_single_frame_animation(self):
        sprites = [{'id': name} for name in ('static', 'empty', 'moving', 'several', 'mixed')]
        clips = [('static', 1), ('moving', 2), ('several', 1), ('several', 1), ('mixed', 2), ('mixed', 1)]
        overview = {'sprites': sprites, 'animations': [{'sprite': sid, 'n': n} for sid, n in clips]}
        with api(lambda h, _: reply(h, body=overview)) as (url, calls):
            self.assertEqual(self.ok(url, 'sprite', 'list')['sprites'], sprites)
            self.assertEqual(self.ok(url, 'sprite', 'list', '--static')['sprites'], [sprites[0]])
            self.assertEqual([entry[:2] for entry in calls], [('GET', '/v1/library')] * 2)

    def test_sprite_bundle_can_be_saved_and_imported(self):
        bundle = {'format': 'spritesmith.library@1', 'sprites': [{'id': 'hero'}],
                  'assets': [{'id': 'hero_head', 'name': 'Head', 'sprite': 'hero', 'png': 'iVBORw0KGgo='}],
                  'animations': [], 'rules': {}}
        with api(lambda h, _: reply(h, body=bundle)) as (url, calls):
            result = self.ok(url, 'sprite', 'bundle', 'hero', '--out', 'hero.json')
            file = self.root / 'hero.json'
            self.assertEqual(result['bytes'], file.stat().st_size)
            self.assertEqual(json.loads(file.read_text()), bundle)
            self.assertEqual(self.run_cli('--api', url, 'sprite', 'bundle', 'hero', '--out', 'hero.json').returncode, 1)
            self.ok(url, 'library', 'import', 'hero.json')
            self.assertEqual([entry[:2] for entry in calls], [
                ('GET', '/v1/library/sprites/hero/bundle'), ('POST', '/v1/library/import?author=agent'),
            ])
            self.assertEqual(json.loads(calls[-1][3]), bundle)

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

    def test_sprite_frame_keeps_rig_metadata_and_resets_shared_edges(self):
        original = {
            'id': 'hero', 'name': 'Hero', 'group': 'Characters',
            'canvas': [100, 120], 'anchor': [48.5, 110.25],
            'body': {'custom': {'detail': 3}}, 'design': 'fixture',
        }
        stored = original | {'revision': 7, 'updated': '2026-12-13T00:00:00Z'}
        revision = 64

        def responder(handler, calls):
            nonlocal stored, revision
            if handler.command == 'GET':
                reply(handler, body={'revision': revision, 'sprites': [stored]})
                return
            expected_body = json.loads(calls[-1][3])
            if (
                handler.path != f'/v1/library/sprites/hero?author=agent&base_revision={revision}'
                or {key: value for key, value in expected_body.items() if key != 'edge'} != original
            ):
                reply(handler, 400, {'error': 'wrong frame write'})
                return
            stored = expected_body
            revision += 1
            reply(handler, body={'revision': revision, 'author': 'agent'})

        with api(responder) as (url, calls):
            frame = self.ok(url, 'sprite', 'frame', 'hero')
            self.assertEqual(frame, {
                'sprite': 'hero', 'revision': 64, 'width': 100, 'height': 120,
                'canvas': [100, 120], 'rig_anchor': [48.5, 110.25],
                'anchor': [48.5, 110.25], 'edge': None,
            })
            self.assertEqual(len(calls), 1)

            frame = self.ok(url, 'sprite', 'frame', 'hero', '--width', '80',
                            '--height', '96', '--anchor-x', '-2.25', '--anchor-y', '121.75')
            self.assertEqual(frame['edge'], {'x0': 50.75, 'y0': -11.5, 'x1': 130.75, 'y1': 84.5})
            self.assertEqual((frame['width'], frame['height']), (80, 96))
            self.assertEqual(frame['anchor'], [-2.25, 121.75])
            self.assertEqual(frame['rig_anchor'], original['anchor'])
            self.assertEqual(frame['canvas'], original['canvas'])
            self.assertEqual(frame['changeset'], {'revision': 65, 'author': 'agent'})

            latest = self.ok(url, 'sprite', 'frame', 'hero', '--width', '128', '--base-revision', '65')
            self.assertEqual(latest['width'], 128)
            self.assertEqual(latest['height'], 96)
            self.assertEqual(latest['anchor'], frame['anchor'])
            frame = self.ok(url, 'sprite', 'frame', 'hero', '--reset')
            self.assertIsNone(frame['edge'])
            self.assertIsNone(stored['edge'])
            self.assertEqual((frame['width'], frame['height']), (100, 120))
            self.assertEqual(frame['anchor'], original['anchor'])
            self.assertEqual(frame['revision'], 67)

    def test_sprite_frame_rejects_invalid_parameters_and_surfaces_conflicts(self):
        def responder(handler, _):
            if handler.command == 'GET':
                reply(handler, body={'revision': 17, 'sprites': [
                    {'id': 'hero', 'canvas': [64, 64], 'anchor': [32, 50]},
                ]})
            else:
                reply(handler, 409, {'error': 'the library changed since your base revision'})
        with api(responder) as (url, calls):
            for args in [
                ['--width', '2049'], ['--height', '7'], ['--width', '12.5'],
                ['--anchor-x', 'inf'], ['--anchor-y', 'NaN'],
                ['--reset', '--height', '64'], ['--base-revision', '17'],
            ]:
                result = self.run_cli('--api', url, 'sprite', 'frame', 'hero', *args)
                self.assertEqual(result.returncode, 2, (args, result.stderr))
            self.assertEqual(calls, [])

            outside = self.run_cli('--api', url, 'sprite', 'frame', 'hero', '--anchor-x', '9000')
            self.assertEqual(outside.returncode, 2)
            self.assertEqual(len(calls), 1)

            for options, expected_revision in [([], '17'), (['--base-revision', '16'], '16')]:
                result = self.run_cli('--api', url, 'sprite', 'frame', 'hero', '--width', '90', *options)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(json.loads(result.stdout)['error']['status'], 409)
                self.assertEqual(
                    parse_qs(urlsplit(calls[-1][1]).query)['base_revision'], [expected_revision],
                )
            self.assertEqual([entry[0] for entry in calls], ['GET', 'GET', 'PUT', 'GET', 'PUT'])

    def test_source_ignores_legacy_box_for_inspection_and_rejects_new_writes(self):
        document = self.ok('unused', 'sprite', 'source', 'inspect', str(SOURCE))
        document['sprite']['edge'] = {'x0': 5.25, 'y0': 4.75, 'x1': 43.25, 'y1': 52.75}
        document['animations']['idle']['edits']['box'] = dict(document['sprite']['edge'])
        path = self.write('legacy.ts', f'export default defineSprite({json.dumps(document)});')
        clean = self.ok('unused', 'sprite', 'source', 'inspect', path)
        self.assertEqual(clean['sprite']['edge'], document['sprite']['edge'])
        self.assertNotIn('box', clean['animations']['idle']['edits'])
        self.assertEqual(clean['animations']['idle']['edits']['ms'], {'0': 100})
        with api(lambda h, _: reply(h)) as (url, calls):
            result = self.run_cli('--api', url, 'sprite', 'source', 'push', 'beacon', path,
                                  '--base-revision', '7')
            self.assertEqual(result.returncode, 1)
            self.assertIn('Use sprite.edge', result.stderr)
            self.assertEqual(calls, [])

    def test_sprite_source_round_trip_keeps_edge_inline_edits_and_revision(self):
        edge = {'x0': -1.5, 'y0': 2.25, 'x1': 60.5, 'y1': 62.25}
        source = SOURCE.read_bytes().decode().replace(
            '"canvas": [64, 64],', f'"canvas": [64, 64], "edge": {json.dumps(edge)},',
        )

        def responder(handler, _):
            if handler.command == 'GET':
                reply(handler, body={'source': source, 'revision': 14})
            else:
                reply(handler, body={'seq': 15, 'author': 'agent'})

        with api(responder) as (url, calls):
            pulled = self.ok(url, 'sprite', 'source', 'pull', 'beacon', '--out', 'beacon.ts')
            self.assertEqual(pulled['revision'], 14)
            path = self.root / 'beacon.ts'
            self.assertEqual(path.read_bytes().decode(), source)
            self.assertEqual(self.run_cli('--api', url, 'sprite', 'source', 'pull', 'beacon',
                                          '--out', 'beacon.ts').returncode, 1)
            document = self.ok('unused', 'sprite', 'source', 'inspect', 'beacon.ts')
            self.assertEqual(document['id'], 'beacon')
            self.assertEqual(document['sprite']['group'], 'Props')
            self.assertEqual(document['sprite']['edge'], edge)
            self.assertIsNone(document['animations']['idle']['hit'])
            self.assertEqual(document['animations']['idle']['edits'], {'ms': {'0': 100}})
            self.assertEqual(self.run_cli('--api', url, 'sprite', 'source', 'push',
                                          'beacon', 'beacon.ts').returncode, 2)
            self.assertEqual(self.run_cli('--api', url, 'sprite', 'source', 'push', 'different',
                                          'beacon.ts', '--base-revision', '14').returncode, 1)
            pushed = self.ok(url, 'sprite', 'source', 'push', 'beacon', '-', '--base-revision', '14',
                             '--session', 'writer', '--batch', 'editing', stdin=source.rstrip().removesuffix(';'))
            self.assertEqual(pushed['seq'], 15)

        self.assertEqual([(method, path) for method, path, _, _ in calls], [
            ('GET', '/v1/library/sprites/beacon/source'),
            ('PUT', '/v1/library/sprites/beacon/source?author=agent&base_revision=14'),
        ])
        self.assertEqual(json.loads(calls[1][3]), {
            'source': source.rstrip().removesuffix(';'), 'session': 'writer', 'batch': 'editing',
        })

    def test_shared_context_reservations_and_batch_operations(self):
        with api(lambda h, _: reply(h, body={'revision': 6})) as (url, calls):
            self.ok(url, 'context', 'list')
            self.ok(url, 'context', 'get', 'editor one')
            self.ok(url, 'reservation', 'acquire', 'writer', 'anim:hero/walk')
            self.ok(url, 'changeset', '-', '--session', 'writer', '--batch', 'walks',
                    '--base-revision', '3', stdin='{"ops":[]}')
            self.ok(url, 'reservation', 'release', 'writer', 'anim:hero/walk')
            self.ok(url, 'undo', 'walks', 'writer')
        self.assertEqual([(method, path) for method, path, _, _ in calls], [
            ('GET', '/v1/library/context'),
            ('GET', '/v1/library/context?session=editor%20one'),
            ('POST', '/v1/library/reservations'),
            ('POST', '/v1/library/changesets'),
            ('DELETE', '/v1/library/reservations'),
            ('POST', '/v1/library/undo'),
        ])
        self.assertEqual(json.loads(calls[2][3]), {'session': 'writer', 'resource': 'anim:hero/walk'})
        self.assertEqual(json.loads(calls[3][3]), {
            'session': 'writer', 'batch': 'walks', 'base_revision': 3, 'author': 'agent', 'ops': [],
        })
        self.assertEqual(json.loads(calls[4][3]), json.loads(calls[2][3]))
        self.assertEqual(json.loads(calls[5][3]), {'session': 'writer', 'batch': 'walks', 'author': 'agent'})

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
        source = (SOURCE.parents[2] / 'src/skill.rs').read_text()
        digest = next(line.split()[-1] for line in source.splitlines() if line.startswith('// Source SHA256: '))
        home = {'HOME': str(self.root)}
        result = self.ok('unused', 'skill', 'install', **home)
        path = self.root / '.claude/skills/spritesmith/SKILL.md'
        self.assertEqual(result['path'], str(path))
        installed = path.read_bytes()
        self.assertEqual(result['bytes'], len(installed))
        self.assertEqual(sha256(installed).hexdigest(), digest)
        self.assertTrue(installed.startswith(b'---\nname: spritesmith\n'))
        path.write_text('mine')
        self.assertEqual(self.run_cli('skill', 'install', **home).returncode, 1)
        self.assertEqual(path.read_text(), 'mine')
        self.ok('unused', 'skill', 'install', '--dir', 'elsewhere')
        self.assertEqual((self.root / 'elsewhere/SKILL.md').read_bytes(), installed)
        self.ok('unused', 'skill', 'install', '--force', **home)
        self.assertEqual(path.read_bytes(), installed)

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
        for term in ('api.spritesmith.ai', 'spritesmith login', '--no-browser', 'workspace list', 'whoami',
                     'Project sync verifies lockfile hashes', 'pull ID', 'push ID', 'history ID', 'restore ID',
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

    def test_legacy_config_file_and_environment_token_are_ignored(self):
        config = Path(self.env['SPRITESMITH_CONFIG_DIR'])
        config.mkdir()
        (config / 'token').write_text('file-fixture-token')
        with api(lambda h, _: reply(h)) as (url, calls):
            self.ok(url, 'library', SPRITESMITH_API_TOKEN='env-fixture-token')
            self.assertNotIn('Authorization', calls[0][2])
        self.assertEqual((config / 'token').read_text(), 'file-fixture-token')

    def test_environment_api_base_and_no_token_means_no_header(self):
        with api(lambda h, _: reply(h)) as (url, calls):
            result = self.run_cli('library', SPRITESMITH_API_BASE=url)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn('Authorization', calls[0][2])

    def test_unauthorized_explains_sign_in_and_hides_server_details(self):
        def responder(handler, _):
            if not auth_reply(handler):
                reply(handler, 401, {'error': TOKEN})
        with api(responder) as (url, _):
            for args in [(), ('login', '--no-browser')]:
                if args:
                    self.ok(url, *args)
                result = self.run_cli('--api', url, 'library')
                self.assertEqual(result.returncode, 1)
                self.assertIn('spritesmith login', result.stderr)
                self.assertNotIn(TOKEN, result.stderr + result.stdout)

    def test_error_statuses_keep_the_server_message(self):
        for status, body, media in [(409, {'error': {'message': 'revision moved'}}, 'application/json'), (500, b'plain failure', 'text/plain'), (404, b'', 'text/plain')]:
            with self.subTest(status=status), api(lambda h, _: reply(h, status, body, media)) as (url, _):
                result = self.run_cli('--api', url, 'library')
                self.assertEqual(result.returncode, 1)
                error = json.loads(result.stdout)['error']
                self.assertEqual(error['status'], status)
                self.assertEqual(error['message'], {409: 'revision moved', 500: 'plain failure', 404: 'API returned status 404'}[status])

    def test_redirects_are_never_followed(self):
        with api(lambda h, _: reply(h)) as (other, other_calls):
            for location in ['/next', other + '/capture']:
                def responder(handler, _):
                    if handler.path.endswith('/library'):
                        reply(handler, 307, b'', Location=location)
                    else:
                        auth_reply(handler)
                with self.subTest(location=location), api(responder) as (url, calls):
                    self.ok(url, 'login', '--no-browser')
                    result = self.run_cli('--api', url, 'library')
                    self.assertEqual(result.returncode, 1)
                    self.assertEqual(json.loads(result.stdout)['error']['status'], 307)
                    self.assertEqual(len(calls), 3)
            with api(lambda h, _: reply(h, 307, b'', Location=other + '/device')) as (url, calls):
                self.assertEqual(self.run_cli('--api', url, 'login', '--no-browser').returncode, 1)
                self.assertEqual(len(calls), 1)
            self.assertEqual(other_calls, [])

    def test_untrusted_transport_and_api_url_credentials_are_refused(self):
        for base in ['http://remote.invalid', f'https://user:{TOKEN}@example.com']:
            result = self.run_cli('--api', base, 'library')
            self.assertEqual(result.returncode, 1)
            self.assertNotIn(TOKEN, result.stderr + result.stdout)

    def test_device_login_workspace_and_logout_with_proxy_prefix(self):
        errors = ['authorization_pending']
        def responder(handler, _):
            if not auth_reply(handler, errors=errors):
                reply(handler)
        with api(responder) as (url, calls):
            root = url + '/api'
            explicit = root + '/orgs/override'
            result = self.run_cli('--api', explicit, 'login', '--no-browser')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(result.stdout)['result'], {'username': ACCOUNT['username']})
            self.assertIn(url + '/device', result.stderr)
            self.assertIn(USER_CODE, result.stderr)
            self.assertNotIn(USER_CODE, result.stdout)
            for private in [TOKEN, DEVICE_CODE]:
                self.assertNotIn(private, result.stdout + result.stderr)
            self.assertEqual([p for _, p, _, _ in calls], [
                '/api/v1/cli/device', '/api/v1/cli/token', '/api/v1/cli/token'])
            self.assertTrue(all('Authorization' not in headers for _, _, headers, _ in calls))
            self.assertEqual(json.loads(calls[1][3]), {'device_code': DEVICE_CODE})

            self.assertEqual(self.ok(explicit, 'whoami'), ACCOUNT)
            self.assertEqual(self.ok(root, 'workspace', 'list')['selected'], 'personal')
            self.assertEqual(self.ok(root, 'workspace', 'use', 'Fixture Studio')['selected'], ORG_ID)
            self.assertEqual(self.ok(root, 'workspace', 'list')['selected'], ORG_ID)
            self.ok(root, 'sprite', 'get', 'hero')
            self.assertEqual(calls[-1][1], f'/api/orgs/{ORG_ID}/v1/library/sprites/hero')
            self.assertEqual(calls[-1][2]['Authorization'], 'Bearer ' + TOKEN)
            self.ok(explicit, 'library')
            self.assertEqual(calls[-1][1], '/api/orgs/override/v1/library')
            self.ok(explicit, 'workspace', 'use', 'personal')
            self.assertEqual(calls[-1][1], '/api/v1/cli/whoami')
            self.ok(root, 'library')
            self.assertEqual(calls[-1][1], '/api/v1/library')
            count = len(calls)
            result = self.run_cli('--api', root, 'login', '--no-browser')
            self.assertEqual(result.returncode, 1)
            self.assertIn('spritesmith logout', result.stderr)
            self.assertEqual(len(calls), count + 1)
            self.assertEqual(calls[-1][1], '/api/v1/cli/whoami')
            self.ok(explicit, 'logout')
            self.assertEqual(calls[-1][1], '/api/v1/cli/logout')
            self.assertEqual(calls[-1][2]['Authorization'], 'Bearer ' + TOKEN)
            self.assertEqual(self.run_cli('--api', root, 'whoami').returncode, 1)
            self.ok(root, 'logout')
            self.ok(root, 'library')
            self.assertNotIn('Authorization', calls[-1][2])

    def test_polling_handles_denial_slowdown_expiry_and_untrusted_browser(self):
        cases = [
            (['access_denied'], None, 30, 'denied', 2),
            (['slow_down', 'access_denied'], None, 3, 'expired', 2),
            ([], None, 1, 'expired', 1),
            ([], 'https://example.invalid/device', 30, 'untrusted', 1),
        ]
        for errors, address, expires, expected, requests in cases:
            def responder(handler, _):
                auth_reply(handler, errors=errors, address=address, expires_in=expires)
            with self.subTest(expected=expected), api(responder) as (url, calls):
                result = self.run_cli('--api', url, 'login', '--no-browser')
                self.assertEqual(result.returncode, 1)
                self.assertIn(expected, result.stderr)
                self.assertNotIn(DEVICE_CODE, result.stderr + result.stdout)
                self.assertEqual(len(calls), requests)

    def test_session_isolated_by_origin_and_config_directory(self):
        def responder(handler, _):
            if not auth_reply(handler):
                reply(handler)
        with api(responder) as (url, calls), api(lambda h, _: reply(h)) as (other, others):
            self.ok(url, 'login', '--no-browser')
            self.ok(other, 'library')
            self.assertNotIn('Authorization', others[-1][2])
            self.ok(url.replace('127.0.0.1', 'localhost'), 'library')
            self.assertNotIn('Authorization', calls[-1][2])
            self.ok(url, 'library', SPRITESMITH_CONFIG_DIR=str(self.root / 'other'))
            self.assertNotIn('Authorization', calls[-1][2])
            self.ok(url, 'library')
            self.assertEqual(calls[-1][2]['Authorization'], 'Bearer ' + TOKEN)
            self.ok(url, 'logout')

    def test_login_replaces_a_revoked_session(self):
        revoked = False
        def responder(handler, _):
            if revoked and handler.path == '/v1/cli/whoami':
                reply(handler, 401, {'error': TOKEN})
            else:
                auth_reply(handler)
        with api(responder) as (url, calls):
            self.ok(url, 'login', '--no-browser')
            revoked = True
            self.ok(url, 'login', '--no-browser')
            self.assertEqual([p for _, p, _, _ in calls], [
                '/v1/cli/device', '/v1/cli/token', '/v1/cli/whoami',
                '/v1/cli/device', '/v1/cli/token',
            ])
            revoked = False
            self.assertEqual(self.ok(url, 'whoami'), ACCOUNT)
            self.ok(url, 'logout')

    def test_logout_retries_transient_failure_and_removes_expired_session(self):
        statuses = [503, 401]
        def responder(handler, _):
            if handler.path == '/v1/cli/logout':
                reply(handler, statuses.pop(0), {'error': TOKEN})
            else:
                auth_reply(handler)
        with api(responder) as (url, calls):
            self.ok(url, 'login', '--no-browser')
            result = self.run_cli('--api', url, 'logout')
            self.assertEqual(result.returncode, 1)
            self.assertNotIn(TOKEN, result.stdout + result.stderr)
            self.assertEqual(self.ok(url, 'whoami'), ACCOUNT)
            self.ok(url, 'logout')
            self.assertEqual(calls[-1][2]['Authorization'], 'Bearer ' + TOKEN)
            self.assertEqual(self.run_cli('--api', url, 'whoami').returncode, 1)

    @unittest.skipUnless(os.name == 'posix' and os.uname().sysname == 'Linux', 'Linux credential helper')
    def test_credential_store_outage_does_not_switch_to_file_fallback(self):
        helper = self.root / self.write('secret-tool', """#!/bin/sh
printf '%s\n' "$*" >> helper-args
case "$1" in
    store) /bin/cat > native-test-session ;;
    lookup) test -f native-test-session && /bin/cat native-test-session ;;
    clear) /bin/rm -f native-test-session ;;
esac
""")
        helper.chmod(0o700)
        with api(lambda h, _: auth_reply(h)) as (url, calls):
            self.ok(url, 'login', '--no-browser')
            config = Path(self.env['SPRITESMITH_CONFIG_DIR']) / 'sessions'
            self.assertEqual(list(config.glob('session-*.json')), [])
            self.assertNotIn(TOKEN, (self.root / 'helper-args').read_text())
            self.assertEqual(self.ok(url, 'whoami'), ACCOUNT)
            helper.chmod(0o600)
            count = len(calls)
            for args in [('login', '--no-browser'), ('whoami',), ('logout',)]:
                result = self.run_cli('--api', url, *args)
                self.assertEqual(result.returncode, 1)
                self.assertIn('OS credential store', result.stderr)
                self.assertNotIn(TOKEN, result.stderr + result.stdout)
            self.assertEqual(len(calls), count)
            self.assertEqual(list(config.glob('session-*.json')), [])
            helper.chmod(0o700)
            self.ok(url, 'logout')
            self.assertFalse((self.root / 'native-test-session').exists())

    @unittest.skipUnless(os.name == 'posix' and os.uname().sysname == 'Linux', 'Linux file fallback')
    def test_failed_session_save_revokes_the_new_credential(self):
        config = Path(self.env['SPRITESMITH_CONFIG_DIR']) / 'sessions'
        config.mkdir(parents=True)
        config.chmod(0o755)
        with api(lambda h, _: auth_reply(h)) as (url, calls):
            result = self.run_cli('--api', url, 'login', '--no-browser')
            self.assertEqual(result.returncode, 1)
            self.assertIn('owner-only directory', result.stderr)
            self.assertNotIn(TOKEN, result.stderr + result.stdout)
            self.assertEqual(calls[-1][1], '/v1/cli/logout')
            self.assertEqual(calls[-1][2]['Authorization'], 'Bearer ' + TOKEN)
            self.assertEqual(list(config.iterdir()), [])

    @unittest.skipUnless(os.name == 'posix' and os.uname().sysname == 'Linux', 'Linux file fallback')
    def test_fallback_uses_atomic_owner_only_storage_and_refuses_symlinks(self):
        with api(lambda h, _: auth_reply(h)) as (url, calls):
            signed_in = self.run_cli('--api', url, 'login', '--no-browser')
            self.assertEqual(signed_in.returncode, 0, signed_in.stderr)
            self.assertIn('credential store is unavailable', signed_in.stderr)
            config = Path(self.env['SPRITESMITH_CONFIG_DIR']) / 'sessions'
            path, = config.glob('session-*.json')
            # A change of digest provider must preserve the previous CLI's session keys.
            key = sha256(url.encode() + b'\0' + os.fsencode(config.parent)).hexdigest()
            self.assertEqual(path.name, f'session-{key}.json')
            self.assertEqual(config.stat().st_mode & 0o777, 0o700)
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.ok(url, 'workspace', 'use', ORG_ID)
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertEqual(list(config.glob('.session-*.tmp')), [])
            count = len(calls)
            path.chmod(0o644)
            self.assertEqual(self.run_cli('--api', url, 'whoami').returncode, 1)
            self.assertEqual(len(calls), count)
            path.chmod(0o600)
            moved = path.with_suffix('.backup')
            path.rename(moved)
            path.symlink_to(moved)
            self.assertEqual(self.run_cli('--api', url, 'whoami').returncode, 1)
            self.assertEqual(len(calls), count)
            path.unlink()
            moved.rename(path)
            self.ok(url, 'logout')
            self.assertFalse(path.exists())


    def test_working_copy_remembers_scope_and_only_sends_changed_fields(self):
        source = self.sprite_document()
        source['animations']['walk'] = dict(source['animations']['idle'])
        remote = {'doc': source, 'revision': 8}
        prefix = f'/orgs/{ORG_ID}/v1/library'

        def responder(handler, calls):
            path = urlsplit(handler.path).path
            if path == prefix + '/sprites/beacon/source':
                reply(handler, body={'source': self.sprite_text(remote['doc']), 'revision': remote['revision']})
            elif path == prefix + '/proposals':
                reply(handler, body={'id': 'proposal-1'})
            elif path == prefix + '/changesets':
                body = json.loads(calls[-1][3])
                remote['doc']['animations']['idle'].update(body['ops'][0]['anim'])
                remote['revision'] += 1
                reply(handler, body={'revision': remote['revision'], 'batch': body['batch'], 'writer': body['session']})
            elif path == prefix + '/reservations':
                reply(handler)
            else:
                reply(handler, 404)

        with api(responder) as (url, calls):
            pulled = self.ok(url + f'/orgs/{ORG_ID}', 'pull', 'beacon')
            other = self.ok(url + f'/orgs/{ORG_ID}', 'pull', 'beacon', '--out', 'alternate.ts')
            self.assertEqual(pulled['workspace'], ORG_ID)
            self.assertNotEqual(pulled['session'], other['session'])
            self.assertEqual(pulled['revision'], 8)
            local = self.sprite_document()
            local['animations']['walk'] = dict(local['animations']['idle'])
            local['animations']['idle']['label'] = 'Pause'
            self.write('beacon.spritesmith.ts', self.sprite_text(local))
            remote['doc']['animations']['walk']['label'] = 'Editor changed walk'
            remote['revision'] = 9
            self.ok(url, 'push', 'beacon', '--propose', '--batch', 'approval')
            self.assertEqual(calls[-1][:2], ('POST', prefix + '/proposals'))
            self.assertEqual(json.loads(calls[-1][3])['base_revision'], 8)
            self.ok(url, 'push', 'beacon', '--summary', 'Rename idle')
            self.assertEqual([(method, path) for method, path, _, _ in calls[-3:]], [
                ('POST', prefix + '/reservations'),
                ('POST', prefix + '/changesets'),
                ('DELETE', prefix + '/reservations'),
            ])
            reservation = json.loads(calls[-3][3])
            body = json.loads(calls[-2][3])
            self.assertEqual(reservation, {'resource': 'anim:beacon/idle', 'session': pulled['session']})
            self.assertEqual(body, {
                'base_revision': 8, 'author': 'agent', 'summary': 'Rename idle',
                'session': pulled['session'], 'batch': pulled['batch'],
                'ops': [{'op': 'anim.put', 'sprite': 'beacon', 'clip': 'idle', 'anim': {'label': 'Pause'}}],
            })
            calls_before = len(calls)
            self.assertFalse(self.ok(url, 'push', 'beacon')['changed'])
            self.assertEqual(len(calls), calls_before)
            local['animations']['walk']['label'] = 'Stale local walk'
            self.write('beacon.spritesmith.ts', self.sprite_text(local))
            error = self.run_cli('--api', url, 'push', 'beacon')
            self.assertEqual(error.returncode, 1)
            self.assertIn('has not seen', error.stderr)
            self.assertEqual(calls[-1][:2], ('GET', prefix + '/sprites/beacon/source'))

    def test_history_diff_checkpoint_and_restore_confirmation(self):
        original = self.sprite_document()
        changed = self.sprite_document()
        changed['animations']['idle']['label'] = 'New label'
        deleted = False

        def responder(handler, calls):
            parsed = urlsplit(handler.path)
            path = parsed.path.removeprefix('/v1/library/sprites/beacon/versions')
            if path == '':
                reply(handler, body={'current': 3 if deleted else 2, 'revision': 12 if deleted else 11, 'nextBefore': 2,
                                     'versions': [{'version': 2, 'summary': 'Rename'}]})
            elif path in ('/1', '/2'):
                n = int(path[1:])
                reply(handler, body={'version': n, 'document': original if n == 1 else changed,
                                     'assets': [], 'rules': {}})
            elif path == '/2/checkpoint' and handler.command == 'POST':
                reply(handler, body={'revision': 11, 'version': 2, 'checkpoint': json.loads(calls[-1][3])['name']})
            elif path == '/3' and handler.command == 'GET':
                reply(handler, body={'version': 3, 'document': None, 'assets': [], 'rules': {}})
            elif path == '/1/restore' and handler.command == 'POST':
                reply(handler, body={'revision': 12, 'version': 3, 'restoredFrom': 1})
            else:
                reply(handler, 404)

        with api(responder) as (url, calls):
            history = self.ok(url, 'history', 'beacon', '--before', 'v12', '--limit', '2')
            self.assertEqual(history['current'], 2)
            self.assertEqual(parse_qs(urlsplit(calls[0][1]).query), {'before': ['12'], 'limit': ['2']})
            diff = self.ok(url, 'diff', 'beacon', 'v1', 'v2')
            self.assertEqual(diff['changes']['animations'], [{
                'id': 'idle', 'change': 'changed', 'fields': [{
                    'id': 'label', 'change': 'changed', 'before': original['animations']['idle']['label'],
                    'after': 'New label',
                }],
            }])
            preview = self.ok(url, 'restore', 'beacon', 'v1', '--clip', 'idle')
            self.assertTrue(preview['dry_run'])
            self.assertEqual(preview['confirmation'], 'cli')
            self.assertEqual(preview['expected_revision'], 11)
            whole = self.ok(url, 'restore', 'beacon', 'v1')
            self.assertEqual(whole['confirmation'], 'studio')
            unavailable = self.run_cli('--api', url, 'restore', 'beacon', 'v1', '--confirm', '--expected-revision', '11')
            self.assertEqual(unavailable.returncode, 2)
            self.assertIn('Studio History', unavailable.stderr)
            self.assertTrue(all(call[0] == 'GET' for call in calls))
            rejected = self.run_cli('--api', url, 'restore', 'beacon', 'v1', '--clip', 'idle',
                                    '--confirm', '--expected-revision', '10')
            self.assertEqual(json.loads(rejected.stdout)['error']['status'], 409)
            self.assertTrue(all(call[0] == 'GET' for call in calls))
            invalid = self.run_cli('--api', url, 'restore', 'beacon', 'v1', '--confirm')
            self.assertEqual(invalid.returncode, 2)
            restored = self.ok(url, 'restore', 'beacon', 'v1', '--clip', 'idle',
                               '--confirm', '--expected-revision', '11')
            self.assertEqual(restored['restoredFrom'], 1)
            self.assertEqual(json.loads(calls[-1][3]) | {'session': None},
                             {'base_revision': 11, 'confirm': True, 'clip': 'idle', 'session': None})
            self.assertEqual(self.ok(url, 'checkpoint', 'beacon', 'Reviewed')['checkpoint'], 'Reviewed')
            self.assertEqual(json.loads(calls[-1][3])['base_revision'], 11)
            deleted = True
            recovery = self.ok(url, 'restore', 'beacon', 'v1')
            self.assertTrue(recovery['current_deleted'])
            self.assertIn('Recently deleted', recovery['studio_action'])
            self.assertEqual(recovery['changes']['animations'][0]['change'], 'added')
            invalid = self.run_cli('--api', url, 'restore', 'beacon', 'v3')
            self.assertEqual(invalid.returncode, 1)
            self.assertIn('before the sprite was deleted', invalid.stderr)

    def test_game_packages_pin_versions_check_hash_and_keep_unrelated_outputs(self):
        import io
        from zipfile import ZIP_STORED, ZipFile, ZipInfo

        def archive(contents):
            data = io.BytesIO()
            with ZipFile(data, 'w') as out:
                out.writestr(ZipInfo('manifest.json'), contents, compress_type=ZIP_STORED)
            return data.getvalue()

        archives = {2: archive('v2'), 3: archive('v3'), 4: archive('v4')}
        current = 2
        prefix = f'/orgs/{ORG_ID}/v1/library/sprites/beacon/versions'

        def responder(handler, _):
            if handler.path == prefix:
                reply(handler, body={'current': current, 'revision': 11, 'versions': []})
            elif handler.path.startswith(prefix + '/') and handler.path.endswith('/export'):
                n = int(handler.path.split('/')[-2])
                reply(handler, body=archives[n], content_type='application/zip')
            else:
                reply(handler, 404)

        self.write('spritesmith.toml', f'workspace = "{ORG_ID}"\n[sprites.beacon]\noutput = "art/beacon.zip"\n')
        lock = self.root / 'spritesmith.lock'
        package = self.root / 'art/beacon.zip'
        with api(responder) as (url, calls):
            bad = self.run_cli('--api', url, 'sync', '--locked')
            self.assertEqual(bad.returncode, 1)
            self.assertFalse(calls)
            pinned = self.ok(url, 'sync')
            self.assertEqual(pinned['sprites']['beacon']['version'], 2)
            self.assertEqual(pinned['sprites']['beacon']['sha256'], sha256(archives[2]).hexdigest())
            self.assertEqual(package.read_bytes(), archives[2])
            lock2 = lock.read_bytes()
            current = 3
            self.assertEqual(self.ok(url, 'outdated')['outdated'][0]['current'], 3)
            package.unlink()
            calls_before = len(calls)
            self.ok(url, 'sync', '--locked')
            self.assertEqual([call[1] for call in calls[calls_before:]], [prefix + '/2/export'])
            self.assertEqual(package.read_bytes(), archives[2])
            self.assertEqual(lock.read_bytes(), lock2)
            # A teammate can commit a newer lock while this checkout still has v2.
            lock.write_text(lock2.decode().replace('version = 2', 'version = 3').replace(
                sha256(archives[2]).hexdigest(), sha256(archives[3]).hexdigest()))
            self.assertFalse(self.ok(url, 'sync', '--locked')['lock_changed'])
            self.assertEqual(package.read_bytes(), archives[3])
            lock.write_bytes(lock2)
            self.assertFalse(self.ok(url, 'sync', '--locked')['lock_changed'])
            self.assertEqual(package.read_bytes(), archives[2])
            self.assertEqual(self.ok(url, 'update', 'beacon')['sprites']['beacon']['version'], 3)
            self.assertEqual(package.read_bytes(), archives[3])
            current = 4
            package.write_bytes(b'local file')
            rejected = self.run_cli('--api', url, 'update', 'beacon')
            self.assertEqual(rejected.returncode, 1)
            self.assertIn('untracked or locally changed bytes', rejected.stderr)
            self.assertEqual(package.read_bytes(), b'local file')
            self.assertIn('version = 3', lock.read_text())
            package.unlink()
            archives[3] = archive('changed bytes for a pinned version')
            error = self.run_cli('--api', url, 'sync', '--locked')
            self.assertEqual(error.returncode, 1)
            self.assertIn('SHA-256 mismatch', error.stderr)
            self.assertFalse(package.exists())

    def test_export_token_stays_on_bound_export_requests_and_redacts_errors(self):
        token = 'sse_' + 'A' * 43
        archive = b'PK\x05\x06' + bytes(18)
        reject = False

        def responder(handler, _):
            if reject:
                reply(handler, 403, {'message': f'Unauthorized credential {token}'})
            elif handler.path == '/v1/library/sprites/beacon/versions/2/export':
                reply(handler, body=archive, content_type='application/zip')
            else:
                reply(handler, body={'versions': []})

        self.write('spritesmith.toml', '[sprites.beacon]\noutput = "art/beacon.zip"\n')
        self.write('spritesmith.lock', 'schema = 1\n[sprites.beacon]\nworkspace = "personal"\n'
                   f'version = 2\noutput = "art/beacon.zip"\nsha256 = "{sha256(archive).hexdigest()}"\n')
        with api(responder) as (url, calls):
            plain = dict(SPRITESMITH_EXPORT_TOKEN=token)
            bound = plain | dict(SPRITESMITH_EXPORT_TOKEN_API_BASE=url)
            bad = self.run_cli('--api', url, 'sync', '--locked', **plain)
            self.assertEqual(bad.returncode, 1)
            self.assertFalse(calls)
            self.ok(url + f'/orgs/{ORG_ID}', 'sync', '--locked', **bound)
            self.assertEqual([(method, path, headers.get('Authorization')) for method, path, headers, _ in calls], [
                ('GET', '/v1/library/sprites/beacon/versions/2/export', 'Bearer ' + token),
            ])
            self.ok(url, 'history', 'beacon', **bound)
            self.assertIsNone(calls[-1][2].get('Authorization'))
            (self.root / 'art/beacon.zip').unlink()
            reject = True
            bad = self.run_cli('--api', url, 'sync', '--locked', **bound)
            self.assertEqual(bad.returncode, 1)
            self.assertNotIn(token, bad.stdout + bad.stderr)

    def test_game_outputs_reject_traversal_and_symlink_directories(self):
        reject = ('../beacon.zip', 'art/../../beacon.zip', 'art//beacon.zip', '/beacon.zip',
                  '.git/objects/beacon.zip', 'art/COM1.zip')
        with api(lambda h, _: reply(h, 404)) as (url, calls):
            for path in reject:
                self.write('spritesmith.toml', f'[sprites.beacon]\noutput = "{path}"\n')
                self.assertEqual(self.run_cli('--api', url, 'sync').returncode, 1, path)
            if os.name != 'nt':
                (self.root / 'redirect').mkdir()
                (self.root / 'art').symlink_to('redirect', target_is_directory=True)
                self.write('spritesmith.toml', '[sprites.beacon]\noutput = "art/beacon.zip"\n')
                self.write('spritesmith.lock', 'schema = 1\n[sprites.beacon]\nworkspace = "personal"\n'
                           f"version = 2\noutput = \"art/beacon.zip\"\nsha256 = \"{'0' * 64}\"\n")
                self.assertEqual(self.run_cli('--api', url, 'sync', '--locked').returncode, 1)
                self.assertFalse((self.root / 'redirect/beacon.zip').exists())
            self.assertFalse(calls)

    @staticmethod
    def sprite_document():
        source = SOURCE.read_text().strip()
        return json.loads(source.removeprefix('export default defineSprite(').removesuffix(');'))

    @staticmethod
    def sprite_text(document):
        return 'export default defineSprite(' + json.dumps(document) + ');\n'


if __name__ == '__main__':
    unittest.main(verbosity=2)
