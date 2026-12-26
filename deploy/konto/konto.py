#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""ZELQA account service: one-time codes by e-mail and signed logins.

Listens on loopback only; a reverse proxy terminates HTTPS in front of it.
Stored on disk: e-mail address, machine id and time. Codes (as keyed hashes)
and rate counters live in memory only.
"""

import hashlib
import hmac
import json
import os
import queue
import re
import secrets
import smtplib
import sqlite3
import ssl
import sys
import threading
import time
from email.message import EmailMessage
from email.utils import formatdate, make_msgid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

CODE_TTL = 600
MAX_ATTEMPTS = 5
HOUR = 3600
MAILS_PER_KEY = 3       # per address and per machine, per hour
MAILS_PER_IP = 10       # requests that may send mail, per IP, per hour
CHECKS_PER_IP = 60      # code checks, per IP, per hour
MAILS_TOTAL = 100       # all outgoing mail per hour, protects the mail server
MAX_TRACKED = 20000     # upper bound on in-memory entries
MAX_BODY = 2048

HEX32 = re.compile(r"[0-9a-fA-F]{32}")
CODE = re.compile(r"[0-9]{8}")
EMAIL = re.compile(r"[a-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}@"
                   r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}")


def normalize_email(value):
    if not isinstance(value, str):
        return None
    value = value.strip().lower()
    if len(value) > 254 or not EMAIL.fullmatch(value):
        return None
    return value


def is_hex32(value):
    return isinstance(value, str) and HEX32.fullmatch(value) is not None


class Store:
    """The only persistent data: machine id, e-mail address, time."""

    def __init__(self, path):
        self._lock = threading.Lock()
        self._db = sqlite3.connect(path, check_same_thread=False)
        self._db.execute("PRAGMA secure_delete = ON")
        self._db.execute("CREATE TABLE IF NOT EXISTS bruker ("
                         "maskin TEXT PRIMARY KEY, epost TEXT NOT NULL, tid INTEGER NOT NULL)")
        self._db.commit()

    def email_for(self, machine):
        with self._lock:
            row = self._db.execute("SELECT epost FROM bruker WHERE maskin = ?", (machine,)).fetchone()
        return row[0] if row else None

    def bind(self, machine, email, now):
        """Binds a machine once. An existing binding to another address is never replaced."""
        with self._lock:
            self._db.execute("INSERT OR IGNORE INTO bruker VALUES (?, ?, ?)", (machine, email, int(now)))
            self._db.commit()
            row = self._db.execute("SELECT epost FROM bruker WHERE maskin = ?", (machine,)).fetchone()
        return row[0] == email

    def delete(self, email_or_machine):
        value = email_or_machine.strip().lower()
        with self._lock:
            cur = self._db.execute("DELETE FROM bruker WHERE epost = ? OR maskin = ?", (value, value))
            self._db.commit()
        return cur.rowcount


class Limiter:
    """Sliding one-hour window per key."""

    def __init__(self, clock):
        self._clock = clock
        self._hits = {}

    def allow(self, key, limit):
        now = self._clock()
        if len(self._hits) >= MAX_TRACKED:
            self._hits = {k: v for k, v in self._hits.items() if v and v[-1] > now - HOUR}
            if len(self._hits) >= MAX_TRACKED and key not in self._hits:
                return False
        hits = [t for t in self._hits.get(key, ()) if t > now - HOUR]
        allowed = len(hits) < limit
        if allowed:
            hits.append(now)
        self._hits[key] = hits
        return allowed


class Codes:
    """One active code per key. Only a keyed hash of the code is kept."""

    def __init__(self, clock):
        self._clock = clock
        self._key = secrets.token_bytes(32)
        self._codes = {}

    def _hash(self, code):
        return hmac.new(self._key, code.encode(), hashlib.sha256).digest()

    def issue(self, key):
        now = self._clock()
        if len(self._codes) >= MAX_TRACKED:
            self._codes = {k: v for k, v in self._codes.items() if v[1] > now}
        code = f"{secrets.randbelow(10 ** 8):08d}"
        self._codes[key] = [self._hash(code), now + CODE_TTL, 0]
        return code

    def check(self, key, code):
        entry = self._codes.get(key)
        if entry is None:
            return False
        digest, expires, attempts = entry
        if self._clock() >= expires or attempts >= MAX_ATTEMPTS:
            del self._codes[key]
            return False
        if hmac.compare_digest(digest, self._hash(code)):
            del self._codes[key]
            return True
        entry[2] += 1
        if entry[2] >= MAX_ATTEMPTS:
            del self._codes[key]
        return False


class Service:
    def __init__(self, store, signing_key, send, clock=time.time):
        self.store = store
        self._signing_key = signing_key
        self._send = send           # send(email, purpose, code); must not block
        self._clock = clock
        self._lock = threading.Lock()
        self._codes = Codes(clock)
        self._limits = Limiter(clock)

    def handle(self, path, body, ip):
        """Returns (HTTP status, JSON object)."""
        routes = {
            "/v1/registrer": (self._register, "mail", MAILS_PER_IP),
            "/v1/glemt": (self._forgot, "mail", MAILS_PER_IP),
            "/v1/bekreft": (self._confirm, "check", CHECKS_PER_IP),
            "/v1/logginn": (self._login, "check", CHECKS_PER_IP),
        }
        if path not in routes:
            return 404, {"ok": False}
        func, group, limit = routes[path]
        with self._lock:
            if not self._limits.allow(("ip", group, ip), limit):
                return 429, {"ok": False}
            if not isinstance(body, dict):
                return 400, {"ok": False}
            return func(body)

    def _mail(self, email, purpose, key):
        """Silently drops mail over the limit, so the answer never depends on it."""
        if not self._limits.allow(("to", email), MAILS_PER_KEY):
            return
        if not self._limits.allow(("total",), MAILS_TOTAL):
            return
        self._send(email, purpose, self._codes.issue(key))

    def _register(self, body):
        email = normalize_email(body.get("epost"))
        if email is None:
            return 400, {"ok": False}
        self._mail(email, "bekreft", ("bekreft", email))
        return 200, {"ok": True}

    def _forgot(self, body):
        machine = body.get("maskin")
        if not is_hex32(machine):
            return 400, {"ok": False}
        machine = machine.lower()
        if self._limits.allow(("machine", machine), MAILS_PER_KEY):
            email = self.store.email_for(machine)
            if email is not None:
                self._mail(email, "logginn", ("logginn", machine))
        return 200, {"ok": True}

    def _confirm(self, body):
        email = normalize_email(body.get("epost"))
        code, machine = body.get("kode"), body.get("maskin")
        if email is None or not is_hex32(machine) or not isinstance(code, str) or not CODE.fullmatch(code):
            return 400, {"ok": False}
        if not self._codes.check(("bekreft", email), code):
            return 403, {"ok": False}
        if not self.store.bind(machine.lower(), email, self._clock()):
            return 403, {"ok": False}
        return 200, {"ok": True}

    def _login(self, body):
        machine, code, challenge = body.get("maskin"), body.get("kode"), body.get("utfordring")
        if (not is_hex32(machine) or not is_hex32(challenge)
                or not isinstance(code, str) or not CODE.fullmatch(code)):
            return 400, {"ok": False}
        key = machine.lower()
        if not self._codes.check(("logginn", key), code) or self.store.email_for(key) is None:
            return 403, {"ok": False}
        # The client verifies against the strings it sent, so sign exactly those.
        message = f"zelqa-logginn-1\n{machine}\n{challenge}\n".encode()
        return 200, {"ok": True, "signatur": self._signing_key.sign(message).hex()}


TEXTS = {
    "bekreft": ("Bekreft e-postadressen din for ZELQA", "Koden for å bekrefte adressen din er"),
    "logginn": ("Innloggingskode for ZELQA", "Koden for å logge inn er"),
}


class LoopbackSMTP(smtplib.SMTP_SSL):
    """Connects to loopback but verifies the certificate for the mail server's real name."""

    def __init__(self, host, port, tls_name):
        self._tls_name = tls_name
        super().__init__(host, port, local_hostname="konto.konfidensiell.no", timeout=30,
                         context=ssl.create_default_context())

    def _get_socket(self, host, port, timeout):
        sock = smtplib.socket.create_connection((host, port), timeout)
        return self.context.wrap_socket(sock, server_hostname=self._tls_name)


class Mailer:
    """Sends in one background thread, so response times do not reveal whether mail was sent."""

    def __init__(self, env):
        self.host = env.get("SMTP_VERT", "127.0.0.1")
        self.port = int(env.get("SMTP_PORT", "4465"))
        self.tls_name = env.get("SMTP_TLS_NAVN", "mail.test.konfidensiell.no")
        self.user = env.get("SMTP_BRUKER", "support@konfidensiell.no")
        self.sender = env.get("AVSENDER", "support@konfidensiell.no")
        self.password_file = env.get("SMTP_PASSORDFIL", "/etc/zelqa-konto/smtp-passord")
        self._queue = queue.Queue(maxsize=100)
        self._paused_until = 0.0

    def send(self, email, purpose, code):
        try:
            self._queue.put_nowait((email, purpose, code))
        except queue.Full:
            print("e-post: køen er full, hopper over", file=sys.stderr, flush=True)

    def message(self, email, purpose, code):
        subject, lead = TEXTS[purpose]
        msg = EmailMessage()
        msg["From"] = f"ZELQA <{self.sender}>"
        msg["To"] = email
        msg["Subject"] = subject
        msg["Date"] = formatdate(localtime=False)
        msg["Message-ID"] = make_msgid(domain="konfidensiell.no")
        msg["Auto-Submitted"] = "auto-generated"
        msg.set_content(f"{lead}:\n\n    {code}\n\nKoden virker i 10 minutter og kan bare brukes én gang.\n"
                        "Har du ikke bedt om den, kan du se bort fra denne e-posten.\n")
        return msg

    def run(self):
        while True:
            item = self._queue.get()
            if time.time() < self._paused_until:
                continue
            try:
                with open(self.password_file, encoding="utf-8") as f:
                    password = f.read().rstrip("\r\n")
                with LoopbackSMTP(self.host, self.port, self.tls_name) as smtp:
                    smtp.login(self.user, password)
                    smtp.send_message(self.message(*item))
                print("e-post: levert til e-postserveren", file=sys.stderr, flush=True)
            except smtplib.SMTPAuthenticationError:
                # Repeated failures can get the sender blocked by the mail server.
                self._paused_until = time.time() + HOUR
                print("e-post: innlogging avvist, stopper utsending i en time", file=sys.stderr, flush=True)
            except Exception as error:  # never log the address or the code
                print(f"e-post: feilet ({type(error).__name__})", file=sys.stderr, flush=True)


def make_server(service, port):
    class Handler(BaseHTTPRequestHandler):
        timeout = 10
        server_version = "zelqa-konto"
        sys_version = ""

        def do_POST(self):
            try:
                length = int(self.headers.get("Content-Length", ""))
            except ValueError:
                length = -1
            if not 0 <= length <= MAX_BODY:
                return self._reply(400, {"ok": False})
            try:
                body = json.loads(self.rfile.read(length))
            except (ValueError, RecursionError):
                body = None
            # Set by the proxy; the service is only reachable over loopback.
            ip = self.headers.get("X-Real-IP") or self.client_address[0]
            self._reply(*service.handle(self.path, body, ip))

        def _reply(self, status, obj):
            data = json.dumps(obj).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass  # no IP addresses or request data in the log

    return ThreadingHTTPServer(("127.0.0.1", port), Handler)


def load_key(path):
    with open(path, "rb") as f:
        return serialization.load_pem_private_key(f.read(), password=None)


def public_hex(key):
    return key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw).hex()


def create_key(path):
    key = Ed25519PrivateKey.generate()
    pem = key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                            serialization.NoEncryption())
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o400)  # never overwrite a key
    with os.fdopen(fd, "wb") as f:
        f.write(pem)
    return key


def main(argv):
    env = os.environ
    db_path = env.get("DATABASE", "/var/lib/zelqa-konto/konto.db")
    key_path = env.get("NOEKKELFIL", "/etc/zelqa-konto/noekkel.pem")
    command = argv[1] if len(argv) > 1 else "tjen"
    if command == "lag-noekkel":
        print(public_hex(create_key(key_path)))
    elif command == "offentlig-noekkel":
        print(public_hex(load_key(key_path)))
    elif command == "slett" and len(argv) == 3:
        print(f"slettet rader: {Store(db_path).delete(argv[2])}")
    elif command == "tjen":
        os.umask(0o077)
        mailer = Mailer(env)
        service = Service(Store(db_path), load_key(key_path), mailer.send)
        threading.Thread(target=mailer.run, daemon=True).start()
        make_server(service, int(env.get("PORT", "8790"))).serve_forever()
    else:
        print("bruk: konto.py [tjen | lag-noekkel | offentlig-noekkel | slett <epost|maskin>]", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
