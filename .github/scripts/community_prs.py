"""Enforce the upstream repository's community PR targets using GitHub metadata."""

import json
import os
import re
import subprocess
from urllib.parse import quote


TARGET_RULESET = 29442501
MAINTAINER_CHECK = "OverExile / maintainer PR source"


def api(endpoint, method="GET", *, body=None):
    command = ["gh", "api", "--method", method, endpoint]
    if body is not None:
        command.extend(["--input", "-"])
    result = subprocess.run(
        command, input=json.dumps(body) if body is not None else None,
        text=True, stdout=subprocess.PIPE, check=True,
    )
    return json.loads(result.stdout)


def open_pulls(repo):
    # Collect the snapshot before closing anything so later pages don't shift.
    output = subprocess.check_output([
        "gh", "api", f"{repo}/pulls?state=open&per_page=100", "--paginate",
        "--jq", ".[] | [.number, .base.ref] | @json",
    ], text=True)
    return [json.loads(line) for line in output.splitlines()]


def active_targets(repo):
    ruleset = api(f"{repo}/rulesets/{TARGET_RULESET}")
    refs = ruleset["conditions"]["ref_name"]
    if (ruleset["enforcement"] != "active" or refs["include"] != ["~ALL"]
            or not any(rule["type"] == "update" for rule in ruleset["rules"])):
        raise ValueError("Expected the active maintainer-only ruleset to restrict all branches.")
    targets = set()
    for ref in refs["exclude"]:
        if not re.fullmatch(r"refs/heads/dev/[^*?\[\]\\]+", ref):
            raise ValueError(f"Expected an exact development branch in the ruleset: {ref!r}")
        branch = ref.removeprefix("refs/heads/")
        version = re.fullmatch(r"dev/(\d+\.\d+\.\d+)", branch)
        if version:
            tag = "v" + version.group(1)
            matches = api(f"{repo}/git/matching-refs/tags/{tag}")
            if any(match["ref"] == f"refs/tags/{tag}" for match in matches):
                continue
        targets.add(branch)
    return targets


def from_maintainer(repo, pull):
    head = pull["head"]["repo"]
    base = pull["base"]["repo"]
    if not head or head["id"] != base["id"]:
        return False
    if pull["user"]["id"] == base["owner"]["id"]:
        return True
    author = quote(pull["user"]["login"], safe="")
    return api(f"{repo}/collaborators/{author}/permission")["permission"] == "admin"


def mark_maintainer_source(repo, pull):
    # A merge SHA ties the result to this base and head. A conflicting PR has
    # no test merge commit and can be checked after the conflict is resolved.
    sha = pull["merge_commit_sha"]
    if not sha or pull["mergeable"] is not True:
        return
    statuses = api(f"{repo}/commits/{sha}/statuses?per_page=100")
    latest = next((s for s in statuses if s["context"] == MAINTAINER_CHECK), None)
    if (latest and latest["state"] == "success"
            and (latest.get("creator") or {}).get("login") == "github-actions[bot]"):
        return
    api(f"{repo}/statuses/{sha}", "POST", body={
        "context": MAINTAINER_CHECK, "state": "success",
        "description": "Opened by an upstream administrator from a branch in this repository.",
    })


def reconcile(repo):
    targets = active_targets(repo)
    print("Open community targets:", ", ".join(sorted(targets)) or "(none)")
    for number, base in open_pulls(repo):
        if base in targets:
            continue
        endpoint = f"{repo}/pulls/{number}"
        # Re-read just before acting: the PR may have closed or been retargeted.
        pull = api(endpoint)
        if pull["state"] != "open" or pull["base"]["ref"] in targets:
            continue
        if from_maintainer(repo, pull):
            mark_maintainer_source(repo, pull)
        else:
            api(endpoint, "PATCH", body={"state": "closed"})
            print(f"Closed PR #{number} to {pull['base']['ref']}.")


if __name__ == "__main__":
    reconcile("repos/" + os.environ["GITHUB_REPOSITORY"])
