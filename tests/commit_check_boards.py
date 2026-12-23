"""Run the commit gate against the disposable Quipu Seeds routing lab."""

import json
import os
from pathlib import Path
import shutil
import sys
import tempfile

from probe import GRAPH, Lab, READ_TOKEN, Witness, prepare


class CommitLab(Lab):
    def start(self, name, config, db):
        # Only the policy and repository registration belong in ROOT.
        self.qp("load", self.root / "policy.ttl", "--db", db)
        return super().start(name, config, db)


def exercise(lab, binary, repo, namespace):
    # The same workflow coordinates mint the same parent in each isolated board.
    create = ["create", "Migration", "--workflow-run", "urn:lab:run",
              "--step", "migration", "--visit", "1"]
    parent = lab.run(["sd", "--store", "scratch.db", "--graph", GRAPH,
                      *create, "--silent"]).stdout.strip()
    lab.write(lab.root / "policy.ttl", f"""
        @prefix p: <{namespace}> .
        <https://example.org/policy> a p:TextRule ;
            p:regex "(?m)^external-scheduler/v1:" ;
            p:enforcementTier "block" ;
            p:identifierClass "commit-scheduler/v1:{parent}" .
        <https://example.org/repos/one> a p:GitRepo ;
            p:externalUrl "https://example.org/team/one" .
    """)
    witness = Witness(lab.root)
    try:
        legacy, split = prepare(lab, witness)
        for endpoint in (legacy, split):
            created = lab.sd(endpoint, *create)
            assert json.loads(created.stdout)["id"] == parent
            child = json.loads(lab.sd(
                endpoint, "create", "Exception", "--parent", parent,
                "--description", "Repository: https://example.org/repos/one\nclock.timer"
            ).stdout)["id"]
            message = repo / "message"
            message.write_text(f"timer\n\nSchedule-Exception: {child}\n")
            # Keep the setup writer profile out of the commit process.
            env = dict(lab.env, SEEDS_GRAPH=GRAPH, XDG_CONFIG_HOME=str(lab.root / "empty"),
                       YUPANA_METRICS_PATH=str(repo / "metrics.jsonl"))
            command = [binary, "commit-check", "--endpoint", endpoint,
                       "--message-file", message]
            if endpoint == split:
                reader = lab.root / "reader"
                lab.write(reader, READ_TOKEN)
                env["SEEDS_QUIPU_READ_TOKEN_FILE"] = str(reader)
            result = lab.run(command, cwd=repo, env=env)
            report = json.loads(result.stdout)
            assert report["outcome"] == "allow" and report["exception"] == child, report
            if endpoint == split:
                # Same live child, policy and graph. Only the named read token changes.
                lab.write(reader, "invalid-fixture-reader")
                result = lab.run(command, cwd=repo, env=env, check=False)
                report = json.loads(result.stdout)
                assert result.returncode and report["outcome"] == "unknown", report
                assert report["exception"] is None and "exception reader failed" in report["reason"], report
    finally:
        lab.close()
        witness.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        lab = CommitLab(root, Path(shutil.which("quipu-server")).parent, root / "log.json")
        lab.env = dict(PATH=os.environ["PATH"], HOME=str(root), USER="fixture",
                       XDG_CONFIG_HOME=str(root / "config"))
        exercise(lab, sys.argv[1], Path(sys.argv[2]), sys.argv[3])
