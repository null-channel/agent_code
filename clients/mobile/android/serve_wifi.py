#!/usr/bin/env python3
"""One-shot handoff from a local desktop daemon to the same daemon with WSS."""

import argparse
import base64
import http.client
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import time

from wifi import PORT, credentials, private_ip


def preflight(ip, directory):
    cert, key = directory / "cert.pem", directory / "key.pem"
    ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER).load_cert_chain(cert, key)
    subprocess.run(
        [
            "openssl",
            "verify",
            "-verify_ip",
            ip,
            "-purpose",
            "sslserver",
            "-CAfile",
            directory / "ca.pem",
            cert,
        ],
        check=True,
    )
    # Check that this address belongs to this computer and the port is free.
    # No listen(), so no connections are accepted during the idle wait.
    with socket.socket() as test:
        test.bind((ip, PORT))


def busy(local):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(10)
        s.connect(str(local))
        with s.makefile("rb") as stream:

            def call(method, params):
                request = dict(jsonrpc="2.0", id=1, method=method, params=params)
                s.sendall(json.dumps(request).encode() + b"\n")
                response = json.loads(stream.readline())
                if response.get("id") != 1 or "result" not in response:
                    raise RuntimeError(f"{method} failed, leaving the daemon alone")
                return response["result"]

            call(
                "initialize",
                dict(
                    protocol=1,
                    client=dict(kind="other", name="agentcode.wifi", version="0.1.0"),
                    capabilities={},
                ),
            )
            if any(t["kind"] != "unix" for t in call("server/info", {})["transports"]):
                raise RuntimeError(
                    "Existing network listener, leaving the daemon alone"
                )
            params = dict(status=["running", "waiting"], include_archived=True, limit=1)
            while True:
                page = call("session/list", params)
                if page["items"]:
                    return True
                if not page.get("next_cursor"):
                    return False
                params["cursor"] = page["next_cursor"]


def check_listener(ip, directory, daemon):
    # Same origin, certificate and upgrade path as the APK. No credentials.
    ctx = ssl.create_default_context(cafile=str(directory / "ca.pem"))
    for _ in range(60):
        if daemon.poll() is not None:
            raise RuntimeError("Daemon exited during startup")
        conn = http.client.HTTPSConnection(ip, PORT, timeout=3, context=ctx)
        try:
            conn.request(
                "GET",
                "/ws",
                headers={
                    "Origin": "https://localhost",
                    "Connection": "Upgrade",
                    "Upgrade": "websocket",
                    "Sec-WebSocket-Version": "13",
                    "Sec-WebSocket-Key": base64.b64encode(os.urandom(16)).decode(),
                },
            )
            if conn.getresponse().status != 101:
                raise RuntimeError("WebSocket upgrade refused")
            print(f"Verified wss://{ip}:{PORT}/ws", flush=True)
            return
        except ConnectionRefusedError:
            time.sleep(0.5)
        finally:
            conn.close()
    raise RuntimeError("Timed out waiting for WebSocket listener")


def run(args):
    ip = args.ip
    directory = credentials(ip)
    local = args.socket
    original = local.stat()
    command = [args.binary, "--socket", local]
    preflight(ip, directory)
    print("Waiting for idle before enabling Wi-Fi", flush=True)
    while True:
        if not os.path.samestat(original, local.stat()):
            raise RuntimeError("Local daemon changed, cancelling handoff")
        if not busy(local):
            if args.check:
                print("Ready, no changes made")
                return
            preflight(ip, directory)
            # Make the CLI recheck for running turns and pending requests
            # immediately before signalling the server.
            outcome = json.loads(
                subprocess.check_output(
                    [*command, "--no-start", "--json", "stop", "--if-idle"]
                )
            )
            if outcome["state"] == "stopped":
                break
            if outcome["state"] != "busy":
                raise RuntimeError("Local daemon changed, cancelling handoff")
        if args.check:
            print("Busy, no changes made")
            return
        time.sleep(5)
    with subprocess.Popen(
        [
            *command,
            "serve",
            "--listen",
            f"{ip}:{PORT}",
            "--tls-cert",
            directory / "cert.pem",
            "--tls-key",
            directory / "key.pem",
        ]
    ) as daemon:
        try:
            check_listener(ip, directory, daemon)
        except (OSError, RuntimeError, http.client.HTTPException) as error:
            # Do not interrupt new work if only the verification failed.
            if daemon.poll() is None:
                print(f"Wi-Fi verification failed. {error}", flush=True)
            else:
                # Startup failed. Restore local service if the socket is free.
                print("Wi-Fi startup failed, returning to local-only mode", flush=True)
                os.execv(args.binary, [*command, "serve"])
        raise SystemExit(daemon.wait())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ip", type=private_ip)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--socket", type=Path, required=True)
    parser.add_argument("--check", action="store_true", help="only check readiness")
    run(parser.parse_args())
