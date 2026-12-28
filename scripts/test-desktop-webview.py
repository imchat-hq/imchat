#!/usr/bin/env python3
"""Exercise a built desktop client's gateway and IPC policy in its native WebView."""

from __future__ import annotations

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import uuid

FILE_ID = "f08cf3c1-8fc4-45cb-a1df-6aa00370d306"
FILE_NAME = "native-webview-fixture.txt"
FILE_TEXT = "IM-Chat desktop fixture attachment"

EXPECTED = {
    "gatewayLoaded": True,
    "remoteProbeDenied": True,
    "remoteScreenshotTokenDenied": True,
    "meetingLoaded": True,
    "meetingRenavigationDenied": True,
    "foreignNavigationDenied": True,
    "unconfirmedCaptureDenied": True,
    "mismatchedFileIdDenied": True,
    "foreignDownloadDenied": True,
    "foreignDownloadRedirectDenied": True,
    "relativeFileOpenDenied": True,
    "authorizedDownload": True,
}


def smoke(executable: Path, timeout: int) -> None:
    results: dict[str, bool | str] = {}
    lock = threading.Lock()
    done = threading.Event()

    def report(values: dict[str, bool | str]) -> None:
        with lock:
            results.update(values)
            required = (EXPECTED.keys() - {"authorizedDownload"}) | {"downloadPath", "sessionScope"}
            if "failure" in results or required <= results.keys():
                done.set()

    class FixtureHandler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def respond(self, body: str, media_type: str = "text/plain") -> None:
            payload = body.encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", f"{media_type}; charset=utf-8")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    class ForeignHandler(FixtureHandler):
        def do_GET(self):
            report({"failure": "an app window reached the unconfigured origin"})
            self.respond("Unconfigured origin")

    with ThreadingHTTPServer(("127.0.0.1", 0), ForeignHandler) as foreign:
        foreign_url = f"http://127.0.0.1:{foreign.server_port}/foreign"

        class GatewayHandler(FixtureHandler):
            def do_GET(self):
                if self.path == "/healthz":
                    self.respond('{"status":"ok"}', "application/json")
                elif self.path == "/meeting/check":
                    report({"meetingLoaded": True})
                    self.respond("<!doctype html><title>Meeting fixture</title>", "text/html")
                elif self.path == f"/api/v1/files/{FILE_ID}?ticket=fixture":
                    self.respond(FILE_TEXT)
                elif self.path == f"/api/v1/files/{FILE_ID}?ticket=redirect":
                    self.send_response(307)
                    self.send_header("Location", foreign_url)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                elif self.path == "/chat":
                    script = GATEWAY_PAGE.replace("FOREIGN_URL", json.dumps(foreign_url))
                    script = script.replace("FIXTURE_FILE_ID", json.dumps(FILE_ID))
                    script = script.replace("FIXTURE_FILE_NAME", json.dumps(FILE_NAME))
                    self.respond(script, "text/html")
                else:
                    self.send_error(404)

            def do_POST(self):
                size = int(self.headers.get("Content-Length", 0))
                if self.path != "/result" or not 0 < size <= 4096:
                    self.send_error(400)
                    return
                report(json.loads(self.rfile.read(size)))
                self.respond("accepted")

        with ThreadingHTTPServer(("127.0.0.1", 0), GatewayHandler) as gateway:
            serve_fixture(executable, timeout, foreign, gateway, lock, done, results)


def serve_fixture(executable, timeout, foreign, gateway, lock, done, results):
    profile = "acl-runtime-smoke-" + uuid.uuid4().hex
    env = dict(os.environ, EIM_SERVER_URL=f"http://127.0.0.1:{gateway.server_port}")
    for server in (gateway, foreign):
        threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        with tempfile.TemporaryFile() as output:
            with subprocess.Popen(
                [str(executable), "--profile", profile],
                env=env,
                stdout=output,
                stderr=subprocess.STDOUT,
            ) as process:
                try:
                    done.wait(timeout)
                    with lock:
                        outcome = dict(results)
                    downloaded = outcome.pop("downloadPath", None)
                    scope = outcome.pop("sessionScope", None)
                    if downloaded is not None and scope is not None:
                        outcome["authorizedDownload"] = verify_and_remove_download(downloaded, scope)
                    if outcome != EXPECTED:
                        output.seek(0)
                        raise AssertionError(
                            f"Native WebView smoke test failed: {outcome}; "
                            f"process status={process.poll()}; "
                            f"runtime log={output.read(4096).decode(errors='replace')}"
                        )
                    print(json.dumps(outcome, sort_keys=True))
                finally:
                    if process.poll() is None:
                        process.terminate()
                        try:
                            process.wait(timeout=10)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.wait()
    finally:
        gateway.shutdown()
        foreign.shutdown()


def verify_and_remove_download(downloaded: str, scope: str) -> bool:
    path = Path(downloaded)
    try:
        scope = str(uuid.UUID(scope))
    except ValueError:
        return False
    if not (
        path.is_absolute()
        and path.name == FILE_NAME
        and path.parent.name == scope
        and path.parent.parent.name == "IM-Chat"
        and not path.is_symlink()
        and path.is_file()
    ):
        return False
    with path.open("rb") as fixture:
        content = fixture.read(len(FILE_TEXT) + 1)
    if content != FILE_TEXT.encode("utf-8"):
        return False
    path.unlink()
    try:
        path.parent.rmdir()
    except OSError:
        pass
    return True


GATEWAY_PAGE = """<!doctype html><meta charset="utf-8"><title>Desktop ACL fixture</title>
<script>
(async () => {
  const report = result => fetch('/result', {method: 'POST', body: JSON.stringify(result)});
  try {
    const ipc = window.__TAURI__.core;
    const blocked = async (cmd, args) => {
      try { await ipc.invoke(cmd, args); return false; } catch { return true; }
    };
    const state = await ipc.invoke('get_server_state');
    await ipc.invoke('open_meeting_window', {
      url: window.location.origin + '/meeting/check', title: 'Meeting fixture'
    });
    const fileId = FIXTURE_FILE_ID;
    const fileUrl = window.location.origin + '/api/v1/files/' + fileId;
    const name = FIXTURE_FILE_NAME;
    const downloadPath = await ipc.invoke('download_url', {
      url: fileUrl + '?ticket=fixture', name, fileId
    });
    await report({
      downloadPath,
      sessionScope: state.session_scope,
      unconfirmedCaptureDenied: await blocked('capture_screen', {confirmed: false}),
      mismatchedFileIdDenied: await blocked('download_url', {
        url: fileUrl + '?ticket=fixture', name, fileId: '119fb98a-ae76-4a53-8b3b-f56a7eb1dcf6'
      }),
      foreignDownloadDenied: await blocked('download_url', {
        url: new URL(FOREIGN_URL).origin + '/api/v1/files/' + fileId + '?ticket=fixture', name, fileId
      }),
      foreignDownloadRedirectDenied: await blocked('download_url', {
        url: fileUrl + '?ticket=redirect', name, fileId
      }),
      relativeFileOpenDenied: await blocked('open_file', {path: '../' + name}),
      gatewayLoaded: state.server_url === window.location.origin,
      remoteProbeDenied: await blocked('probe_server', {url: window.location.origin}),
      remoteScreenshotTokenDenied: await blocked('get_shot_token', {}),
      meetingRenavigationDenied: await blocked('open_meeting_window', {
        url: FOREIGN_URL, title: 'Foreign test site'
      })
    });
    setTimeout(() => void report({foreignNavigationDenied: true}), 750);
    window.location.assign(FOREIGN_URL);
  } catch (error) {
    await report({failure: String(error)});
  }
})();
</script>
"""


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", type=Path, help="macOS .app or Windows application executable")
    parser.add_argument("--timeout", type=int, default=45)
    args = parser.parse_args()
    executable = args.client.resolve()
    if executable.suffix == ".app":
        executable = executable / "Contents" / "MacOS" / "eim-desktop"
    if not executable.is_file():
        parser.error(f"client executable does not exist: {executable}")
    smoke(executable, args.timeout)
