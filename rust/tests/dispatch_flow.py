"""Queue checks with a disposable PostgreSQL. No provider, media or live data."""
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

RUST = Path(__file__).resolve().parents[1]
MIGRATIONS = RUST.parent / "backend/internal/database/migrations"


def main():
    pg = Path(os.environ.get("PG_BINDIR") or subprocess.check_output(["pg_config", "--bindir"], text=True).strip())
    work = Path(tempfile.mkdtemp(prefix="ytmdl-dispatch.", dir="/tmp"))
    env = {k: v for k, v in os.environ.items() if not k.startswith(("PG", "YTMDL", "MUSICDL", "DATABASE"))}
    env["YTMDL_DISPATCH_SOCKET"] = str(work)
    run = lambda *args, **more: subprocess.run(args, env=env, check=True, **more)
    try:
        run(pg / "initdb", "-D", work / "db", "--auth-local=trust", "--auth-host=reject", "--no-locale",
            "-E", "UTF8", stdout=subprocess.DEVNULL)
        run(pg / "pg_ctl", "-D", work / "db", "-l", work / "db.log", "-w", "-o",
            f"-c listen_addresses='' -k {work}", "start", stdout=subprocess.DEVNULL)
        psql = (pg / "psql", "-XqAt", "-v", "ON_ERROR_STOP=1", "-h", work)
        run(*psql, "-d", "postgres", "-c", "CREATE DATABASE fixture", stdout=subprocess.DEVNULL)
        for path in sorted(MIGRATIONS.glob("*.sql")):
            run(*psql, "-1", "-d", "fixture", "-f", path, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        run(*psql, "-d", "fixture", "-c", "INSERT INTO tracks(id,title,artists_json,identity_key,created_at,updated_at) "
            "VALUES('fixture','Fixture','[]','fixture',now(),now())")
        run("cargo", "test", "--locked", "--bin", "ytmdl-server", "dispatch::", "--", "--include-ignored",
            *sys.argv[1:], cwd=RUST)
    finally:
        if (work / "db/postmaster.pid").exists():
            run(pg / "pg_ctl", "-D", work / "db", "-m", "immediate", "stop", stdout=subprocess.DEVNULL)
        shutil.rmtree(work)
    print("queue recovery, scheduling, cancellation, pauses and retries passed")


if __name__ == "__main__":
    main()
