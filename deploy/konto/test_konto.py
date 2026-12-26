# SPDX-License-Identifier: Apache-2.0
"""Tests for konto.py against a throwaway PostgreSQL. Run with: sh test.sh"""

import json
import os
import sqlite3
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

import psycopg2
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import konto

MACHINE = "0123456789abcdef0123456789abcdef"
OTHER = "f" * 32
CHALLENGE = "00112233445566778899aabbccddeeff"
EMAIL = "kari@example.com"
PASSWORD = "riktig hest batteri"
NEW_PASSWORD = "et helt annet passord"
DSN = os.environ["TEST_DATABASE"]   # must be a disposable database: its tables are dropped
assert "zelqa_test" in DSN, DSN


def query(sql):
    db = psycopg2.connect(DSN)
    with db, db.cursor() as cur:
        cur.execute(sql)
        rows = cur.fetchall() if cur.description else []
    db.close()
    return rows


class Clock:
    def __init__(self):
        self.now = 1_000_000.0

    def __call__(self):
        return self.now


class Base(unittest.TestCase):
    def setUp(self):
        query("DROP TABLE IF EXISTS token, konto, maskin")
        self.clock = Clock()
        self.sent = []
        self.key = Ed25519PrivateKey.generate()
        self.service = konto.Service(konto.Store(DSN), self.key,
                                     lambda *mail: self.sent.append(mail), self.clock)

    def tearDown(self):
        self.service.store.close()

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

    def test_only_the_listed_data_is_stored(self):
        columns = query("SELECT table_name, column_name FROM information_schema.columns "
                        "WHERE table_schema = 'public' ORDER BY 1, ordinal_position")
        self.assertEqual(columns, [
            ("konto", "epost"), ("konto", "passordhash"), ("konto", "laget"), ("konto", "endret"),
            ("maskin", "maskin"), ("maskin", "epost"), ("maskin", "tid"),
            ("token", "hash"), ("token", "epost"), ("token", "laget"), ("token", "utloper")])

    def test_plain_code_is_not_kept_in_memory(self):
        self.post("registrer", epost=EMAIL)
        self.assertNotIn(self.code(), repr(self.service._codes._codes))

    def test_delete_removes_user_completely(self):
        self.bind()
        code = self.login_code()
        self.assertEqual(self.service.store.delete(EMAIL), 1)
        self.assertEqual(self.login(code)[0], 403)
        self.assertEqual(query("SELECT * FROM maskin"), [])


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


class AccountBase(Base):
    def create(self, email=EMAIL, password=PASSWORD):
        self.post("konto/ny", epost=email, passord=password)
        return self.post("konto/bekreft", epost=email, kode=self.code())

    def sign_in(self, password=PASSWORD, email=EMAIL, ip="192.0.2.1"):
        return self.post("konto/logginn", ip=ip, epost=email, passord=password)

    def token(self):
        return self.sign_in()[1]["token"]

    def reset_code(self):
        self.post("konto/glemt", epost=EMAIL)
        return self.code()

    def reset(self, code, password=NEW_PASSWORD):
        return self.post("konto/nytt-passord", epost=EMAIL, kode=code, passord=password)

    def delete(self, token, password=PASSWORD):
        return self.post("konto/slett", token=token, passord=password)


class AccountTest(AccountBase):
    def test_create_confirm_and_sign_in(self):
        self.assertEqual(self.post("konto/ny", epost=EMAIL, passord=PASSWORD), (200, {"ok": True}))
        self.assertEqual(self.sign_in()[0], 403)  # not active before confirmation
        self.assertEqual(query("SELECT * FROM konto"), [])
        self.assertEqual(self.post("konto/bekreft", epost=EMAIL, kode=self.code()), (200, {"ok": True}))
        self.clock.now += konto.HOUR
        status, reply = self.sign_in()
        self.assertEqual(status, 200)
        self.assertRegex(reply["token"], r"^[0-9a-f]{64}$")

    def test_password_is_argon2id_and_token_is_hashed(self):
        self.create()
        token = self.token()
        stored = query("SELECT passordhash FROM konto")[0][0]
        self.assertTrue(stored.startswith("$argon2id$"), stored[:12])
        self.assertNotIn(PASSWORD, stored)
        self.assertEqual(bytes(query("SELECT hash FROM token")[0][0]), konto.token_hash(token))

    def test_password_length(self):
        for password in ("x" * 9, "x" * 129, 12345678901, None, "\ud800" * 12):
            self.assertEqual(self.post("konto/ny", epost=EMAIL, passord=password)[0], 400, repr(password))
        for i, password in enumerate(("x" * 10, "æ" * 128)):
            self.assertEqual(self.create(f"a{i}@example.com", password)[0], 200)

    def test_new_does_not_change_an_existing_account(self):
        self.create()
        self.assertEqual(self.post("konto/ny", epost=EMAIL, passord=NEW_PASSWORD), (200, {"ok": True}))
        self.assertEqual(self.sent[-1][1:], ("finnes", None))
        self.assertEqual(self.sign_in(NEW_PASSWORD)[0], 403)
        self.assertEqual(self.sign_in()[0], 200)

    def test_confirmation_code_rules(self):
        self.post("konto/ny", epost=EMAIL, passord=PASSWORD)
        code = self.code()
        self.clock.now += konto.CODE_TTL
        self.assertEqual(self.post("konto/bekreft", epost=EMAIL, kode=code)[0], 403)
        self.post("konto/ny", epost=EMAIL, passord=PASSWORD)
        code = self.code()
        for _ in range(5):
            self.assertEqual(self.post("konto/bekreft", epost=EMAIL, kode=self.wrong())[0], 403)
        self.assertEqual(self.post("konto/bekreft", epost=EMAIL, kode=code)[0], 403)
        self.clock.now += konto.HOUR + 1
        self.assertEqual(self.create()[0], 200)
        self.assertEqual(self.post("konto/bekreft", epost=EMAIL, kode=self.code())[0], 403)

    def test_sign_out(self):
        self.create()
        first, second = self.token(), self.token()
        self.assertEqual(self.post("konto/ut", token=first), (200, {"ok": True}))
        self.assertEqual(self.post("konto/ut", token=first), (200, {"ok": True}))
        self.assertEqual(self.delete(first)[0], 403)
        self.assertEqual(self.delete(second)[0], 200)

    def test_token_expires_after_thirty_days(self):
        self.create()
        token = self.token()
        self.clock.now += konto.TOKEN_TTL
        self.assertEqual(self.delete(token)[0], 403)

    def test_token_works_just_before_expiry(self):
        self.create()
        token = self.token()
        self.clock.now += konto.TOKEN_TTL - 1
        self.assertEqual(self.delete(token)[0], 200)

    def test_new_password_ends_all_sessions(self):
        self.create()
        tokens = [self.token(), self.token()]
        code = self.reset_code()
        self.assertEqual(self.reset(code), (200, {"ok": True}))
        self.assertEqual(query("SELECT count(*) FROM token"), [(0,)])
        for token in tokens:
            self.assertEqual(self.delete(token, NEW_PASSWORD)[0], 403)
        self.assertEqual(self.sign_in()[0], 403)
        self.assertEqual(self.sign_in(NEW_PASSWORD)[0], 200)
        self.assertEqual(self.reset(code)[0], 403)

    def test_delete_removes_everything(self):
        self.bind()
        self.create()
        token = self.token()
        self.assertEqual(self.delete(token, NEW_PASSWORD)[0], 403)
        self.assertEqual(self.delete(token), (200, {"ok": True}))
        for table in ("konto", "token", "maskin"):
            self.assertEqual(query(f"SELECT * FROM {table}"), [], table)
        self.assertEqual(self.sign_in()[0], 403)

    def test_operator_delete_removes_account_too(self):
        self.create()
        self.token()
        self.assertEqual(self.service.store.delete(EMAIL), 1)
        self.assertEqual(query("SELECT * FROM token"), [])


class AccountPrivacyTest(AccountBase):
    def test_same_answers_for_known_and_unknown(self):
        self.create()
        other = "ny@example.com"
        for path, extra in (("konto/ny", {"passord": NEW_PASSWORD}), ("konto/glemt", {}),
                            ("konto/logginn", {"passord": NEW_PASSWORD}),
                            ("konto/bekreft", {"kode": "00000000"}),
                            ("konto/nytt-passord", {"kode": "00000000", "passord": NEW_PASSWORD})):
            self.assertEqual(self.post(path, epost=EMAIL, **extra), self.post(path, epost=other, **extra), path)

    def test_similar_time_for_known_and_unknown(self):
        self.create()

        def median(path, email):
            times = []
            for i in range(9):
                self.clock.now += konto.HOUR + 1
                start = time.perf_counter()
                self.post(path, ip=f"ip{i}", epost=email, passord=NEW_PASSWORD)
                times.append(time.perf_counter() - start)
            return sorted(times)[4]

        for path in ("konto/logginn", "konto/ny"):
            known, unknown = median(path, EMAIL), median(path, "ukjent@example.com")
            print(f"\n  {path}: finnes {known * 1000:.0f} ms, finnes ikke {unknown * 1000:.0f} ms", end=" ")
            self.assertLess(abs(known - unknown), 0.5 * max(known, unknown), path)


class AccountLimitTest(AccountBase):
    def test_wait_grows_after_wrong_passwords(self):
        self.create()
        for _ in range(3):
            self.assertEqual(self.sign_in(NEW_PASSWORD)[0], 403)
        for wait in (30, 60, 120):
            self.assertEqual(self.sign_in()[0], 429)
            self.clock.now += wait - 1
            self.assertEqual(self.sign_in()[0], 429)
            self.clock.now += 1
            if wait < 120:
                self.assertEqual(self.sign_in(NEW_PASSWORD)[0], 403)
        self.assertEqual(self.sign_in()[0], 200)
        self.assertEqual(self.sign_in(NEW_PASSWORD)[0], 403)  # success reset the count
        self.assertEqual(self.sign_in()[0], 200)

    def test_wait_is_capped_and_applies_to_unknown_addresses(self):
        for _ in range(20):
            self.clock.now += konto.MAX_WAIT
            self.assertEqual(self.sign_in(email="ukjent@example.com")[0], 403)
        self.assertEqual(self.sign_in(email="ukjent@example.com")[0], 429)

    def test_password_checks_per_ip(self):
        statuses = [self.sign_in(email=f"a{i}@example.com")[0] for i in range(konto.LOGINS_PER_IP + 1)]
        self.assertEqual(statuses, [403] * konto.LOGINS_PER_IP + [429])
        self.assertEqual(self.sign_in(ip="192.0.2.9")[0], 403)

    def test_mail_limit_per_address(self):
        for i in range(5):
            self.post("konto/ny", ip=f"ip{i}", epost=EMAIL, passord=PASSWORD)
        self.assertEqual(len(self.sent), konto.MAILS_PER_KEY)


class MigrationTest(Base):
    def test_old_rows_are_moved_and_old_login_still_works(self):
        with tempfile.TemporaryDirectory() as d:
            path = str(Path(d) / "gammel.db")
            old = sqlite3.connect(path)
            old.execute("CREATE TABLE bruker (maskin TEXT PRIMARY KEY, epost TEXT NOT NULL, tid INTEGER NOT NULL)")
            old.executemany("INSERT INTO bruker VALUES (?, ?, ?)", [(MACHINE, EMAIL, 1), (OTHER, "a@b.no", 2)])
            old.commit()
            old.close()
            self.assertEqual(konto.import_sqlite(path, self.service.store), (2, 2))
            self.assertEqual(konto.import_sqlite(path, self.service.store), (2, 2))
        self.assertEqual(self.login(self.login_code())[0], 200)


if __name__ == "__main__":
    unittest.main()
