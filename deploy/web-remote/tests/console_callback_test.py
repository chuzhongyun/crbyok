"""Run the V4 site patch against isolated copies of the proxy template."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import console_callback as cli


class Callback(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        d = Path(tmp.name)
        self.s = SimpleNamespace(APP=d, ENV=d / "compose.env", PRIV=d, dc=Mock(),
                                 write=lambda path, text: path.write_text(text))
        self.base = (ROOT / "tests/fixtures/v4-nginx.conf").read_text()
        (d / "site.conf").write_text(self.base)
        self.conf = d / "origin/default.conf"
        self.conf.parent.mkdir()
        self.conf.write_text(self.base)
        self.html = d / "bundle/dist/console.html"
        self.html.parent.mkdir(parents=True)
        self.html.write_text('<link href="/assets/console-example.css">')

    def test_repeat_and_undo(self):
        cli.update(self.s, False)
        patched = self.conf.read_text()
        self.assertEqual(patched.count(cli.CALLBACK), 1)
        self.assertIn("error_page 401 403 = @console_retry;", patched)
        self.assertIn("下一组动态验证码", patched)
        self.assertTrue(patched.endswith(cli.ROUTE + self.base.split(cli.ROUTE)[1]))
        cli.update(self.s, False)
        self.assertEqual(self.conf.read_text(), patched)
        cli.update(self.s, True)
        self.assertEqual(self.conf.read_text(), self.base)

    def test_custom_changes(self):
        self.conf.write_text(self.base + "# local change")
        with self.assertRaises(SystemExit):
            cli.update(self.s, False)
        self.s.dc.assert_not_called()
        self.assertTrue(self.conf.read_text().endswith("# local change"))

    def test_check_and_reload_failure(self):
        for failures in ([OSError(), None, None], [None, OSError(), None, None]):
            self.s.dc.side_effect = failures
            with self.assertRaises(OSError):
                cli.update(self.s, False)
            self.assertEqual(self.conf.read_text(), self.base)

    def test_cdn_requires_header_removal(self):
        with self.assertRaises(SystemExit):
            cli.patch("include origin.guard;\n" + self.base, self.html.read_text())
        cdn = "include origin.guard;\n" + self.base.replace(
            "proxy_set_header Host ", 'proxy_set_header X-CRBYOK-Origin "";\n        proxy_set_header Host ')
        patched = cli.patch(cdn, self.html.read_text())
        block = patched.split(cli.CALLBACK)[1].split(cli.ROUTE)[0]
        self.assertIn('proxy_set_header X-CRBYOK-Origin "";', block)
        self.assertIn('proxy_set_header Cookie "$safe_console; $safe_console_login";', block)


if __name__ == "__main__":
    unittest.main()
