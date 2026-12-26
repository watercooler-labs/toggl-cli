"""Read-only checks before exchanging GitHub OIDC for a crates.io token."""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import tomllib
from urllib.request import Request, urlopen

import release

REPOSITORY = "watercooler-labs/toggl-cli"


def check_event(event, ref, sha, package):
    if event["action"] != "published" or event["repository"]["full_name"] != REPOSITORY:
        raise ValueError("expected a published toggl-cli release")
    tag = event["release"]["tag_name"]
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag) or ref != f"refs/tags/{tag}":
        raise ValueError("expected a stable vMAJOR.MINOR.PATCH release tag")
    if package["name"] != "toggl" or tag != f"v{package['version']}":
        raise ValueError("release does not match the toggl package in Cargo.toml")
    check_release(event["release"], tag, sha)
    return tag


def check_release(record, tag, sha):
    if record["draft"] is not False or record["prerelease"] is not False or not record["published_at"]:
        raise ValueError("release is not published and stable")
    # Draft Release always pins the full SHA, never a branch name.
    if record["tag_name"] != tag or record["target_commitish"] != sha:
        raise ValueError("release tag or target differs from the event commit")


def check_live_release(tag, release_id, sha):
    repo = f"repos/{REPOSITORY}"
    current = json.loads(subprocess.check_output(["gh", "api", f"{repo}/releases/tags/{tag}"]))
    check_release(current, tag, sha)
    if current["id"] != release_id:
        raise ValueError("release was replaced")
    commit = subprocess.check_output(
        ["gh", "api", f"{repo}/commits/refs/tags/{tag}", "--jq", ".sha"], text=True
    ).strip()
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    if head != sha or commit != sha:
        raise ValueError("checkout, live tag and release commit must agree")


def download(url):
    request = Request(url, headers={"User-Agent": f"toggl-cli release (https://github.com/{REPOSITORY})"})
    with urlopen(request, timeout=30) as response:
        return response.read()


def already_published(version, sha):
    # This crate already exists. A lookup error (even a 404) is not permission to publish.
    index = download("https://index.crates.io/to/gg/toggl")
    records = [json.loads(line) for line in index.splitlines()]
    if not records or any(record["name"] != "toggl" for record in records):
        raise ValueError("unexpected crates.io index for toggl")
    for record in records:
        if record["vers"] != version:
            continue
        if record["yanked"] is not False:
            raise ValueError(f"toggl {version} was yanked; investigate before retrying")
        data = download(f"https://static.crates.io/crates/toggl/toggl-{version}.crate")
        if hashlib.sha256(data).hexdigest() != record["cksum"]:
            raise ValueError("published crate checksum does not match the index")
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
            with archive.extractfile(f"toggl-{version}/.cargo_vcs_info.json") as metadata:
                vcs = json.load(metadata)
        if vcs["git"]["sha1"] != sha or vcs["git"].get("dirty"):
            raise ValueError("published crate does not identify the clean release commit")
        return True
    return False


def main():
    if os.environ["GITHUB_EVENT_NAME"] != "release":
        raise ValueError("only release events can publish to crates.io")
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    sha = os.environ["GITHUB_SHA"]
    with (release.ROOT / "Cargo.toml").open("rb") as manifest:
        package = tomllib.load(manifest)["package"]
    tag = check_event(event, os.environ["GITHUB_REF"], sha, package)
    check_live_release(tag, event["release"]["id"], sha)

    # Rerunning a single job reuses the original verification job's result.
    if os.environ["GITHUB_RUN_ATTEMPT"] != "1":
        with tempfile.TemporaryDirectory() as directory:
            subprocess.run([
                "gh", "release", "download", tag, "--repo", REPOSITORY, "--dir", directory,
                "--pattern", "*.zip", "--pattern", "*.sha256", "--pattern", "VERSION",
            ], check=True)
            release.verify(Path(directory), package["version"])

    published = already_published(package["version"], sha)
    if published:
        print(f"{tag} already published from {sha}; skipping authentication and upload")
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
        print("publish=false" if published else "publish=true", file=output)


if __name__ == "__main__":
    main()
