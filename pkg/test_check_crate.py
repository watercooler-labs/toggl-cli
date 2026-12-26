"""Exercise the release gate without credentials, a network or a real publisher."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import check_crate

SHA = "a" * 40
TAG = "v0.10.12"


def crate_bytes(sha=SHA, dirty=False):
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w:gz") as archive:
        git = {"sha1": sha}
        if dirty:
            git["dirty"] = True
        content = json.dumps({"git": git}).encode()
        info = tarfile.TarInfo(f"toggl-{TAG[1:]}/.cargo_vcs_info.json")
        info.size = len(content)
        archive.addfile(info, io.BytesIO(content))
    return data.getvalue()


class CrateChecks(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.enterContext(patch.object(check_crate.release, "ROOT", self.root))
        self.manifest = self.root / "Cargo.toml"
        self.manifest.write_text(f'[package]\nname = "toggl"\nversion = "{TAG[1:]}"\n')
        self.output = self.root / "output"
        self.event_path = self.root / "event.json"
        self.enterContext(patch.dict(os.environ, {
            "GITHUB_EVENT_NAME": "release", "GITHUB_EVENT_PATH": str(self.event_path),
            "GITHUB_OUTPUT": str(self.output), "GITHUB_SHA": SHA,
            "GITHUB_REF": f"refs/tags/{TAG}", "GITHUB_RUN_ATTEMPT": "1",
        }))
        self.record = {
            "tag_name": TAG, "id": 42, "target_commitish": SHA, "draft": False,
            "prerelease": False, "published_at": "2026-01-02T00:00:00Z",
        }
        self.event = {
            "action": "published", "release": self.record,
            "repository": {"full_name": "watercooler-labs/toggl-cli"},
        }
        self.event_path.write_text(json.dumps(self.event))
        self.commands = self.enterContext(patch.object(subprocess, "check_output"))
        self.commands.side_effect = [json.dumps(self.record), SHA, SHA]
        self.fetch = self.enterContext(patch.object(check_crate, "download"))
        self.fetch.return_value = b'{"name":"toggl","vers":"0.6.1"}\n'

    def test_new_stable_version_is_eligible(self):
        check_crate.main()
        self.assertEqual(self.output.read_text(), "publish=true\n")
        self.fetch.assert_called_once_with("https://index.crates.io/to/gg/toggl")

    def test_non_release_events_cannot_publish(self):
        for name in ("workflow_dispatch", "push", "pull_request"):
            with self.subTest(name=name), patch.dict(os.environ, GITHUB_EVENT_NAME=name):
                with self.assertRaises(ValueError):
                    check_crate.main()
        self.commands.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_rejects_wrong_event_release_ref_or_package(self):
        for changes in ({"action": "edited"}, {"repository": {"full_name": "fork/toggl-cli"}},
                        {"release": dict(self.record, draft=True)}, {"release": dict(self.record, prerelease=True)},
                        {"release": dict(self.record, target_commitish="main")}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.event_path.write_text(json.dumps(self.event | changes))
                check_crate.main()
        self.event_path.write_text(json.dumps(self.event))
        with patch.dict(os.environ, GITHUB_REF=f"refs/heads/{TAG}"), self.assertRaises(ValueError):
            check_crate.main()
        for name, version in (("other", TAG[1:]), ("toggl", "0.10.11")):
            with self.subTest(name=name, version=version), self.assertRaises(ValueError):
                self.manifest.write_text(f'[package]\nname = "{name}"\nversion = "{version}"\n')
                check_crate.main()
        self.commands.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_matching_prerelease_or_build_tag_is_not_stable(self):
        for version in ("1.2.3-rc.1", "1.2.3+build", "1.2"):
            tag = "v" + version
            self.record["tag_name"] = tag
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                check_crate.check_event(self.event, f"refs/tags/{tag}", SHA, {"name": "toggl", "version": version})

    def test_rechecks_live_release_and_checkout_on_each_attempt(self):
        for changes in ({"id": 43}, {"tag_name": "v0.10.13"}, {"target_commitish": "b" * 40},
                        {"draft": True}, {"prerelease": True}, {"published_at": None}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.commands.side_effect = [json.dumps(self.record | changes)]
                check_crate.main()
        for tag, head in (("b" * 40, SHA), (SHA, "b" * 40)):
            with self.subTest(tag=tag, head=head), self.assertRaises(ValueError):
                self.commands.side_effect = [json.dumps(self.record), tag, head]
                check_crate.main()
        self.fetch.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_retry_must_reverify_assets_before_checking_registry(self):
        with patch.dict(os.environ, GITHUB_RUN_ATTEMPT="2"), patch.object(subprocess, "run") as download:
            with self.assertRaises(FileNotFoundError):
                check_crate.main()  # No VERSION in the simulated download.
            self.assertEqual(download.call_args.args[0][:4], ["gh", "release", "download", TAG])
        self.fetch.assert_not_called()
        self.assertFalse(self.output.exists())

    def existing(self, data, **changes):
        record = {"name": "toggl", "vers": TAG[1:], "yanked": False, "cksum": hashlib.sha256(data).hexdigest()}
        self.fetch.side_effect = [json.dumps(record | changes).encode(), data]

    def test_matching_published_crate_is_a_no_op(self):
        self.existing(crate_bytes())
        check_crate.main()
        self.assertEqual(self.output.read_text(), "publish=false\n")

    def test_mismatch_or_yank_is_not_success(self):
        for data, changes in ((crate_bytes(), {"yanked": True}), (crate_bytes(), {"cksum": "wrong"}),
                              (crate_bytes("b" * 40), {}), (crate_bytes(dirty=True), {})):
            self.existing(data, **changes)
            with self.assertRaises(ValueError):
                check_crate.already_published(TAG[1:], SHA)

    def test_registry_failure_does_not_authorize_upload(self):
        for result in (OSError("offline"), b"", b"not json", b'{"name":"other"}'):
            with self.subTest(result=result), self.assertRaises((OSError, ValueError)):
                self.fetch.side_effect = [result]
                check_crate.already_published(TAG[1:], SHA)


if __name__ == "__main__":
    unittest.main()
