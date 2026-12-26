# SPDX-License-Identifier: Apache-2.0
"""Tests for konto.py. Run from this directory: python3 -m unittest -v test_konto"""

import json
import sqlite3
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import konto

MACHINE = "0123456789abcdef0123456789abcdef"
OTHER = "f" * 32
CHALLENGE = "00112233445566778899aabbccddeeff"
EMAIL = "kari@example.com"


class Clock:
    def __init__(self):
        self.now = 1_000_000.0

    def __call__(self):
        return self.now


class Base(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.db = str(Path(self.dir.name) / "konto.db")
        self.clock = Clock()
        self.sent = []
        self.key = Ed25519PrivateKey.generate()
        self.service = konto.Service(konto.Store(self.db), self.key,
                                     lambda *mail: self.sent.append(mail), self.clock)

    def tearDown(self):
        self.dir.cleanup()

    def post(self, path, ip="192.0.2.1", **body):
        return self.service.handle("/v1/" + path, body, ip)

    def code(self):
        return self.sent[-1][2]

    def wrong(self):
        return f"{(int(self.code()) + 1) % 10 ** 8:08d}"

    def bind(self, machine=MACHINE, email=EMAIL):
        self.post("registrer", epost=email)
        return self.post("bekreft", epost=email, kode=self.code(), maskin=machine)

    def login_code(self):
        self.post("glemt", maskin=MACHINE)
        return self.code()

    def login(self, code):
        return self.post("logginn", maskin=MACHINE, kode=code, utfordring=CHALLENGE)


class LoginTest(Base):
    def test_full_flow_gives_valid_signature(self):
        self.assertEqual(self.bind(), (200, {"ok": True}))
        code = self.login_code()
        self.assertRegex(code, r"^[0-9]{8}$")
        status, reply = self.login(code)
        self.assertEqual(status, 200)
        message = f"zelqa-logginn-1\n{MACHINE}\n{CHALLENGE}\n".encode()
        self.key.public_key().verify(bytes.fromhex(reply["signatur"]), message)

    def test_code_works_once(self):
        self.bind()
        code = self.login_code()
        self.assertEqual(self.login(code)[0], 200)
        self.assertEqual(self.login(code)[0], 403)

    def test_code_valid_just_before_expiry(self):
        self.bind()
        code = self.login_code()
        self.clock.now += konto.CODE_TTL - 1
        self.assertEqual(self.login(code)[0], 200)

    def test_code_expires_after_ten_minutes(self):
        self.bind()
        code = self.login_code()
        self.clock.now += konto.CODE_TTL
        self.assertEqual(self.login(code)[0], 403)

    def test_wrong_code_is_rejected_and_right_one_still_works(self):
        self.bind()
        code = self.login_code()
        self.assertEqual(self.login(self.wrong()), (403, {"ok": False}))
        self.assertEqual(self.login(code)[0], 200)

    def test_fifth_attempt_may_succeed(self):
        self.bind()
        code = self.login_code()
        for _ in range(4):
            self.login(self.wrong())
        self.assertEqual(self.login(code)[0], 200)

    def test_five_wrong_attempts_burn_the_code(self):
        self.bind()
        code = self.login_code()
        for _ in range(5):
            self.assertEqual(self.login(self.wrong())[0], 403)
        self.assertEqual(self.login(code)[0], 403)

    def test_confirm_code_cannot_be_used_to_log_in(self):
        self.bind()
        self.post("registrer", epost=EMAIL)
        self.assertEqual(self.login(self.code())[0], 403)

    def test_bound_machine_cannot_be_taken_over(self):
        self.bind()
        self.assertEqual(self.bind(email="ola@example.com"), (403, {"ok": False}))
        self.assertEqual(self.service.store.email_for(MACHINE), EMAIL)


class PrivacyTest(Base):
    def test_same_answer_for_known_and_unknown(self):
        self.bind()
        self.assertEqual(self.post("glemt", maskin=MACHINE), self.post("glemt", maskin=OTHER))
        self.assertEqual(self.post("registrer", epost=EMAIL), self.post("registrer", epost="ny@example.com"))

    def test_unknown_machine_gets_no_mail(self):
        self.post("glemt", maskin=OTHER)
        self.assertEqual(self.sent, [])

    def test_only_machine_email_and_time_are_stored(self):
        self.bind()
        db = sqlite3.connect(self.db)
        self.assertEqual([r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table'")],
                         ["bruker"])
        self.assertEqual([r[1] for r in db.execute("PRAGMA table_info(bruker)")], ["maskin", "epost", "tid"])
        db.close()

    def test_plain_code_is_not_kept_in_memory(self):
        self.post("registrer", epost=EMAIL)
        self.assertNotIn(self.code(), repr(self.service._codes._codes))

    def test_delete_removes_user_completely(self):
        self.bind()
        code = self.login_code()
        self.assertEqual(self.service.store.delete(EMAIL), 1)
        self.assertEqual(self.login(code)[0], 403)
        self.assertNotIn(EMAIL.encode(), Path(self.db).read_bytes())


class LimitTest(Base):
    def test_three_mails_per_address_per_hour(self):
        for i in range(5):
            self.assertEqual(self.post("registrer", ip=f"192.0.2.{i}", epost=EMAIL), (200, {"ok": True}))
        self.assertEqual(len(self.sent), 3)
        self.clock.now += konto.HOUR + 1
        self.post("registrer", epost=EMAIL)
        self.assertEqual(len(self.sent), 4)

    def test_three_mails_per_machine_per_hour(self):
        self.bind()
        self.clock.now += konto.HOUR + 1
        before = len(self.sent)
        for i in range(5):
            self.assertEqual(self.post("glemt", ip=f"192.0.2.{i}", maskin=MACHINE), (200, {"ok": True}))
        self.assertEqual(len(self.sent) - before, 3)

    def test_limit_per_ip(self):
        statuses = [self.post("registrer", epost=f"a{i}@example.com")[0]
                    for i in range(konto.MAILS_PER_IP + 1)]
        self.assertEqual(statuses, [200] * konto.MAILS_PER_IP + [429])
        self.assertEqual(len(self.sent), konto.MAILS_PER_IP)

    def test_limit_on_code_checks_per_ip(self):
        for _ in range(konto.CHECKS_PER_IP):
            self.login("00000000")
        self.assertEqual(self.login("00000000")[0], 429)

    def test_total_mail_limit(self):
        for i in range(konto.MAILS_TOTAL + 5):
            self.post("registrer", ip=f"ip{i}", epost=f"a{i}@example.com")
        self.assertEqual(len(self.sent), konto.MAILS_TOTAL)


class InputTest(Base):
    def test_bad_input_is_rejected(self):
        for path, body in [("registrer", {"epost": "a@b.no\r\nBcc: x@y.no"}), ("registrer", {"epost": 5}),
                           ("glemt", {"maskin": "kort"}), ("logginn", {}), ("bekreft", {"epost": EMAIL})]:
            self.assertEqual(self.service.handle("/v1/" + path, body, "ip")[0], 400, (path, body))
        self.assertEqual(self.service.handle("/v1/registrer", [1], "ip")[0], 400)
        self.assertEqual(self.sent, [])

    def test_over_http(self):
        server = konto.make_server(self.service, 0)
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            url = f"http://127.0.0.1:{server.server_address[1]}/v1/"

            def call(path, data):
                try:
                    with urllib.request.urlopen(urllib.request.Request(url + path, data=data), timeout=5) as r:
                        return r.status, json.load(r)
                except urllib.error.HTTPError as error:
                    with error:
                        return error.code, json.load(error)

            self.assertEqual(call("registrer", json.dumps({"epost": EMAIL}).encode()), (200, {"ok": True}))
            self.assertEqual(call("registrer", b"ikke json")[0], 400)
            self.assertEqual(call("registrer", b"x" * (konto.MAX_BODY + 1))[0], 400)
            self.assertEqual(call("annet", b"{}")[0], 404)
        finally:
            server.shutdown()
            thread.join()
            server.server_close()


class MailTest(unittest.TestCase):
    def test_message(self):
        msg = konto.Mailer({}).message(EMAIL, "logginn", "01234567")
        self.assertEqual(msg["From"], "ZELQA <support@konfidensiell.no>")
        self.assertEqual(msg["To"], EMAIL)
        self.assertIn("01234567", msg.get_content())


if __name__ == "__main__":
    unittest.main()
