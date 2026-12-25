"""Tests for system/guard/chronos-guard in a throwaway root (CHRONOS_GUARD_ROOT), never on the real system.

Run: python3 -m unittest scripts/tests/test_chronos_guard.py
"""
import base64
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import tarfile
import tempfile
import unittest

GUARD = pathlib.Path(__file__).resolve().parents[2] / "system/guard/chronos-guard"


class Base(unittest.TestCase):
    def setUp(self):
        self.assertNotEqual(os.getuid(), 0, "nunca como root")
        t = tempfile.TemporaryDirectory(prefix="chronos-guard-")
        self.addCleanup(t.cleanup)
        self.tmp = pathlib.Path(t.name)
        self.root = self.tmp / "root"
        self.root.mkdir()

    def guard(self, *args, **env):
        full = {**os.environ, "CHRONOS_GUARD_ROOT": str(self.root), **env}
        return subprocess.run(["bash", str(GUARD), *map(str, args)], env=full, capture_output=True, text=True,
                              timeout=60)


class VersionOrder(Base):
    def less(self, a, b):
        env = {**os.environ, "CHRONOS_GUARD_ROOT": str(self.root), "CHRONOS_GUARD_LIB_ONLY": "1"}
        cmd = ["bash", "-c", 'g="$1" a="$2" b="$3"; set --; . "$g"; version_less_than "$a" "$b"', "_", str(GUARD), a, b]
        r = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=60)
        self.assertIn(r.returncode, (0, 1), r.stderr)
        self.assertEqual(r.stderr, "")
        return r.returncode == 0

    def test_same_order_as_the_app(self):
        order = ["1.3.0", "1.3.1-rc.1", "1.3.1-rc.2", "1.3.1-rc.10", "1.3.1", "1.3.2-rc.1", "1.10.0", "2.0.0"]
        for i, a in enumerate(order):
            for j, b in enumerate(order):
                self.assertEqual(self.less(a, b), i < j, f"{a} < {b}")

    def test_prefix_build_and_dev_do_not_count(self):
        for a, b in [("v1.3.1", "1.3.1"), ("1.3.1+7", "1.3.1"), ("1.3.1-dev", "1.3.1"), ("1.3.1-rc.1+7", "1.3.1-rc.1")]:
            self.assertFalse(self.less(a, b), (a, b))
            self.assertFalse(self.less(b, a), (a, b))

    def test_unknown_suffix_is_below_every_known_version_of_the_same_number(self):
        for bad in ("1.3.1-rc", "1.3.1-rc.x", "1.3.1-beta.9"):
            self.assertTrue(self.less(bad, "1.3.1-rc.1"), bad)
            self.assertFalse(self.less("1.3.1-rc.1", bad), bad)


class Downgrade(Base):
    def setUp(self):
        super().setUp()
        key = subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519"], capture_output=True, check=True).stdout
        self.key = self.tmp / "key.pem"
        self.key.write_bytes(key)
        der = subprocess.run(["openssl", "pkey", "-pubout", "-outform", "DER"], input=key, capture_output=True,
                             check=True).stdout
        self.pub = base64.b64encode(der[-32:]).decode()

    def update(self, version, anti_cheat):
        dist = self.tmp / f"dist-{version}"
        bundle = dist / "bundle"
        for f in ("chronos_app", "chronos_proxy", "lib/x.so", "data/x"):
            (bundle / f).parent.mkdir(parents=True, exist_ok=True)
            (bundle / f).write_text("#!/bin/sh\n")
        tarball = dist / f"chronos-linux-x64-{version}.tar.gz"
        with tarfile.open(tarball, "w:gz") as tar:
            tar.add(bundle, ".")
        data = tarball.read_bytes()
        asset = {"name": tarball.name, "sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}
        manifest = dist / "latest.json"
        manifest.write_text(json.dumps({"version": version, "assets": {"linux-x64": asset}}))
        raw = subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", self.key, "-in", manifest],
                             capture_output=True, check=True).stdout
        (dist / "latest.json.sig").write_text(base64.b64encode(raw).decode() + "\n")
        state = self.root / "var/lib/chronos/vault/alice/state.json"
        state.parent.mkdir(parents=True, exist_ok=True)
        config = {"anti_cheat_mode": "CHALLENGE" if anti_cheat else "OFF"}
        state.write_text(json.dumps({"snapshot": {"config": config}}))
        return self.guard("update-app", tarball, CHRONOS_TEST_UPDATE_PUBKEY_B64=self.pub, CHRONOS_TEST_NOW="1000")

    def installed(self):
        return (self.root / "usr/local/lib/chronos/bundle/.version").read_text().strip()

    def test_final_does_not_go_back_to_rc_under_anti_cheat(self):
        r = self.update("1.3.1", anti_cheat=False)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = self.update("1.3.1-rc.1", anti_cheat=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("downgrade", r.stderr)
        self.assertEqual(self.installed(), "1.3.1")
        # Without Anti-Burla going back stays possible, as before.
        self.assertEqual(self.update("1.3.1-rc.1", anti_cheat=False).returncode, 0)
        self.assertEqual(self.installed(), "1.3.1-rc.1")

    def test_rc_moves_forward_under_anti_cheat(self):
        self.assertEqual(self.update("1.3.1-rc.1", anti_cheat=False).returncode, 0)
        for v in ("1.3.1-rc.2", "1.3.1-rc.2", "1.3.1", "1.4.0"):
            r = self.update(v, anti_cheat=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(self.installed(), v)


class ContractReapply(Base):
    def setUp(self):
        super().setUp()
        etc = self.root / "etc"
        etc.mkdir()
        (etc / "passwd").write_text("root:x:0:0::/root:/bin/bash\nalice:x:1000:1000::/home/alice:/bin/bash\n"
                                    "guardian:x:1001:1001::/home/guardian:/bin/bash\n")
        (etc / "group").write_text("root:x:0:\nwheel:x:10:alice,guardian\nsudo:x:27:alice\n")
        (etc / "shadow").write_text("root:$6$x$y:19000:0:99999:7:::\n")

    def apply(self, until, now, mode="SELF_CONTROL"):
        return self.guard("contract-apply", "alice", mode, until, CHRONOS_TEST_NOW=str(now))

    def state(self, key):
        text = (self.root / "var/lib/chronos/contract/alice.state").read_text()
        return dict(line.split("=", 1) for line in text.splitlines())[key].strip('"')

    def release(self, now):
        return self.guard("contract-release", "alice", "expired", CHRONOS_TEST_NOW=str(now))

    def test_reapplying_never_brings_the_end_closer(self):
        self.assertEqual(self.apply(5000, 1000).returncode, 0)
        r = self.apply(1001, 1000)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.state("UNTIL_UTC"), "5000")
        self.assertIn("até=5000", r.stdout)
        self.assertNotEqual(self.release(2000).returncode, 0, "ainda preso")
        self.assertEqual(self.release(5001).returncode, 0)
        self.assertIn("alice", (self.root / "etc/group").read_text().split("wheel:x:10:")[1].split("\n")[0])

    def test_reapplying_can_extend(self):
        self.assertEqual(self.apply(5000, 1000).returncode, 0)
        self.assertEqual(self.apply(9000, 2000).returncode, 0)
        self.assertEqual(self.state("UNTIL_UTC"), "9000")
        self.assertEqual(self.state("GROUPS"), "wheel sudo")

    def test_a_contract_without_deadline_does_not_gain_one(self):
        self.assertEqual(self.apply(0, 1000).returncode, 0)
        self.assertEqual(self.apply(1001, 1000).returncode, 0)
        self.assertEqual(self.state("UNTIL_UTC"), "0")
        self.assertNotEqual(self.release(2000).returncode, 0)

    def test_deadline_can_become_a_challenge_without_deadline(self):
        self.assertEqual(self.apply(5000, 1000).returncode, 0)
        self.assertEqual(self.apply(0, 1000).returncode, 0)
        self.assertEqual(self.state("UNTIL_UTC"), "0")

    def test_an_expired_or_damaged_state_does_not_block_a_new_contract(self):
        self.assertEqual(self.apply(5000, 1000).returncode, 0)
        self.assertEqual(self.apply(7000, 6000).returncode, 0)
        self.assertEqual(self.state("UNTIL_UTC"), "7000")
        path = self.root / "var/lib/chronos/contract/alice.state"
        path.write_text(path.read_text().replace("UNTIL_UTC=7000", "UNTIL_UTC=lixo"))
        r = self.apply(8000, 6000)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.state("UNTIL_UTC"), "8000")

    def test_parental_contract_is_not_replaced_by_one_that_ends_by_itself(self):
        self.assertEqual(self.apply(0, 1000, "PARENTAL").returncode, 0)
        self.assertNotEqual(self.apply(1001, 1000).returncode, 0)
        self.assertEqual(self.state("MODE"), "PARENTAL")
        self.assertEqual(self.apply(0, 1000, "PARENTAL").returncode, 0, "reaplicar o mesmo continua valendo")


UPDATE = "/usr/local/lib/chronos/chronos-guard update-app "
DOWNLOAD = "/home/ana/.local/share/chronos/app/.download/chronos-linux-x64-1.3.1-rc.3.tar.gz"


def polkit(rule_files, command, user="ana", local=True):
    """Answer of polkit (first rule that decides), with the rules run by node."""
    js = """
const R = {YES:'yes', NO:'no', AUTH_ADMIN:'auth_admin', NOT_HANDLED:null}; const rules = [];
const polkit = {Result: R, addRule: f => rules.push(f)};
const [cmd, user, local, ...files] = process.argv.slice(1);
for (const f of files) new Function('polkit', require('fs').readFileSync(f, 'utf8'))(polkit);
const action = {id: 'org.chronos.guard.run', lookup: k => k === 'command_line' ? cmd : ''};
const subject = {user, local: local === '1', active: local === '1'};
let out = 'default'; for (const f of rules) { const r = f(action, subject); if (r) { out = r; break; } }
console.log(out);
"""
    r = subprocess.run(["node", "-e", js, "--", command, user, "1" if local else "0", *map(str, rule_files)],
                       capture_output=True, text=True, check=True)
    return r.stdout.strip()


class UpdateWithoutAdministrator(Base):
    """In-app update: `update-app` only installs a signed, newer package, so polkit asks nobody for a password."""

    def rules(self, mode="SELF_CONTROL"):
        etc = self.root / "etc"
        etc.mkdir(exist_ok=True)
        (etc / "passwd").write_text("root:x:0:0::/root:/bin/bash\nana:x:1000:1000::/home/ana:/bin/bash\n"
                                    "guardian:x:1001:1001::/home/guardian:/bin/bash\n")
        (etc / "group").write_text("root:x:0:\nsudo:x:27:ana,guardian\n")
        (etc / "shadow").write_text("root:$6$x$y:19000:0:99999:7:::\n")
        shutil.rmtree(self.root / "var", ignore_errors=True)
        r = self.guard("contract-apply", "ana", mode, 0)
        self.assertEqual(r.returncode, 0, r.stderr)
        out = self.root / "etc/polkit-1/rules.d/47-chronos-contract.rules"
        # The rules of the installer, with its variables filled in by the same bash heredoc.
        text = GUARD.with_name("install-guard.sh").read_text()
        body = text.split('49-chronos-guard.rules" <<EOF\n', 1)[1].split("\nEOF\n", 1)[0]
        user = self.root / "49.rules"
        r = subprocess.run(["bash"], input=f"TARGET_USER=ana TARGET_HOME=/home/ana; ESCAPED_HOME='\\/home\\/ana'\ncat <<EOF\n{body}\nEOF\n",
                           capture_output=True, text=True, check=True)
        user.write_text(r.stdout)
        return out, user

    def test_update_is_allowed_with_and_without_a_contract(self):
        for mode in ("SELF_CONTROL", "PARENTAL"):
            contract, user = self.rules(mode)
            self.assertEqual(polkit([contract, user], UPDATE + DOWNLOAD), "yes", mode)
        self.assertEqual(polkit([user], UPDATE + DOWNLOAD), "yes")
        # A Guard updated by the app keeps the old 49 rules: the contract ones are enough.
        self.assertEqual(polkit([contract], UPDATE + DOWNLOAD), "yes")

    def test_nothing_else_slips_through(self):
        contract, user = self.rules()
        d = DOWNLOAD.rsplit("/", 1)[0]
        for args in (DOWNLOAD + " /tmp/latest.json", d + "/x " + DOWNLOAD, DOWNLOAD + " /tmp/a /tmp/b", "/tmp/chronos-linux-x64-1.3.1.tar.gz",
                     d + "/../x/chronos-linux-x64-1.tar.gz", d + "/other.tar.gz", d + "/chronos-linux-x64-1.tar.gz.sh",
                     "/home/bob/.local/share/chronos/app/.download/chronos-linux-x64-1.tar.gz",
                     d + "/chronos-linux-x64-a/b.tar.gz", ""):
            self.assertEqual(polkit([contract, user], UPDATE + args), "no", args)
            self.assertEqual(polkit([user], UPDATE + args), "default", args)
        for cmd in ("uninstall", "contract-release ana guardian:x"):
            self.assertEqual(polkit([contract, user], "/usr/local/lib/chronos/chronos-guard " + cmd), "no", cmd)
        self.assertEqual(polkit([contract, user], UPDATE + DOWNLOAD, local=False), "no", "remote session")
        self.assertEqual(polkit([contract, user], UPDATE + DOWNLOAD, user="bob"), "default")


if __name__ == "__main__":
    unittest.main()
