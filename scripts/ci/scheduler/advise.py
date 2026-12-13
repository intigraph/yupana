#!/usr/bin/env python3
"""Replay committed Git ranges through the real CLI with a local warn catalogue."""

import argparse
from collections import Counter
from contextlib import contextmanager
import http.server
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import threading


class Advisory(http.server.BaseHTTPRequestHandler):
    """Finite catalogue. Never resolve exceptions or contact the host store."""

    def do_POST(self):
        query = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["query"]
        subject = "https://example.org/scheduler-policy"
        if "SELECT ?c WHERE" in query:
            rows = []
        elif "SELECT DISTINCT ?s WHERE" in query and "commit-scheduler/v1:" in query:
            # Take the vocabulary namespace from the CLI's membership query.
            match = re.search(r"<([^<> ]+/)identifierClass>", query)
            if not match:
                self.send_error(400)
                return
            self.server.namespace = match.group(1)
            rows = [{"s": {"type": "uri", "value": subject}}]
        elif query == f"SELECT ?property ?value WHERE {{ <{subject}> ?property ?value }}":
            values = {"regex": "(?m)^external-scheduler/v1:", "enforcementTier": "warn",
                      "identifierClass": "commit-scheduler/v1:change-root"}
            rows = [{"property": {"type": "uri", "value": self.server.namespace + key},
                     "value": {"type": "literal", "value": value}}
                    for key, value in values.items()]
        else:
            self.send_error(400)
            return
        body = json.dumps({"results": {"bindings": rows}}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


@contextmanager
def catalogue():
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Advisory) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def ranges(repo, base, to, last):
    def git(*args):
        return subprocess.check_output(
            ["git", "-C", repo, *args], text=True, timeout=30
        ).strip()

    def commit(ref):
        return git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}")

    head = commit(to)
    if base is not None:
        return [(commit(base), head)]
    if not 1 <= last <= 1000:
        raise ValueError("history length must be 1..1000")
    chain = git("rev-list", "--first-parent", f"-n{last + 1}", head).splitlines()
    if len(chain) != last + 1:
        raise ValueError("insufficient first-parent history for the requested sample")
    return list(zip(chain[1:], chain))


def check(binary, repo, endpoint, home, base, head):
    # No caller credentials, live configuration, or shared metrics destination.
    env = {"PATH": os.environ["PATH"], "HOME": home, "GIT_TERMINAL_PROMPT": "0",
           "YUPANA_METRICS_PATH": str(Path(home) / "metrics.jsonl")}
    result = subprocess.run(
        [binary, "commit-check", "--repo", repo, "--endpoint", endpoint,
         "--base", base, "--to", head],
        capture_output=True, env=env, timeout=60,
    )
    report = json.loads(result.stdout)
    outcome = report["outcome"]
    additions = len(report["additions"])
    if outcome not in {"advise", "allow", "unknown", "unavailable"}:
        raise ValueError("unexpected outcome for local advisory policy")
    if (result.returncode != 0) != (outcome == "unknown"):
        raise ValueError("CLI exit status contradicts outcome")
    if outcome in {"allow", "advise"} and (
        not report["rules"] or (outcome == "advise") != bool(additions)
    ):
        raise ValueError("inconsistent advisory result")
    # Never echo the definition or command from untrusted source.
    return {"base": base, "head": head, "outcome": outcome, "additions": additions,
            "locations": [{"path": fact["path"], "kind": fact["kind"]}
                          for fact in report["additions"]]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True)
    parser.add_argument("--repo", default=".")
    parser.add_argument("--to", required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--base")
    mode.add_argument("--last", type=int)
    args = parser.parse_args()
    pairs = ranges(args.repo, args.base, args.to, args.last)
    counts = Counter()
    with catalogue() as endpoint, tempfile.TemporaryDirectory() as home:
        for base, head in pairs:
            row = check(args.binary, args.repo, endpoint, home, base, head)
            print(json.dumps(row))
            counts[row["outcome"]] += 1
    print(json.dumps({"mode": "advise", "total": len(pairs), "counts": counts}))
    if counts["advise"]:
        print("::warning::Scheduled work added. Use a Chaski reaction on a Quipu event or stored deadline.")
    if counts["unknown"] or counts["unavailable"]:
        print("::warning::Scheduler review incomplete. Inspect unresolved ranges.")
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
