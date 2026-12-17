#!/usr/bin/env python3
"""Run the real server with the synthetic library on this Mac, for measurements.

    python3 apple/Scripts/library-server.py          # 250,000 tracks, reused next time
    python3 apple/Scripts/library-server.py --reset  # throw everything away first

PostgreSQL runs in a container (podman or docker), the server is built from this
checkout. Both listen on loopback only. Providers, subscriptions, update checks
and all background changes to the library are off. Nothing here ever talks to a
real installation. The first start seeds the library of
backend/internal/database/dbtest and gives every release with tracks a cover;
everything is kept in ~/Library/Caches/ytmdl-library-server and a container volume.
Another --dir has a container and a volume of its own.

Loopback hides what a network costs. The same server also answers on the next
port as if it were far away: every packet takes half of --latency. Only opening a
connection is free, so each new one is a round trip too fast.

Sign in with the account below. It exists in this database only.
"""
import argparse
import asyncio
import fcntl
import hashlib
import http.cookiejar
import json
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

REPOSITORY = pathlib.Path(__file__).resolve().parents[2]
BACKEND = REPOSITORY / 'backend'
USERNAME, PASSWORD = 'fixture', 'fixture-library-only'
NAME = 'ytmdl-library-server'
DATA = pathlib.Path.home() / 'Library/Caches' / NAME
IMAGE = 'docker.io/library/postgres:18-alpine'


def run(*command, **options):
    return subprocess.run([str(part) for part in command], check=True, **options)


def engine():
    for name in ('podman', 'docker'):
        if shutil.which(name):
            return name
    sys.exit('podman or docker is needed for PostgreSQL')


def start_database(tool, name, port, reset):
    subprocess.run([tool, 'rm', '-f', name], capture_output=True)
    if reset:
        subprocess.run([tool, 'volume', 'rm', name], capture_output=True)
    run(tool, 'run', '-d', '--name', name, '-p', f'127.0.0.1:{port}:5432', '-v', f'{name}:/var/lib/postgresql',
        '-e', 'POSTGRES_USER=fixture', '-e', 'POSTGRES_PASSWORD=fixture', '-e', 'POSTGRES_DB=fixture',
        '--shm-size', '512m', IMAGE, stdout=subprocess.DEVNULL)
    for _ in range(60):
        # Over TCP: the socket also answers during the first initialisation.
        if subprocess.run([tool, 'exec', name, 'pg_isready', '-h', '127.0.0.1', '-U', 'fixture'], capture_output=True).returncode == 0:
            return
        time.sleep(1)
    sys.exit('PostgreSQL did not start')


def build(directory):
    """Build the server and the seeder, which only pretends to be in the backend."""
    run('go', 'build', '-o', directory / 'server', './cmd/server', cwd=BACKEND)
    seeder = BACKEND / 'cmd' / 'apple-library-seed' / 'main.go'
    with tempfile.NamedTemporaryFile('w', suffix='.json') as overlay:
        json.dump({'Replace': {str(seeder): str(pathlib.Path(__file__).parent / 'library-server' / 'seed.go')}}, overlay)
        overlay.flush()
        run('go', 'build', '-overlay', overlay.name, '-o', directory / 'seed', './cmd/apple-library-seed', cwd=BACKEND)


def environment(data, port, database_port):
    # From scratch, so that no setting of this shell reaches the server.
    return {
        'PATH': os.environ['PATH'], 'HOME': str(data), 'TMPDIR': str(data / 'tmp'),
        'MUSICDL_DATABASE_URL': f'postgres://fixture:fixture@127.0.0.1:{database_port}/fixture?sslmode=disable',
        'MUSICDL_LISTEN_ADDR': f'127.0.0.1:{port}',
        'MUSICDL_LIBRARY': str(data / 'library'), 'MUSICDL_STAGING_DIR': str(data / 'staging'),
        'MUSICDL_COOKIE_DIR': str(data / 'cookies'), 'MUSICDL_COVER_CACHE_DIR': str(data / 'covers'),
        'YTDM_TEMP_DIR': str(data / 'tmp'), 'YTDM_LOG_FORMAT': 'json',
        'MUSICDL_LIBRARY_MIN_FREE_BYTES': '0', 'MUSICDL_STAGING_MIN_FREE_BYTES': '0',
        'MUSICDL_LIBRARY_AUTO_RENAME': 'false', 'MUSICDL_LIBRARY_IDENTITY_MIGRATION': 'false',
        'MUSICDL_LIBRARY_LYRICS_ENABLED': 'false', 'MUSICDL_GENIUS_ENABLED': 'false',
        'MUSICDL_SUBSCRIPTIONS_ENABLED': 'false', 'MUSICDL_UPDATE_CHECKS_ENABLED': 'false',
        'YTDM_DEEZER_ENABLED': 'false', 'YTDM_YOUTUBE_ENABLED': 'false',
        'YTDM_SOUNDCLOUD_ENABLED': 'false', 'YTDM_SPOTIFY_ENABLED': 'false',
        # The server insists on one metadata provider: this one ends at a closed port.
        'YTDM_YTMUSIC_ENABLED': 'true', 'YTDM_YTMUSIC_BASE_URL': 'http://127.0.0.1:9',
        'HTTP_PROXY': 'http://127.0.0.1:9', 'HTTPS_PROXY': 'http://127.0.0.1:9',
    }


def create_account(origin, log, server):
    """Sign in, or set the account up with the token from the server's log."""
    jar = http.cookiejar.CookieJar()
    opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))

    def call(path, body=None):
        headers = {'Content-Type': 'application/json'}
        headers.update({'X-CSRF-Token': c.value for c in jar if c.name == 'ytmdl_csrf'})
        request = urllib.request.Request(origin + '/api/v1' + path, headers=headers,
                                         data=None if body is None else json.dumps(body).encode())
        return json.load(opener.open(request, timeout=30))

    for _ in range(120):
        try:
            call('/auth/status')
            break
        except OSError:
            if server.poll() is not None:
                break
            time.sleep(1)
    if server.poll() is not None:
        sys.exit(f'the server did not start, see {log}')
    token = None
    for line in log.read_text().splitlines():
        try:
            token = json.loads(line).get('setup_token', token)
        except ValueError:
            continue
    if token:
        call('/auth/setup', {'username': USERNAME, 'password': PASSWORD, 'setup_token': token})
    else:
        call('/auth/login', {'username': USERNAME, 'password': PASSWORD})
    return call('/health')['data']


def serve_distant(port, target, latency):
    """Forward port to target and deliver everything late, in order."""
    async def forward(reader, writer):
        queue = asyncio.Queue()

        async def deliver():
            while (item := await queue.get()) is not None:
                due, data = item
                await asyncio.sleep(max(0, due - time.monotonic()))
                writer.write(data)
                await writer.drain()
            writer.close()

        delivery = asyncio.create_task(deliver())
        try:
            while data := await reader.read(65536):
                queue.put_nowait((time.monotonic() + latency / 2, data))
        except OSError:
            pass
        queue.put_nowait(None)
        await asyncio.gather(delivery, return_exceptions=True)

    async def accept(reader, writer):
        upstream_reader, upstream_writer = await asyncio.open_connection('127.0.0.1', target)
        await asyncio.gather(forward(reader, upstream_writer), forward(upstream_reader, writer))

    async def serve():
        try:
            server = await asyncio.start_server(accept, '127.0.0.1', port)
        except OSError as error:
            failure.append(error)
            return
        finally:
            ready.set()
        async with server:
            await server.serve_forever()

    ready, failure = threading.Event(), []
    threading.Thread(target=lambda: asyncio.run(serve()), daemon=True).start()
    ready.wait()
    if failure:
        sys.exit(f'port {port} for the distant server is not free')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--port', type=int, default=59590, help='and the next one for the distant server')
    parser.add_argument('--latency', type=float, default=60, help='round trip to the distant server in milliseconds')
    parser.add_argument('--database-port', type=int, default=59595)
    parser.add_argument('--scale', type=float, default=1, help='fraction of 250,000 tracks, only with a new library')
    parser.add_argument('--reset', action='store_true')
    parser.add_argument('--dir', type=pathlib.Path, default=DATA)
    options = parser.parse_args()

    data, tool = options.dir.resolve(), engine()
    name = NAME if data == DATA else NAME + '-' + hashlib.sha256(str(data).encode()).hexdigest()[:12]
    data.parent.mkdir(parents=True, exist_ok=True)
    # Beside the directory, which a reset removes. Held until this process ends.
    lock = data.with_name(data.name + '.lock').open('w')
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        sys.exit(f'another library-server.py is using {data}')
    made, seeded = data / 'made-by-library-server', data / 'seeded'
    # A directory that was moved, or another engine, has no volume to go with it.
    stored = subprocess.run([tool, 'volume', 'inspect', name], capture_output=True).returncode == 0
    reset = options.reset or not seeded.exists() or not stored
    if reset and data.exists():
        if data != DATA and not made.exists() and not seeded.exists() and any(data.iterdir()):
            sys.exit(f'{data} exists and was not made by this script')
        # First, so that half a library is never taken for a whole one.
        seeded.unlink(missing_ok=True)
        shutil.rmtree(data)
    for folder in ('library', 'staging', 'cookies', 'covers', 'tmp'):
        (data / folder).mkdir(parents=True, exist_ok=True)
    made.touch()

    env = environment(data, options.port, options.database_port)
    build(data)
    server = None
    ends = (signal.SIGTERM, signal.SIGHUP)

    def end(*_):
        # A closing terminal sends two: the second must not stop the cleanup.
        for number in ends:
            signal.signal(number, signal.SIG_IGN)
        sys.exit(0)

    for number in ends:
        signal.signal(number, end)
    try:
        start_database(tool, name, options.database_port, reset)
        if reset:
            run(data / 'seed', '-library', data / 'library', env=env | {'MUSICDL_LIBRARY_SCALE': str(options.scale)})
            seeded.write_text(str(options.scale))
        log = data / 'server.log'
        with log.open('w') as output:
            server = subprocess.Popen([data / 'server'], cwd=data, env=env, stdout=output, stderr=output)
        health = create_account(f'http://127.0.0.1:{options.port}', log, server)
        serve_distant(options.port + 1, options.port, options.latency / 1000)
        print(f'server {health["version"]} with scale {seeded.read_text()}: http://127.0.0.1:{options.port}, '
              f'{options.latency:.0f} ms away: http://127.0.0.1:{options.port + 1}', flush=True)
        server.wait()
        sys.exit(f'the server stopped, see {log}')
    except KeyboardInterrupt:
        pass
    finally:
        if server and server.poll() is None:
            server.terminate()
            server.wait(30)
        subprocess.run([tool, 'stop', name], capture_output=True)


if __name__ == '__main__':
    main()
