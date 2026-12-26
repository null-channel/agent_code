#!/usr/bin/env python3
"""Opt-in Android development build for one private IPv4 address."""

import argparse
import ipaddress
import os
from pathlib import Path
import subprocess
import tempfile
from zipfile import ZipFile

PORT = 7433


def private_ip(value):
    ip = ipaddress.IPv4Address(value)
    if not any(
        ip in ipaddress.ip_network(n)
        for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")
    ):
        raise ValueError("Expected a private LAN address")
    return str(ip)


def credentials(ip):
    return (
        Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
        / "agentcode"
        / "mobile"
        / ip
    )


def openssl(*args):
    subprocess.run(["openssl", *args], check=True)


def prepare(ip, directory):
    if not directory.exists():
        directory.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        with tempfile.TemporaryDirectory(dir=directory.parent) as tmp:
            tmp = Path(tmp)
            output = tmp / "server"
            output.mkdir(mode=0o700)
            # The temporary signing key is discarded. Only the TLS server key
            # survives, on the computer, outside both the checkout and APK.
            ca = output / "ca.pem"
            ca_key = tmp / "ca.key"
            common = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes"]
            openssl(
                "req",
                "-x509",
                *common,
                "-subj",
                "/CN=Agentcode Wi-Fi development",
                "-addext",
                "basicConstraints=critical,CA:TRUE,pathlen:0",
                "-addext",
                "keyUsage=critical,keyCertSign",
                "-addext",
                "subjectKeyIdentifier=hash",
                "-days",
                "365",
                "-keyout",
                ca_key,
                "-out",
                ca,
            )
            openssl(
                "req",
                "-new",
                *common,
                "-subj",
                f"/CN={ip}",
                "-keyout",
                output / "key.pem",
                "-out",
                tmp / "server.csr",
            )
            extensions = tmp / "extensions"
            extensions.write_text(
                f"subjectAltName=IP:{ip}\nbasicConstraints=critical,CA:FALSE\n"
                "keyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n"
                "authorityKeyIdentifier=keyid:always\n"
            )
            openssl(
                "x509",
                "-req",
                "-in",
                tmp / "server.csr",
                "-CA",
                ca,
                "-CAkey",
                ca_key,
                "-days",
                "180",
                "-extfile",
                extensions,
                "-out",
                output / "cert.pem",
            )
            output.rename(directory)
    openssl(
        "verify",
        "-purpose",
        "sslserver",
        "-CAfile",
        directory / "ca.pem",
        "-verify_ip",
        ip,
        directory / "cert.pem",
    )


def html(index, ip):
    tag = f'<meta name="agentcode-dev-server" content="{ip}:{PORT}" />'
    if index.count(b"</head>") != 1:
        raise ValueError("Mobile HTML head is missing")
    return index.replace(b"</head>", tag.encode() + b"</head>")


def bundle(ip, directory, work):
    prepare(ip, directory)
    res = work / "res"
    (res / "raw").mkdir()
    # Re-encode a single public certificate, never copy a PEM bundle or key.
    openssl(
        "x509",
        "-in",
        directory / "ca.pem",
        "-outform",
        "DER",
        "-out",
        res / "raw" / "dev_ca.der",
    )
    config = res / "xml" / "network_security_config.xml"
    block = f"""    <domain-config cleartextTrafficPermitted="false">
        <domain includeSubdomains="false">{ip}</domain>
        <trust-anchors><certificates src="@raw/dev_ca" /></trust-anchors>
    </domain-config>
"""
    config.write_text(
        config.read_text().replace(
            "</network-security-config>", block + "</network-security-config>"
        )
    )
    index = work / "assets" / "mobile" / "index.html"
    index.write_bytes(html(index.read_bytes(), ip))


def verify(ip, directory, apk, index):
    der = subprocess.check_output(
        ["openssl", "x509", "-in", directory / "ca.pem", "-outform", "DER"]
    )
    with ZipFile(apk) as z:
        if z.read("res/raw/dev_ca.der") != der or z.read(
            "assets/mobile/index.html"
        ) != html(index.read_bytes(), ip):
            raise ValueError(
                "Wi-Fi certificate or server address does not match the requested computer"
            )


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ip", type=private_ip)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("prepare")
    sub.add_parser("bundle").add_argument("work", type=Path)
    check = sub.add_parser("verify")
    check.add_argument("apk", type=Path)
    check.add_argument("index", type=Path)
    args = parser.parse_args()
    directory = credentials(args.ip)
    if args.command == "prepare":
        prepare(args.ip, directory)
    elif args.command == "bundle":
        bundle(args.ip, directory, args.work)
    else:
        verify(args.ip, directory, args.apk, args.index)
