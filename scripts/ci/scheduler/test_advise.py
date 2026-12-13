"""Exercise committed ranges, including a shrink and an unresolved comparison."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from advise import catalogue, check, ranges


class Advice(unittest.TestCase):
    def test_committed_changes(self):
        binary = Path(os.environ["YUPANA_TEST_BINARY"]).resolve(strict=True)
        examples = json.loads(Path(__file__).with_name("fixtures.json").read_text())
        with tempfile.TemporaryDirectory() as tmp, catalogue() as endpoint:
            repo = Path(tmp) / "repo"

            def git(*args):
                subprocess.run(["git", "-C", repo, *args], check=True)

            def commit():
                git("add", "-A")
                git("-c", "user.name=Fixture", "-c", "user.email=test@example.org",
                    "commit", "-qm", "fixture")

            repo.mkdir()
            git("init", "-q")
            (repo / "README.md").write_text("ordinary change\n")
            commit()
            for path, content in examples.items():
                file = repo / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(content)
                commit()
            for path in examples:
                (repo / path).unlink()
            commit()
            pairs = ranges(repo, None, "HEAD", len(examples) + 1)
            self.assertEqual(pairs[:1], ranges(repo, "HEAD^", "HEAD", None))
            with self.assertRaises(ValueError):
                ranges(repo, None, "HEAD", len(pairs) + 1)
            for index, pair in enumerate(pairs):
                row = check(binary, repo, endpoint, tmp, *pair)
                self.assertEqual(row["outcome"], "advise" if index else "allow", pair)
                self.assertEqual(row["additions"], int(index != 0))
            row = check(binary, repo, endpoint, tmp, "missing", "HEAD")
            self.assertEqual(row["outcome"], "unknown")
            metrics = [json.loads(line) for line in (Path(tmp) / "metrics.jsonl").read_text().splitlines()]
            self.assertEqual([event["result"] for event in metrics if event["kind"] == "commit-schedule"],
                             ["allow"] + ["advise"] * len(examples) + ["unknown"])


if __name__ == "__main__":
    unittest.main()
