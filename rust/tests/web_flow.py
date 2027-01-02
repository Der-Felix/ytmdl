"""Fresh Rust server and WASM client with a disposable DB.

WEB_BROWSER selects chromium (default), firefox or webkit. WEB_TEST_SCOPE=audio plays
generated silent files in the real player, every other scope plays nothing. Needs PostgreSQL 18 tools on PATH.
"""
import base64
import os
from pathlib import Path
import secrets
import socket
import subprocess as sp
import sys
import time
from worker_flow import isolated, free_port

SCOPE = os.environ.get("WEB_TEST_SCOPE", "full")
CODECS = dict(mp3="libmp3lame", flac="flac", m4a="aac", opus="libopus")

def silence(library, env):
    """Twelve seconds of silence per format, and a file no browser can decode."""
    for name, codec in CODECS.items():
        path = library / f"silent.{name}"
        sp.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo",
                "-t", "12", "-c:a", codec, path], check=True, env=env)
        pcm = sp.check_output(["ffmpeg", "-v", "error", "-i", path, "-f", "s16le", "-"], env=env)
        assert len(pcm) > 48000 * 4 * 11 and not any(pcm), f"{name} is not silent"
    (library / "broken.mp3").write_bytes(bytes(4096))
    rows = [(name, f"silent.{name}") for name in CODECS] + [("defekt", "broken.mp3")]
    return "INSERT INTO artists(id,name,provider,source_id,created_at,updated_at) VALUES ('artist','Testgruppe','test','local',now(),now());" + "".join(
        f"""INSERT INTO tracks(id,artist_id,title,identity_key,duration_ms,created_at,updated_at)
            VALUES ('silent-{name}','artist','Stille {name}','{name}',12000,now()-{i}*interval '1 minute',now());
            INSERT INTO files(id,track_id,path,duration_ms,created_at,updated_at)
            VALUES ('file-{name}','silent-{name}','{path}',12000,now(),now());""" for i, (name, path) in enumerate(rows))

def run(root, env):
    profile = os.environ.get("WEB_SERVER_PROFILE", "debug")
    assert profile in ("debug", "release")
    binary = (Path("target") / profile / "ytmdl-server").resolve(strict=True)
    dist = Path("web/dist").resolve(strict=True)
    port = free_port()
    for folder in ("library", "staging"):
        (root / folder).mkdir()
    (root / "library/synthetic").mkdir()
    (root / "library/synthetic/cover.png").write_bytes(base64.b64decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="))
    token = root / "setup"
    token.write_text(secrets.token_hex(20))
    token.chmod(0o600)
    config = dict(env, MUSICDL_YTDLP="/usr/bin/false", MUSICDL_LIBRARY=str(root / "library"),
                  MUSICDL_STAGING_DIR=str(root / "staging"), YTMDL_RUST_WEB_ROOT=str(dist),
                  YTMDL_SETUP_TOKEN_FILE=str(token), YTMDL_RUST_MIGRATE="1",
                  YTMDL_AUTH_DATABASE_URL=f"postgresql://localhost/postgres?host={root}&sslmode=disable",
                  YTMDL_RUST_LISTEN=f"127.0.0.1:{port}", MUSICDL_UPDATE_CHECKS_ENABLED="false",
                  YTDM_DEEZER_API_BASE_URL="http://127.0.0.1:1", YTDM_YTMUSIC_BASE_URL="http://127.0.0.1:1",
                  YTMDL_RUST_LRCLIB="http://127.0.0.1:1/", MUSICDL_SUBSCRIPTIONS_ENABLED="false")
    proc = sp.Popen([binary, "serve"], env=config, cwd=root)
    try:
        for _ in range(300):
            assert proc.poll() is None, "server exited"
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                time.sleep(.05)
        sp.run(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root), "-d", "postgres",
                "-c", silence(root / "library", env) if SCOPE == "audio" else """INSERT INTO artist_subscriptions
                (id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at,download_priority,enabled)
                SELECT 'bench'||i,'deezer',i::text,'Test '||lpad(i::text,4,'0'),now()+interval '1 day',
                now(),now(),1,true FROM generate_series(1,1000) i;
                INSERT INTO artists(id,name,provider,source_id,created_at,updated_at)
                VALUES ('artist','Testgruppe','test','local',now(),now());
                INSERT INTO tracks(id,artist_id,title,identity_key,created_at,updated_at)
                SELECT 'track'||i,'artist','Testtitel '||lpad(i::text,4,'0'),'key'||i,now(),now()
                FROM generate_series(1,1000) i;
                INSERT INTO files(id,track_id,path,created_at,updated_at)
                SELECT 'file'||i,'track'||i,'synthetic/'||i,now(),now() FROM generate_series(1,1000) i;
                CREATE FUNCTION seed_users() RETURNS trigger LANGUAGE plpgsql AS $$
                BEGIN
                  INSERT INTO users (id,username,display_name,password_hash,role,enabled,created_at,updated_at)
                  SELECT 'u'||i,'fixture'||i,'Demo '||i,'disabled','user',false,
                    now()+i*interval '1 second',now() FROM generate_series(1,101) i;
                  RETURN NEW;
                END $$;
                CREATE TRIGGER add_users AFTER INSERT ON users FOR EACH ROW
                WHEN (NEW.username='local-test') EXECUTE FUNCTION seed_users()"""], env=env, check=True)
        # Firefox wants a profile folder of its own, never the one of the person testing.
        (root / "home/Library/Application Support").mkdir(parents=True)
        script = "web_audio" if SCOPE == "audio" else "web_flow"
        browser_env = dict(env, HOME=os.environ["HOME"], WEB_TEST_SCOPE=SCOPE,
                           CFFIXED_USER_HOME=str(root / "home"),
                           WEB_BROWSER=os.environ.get("WEB_BROWSER", "chromium"))
        if "PULSE_SERVER" in os.environ:
            browser_env["PULSE_SERVER"] = os.environ["PULSE_SERVER"]
        sp.run(["node", f"tests/{script}.mjs", str(port)], input=token.read_bytes(),
               env=browser_env, check=True, timeout=150)
        if SCOPE == "audio":
            plays = sp.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root),
                                     "-d", "postgres", "-c",
                                     "SELECT coalesce(sum(play_count), 0) FROM listening_history "
                                     "WHERE track_id='silent-mp3'"], env=env, text=True)
            assert int(plays) >= 1, "the MP3 play was not saved"
        if SCOPE == "full":
            sp.run(["node", "tests/long_lists/run.mjs", str(dist)],
                   env=browser_env, check=True, timeout=240)
        if SCOPE not in ("shell", "audio"):
            paused = sp.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root),
                                      "-d", "postgres", "-c",
                                      "SELECT count(*) FROM artist_subscriptions WHERE NOT enabled"],
                                     env=env, text=True)
            assert paused.strip() == "1000", "batch pause did not persist every row"
    finally:
        if sys.platform == "darwin" and (root / "home").exists():
            # macOS forbids deleting the folders it creates in a new home.
            sp.run(["chmod", "-RN", root / "home"], check=True)
        proc.terminate()
        proc.wait(timeout=15)
    assert proc.returncode == 0

if __name__ == "__main__":
    isolated(run)
