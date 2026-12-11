"""Bounded private producer diagnostics; never include child command arguments."""

import os
import re
import sys

STDERR_LIMIT = 8192


def report_failure(error):
    """Redact the whole child diagnostic before bounding its retained tail."""
    value = error.stderr or ""
    text = value.decode("utf-8", errors="replace") if isinstance(value, bytes) else value
    text = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", text)
    for key, secret in os.environ.items():
        if len(secret) >= 4 and re.search(r"token|secret|password|credential|private.?key", key, re.I):
            text = text.replace(secret, "[REDACTED]")
    text = re.sub(r"(?i)((?:authorization\s*[:=]\s*)?(?:bearer|basic)\s+)\S+", r"\1[REDACTED]", text)
    text = re.sub(r"(?i)((?:token|password|secret|api[_-]?key)\s*[:=]\s*)[^\s,;]+", r"\1[REDACTED]", text)
    text = re.sub(r"(?:gh[pousr]_[A-Za-z0-9_]+|github_pat_[A-Za-z0-9_]+|AGE-SECRET-KEY-[A-Z0-9]+)", "[REDACTED]", text)
    text = re.sub(r"(https?://)[^/\s@]+@", r"\1[REDACTED]@", text)
    text = re.sub(r"-----BEGIN [^-]*PRIVATE KEY-----.*?(?:-----END [^-]*PRIVATE KEY-----|$)",
                  "[REDACTED PRIVATE KEY]", text, flags=re.S)
    if text.strip():
        marker = " [truncated]" if len(text) > STDERR_LIMIT else ""
        print(f"repository-share child exited {error.returncode}{marker}: " + text.strip()[-STDERR_LIMIT:], file=sys.stderr)
