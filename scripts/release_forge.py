"""Release operations by forge. Callers ask a provider; they never name its CLI.

A provider builds argument vectors and reads their output. Running them stays
with the caller, which owns timeouts, error reporting and publication holds.
"""

import json

FORGE = "github"


class GitHubReleases:
    def __init__(self, repository):
        self.repository = repository

    def _release(self, action, tag, *rest):
        return ["gh", "release", action, tag, "--repo", self.repository, *rest]

    def view_assets(self, tag):
        return self._release("view", tag, "--json", "assets")

    def asset_names(self, output):
        return {asset["name"] for asset in json.loads(output)["assets"]}

    def upload(self, tag, paths):
        """Never passes --clobber: an existing asset must fail the upload."""
        return self._release("upload", tag, *paths)

    def download(self, tag, folder, names):
        patterns = [arg for name in names for arg in ("--pattern", name)]
        return self._release("download", tag, "--dir", folder, *patterns)


PROVIDERS = {"github": GitHubReleases}


def releases(repository, forge=None):
    """Return the release provider for a forge, or refuse naming the supported ones."""
    name = FORGE if forge is None else forge
    provider = PROVIDERS.get(name)
    if provider is None:
        raise ValueError(f"no release provider for forge {name!r}; supported: {', '.join(sorted(PROVIDERS))}")
    return provider(repository)
