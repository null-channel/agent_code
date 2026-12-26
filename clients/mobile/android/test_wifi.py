"""Offline checks for the Android Wi-Fi handoff."""

import io
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import serve_wifi
import wifi


class WifiTests(unittest.TestCase):
    def test_new_certificate_passes_strict_startup_verification(self):
        with tempfile.TemporaryDirectory() as tmp:
            ip = "192.168.1.20"
            directory = Path(tmp) / ip
            wifi.prepare(ip, directory)
            wifi.openssl(
                "verify",
                "-x509_strict",
                "-verify_ip",
                ip,
                "-purpose",
                "sslserver",
                "-CAfile",
                directory / "ca.pem",
                directory / "cert.pem",
            )

    def test_only_private_ipv4(self):
        for ip in ("127.0.0.1", "0.0.0.0", "203.0.113.1", "192.168.1.1:80", "../"):
            with self.assertRaises(ValueError):
                wifi.private_ip(ip)
        ip = wifi.private_ip("192.168.1.20")
        self.assertIn(b'content="192.168.1.20:7433"', wifi.html(b"<head></head>", ip))

    @patch("serve_wifi.socket.socket")
    def test_waiting_on_another_page(self, socket):
        results = [
            {},
            {"transports": [{"kind": "unix"}]},
            {"items": [], "next_cursor": "second"},
            {"items": [{"status": "waiting"}]},
        ]
        peer = socket.return_value.__enter__.return_value
        peer.makefile.return_value = io.BytesIO(
            b"".join(json.dumps(dict(id=1, result=r)).encode() + b"\n" for r in results)
        )
        self.assertTrue(serve_wifi.busy("/unused"))
        params = json.loads(peer.sendall.call_args.args[0])["params"]
        self.assertEqual(params["cursor"], "second")
        self.assertEqual(params["status"], ["running", "waiting"])
        self.assertTrue(params["include_archived"])

    @patch("serve_wifi.subprocess.Popen")
    @patch("serve_wifi.subprocess.check_output")
    @patch("serve_wifi.time.sleep")
    @patch("serve_wifi.busy", side_effect=[True, False, False])
    @patch("serve_wifi.preflight")
    @patch("serve_wifi.check_listener")
    def test_waits_and_rechecks_before_stop(
        self, verify, preflight, busy, sleep, stop, start
    ):
        stop.side_effect = [b'{"state":"busy"}', b'{"state":"stopped"}']
        args = SimpleNamespace(
            ip="192.168.1.20",
            socket=Path(__file__),
            binary=Path("/fake/agentcode"),
            check=False,
        )
        with self.assertRaises(SystemExit):
            serve_wifi.run(args)
        self.assertEqual(busy.call_count, 3)
        self.assertEqual(sleep.call_count, 2)
        self.assertEqual(stop.call_count, 2)
        for call in stop.call_args_list:
            self.assertEqual(call.args[0][-2:], ["stop", "--if-idle"])
        start.assert_called_once()
        command = start.call_args.args[0]
        self.assertIn("192.168.1.20:7433", command)
        self.assertIn("--tls-key", command)
        self.assertIn("--tls-cert", command)
        self.assertNotIn("--allow-plaintext", command)
        verify.assert_called_once()
