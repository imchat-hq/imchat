"""Two local auth processes, disposable PostgreSQL DB, private Redis with restart."""
import base64
import concurrent.futures
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
POSTGRES = os.environ["EIM_TEST_DATABASE_URL"]
BINARY = ROOT / "target/debug/auth-service"
http = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def call(addr, path, body=None, cookie=None):
    """返回 (status, json, refresh_cookie)。refresh cookie 走 HttpOnly Set-Cookie。"""
    data = json.dumps(body if body is not None else {}).encode() if body is not None else None
    headers = {"content-type": "application/json"}
    if cookie:
        headers["cookie"] = cookie
    req = urllib.request.Request(f"http://127.0.0.1:{addr}{path}", data, headers)
    try:
        with http.open(req, timeout=10) as res:
            set_cookie = res.headers.get("set-cookie")
            pair = set_cookie.split(";", 1)[0] if set_cookie else None
            return res.status, json.load(res) if body else {}, pair
    except urllib.error.HTTPError as error:
        return error.code, {}, None


def run(directory):
    processes = []
    redis_port = port()
    env = {k: v for k, v in os.environ.items() if not k.startswith("EIM_")}
    env.update(EIM_ENV="development", EIM_SESSION_STRICT="1", EIM_DATABASE_URL=POSTGRES,
               EIM_REDIS_URL=f"redis://127.0.0.1:{redis_port}/0",
               EIM_JWT_SECRET=secrets.token_hex(32),
               EIM_TOTP_SEED_KEY=base64.b64encode(secrets.token_bytes(32)).decode())

    def redis():
        proc = subprocess.Popen([os.environ.get("TEST_REDIS_BIN", "redis-server"),
                                 "--bind", "127.0.0.1", "--port", str(redis_port),
                                 "--dir", str(directory), "--save", "60", "1"],
                                stdout=subprocess.DEVNULL)
        processes.append(proc)
        for _ in range(100):
            assert proc.poll() is None
            try:
                with socket.create_connection(("127.0.0.1", redis_port), timeout=1):
                    return proc
            except OSError:
                time.sleep(.05)
        raise RuntimeError("Redis failed to start")

    def auth(name):
        addr = port()
        work = directory / name
        work.mkdir()
        config = (ROOT / "config/auth.example.toml").read_text()
        config = config.replace("0.0.0.0:8081", f"127.0.0.1:{addr}").replace("enabled = true", "enabled = false")
        (work / "local.toml").write_text(config)
        proc = subprocess.Popen([BINARY], cwd=work, stdout=subprocess.DEVNULL,
                                env=dict(env, EIM_AUTH_CONFIG="local.toml", EIM_INSTANCE_ID=name))
        processes.append(proc)
        return addr, proc

    login = {"username": "zhangming", "password": "pass123", "device": "pc"}
    try:
        server = redis()
        nodes = [auth("auth-a"), auth("auth-b")]
        for addr, proc in nodes:
            for _ in range(200):
                assert proc.poll() is None, "auth failed to start"
                try:
                    if call(addr, "/healthz")[0] == 200:
                        break
                except OSError:
                    pass
                time.sleep(.1)
            else:
                raise RuntimeError("auth readiness timed out")
        a, b = [addr for addr, _ in nodes]
        status, _, cookie = call(a, "/api/v1/auth/login", login)
        assert status == 200, status
        assert cookie and cookie.startswith("eim_refresh="), cookie

        def refresh(node):
            code, _, next_cookie = call(node, "/api/v1/auth/refresh", {}, cookie)
            return code, next_cookie

        # 并发刷新：同一 cookie 只能成功一次（一次性轮换）
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            responses = list(pool.map(refresh, [a, b]))
        assert sorted(s for s, _ in responses) == [200, 401]
        valid = next(c for s, c in responses if s == 200)
        assert valid and valid.startswith("eim_refresh="), valid
        print("PASS concurrent refresh across processes", flush=True)
        server.terminate()
        assert server.wait(timeout=10) == 0
        assert call(a, "/api/v1/auth/login", login)[0] == 503
        assert call(b, "/api/v1/auth/refresh", {}, valid)[0] == 503
        print("PASS Redis outage", flush=True)
        redis()
        for _ in range(45):
            status, _, _ = call(b, "/api/v1/auth/refresh", {}, valid)
            if status != 503:
                break
            time.sleep(1)
        assert status == 200, status
        print("PASS refresh after Redis recovery")
    finally:
        for proc in reversed(processes):
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=10)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="im-auth-failover-") as temp:
        run(Path(temp))
