#!/usr/bin/env python3
"""Packaging/readback refusal controls; synthetic data is not native acceptance.

# arming: ci; release asset publication contract invokes this script.
"""

import functools
import importlib.util
import json
import os
import shutil
import subprocess
import sys
from types import SimpleNamespace
from unittest.mock import patch
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


builder = load("builder_test", ROOT / "build-repository-share.py")

publisher = load("publisher_test", ROOT / "publish_repository_share.py")
verifier = load("verifier_test", ROOT / "verify-repository-share.py")
release_forge = sys.modules["release_forge"]


class Publication(unittest.TestCase):
    def setUp(self):
        environment = patch.dict(os.environ, {"GITHUB_REPOSITORY": "example-owner/yupana"})
        environment.start()
        self.addCleanup(environment.stop)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.stage = self.root / "stage"
        self.stage.mkdir()
        recipe = {"model": "model.onnx", "model_sha256": "a" * 64, "tokenizer_sha256": "b" * 64, "dimension": 384}
        (self.stage / "manifest.json").write_text(json.dumps({"embedding": recipe}))
        for name in ("export.nt", "manifest.ttl", "shapes.ttl", "queries.ttl"):
            (self.stage / name).write_text("# synthetic fixture only\n")
        self.archive = self.root / "yupana-v1.2.3-repository.pendant.tar.gz"
        self.revision = "1" * 40

    def prepare(self):
        publisher.package(self.stage, self.archive)
        sha = publisher.digest(self.archive)
        self.archive.with_name(self.archive.name + ".sha256").write_text(sha + "  " + self.archive.name + "\n")
        self.proof = {
            "schema": "quipu.repository-share-producer/v1",
            "source_repository": "example-owner/yupana",
            "source_revision": self.revision,
            "release_tag": "v1.2.3",
            "archive_sha256": sha,
            "destination": "outward",
            "quipu_sha256": "2" * 64,
            "quipu_server_sha256": "5" * 64,
            "bobbin_sha256": "3" * 64,
            "engine_source_revision": "4" * 40,
        }
        self.proof_path = self.archive.with_name(self.archive.name + ".provenance.json")
        self.proof_path.write_text(json.dumps(self.proof))

    def test_isolated_native_workers_keep_runtime_but_drop_credentials(self):
        runtime = str(self.root / "pinned-runtime" / "libonnxruntime.so")
        with patch.dict(os.environ, {"ORT_DYLIB_PATH": runtime, "GH_TOKEN": "synthetic-secret",
                                    "QUIPU_AUTH_TOKEN": "synthetic-secret",
                                    "QUIPU_SERVER": "https://private.invalid"}):
            environment = builder.isolated_environment(self.root)
        self.assertEqual(environment["ORT_DYLIB_PATH"], runtime)
        for key in ("GH_TOKEN", "QUIPU_AUTH_TOKEN", "QUIPU_SERVER"):
            self.assertNotIn(key, environment)
        self.assertEqual(environment["HOME"], str((self.root / "worker-home").resolve()))

    def test_receiver_shapes_exclude_rule_sets_but_keep_shacl(self):
        shapes = self.root / "tooling" / "shapes"
        shapes.mkdir(parents=True)
        (shapes / "aegis-class-subsumption.rules.ttl").write_text("# rules, not SHACL")
        with self.assertRaisesRegex(ValueError, "no receiver shapes"):
            builder.receiver_shapes(shapes.parent)
        expected = [shapes / "a.ttl", shapes / "z.shapes.ttl"]
        for path in reversed(expected):
            path.write_text("# SHACL fixture")
        self.assertEqual(builder.receiver_shapes(shapes.parent), expected)

    def test_deterministic_archive_and_exact_readback(self):
        self.prepare()
        other = self.root / "second.tar.gz"
        publisher.package(self.stage, other)
        self.assertEqual(self.archive.read_bytes(), other.read_bytes())
        self.assertEqual(verifier.verify(self.root, "v1.2.3", self.revision)["source_revision"], self.revision)

    def test_required_members_and_recipe(self):
        (self.stage / "queries.ttl").unlink()
        with self.assertRaisesRegex(ValueError, "required nonempty"):
            publisher.check_share(self.stage)
        (self.stage / "queries.ttl").write_text("# query")
        (self.stage / "manifest.json").write_text("{}")
        with self.assertRaisesRegex(ValueError, "provider-byte"):
            publisher.check_share(self.stage)

    def test_text_line_span_and_private_members_refuse(self):
        for predicate in ("content", "startLine", "endLine"):
            (self.stage / "export.nt").write_text(
                "<https://example.org/s> <http://aegis.gastown.local/ontology/" + predicate + '> "body" .\n'
            )
            with self.subTest(predicate=predicate), self.assertRaisesRegex(ValueError, "duplicates source"):
                publisher.check_share(self.stage)
        (self.stage / "export.nt").write_text("# empty synthetic")
        (self.stage / "policy-token").write_text("not a real token")
        with self.assertRaisesRegex(ValueError, "unexpected"):
            publisher.check_share(self.stage)

    def test_foreign_repository_and_wrong_source_refuse(self):
        self.prepare()
        for field, value in [
            ("source_repository", "scbrown/quipu"),
            ("source_revision", "f" * 40),
            ("release_tag", "v9.9.9"),
            ("archive_sha256", "f" * 64),
        ]:
            self.proof_path.write_text(json.dumps({**self.proof, field: value}))
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "provenance mismatch"):
                verifier.verify(self.root, "v1.2.3", self.revision)

    def test_checksum_refuses(self):
        self.prepare()
        self.archive.with_name(self.archive.name + ".sha256").write_text("wrong")
        with self.assertRaisesRegex(ValueError, "checksum"):
            verifier.verify(self.root, "v1.2.3", self.revision)

    def test_hold_absence_presence_symlink_and_unknown(self):
        path = self.root / "operator-hold"
        with patch.dict(os.environ, {"QUIPU_SHARE_HOLD_FILE": str(path)}):
            self.assertFalse(publisher.held())
            path.write_text("hold")
            self.assertTrue(publisher.held())
            path.unlink()
            path.symlink_to(self.root / "missing")
            self.assertTrue(publisher.held())
            with patch.object(Path, "lstat", side_effect=PermissionError("fixture")):
                with self.assertRaisesRegex(ValueError, "hold state unreadable"):
                    publisher.held()

    def test_wait_is_bounded(self):
        calls, pauses = [], []

        class Result:
            returncode = 1

        def run(args, **kwargs):
            calls.append(args)
            return Result()

        with self.assertRaisesRegex(ValueError, "bounded"):
            verifier.wait("v1.2.3", self.revision, attempts=2, pause=pauses.append, run=run, admitted=True)
        folder = calls[0][calls[0].index("--dir") + 1]
        self.assertEqual(calls[0], [
            "gh", "release", "download", "v1.2.3", "--repo", "example-owner/yupana", "--dir", folder,
            "--pattern", self.archive.name, "--pattern", self.archive.name + ".sha256",
            "--pattern", self.archive.name + ".provenance.json"])
        self.assertEqual(len(calls), 2)
        self.assertEqual(pauses, [30])

    def test_supported_forge_builds_release_commands(self):
        forge = release_forge.releases("example-owner/yupana")
        base = ["--repo", "example-owner/yupana"]
        self.assertEqual(forge.view_assets("v1.2.3"), ["gh", "release", "view", "v1.2.3", *base, "--json", "assets"])
        self.assertEqual(forge.asset_names('{"assets": [{"name": "a"}, {"name": "b"}]}'), {"a", "b"})
        self.assertEqual(forge.upload("v1.2.3", ["x", "y"]), ["gh", "release", "upload", "v1.2.3", *base, "x", "y"])

    def test_unsupported_forges_refuse_before_any_command(self):
        def forbidden(*args, **kwargs):
            self.fail("a refused forge ran a command")

        for name in ("forgejo", "gitlab", "", "GitHub"):
            with self.subTest(forge=name), patch.object(release_forge, "FORGE", name), \
                    patch.object(publisher, "command", forbidden), \
                    patch.dict(os.environ, {"QUIPU_SHARE_HOLD_FILE": str(self.root / "no-hold")}):
                with self.assertRaisesRegex(ValueError, "no release provider.*supported: github"):
                    publisher.publish("v1.2.3", self.revision, self.root / "output")
                with self.assertRaisesRegex(ValueError, "no release provider.*supported: github"):
                    verifier.wait("v1.2.3", self.revision, attempts=1, run=forbidden, admitted=True)

    def test_unadmitted_release_makes_no_read_or_wait(self):
        def forbidden(*args, **kwargs):
            self.fail("unadmitted release attempted a read or pause")

        result = verifier.wait("v1.2.3", self.revision, run=forbidden, pause=forbidden)
        self.assertEqual(result, {
            "status": "NOT_ADMITTED", "source_repository": "example-owner/yupana",
            "release_tag": "v1.2.3", "source_revision": self.revision,
        })
        with self.assertRaisesRegex(ValueError, "invalid release identity"):
            verifier.wait("bad-tag", self.revision, run=forbidden)
        with self.assertRaisesRegex(ValueError, "boolean"):
            verifier.wait("v1.2.3", self.revision, admitted="false", run=forbidden)

    def test_admitted_release_still_verifies_downloaded_bytes(self):
        self.prepare()
        calls = []

        def download(args, **kwargs):
            calls.append(args)
            folder = Path(args[args.index("--dir") + 1])
            for source in (self.archive, self.proof_path, Path(str(self.archive) + ".sha256")):
                shutil.copyfile(source, folder / source.name)
            return subprocess.CompletedProcess(args, 0)

        result = verifier.wait("v1.2.3", self.revision, attempts=1, run=download, admitted=True)
        self.assertEqual(result["status"], "VERIFIED")
        self.assertEqual(result["source_revision"], self.revision)
        self.assertEqual(len(calls), 1)
        self.archive.with_name(self.archive.name + ".sha256").write_text("wrong")
        with self.assertRaisesRegex(ValueError, "checksum"):
            verifier.wait("v1.2.3", self.revision, attempts=1, run=download, admitted=True)

    def test_admission_cli_reports_output_and_refuses_malformed_values(self):
        for value, status, output in [(None, "NOT_ADMITTED", "false"), ("", "NOT_ADMITTED", "false"),
                                      ("false", "NOT_ADMITTED", "false"), ("true", "ADMITTED", "true")]:
            with self.subTest(value=value):
                env = dict(os.environ)
                env.pop("TRUSTED_REPOSITORY_SHARE_ENABLED", None)
                if value is not None:
                    env["TRUSTED_REPOSITORY_SHARE_ENABLED"] = value
                target = self.root / "github-output"
                target.write_text("existing=retained\n")
                env["GITHUB_OUTPUT"] = str(target)
                result = subprocess.run([sys.executable, str(ROOT / "verify-repository-share.py"), "--admission"],
                                        env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(json.loads(result.stdout)["status"], status)
                self.assertEqual(target.read_text(), "existing=retained\nadmitted=" + output + "\n")
        for value in ("TRUE", "1", " false "):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "admission"):
                verifier.publisher_admitted(value)

    def test_repository_identity_is_required_and_owner_independent(self):
        for value in ("new-owner/renamed-repo", "another.owner/project"):
            with patch.dict(os.environ, {"GITHUB_REPOSITORY": value}):
                self.assertEqual(publisher.repository_identity(), value)
                self.assertEqual(verifier.main(["--admission"])["source_repository"], value)
                self.assertEqual(builder.repository_identity(), value)
        for value in ("", "owner", "owner/repo/extra", "--repo", "owner/repo;cmd"):
            with patch.dict(os.environ, {"GITHUB_REPOSITORY": value}):
                with self.assertRaisesRegex(ValueError, "GITHUB_REPOSITORY"):
                    publisher.repository_identity()

    def test_pendant_scripts_have_no_hardcoded_owner(self):
        for name in ("publish_repository_share.py", "verify-repository-share.py", "build-repository-share.py"):
            source = (ROOT / name).read_text()
            self.assertIn("repository_identity()", source)
            self.assertNotRegex(source, r'["\'][A-Za-z0-9_.-]+/yupana["\']')

    def test_release_workflow_binds_admission_before_readback(self):
        workflow = (ROOT.parent / ".github/workflows/release.yml").read_text()
        job = workflow.split("  repository-pendant:\n", 1)[1]
        self.assertIn("GITHUB_REPOSITORY: ${{ github.repository }}", job)
        self.assertIn("TRUSTED_REPOSITORY_SHARE_ENABLED: ${{ vars.TRUSTED_REPOSITORY_SHARE_ENABLED }}", job)
        self.assertIn("id: publisher\n        run: python3 scripts/verify-repository-share.py --admission", job)
        self.assertIn("if: steps.publisher.outputs.admitted == 'true'", job)
        self.assertLess(job.index("--admission"), job.index("Verify the bounded public pointer corpus"))


class WorkerEnvironment(unittest.TestCase):
    def test_actual_command_and_mcp_child_do_not_inherit_host_configuration(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            host, private = root / "host", root / "private"
            host.mkdir()
            private.mkdir()
            (host / "host-marker").write_text("synthetic fixture")
            ambient = {
                "HOME": str(host), "XDG_CONFIG_HOME": str(host),
                "XDG_DATA_HOME": str(host), "XDG_CACHE_HOME": str(host),
                "XDG_STATE_HOME": str(host), "QUIPU_SERVER": "https://fixture.invalid",
                "QUIPU_AUTH_TOKEN": "synthetic", "BOBBIN_QUIPU_TOKEN": "synthetic",
                "BOBBIN_SERVER": "https://fixture.invalid", "BOBBIN_QUIPU_REMOTE": "fixture",
                "GH_TOKEN": "synthetic", "UNRECOGNIZED_SECRET": "synthetic",
                "HTTP_PROXY": "https://fixture.invalid", "PYTHONPATH": str(host),
            }
            probe = """import os,json,pathlib
keys = ["QUIPU_SERVER","QUIPU_AUTH_TOKEN","BOBBIN_QUIPU_TOKEN","BOBBIN_SERVER","BOBBIN_QUIPU_REMOTE","GH_TOKEN","UNRECOGNIZED_SECRET","HTTP_PROXY","PYTHONPATH"]
result = {"host_marker": (pathlib.Path.home()/"host-marker").exists(), "ambient_keys": [key for key in keys if key in os.environ], "home": str(pathlib.Path.home()), "xdg": {key: os.environ[key] for key in ("XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_CACHE_HOME","XDG_STATE_HOME")}}
"""
            fake = private / "fake-mcp"
            fake.write_text("#!" + sys.executable + "\n" + probe + """
import sys
for line in sys.stdin:
    request=json.loads(line)
    if "id" not in request:
        continue
    response = {} if request["id"] == 0 else {"content":[{"type":"text","text":json.dumps(result)}]}
    print(json.dumps({"jsonrpc":"2.0","id":request["id"],"result":response}),flush=True)
""")
            fake.chmod(0o700)
            with patch.dict(os.environ, ambient):
                direct = json.loads(builder.command([sys.executable, "-c", probe + "print(json.dumps(result))"], cwd=private))
                (mcp,) = builder.local_mcp(fake, private / "test.db", [("fixture", {})])
                # Explicit caller environments remain available only when requested,
                # as required by the live-policy helper's reviewed exception.
                explicit = json.loads(builder.command([sys.executable, "-c", probe + "print(json.dumps(result))"], cwd=private, env=dict(os.environ)))
            self.assertTrue(explicit["host_marker"])
            self.assertIn("GH_TOKEN", explicit["ambient_keys"])
            for result in (direct, mcp):
                self.assertFalse(result["host_marker"])
                self.assertEqual(result["ambient_keys"], [])
                home = Path(result["home"])
                self.assertEqual(home.parent, private)
                self.assertEqual(home.stat().st_mode & 0o777, 0o700)
                for directory in result["xdg"].values():
                    self.assertEqual(Path(directory).parent, home)
                    self.assertEqual(Path(directory).stat().st_mode & 0o777, 0o700)


def load_tests(loader, tests, pattern):
    provider_tests = load("repository_embedding_controls", ROOT / "test-repository-share-embedding.py")
    tests.addTests(loader.loadTestsFromModule(provider_tests))
    return tests


class ReleaseReads(unittest.TestCase):
    """Forge reads survive a dropped connection; the upload is never repeated."""

    setUp = Publication.setUp

    def attempt(self, failures):
        """Run publish() against a fake forge; failures maps an action to its failing calls."""
        names, calls, pauses, published = [], [], [], {}
        engine = self.root / "engine"
        engine.mkdir()
        for name in ("quipu", "quipu-server", "bobbin"):
            (engine / name).write_text(name)

        def command(args):
            args = [str(value) for value in args]
            if args[0] == "git":
                return "" if "status" in args else self.revision + "\n"
            action = args[2]
            calls.append(action)
            folder = Path(args[args.index("--dir") + 1]) if action == "download" else None
            if calls.count(action) <= failures.get(action, 0):
                if folder:
                    (folder / names[0]).write_text("partial")
                raise subprocess.CalledProcessError(1, args, stderr="net/http: TLS handshake timeout")
            if action == "view":
                return json.dumps({"assets": [{"name": name} for name in published]})
            if action == "upload":
                for path in map(Path, args[6:]):
                    published[path.name] = path.read_bytes()
                    names.append(path.name)
                return ""
            for name, data in published.items():
                with (folder / name).open("xb") as handle:
                    handle.write(data)
            return ""

        def build(revision, source, tooling, binary, bobbin, stage):
            shutil.copytree(self.stage, stage)

        environment = {
            "QUIPU_SHARE_HOLD_FILE": str(self.root / "no-hold"),
            "QUIPU_SHARE_ENGINE_BIN": str(engine / "quipu"),
            "QUIPU_SHARE_ENGINE_SOURCE": str(engine),
            "QUIPU_SHARE_BOBBIN": str(engine / "bobbin"),
            "QUIPU_SHARE_ENGINE_REVISION": self.revision,
            "QUIPU_SHARE_ENGINE_BIN_SHA256": publisher.digest(engine / "quipu"),
            "QUIPU_SHARE_ENGINE_SERVER_SHA256": publisher.digest(engine / "quipu-server"),
            "QUIPU_SHARE_BOBBIN_SHA256": publisher.digest(engine / "bobbin"),
        }
        loader = SimpleNamespace(
            spec_from_file_location=lambda *_: SimpleNamespace(loader=SimpleNamespace(exec_module=lambda _: None)),
            module_from_spec=lambda _: SimpleNamespace(build=build))
        read = functools.partial(publisher.read_release, pause=pauses.append)
        outcome = None
        with patch.dict(os.environ, environment), \
                patch.object(publisher, "command", command), \
                patch.object(publisher, "read_release", read), \
                patch.object(publisher, "importlib", SimpleNamespace(util=loader)):
            try:
                outcome = publisher.publish("v1.2.3", self.revision, self.root / "output")
            except subprocess.CalledProcessError as error:
                outcome = error
        return outcome, calls, pauses

    def test_dropped_reads_recover_and_upload_happens_once(self):
        outcome, calls, pauses = self.attempt({"view": 1, "download": 2})
        self.assertIs(outcome["published_and_read_back"], True)
        self.assertEqual(calls, ["view", "view", "upload", "download", "download", "download"])
        self.assertEqual(pauses, [5, 5, 10])

    def test_failed_upload_is_not_retried(self):
        outcome, calls, pauses = self.attempt({"upload": 1})
        self.assertIsInstance(outcome, subprocess.CalledProcessError)
        self.assertEqual((calls, pauses), (["view", "upload"], []))

    def test_persistent_read_failure_is_bounded_and_uploads_nothing(self):
        outcome, calls, pauses = self.attempt({"view": 99})
        self.assertIsInstance(outcome, subprocess.CalledProcessError)
        self.assertEqual(calls, ["view"] * (len(publisher.READ_PAUSES) + 1))
        self.assertEqual(pauses, list(publisher.READ_PAUSES))


class CommandStderr(unittest.TestCase):
    """A failed tool's own stderr must reach this process's stderr."""

    command = staticmethod(publisher.command)

    def run_command(self, code):
        import contextlib
        import io
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            try:
                return self.command([sys.executable, "-c", code]), err.getvalue(), None
            except subprocess.CalledProcessError as error:
                return None, err.getvalue(), error

    def test_failed_command_surfaces_its_stderr_and_still_raises(self):
        out, err, error = self.run_command(
            "import sys; sys.stderr.write('HTTP 422: asset name already exists'); sys.exit(3)")
        self.assertIsNotNone(error)
        self.assertEqual(error.returncode, 3)
        self.assertIn("HTTP 422: asset name already exists", err)
        self.assertIn("exited 3", err)

    def test_failed_command_stderr_is_bounded(self):
        _, err, error = self.run_command("import sys; sys.stderr.write('x' * 20000 + 'TAIL'); sys.exit(1)")
        self.assertIsNotNone(error)
        self.assertIn("TAIL", err)
        self.assertLess(len(err), 8500)

    def test_success_returns_stdout_and_stays_quiet(self):
        out, err, error = self.run_command("print('ok')")
        self.assertIsNone(error)
        self.assertEqual(out, "ok\n")
        self.assertEqual(err, "")


class BuilderCommandStderr(CommandStderr):
    command = staticmethod(builder.command)

    def test_child_diagnostic_redacted_before_tail_and_without_argv(self):
        import contextlib
        import io
        multiline = "fixture-secret-start\n" + "x" * 20000 + "\nfixture-secret-end"
        error = subprocess.CalledProcessError(7, ["private-command", "private-argument"], stderr=(
            multiline + "\n"
            "Authorization: Bearer fixture-bearer password=fixture-pass "
            "https://fixture-user:fixture-password@example.org/ ghp_fixturetoken "
            "fixture-env-value\nRuntimeError: owl:sameAs alias published"))
        captured = io.StringIO()
        with patch.dict(os.environ, {"FIXTURE_SECRET": "fixture-env-value", "MULTILINE_SECRET": multiline}), \
                patch.object(subprocess, "run", side_effect=error), contextlib.redirect_stderr(captured):
            with self.assertRaises(subprocess.CalledProcessError) as raised:
                self.command(["private-command", "private-argument"])
        self.assertIs(raised.exception, error)
        output = captured.getvalue()
        self.assertIn("RuntimeError: owl:sameAs alias published", output)
        self.assertIn("[REDACTED]", output)
        self.assertNotIn("fixture-secret-end", output)
        self.assertNotIn("x" * 100, output)
        for secret in ("fixture-bearer", "fixture-pass", "fixture-user", "fixture-password",
                       "ghp_fixturetoken", "fixture-env-value", "private-command", "private-argument"):
            self.assertNotIn(secret, output)
        self.assertLess(len(output), 8500)


class PublisherRedaction(BuilderCommandStderr):
    command = staticmethod(publisher.command)


if __name__ == "__main__":
    unittest.main()
