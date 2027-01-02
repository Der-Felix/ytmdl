"""Fresh Rust server and WASM client with a disposable DB.

WEB_BROWSER selects chromium (default), firefox or webkit. WEB_TEST_SCOPE=audio plays
generated silent files in the real player, every other scope plays nothing. WEB_TEST_SCOPE=pages measures every
page with a larger library (Chromium only). Needs PostgreSQL 18 tools on PATH.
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

# 20,000 titles, 2,000 albums, 500 artists, and for the first account 5,000 favorites, playlists and a history.
PAGES = """
INSERT INTO artists(id,name,provider,source_id,genres_json,created_at,updated_at)
SELECT 'artist'||i,'Gruppe '||i,'test','a'||i,jsonb_build_array('Genre '||i%40),now(),now() FROM generate_series(1,500) i;
INSERT INTO releases(id,artist_id,title,album_artist,release_type,year,track_count,provider,source_id,created_at,updated_at)
SELECT 'release'||i,'artist'||(i%500+1),'Album '||i,'Gruppe '||(i%500+1),(ARRAY['album','ep','single'])[i%3+1],
  1980+i%45,10,'test','r'||i,now()-i*interval '1 minute',now() FROM generate_series(1,2000) i;
INSERT INTO tracks(id,release_id,artist_id,title,artists_json,album,album_artist,track_number,duration_ms,year,
  identity_key,created_at,updated_at)
SELECT 'track'||i,r.id,r.artist_id,'Titel '||i,jsonb_build_array(jsonb_build_object('id',r.artist_id,'name',r.album_artist)),
  r.title,r.album_artist,(i-1)/2000+1,180000+i,r.year,'key'||i,now()-i*interval '1 second',now()
FROM generate_series(1,20000) i JOIN releases r ON r.id='release'||((i-1)%2000+1);
INSERT INTO files(id,track_id,path,codec,size_bytes,duration_ms,created_at,updated_at)
SELECT 'file'||i,'track'||i,'synthetic/'||i,'opus',3000000,180000+i,now(),now() FROM generate_series(1,20000) i;
INSERT INTO artist_subscriptions(id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at,enabled)
SELECT 'sub'||i,'deezer',i::text,'Abo '||i,now()+interval '1 day',now(),now(),true FROM generate_series(1,1000) i;
INSERT INTO jobs(id,type,status,label,metadata_provider,target_id,total,completed,failed,created_at,updated_at,finished_at)
SELECT 'job'||i,'release',(ARRAY['completed','failed','cancelled'])[i%3+1],'Auftrag '||i,'deezer','r'||i,
  CASE i WHEN 1 THEN 500 ELSE 3 END,1,1,now()-i*interval '1 minute',now(),now() FROM generate_series(1,3000) i;
INSERT INTO job_items(id,job_id,position,status,track_json,label,error_code,created_at,updated_at)
SELECT 'item'||i||'-'||n,'job'||i,n,(ARRAY['completed','failed','skipped'])[n%3+1],
  jsonb_build_object('id','x'||n,'title','Posten '||n),'Posten '||n,CASE n%3 WHEN 1 THEN 'NO_MATCH' ELSE '' END,now(),now()
FROM generate_series(1,3000) i, LATERAL generate_series(1,CASE i WHEN 1 THEN 500 ELSE 3 END) n;
CREATE FUNCTION seed_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO users(id,username,display_name,password_hash,role,enabled,created_at,updated_at)
  SELECT 'u'||i,'fixture'||i,'Demo '||i,'disabled','user',false,now()+i*interval '1 second',now() FROM generate_series(1,101) i;
  INSERT INTO favorite_tracks SELECT NEW.id,'track'||i,now()-i*interval '1 second' FROM generate_series(1,5000) i;
  INSERT INTO listening_history SELECT NEW.id,'track'||i,i%20+1,now()-i*interval '1 hour' FROM generate_series(1,2000) i;
  INSERT INTO playlists(id,user_id,name,created_at,updated_at) SELECT 'list'||i,NEW.id,'Liste '||i,now(),now() FROM generate_series(1,100) i;
  INSERT INTO playlists(id,user_id,name,smart_rules,created_at,updated_at) VALUES
    ('long',NEW.id,'Lange Liste',NULL,now(),now()+interval '1 second'), ('smart',NEW.id,'Regelliste','{"genre":"Genre 1","artist_id":"","favorites":false,"added_days":0,"sort":"recent","limit":100}',now(),now());
  INSERT INTO playlist_tracks SELECT 'long','track'||i,i,now() FROM generate_series(1,5000) i;
  INSERT INTO playlist_tracks SELECT 'list'||i,'track'||(i*10+n),n,now() FROM generate_series(1,100) i, generate_series(1,20) n;
  RETURN NEW;
END $$;
CREATE TRIGGER add_account AFTER INSERT ON users FOR EACH ROW WHEN (NEW.username='local-test') EXECUTE FUNCTION seed_account();
ANALYZE;
"""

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
                "-c", silence(root / "library", env) if SCOPE == "audio" else PAGES if SCOPE == "pages" else """INSERT INTO artist_subscriptions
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
        script = {"audio": "web_audio", "pages": "web_pages"}.get(SCOPE, "web_flow")
        browser_env = dict(env, HOME=os.environ["HOME"], WEB_TEST_SCOPE=SCOPE,
                           CFFIXED_USER_HOME=str(root / "home"),
                           WEB_BROWSER=os.environ.get("WEB_BROWSER", "chromium"))
        if "WEB_PAGES_OUTPUT" in os.environ:
            browser_env["WEB_PAGES_OUTPUT"] = os.environ["WEB_PAGES_OUTPUT"]
        if "PULSE_SERVER" in os.environ:
            browser_env["PULSE_SERVER"] = os.environ["PULSE_SERVER"]
        sp.run(["node", f"tests/{script}.mjs", str(port)], input=token.read_bytes(),
               env=browser_env, check=True, timeout=600 if SCOPE == "pages" else 150)
        if SCOPE == "audio":
            plays = sp.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root),
                                     "-d", "postgres", "-c",
                                     "SELECT coalesce(sum(play_count), 0) FROM listening_history "
                                     "WHERE track_id='silent-mp3'"], env=env, text=True)
            assert int(plays) >= 1, "the MP3 play was not saved"
        if SCOPE == "full":
            sp.run(["node", "tests/long_lists/run.mjs", str(dist)],
                   env=browser_env, check=True, timeout=240)
        if SCOPE not in ("shell", "audio", "pages"):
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
