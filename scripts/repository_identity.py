"""Repository identity shared by pendant production and readback."""

import os
import re


def repository_identity():
    """Require the release repository supplied by CI or the trusted dispatcher."""
    repository = os.environ.get("GITHUB_REPOSITORY", "")
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repository):
        raise ValueError("GITHUB_REPOSITORY must be an owner/repository identity")
    return repository
