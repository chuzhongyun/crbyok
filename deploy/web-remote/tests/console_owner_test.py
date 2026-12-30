"""Offline command contract. No server, system credentials or Docker required."""
import contextlib
import io
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import console_owner as cli


class Owner(unittest.TestCase):
    def setUp(self):
        self.s = Mock()
        self.s.host.return_value = "site.example.test"
        self.s.ask.side_effect = lambda prompt, default="": input(prompt).strip() or default
        self.statements = []
        self.person = dict(ref=str(uuid4()), subject=str(uuid4()), version=1, enabled=True,
                           issuer="https://site.example.test/realms/crbyok-staff")
        self.rows = []
        self.blocked = "f"
        self.s.sql.side_effect = self.query
        self.addr = "owner@example.test"
        self.pwd = "Fixture-Only-001"
        self.client = self.enterContext(patch.object(cli, "identity"))
        self.client.return_value = {"id": self.person["subject"], "email": self.addr}
        self.output = self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def query(self, service, sql, capture):
        self.assertEqual(service, "accounts-db")
        self.assertTrue(capture)
        self.assertNotIn(self.pwd, sql)
        self.assertNotIn(self.addr, sql)
        self.statements.append(sql)
        if sql.startswith("SELECT (EXISTS"):
            return self.blocked
        if "json_agg" in sql:
            return json.dumps(self.rows)
        if "SELECT actor" in sql:
            return self.person["ref"]
        return ""

    def invoke(self, op, entries=(), passwords=()):
        with patch("builtins.input", side_effect=entries), patch.object(cli.getpass,"getpass",side_effect=passwords):
            cli.manage(self.s, {}, op)

    def test_create(self):
        self.invoke("console-add", [self.addr]*2, [self.pwd]*2)
        self.assertEqual([c.kwargs["op"] for c in self.client.call_args_list], ["available","create"])
        self.assertIn("INSERT INTO site.staff", self.statements[-1])
        self.assertIn(self.person["subject"], self.statements[-1])
        self.assertNotIn(self.pwd, self.output.getvalue())

    def test_duplicate_and_disabled(self):
        self.rows = [self.person]
        with self.assertRaises(SystemExit):
            self.invoke("console-add")
        self.person["enabled"] = False
        with self.assertRaises(SystemExit):
            self.invoke("console-edit")
        self.client.assert_not_called()

    def test_password_and_confirmation(self):
        for passwords in [["bad"], [self.pwd,"different"], [self.pwd]*2]:
            with self.assertRaises(SystemExit):
                self.invoke("console-add", [self.addr,"wrong@example.test"], passwords)
        self.assertEqual([c.kwargs["op"] for c in self.client.call_args_list], ["available"] * 3)
        self.assertFalse(any("INSERT" in q or "UPDATE" in q for q in self.statements))

    def test_password_only(self):
        self.rows = [self.person]
        self.invoke("console-edit", ["",self.addr], [self.pwd]*2)
        self.assertIsNone(self.client.call_args.kwargs["address"])
        self.assertEqual(self.client.call_args.kwargs["subject"], self.person["subject"])
        self.assertIn("DELETE FROM site.sessions", self.statements[-1])
        self.assertIn("version=version+1", self.statements[-2])

    def test_email_only_and_no_change(self):
        self.rows = [self.person]
        self.invoke("console-edit", [""], [""])
        self.assertEqual(len(self.statements), 1)
        self.invoke("console-edit", ["new@example.test"]*2, [""])
        self.assertIsNone(self.client.call_args.kwargs["password"])
        self.assertEqual(self.client.call_args.kwargs["address"], "new@example.test")

    def test_conflicting_mailbox(self):
        self.client.side_effect = SystemExit("conflict")
        with self.assertRaises(SystemExit):
            self.invoke("console-add", [self.addr]*2, [self.pwd]*2)
        self.assertFalse(any("INSERT" in q or "UPDATE" in q for q in self.statements))

    def pending(self):
        return {"invitation": {"id": str(uuid4()), "ref": str(uuid4())}}

    def test_replace_invite_with_distinct_subject(self):
        pending = self.pending()
        self.client.side_effect = [pending, {"retired":True}, {"id":self.person["subject"]}]
        self.invoke("console-add", [self.addr,"REPLACE",self.addr], [self.pwd]*2)
        check, retire, create = self.client.call_args_list
        self.assertEqual(retire.kwargs["op"], "retire")
        self.assertEqual(retire.kwargs["subject"], pending["invitation"]["id"])
        self.assertEqual(retire.kwargs["invitation"], pending["invitation"]["ref"])
        self.assertNotIn("password", check.kwargs)
        self.assertNotIn("password", retire.kwargs)
        self.assertEqual(create.kwargs["op"], "create")
        self.assertIn(self.person["subject"], self.statements[-1])
        self.assertNotIn(pending["invitation"]["id"], self.statements[-1])

    def test_cancel_before_password_and_writes(self):
        self.client.return_value = self.pending()
        with self.assertRaisesRegex(SystemExit, "已取消"):
            self.invoke("console-add", [self.addr,"NO"])
        self.assertEqual(self.client.call_count, 1)
        self.assertFalse(any("UPDATE" in q or "INSERT" in q for q in self.statements))

    def test_staff_history_blocks_replacement(self):
        self.blocked = "t"
        self.client.return_value = self.pending()
        with self.assertRaisesRegex(SystemExit, "邀请不匹配"):
            self.invoke("console-add", [self.addr])
        self.assertEqual(self.client.call_count, 1)
        self.assertFalse(any("UPDATE" in q or "INSERT" in q for q in self.statements))

    def test_only_pristine_invitation_can_be_retired(self):
        ref = str(uuid4())
        user = dict(id=str(uuid4()), username="staff-"+ref, enabled=True, email=self.addr,
                    emailVerified=False, firstName="Site",lastName="Staff",
                    requiredActions=["VERIFY_EMAIL","UPDATE_PASSWORD","CONFIGURE_TOTP"])
        self.assertEqual(cli.unused_invitation(user,self.addr,[])["ref"],ref)
        for change in (dict(enabled=False), dict(emailVerified=True), dict(username="owner-"+ref),
                       dict(email="x@example.test"), dict(requiredActions=[]),
                       dict(serviceAccountClientId="job"), dict(federationLink="foreign")):
            with self.subTest(change=change), self.assertRaises(SystemExit):
                cli.unused_invitation({**user,**change},self.addr,[])
        for cred in ("password", "otp"):
            with self.assertRaises(SystemExit):
                cli.unused_invitation(user,self.addr,[{"type":cred}])

    def test_failure_after_confirmation_does_not_create_owner(self):
        self.client.side_effect = [self.pending(),SystemExit("changed")]
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaisesRegex(SystemExit, "changed"):
            self.invoke("console-add", [self.addr,"REPLACE",self.addr], [self.pwd]*2)
        self.assertIn("incomplete",self.statements[-1])
        self.assertFalse(any("INSERT INTO site.staff" in q for q in self.statements))

    def test_transport_does_not_use_secret_arguments(self):
        self.s.dc.return_value = "a"*64
        self.s.run.side_effect = ["123", "{}"]
        self.s.readenv.return_value = {"STAFF_INVITE_SECRET":"fixture-secret"}
        with patch.object(cli, "identity", original_identity):
            cli.identity(self.s, op="edit", subject=self.person["subject"], password=self.pwd)
        call = self.s.run.call_args
        self.assertNotIn(self.pwd, str(call.args))
        self.assertNotIn("fixture-secret", str(call.args))
        self.assertEqual(json.loads(call.kwargs["data"])["password"], self.pwd)


original_identity = cli.identity
if __name__ == "__main__":
    unittest.main()
