"""Source-only checks for the hand-off to the Android builder. No APK or device."""
import hashlib
from pathlib import Path
import subprocess
import unittest
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
A = "{http://schemas.android.com/apk/res/android}"

class SourceHandoff(unittest.TestCase):
    def test_existing_signer_required_before_any_build(self):
        script = ROOT / "build-apk.sh"
        self.assertTrue(script.stat().st_mode & 0o111)
        subprocess.run(["bash", "-n", script], check=True)
        result = subprocess.run(["bash", script], env={"PATH": "/usr/bin:/bin"}, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"FOLIO_KEYSTORE", result.stderr)
        text = script.read_text()
        self.assertNotIn("keytool -gen", text)
        self.assertNotIn("--ks-pass pass:", text)
        self.assertIn("classes.dex", text)

    def test_session_credentials_excluded_from_all_android_backup_transports(self):
        app = ET.parse(ROOT / "android/AndroidManifest.xml").find("application")
        def rules(key):
            self.assertTrue(app.attrib[A + key].startswith("@xml/"))
            f = app.attrib[A + key][5:]
            return ET.parse(ROOT / ("android/res/xml/" + f + ".xml")).getroot()
        protected = {"folio-cloud-session.json", "folio-cloud-session.tmp"}
        modern = rules("dataExtractionRules")
        for rule in [rules("fullBackupContent"), modern.find("cloud-backup"), modern.find("device-transfer")]:
            paths = {v.attrib["path"] for v in rule.findall("exclude") if v.attrib["domain"] == "file"}
            self.assertTrue(protected <= paths)

    def test_shipped_cover_manifest(self):
        folder = ROOT / "assets/covers"
        expected = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.glob("*.jpg")}
        actual = dict((name, digest) for digest, name in (s.split() for s in (folder / "SHA256SUMS").read_text().splitlines()))
        self.assertEqual(expected, actual)
