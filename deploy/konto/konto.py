#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""ZELQA account service: accounts, one-time codes by e-mail and signed logins.

Listens on loopback only; a reverse proxy terminates HTTPS in front of it.
Stored in PostgreSQL: e-mail address, Argon2id password hash, hashed session
tokens, machine id and times. Codes (as keyed hashes), accounts waiting for
confirmation and rate counters live in memory only.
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
import unicodedata
from email.message import EmailMessage
from email.utils import formatdate, make_msgid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import psycopg2
from argon2 import PasswordHasher, Type
from argon2.exceptions import VerificationError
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
MAX_BODY = 4096
LOGINS_PER_IP = 30      # password checks, per IP, per hour
FREE_FAILURES = 2       # wrong passwords before the first wait
FIRST_WAIT = 30         # seconds, doubled for each further wrong password
MAX_WAIT = 900
PASSWORD_MIN = 10
PASSWORD_MAX = 128
TOKEN_TTL = 30 * 24 * HOUR

HEX32 = re.compile(r"[0-9a-fA-F]{32}")
HEX64 = re.compile(r"[0-9a-fA-F]{64}")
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


def normalize_password(value):
    if not isinstance(value, str):
        return None
    value = unicodedata.normalize("NFC", value)
    if not PASSWORD_MIN <= len(value) <= PASSWORD_MAX:
        return None
    try:
        value.encode()
    except UnicodeEncodeError:  # lone surrogates from JSON escapes
        return None
    return value


def token_hash(token):
    return hashlib.sha256(token.lower().encode()).digest()


def is_hex64(value):
    return isinstance(value, str) and HEX64.fullmatch(value) is not None


def is_hex32(value):
    return isinstance(value, str) and HEX32.fullmatch(value) is not None


SCHEMA = """
CREATE TABLE IF NOT EXISTS maskin (
    maskin text PRIMARY KEY, epost text NOT NULL, tid bigint NOT NULL);
CREATE TABLE IF NOT EXISTS konto (
    epost text PRIMARY KEY, passordhash text NOT NULL, laget bigint NOT NULL, endret bigint NOT NULL);
CREATE TABLE IF NOT EXISTS token (
    hash bytea PRIMARY KEY, epost text NOT NULL REFERENCES konto ON DELETE CASCADE,
    laget bigint NOT NULL, utloper bigint NOT NULL);
"""


class Store:
    """The only persistent data. Every method is one transaction."""

    def __init__(self, dsn):
        self._dsn = dsn
        self._lock = threading.Lock()
        self._db = None
        self._run(lambda cur: cur.execute(SCHEMA))

    def _run(self, work):
        with self._lock:
            for attempt in (1, 2):
                try:
                    if self._db is None or self._db.closed:
                        self._db = psycopg2.connect(self._dsn)
                    with self._db, self._db.cursor() as cur:
                        return work(cur)
                except (psycopg2.OperationalError, psycopg2.InterfaceError):
                    self.close()  # the database was restarted; reconnect once
                    if attempt == 2:
                        raise

    def close(self):
        if self._db is not None:
            self._db.close()
            self._db = None

    def _one(self, sql, args):
        def work(cur):
            cur.execute(sql, args)
            row = cur.fetchone()
            return row[0] if row else None
        return self._run(work)

    def email_for(self, machine):
        return self._one("SELECT epost FROM maskin WHERE maskin = %s", (machine,))

    def bind(self, machine, email, now):
        """Binds a machine once. An existing binding to another address is never replaced."""
        def work(cur):
            cur.execute("INSERT INTO maskin VALUES (%s, %s, %s) ON CONFLICT DO NOTHING",
                        (machine, email, int(now)))
            cur.execute("SELECT epost FROM maskin WHERE maskin = %s", (machine,))
            return cur.fetchone()[0] == email
        return self._run(work)

    def password_hash(self, email):
        return self._one("SELECT passordhash FROM konto WHERE epost = %s", (email,))

    def create_account(self, email, digest, now):
        def work(cur):
            cur.execute("INSERT INTO konto VALUES (%s, %s, %s, %s) ON CONFLICT DO NOTHING",
                        (email, digest, int(now), int(now)))
            return cur.rowcount == 1
        return self._run(work)

    def set_password(self, email, digest, now):
        """Changes the password and ends every session in the same transaction."""
        def work(cur):
            cur.execute("UPDATE konto SET passordhash = %s, endret = %s WHERE epost = %s",
                        (digest, int(now), email))
            changed = cur.rowcount == 1
            cur.execute("DELETE FROM token WHERE epost = %s", (email,))
            return changed
        return self._run(work)

    def add_token(self, digest, email, now):
        def work(cur):
            cur.execute("DELETE FROM token WHERE utloper <= %s", (int(now),))
            cur.execute("INSERT INTO token VALUES (%s, %s, %s, %s)",
                        (digest, email, int(now), int(now) + TOKEN_TTL))
        self._run(work)

    def token_owner(self, digest, now):
        return self._one("SELECT epost FROM token WHERE hash = %s AND utloper > %s", (digest, int(now)))

    def drop_token(self, digest):
        self._run(lambda cur: cur.execute("DELETE FROM token WHERE hash = %s", (digest,)))

    def delete(self, email_or_machine):
        """Removes an address with everything that belongs to it, or one machine binding."""
        value = email_or_machine.strip().lower()

        def work(cur):
            cur.execute("DELETE FROM maskin WHERE epost = %s OR maskin = %s", (value, value))
            rows = cur.rowcount
            cur.execute("DELETE FROM konto WHERE epost = %s", (value,))  # tokens cascade
            return rows + cur.rowcount
        return self._run(work)


def import_sqlite(path, store):
    """Copies the old database. Returns (rows in the old one, rows found intact afterwards)."""
    old = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    rows = old.execute("SELECT maskin, epost, tid FROM bruker").fetchall()
    old.close()

    def work(cur):
        for row in rows:
            cur.execute("INSERT INTO maskin VALUES (%s, %s, %s) ON CONFLICT DO NOTHING", row)
        cur.execute("SELECT maskin, epost, tid FROM maskin")
        return len(set(rows) & set(cur.fetchall()))
    return len(rows), store._run(work)


class Backoff:
    """Growing wait per address after wrong passwords. Unknown addresses count the same way."""

    def __init__(self, clock):
        self._clock = clock
        self._state = {}

    def blocked(self, key):
        return self._clock() < self._state.get(key, (0, 0))[1]

    def fail(self, key):
        now = self._clock()
        if len(self._state) >= MAX_TRACKED:
            self._state = {k: v for k, v in self._state.items() if v[1] > now - 24 * HOUR}
        failures = self._state.get(key, (0, 0))[0] + 1
        wait = 0
        if failures > FREE_FAILURES:
            wait = min(MAX_WAIT, FIRST_WAIT * 2 ** min(failures - FREE_FAILURES - 1, 10))
        self._state[key] = (failures, now + wait)

    def clear(self, key):
        self._state.pop(key, None)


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

    def issue(self, key, data=None):
        """data travels with the code and is returned only to whoever presents it."""
        now = self._clock()
        if len(self._codes) >= MAX_TRACKED:
            self._codes = {k: v for k, v in self._codes.items() if v[1] > now}
        code = f"{secrets.randbelow(10 ** 8):08d}"
        self._codes[key] = [self._hash(code), now + CODE_TTL, 0, data]
        return code

    def take(self, key, code):
        """Returns (accepted, data). An accepted code is gone."""
        entry = self._codes.get(key)
        if entry is None:
            return False, None
        digest, expires, attempts, data = entry
        if self._clock() >= expires or attempts >= MAX_ATTEMPTS:
            del self._codes[key]
            return False, None
        if hmac.compare_digest(digest, self._hash(code)):
            del self._codes[key]
            return True, data
        entry[2] += 1
        if entry[2] >= MAX_ATTEMPTS:
            del self._codes[key]
        return False, None

    def check(self, key, code):
        return self.take(key, code)[0]

    def forget(self, key):
        self._codes.pop(key, None)


class Service:
    def __init__(self, store, signing_key, send, clock=time.time):
        self.store = store
        self._signing_key = signing_key
        self._send = send           # send(email, purpose, code); must not block
        self._clock = clock
        self._lock = threading.Lock()
        self._codes = Codes(clock)
        self._limits = Limiter(clock)
        self._backoff = Backoff(clock)
        # OWASP's Argon2id minimum. The service lock allows one hash at a time, which bounds memory.
        self._hasher = PasswordHasher(time_cost=2, memory_cost=19456, parallelism=1, type=Type.ID)
        self._dummy = self._hasher.hash(secrets.token_hex(32))  # verified for unknown addresses

    def handle(self, path, body, ip):
        """Returns (HTTP status, JSON object)."""
        routes = {
            "/v1/registrer": (self._register, "mail", MAILS_PER_IP),
            "/v1/glemt": (self._forgot, "mail", MAILS_PER_IP),
            "/v1/bekreft": (self._confirm, "check", CHECKS_PER_IP),
            "/v1/logginn": (self._login, "check", CHECKS_PER_IP),
            "/v1/konto/ny": (self._new, "mail", MAILS_PER_IP),
            "/v1/konto/glemt": (self._account_forgot, "mail", MAILS_PER_IP),
            "/v1/konto/bekreft": (self._activate, "check", CHECKS_PER_IP),
            "/v1/konto/nytt-passord": (self._new_password, "check", CHECKS_PER_IP),
            "/v1/konto/ut": (self._logout, "check", CHECKS_PER_IP),
            "/v1/konto/logginn": (self._account_login, "password", LOGINS_PER_IP),
            "/v1/konto/slett": (self._delete_account, "password", LOGINS_PER_IP),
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

    def _mail(self, email, purpose, key, data=None):
        """Silently drops mail over the limit, so the answer never depends on it."""
        if not self._limits.allow(("to", email), MAILS_PER_KEY):
            return
        if not self._limits.allow(("total",), MAILS_TOTAL):
            return
        self._send(email, purpose, self._codes.issue(key, data) if key else None)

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


    def _new(self, body):
        email, password = normalize_email(body.get("epost")), normalize_password(body.get("passord"))
        if email is None or password is None:
            return 400, {"ok": False}
        digest = self._hasher.hash(password)  # always, so that timing tells nothing
        if self.store.password_hash(email) is None:
            self._mail(email, "ny", ("ny", email), digest)
        else:
            self._mail(email, "finnes", None)
        return 200, {"ok": True}

    def _activate(self, body):
        email, code = normalize_email(body.get("epost")), body.get("kode")
        if email is None or not isinstance(code, str) or not CODE.fullmatch(code):
            return 400, {"ok": False}
        accepted, digest = self._codes.take(("ny", email), code)
        if not accepted or not self.store.create_account(email, digest, self._clock()):
            return 403, {"ok": False}
        self._backoff.clear(email)
        return 200, {"ok": True}

    def _password_matches(self, digest, password):
        try:
            self._hasher.verify(digest or self._dummy, password)
        except VerificationError:
            return False
        return digest is not None

    def _account_login(self, body):
        email, password = normalize_email(body.get("epost")), normalize_password(body.get("passord"))
        if email is None or password is None:
            return 400, {"ok": False}
        if self._backoff.blocked(email):
            return 429, {"ok": False}
        if not self._password_matches(self.store.password_hash(email), password):
            self._backoff.fail(email)
            return 403, {"ok": False}
        self._backoff.clear(email)
        token = secrets.token_hex(32)
        self.store.add_token(token_hash(token), email, self._clock())
        return 200, {"ok": True, "token": token}

    def _logout(self, body):
        token = body.get("token")
        if not is_hex64(token):
            return 400, {"ok": False}
        self.store.drop_token(token_hash(token))
        return 200, {"ok": True}

    def _account_forgot(self, body):
        email = normalize_email(body.get("epost"))
        if email is None:
            return 400, {"ok": False}
        if self.store.password_hash(email) is not None:
            self._mail(email, "nytt", ("nytt", email))
        return 200, {"ok": True}

    def _new_password(self, body):
        email, password = normalize_email(body.get("epost")), normalize_password(body.get("passord"))
        code = body.get("kode")
        if email is None or password is None or not isinstance(code, str) or not CODE.fullmatch(code):
            return 400, {"ok": False}
        if not self._codes.check(("nytt", email), code):
            return 403, {"ok": False}
        if not self.store.set_password(email, self._hasher.hash(password), self._clock()):
            return 403, {"ok": False}
        self._backoff.clear(email)
        return 200, {"ok": True}

    def _delete_account(self, body):
        token, password = body.get("token"), normalize_password(body.get("passord"))
        if not is_hex64(token) or password is None:
            return 400, {"ok": False}
        email = self.store.token_owner(token_hash(token), self._clock())
        if email is None:
            return 403, {"ok": False}
        if self._backoff.blocked(email):
            return 429, {"ok": False}
        if not self._password_matches(self.store.password_hash(email), password):
            self._backoff.fail(email)
            return 403, {"ok": False}
        self.store.delete(email)
        for purpose in ("bekreft", "ny", "nytt"):
            self._codes.forget((purpose, email))
        self._backoff.clear(email)
        return 200, {"ok": True}


TEXTS = {
    "finnes": ("Du har allerede en ZELQA-konto",
               "Noen prøvde å opprette en konto med denne adressen, men den finnes allerede."),
    "ny": ("Bekreft ZELQA-kontoen din", "Koden for å opprette kontoen er"),
    "nytt": ("Nytt passord til ZELQA-kontoen", "Koden for å velge nytt passord er"),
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
        if code is None:
            msg.set_content(f"{lead}\n\nHar du glemt passordet, velger du «glemt passord» i ZELQA.\n"
                            "Har du ikke bedt om dette, kan du se bort fra denne e-posten.\n")
        else:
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
            try:
                result = service.handle(self.path, body, ip)
            except Exception as error:  # never log request data
                print(f"forespørsel feilet ({type(error).__name__})", file=sys.stderr, flush=True)
                result = 503, {"ok": False}
            self._reply(*result)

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
    dsn = env.get("DATABASE", "dbname=zelqakonto")  # local socket, peer authentication
    key_path = env.get("NOEKKELFIL", "/etc/zelqa-konto/noekkel.pem")
    command = argv[1] if len(argv) > 1 else "tjen"
    if command == "lag-noekkel":
        print(public_hex(create_key(key_path)))
    elif command == "offentlig-noekkel":
        print(public_hex(load_key(key_path)))
    elif command == "slett" and len(argv) == 3:
        print(f"slettet rader: {Store(dsn).delete(argv[2])}")
    elif command == "flytt" and len(argv) == 3:
        total, intact = import_sqlite(argv[2], Store(dsn))
        print(f"rader i SQLite: {total}, funnet uendret i PostgreSQL: {intact}")
        return 0 if total == intact else 1
    elif command == "tjen":
        os.umask(0o077)
        mailer = Mailer(env)
        service = Service(Store(dsn), load_key(key_path), mailer.send)
        threading.Thread(target=mailer.run, daemon=True).start()
        make_server(service, int(env.get("PORT", "8790"))).serve_forever()
    else:
        print("bruk: konto.py [tjen | lag-noekkel | offentlig-noekkel | slett <epost|maskin> | flytt <sqlite>]", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
