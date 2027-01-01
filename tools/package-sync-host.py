"""Build an upload-only archive. Keep the adjacent local access file private."""
import argparse
import hashlib
import os
from pathlib import Path
import secrets
import urllib.parse
import zipfile
import time

parser = argparse.ArgumentParser()
parser.add_argument("base", help="canonical URL including /index.php")
parser.add_argument("output", type=Path)
parser.add_argument("--local-test", action="store_true")
args = parser.parse_args()
url = urllib.parse.urlsplit(args.base)
if (url.scheme != "https" and not (args.local_test and url.hostname == "127.0.0.1" and url.scheme == "http")) or url.query or url.fragment or url.username or not url.hostname or not url.path.endswith("/index.php") or any(c not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-.:_/" for c in args.base):
    parser.error("Use the canonical HTTPS address, ending in /index.php")
args.output.mkdir(parents=True,exist_ok=True)
access = args.output / "owner-access.txt"
if access.exists():
    old_url, admin, setup = access.read_text().splitlines()[:3]
    if old_url != args.base:
        parser.error("Use a different folder for each site")
else:
    admin, setup = secrets.token_urlsafe(32), secrets.token_urlsafe(32)
    with open(os.open(access, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as output:
        output.write(f"{args.base}\n{admin}\n{setup}\n\nLine 2 signs into the dashboard. Line 3 is a single-use group setup code.\nKeep this file private. Never upload or share it.\n")
digest = lambda text: hashlib.sha256(text.encode()).hexdigest()
config = f"""<?php
const BASE = '{args.base}';
const ADMIN = '{digest(admin)}';
const SETUP = '{digest(setup)}';
const LOCAL_TEST = {'true' if args.local_test else 'false'};
"""
root = Path(__file__).resolve().parents[1] / "web" / "sync-point"
with zipfile.ZipFile(args.output / "spindle-sync.zip", "w", zipfile.ZIP_DEFLATED) as z:
    for item in ("index.php", "dashboard.php", "app.css", ".htaccess"):
        entry=zipfile.ZipInfo(item,time.localtime()[:6])
        entry.create_system=3
        entry.external_attr=0o100644 << 16
        z.writestr(entry,(root / item).read_bytes(),zipfile.ZIP_DEFLATED)
    private=zipfile.ZipInfo("settings.php",time.localtime()[:6])
    private.create_system=3
    private.external_attr=0o100600 << 16
    z.writestr(private,config,zipfile.ZIP_DEFLATED)
    if args.local_test:
        z.extractall(args.output / "public")
