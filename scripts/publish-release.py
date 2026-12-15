#!/usr/bin/env python3
"""Manage this workflow's private release draft; publish only complete assets.

This script runs on GitHub Actions with the job's scoped GH_TOKEN. It never
moves an existing tag, replaces a published release, or touches a user draft.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

from release_assets import PLATFORMS, expected_assets, flatpak_name
RELEASE_NOTES = Path(__file__).resolve().parents[1] / "docs" / "releases"


class GitHub:
    def __init__(self) -> None:
        self.repo = os.environ["GITHUB_REPOSITORY"]
        self.api = os.environ.get("GITHUB_API_URL", "https://api.github.com").rstrip("/")
        self.token = os.environ["GH_TOKEN"]
        if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", self.repo):
            raise ValueError("Invalid GitHub repository name")

    def request(self, path: str, method: str = "GET", payload=None, binary: bytes | None = None, missing=False):
        url = path if path.startswith("https://") else self.api + "/repos/" + self.repo + "/" + path.lstrip("/")
        headers = {"Authorization": "Bearer " + self.token, "Accept": "application/vnd.github+json",
                   "X-GitHub-Api-Version": "2022-11-28", "User-Agent": "OverExile-release-workflow"}
        data = None
        if binary is not None:
            data = binary
            headers["Content-Type"] = "application/octet-stream"
        elif payload is not None:
            data = json.dumps(payload).encode("utf-8")
            headers["Content-Type"] = "application/json"
        request = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with urllib.request.urlopen(request, timeout=180 if binary is not None else 30) as response:
                raw = response.read()
                return json.loads(raw) if raw else None
        except urllib.error.HTTPError as error:
            if missing and error.code == 404:
                return None
            try:
                detail = json.loads(error.read()).get("message", "GitHub API error")
            except Exception:
                detail = "GitHub API error"
            raise RuntimeError(f"GitHub {method} {urllib.parse.urlsplit(url).path}: HTTP {error.code}: {detail}") from None

    def releases(self):
        result = []
        for page in range(1, 101):
            entries = self.request(f"releases?per_page=100&page={page}")
            result.extend(entries)
            if len(entries) < 100:
                return result
        raise RuntimeError("Release listing exceeds bounded pagination")


def marker(tag: str) -> str:
    return f"<!-- overexile-release-workflow:{tag} -->"


def run_url(repo: str) -> str:
    return f"{os.environ.get('GITHUB_SERVER_URL', 'https://github.com')}/{repo}/actions/runs/{os.environ.get('GITHUB_RUN_ID', '')}"


def validate_identity(tag: str, commit: str) -> None:
    if not re.fullmatch(r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", tag):
        raise ValueError("Invalid release tag")
    if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", commit):
        raise ValueError("Invalid source commit")


def assert_tag_target(api: GitHub, tag: str, commit: str, required=False) -> None:
    path = "git/ref/tags/" + urllib.parse.quote(tag, safe="")
    # Publishing a draft can return before GitHub's refs API sees its tag.
    for delay in ((0, 1, 2, 4, 8, 15, 30) if required else (0,)):
        if delay:
            time.sleep(delay)
        ref = api.request(path, missing=True)
        if ref:
            break
    else:
        if required:
            raise RuntimeError(f"Published release tag {tag} is still unavailable after 60 seconds")
        return
    obj = ref["object"]
    for _ in range(8):
        if obj["type"] != "tag":
            break
        obj = api.request("git/tags/" + obj["sha"])["object"]
    if obj["type"] != "commit" or obj["sha"] != commit:
        raise RuntimeError(f"Existing {tag} points elsewhere; refusing to move or republish it.")


def owned_draft(api: GitHub, release_id: int, tag: str, commit: str):
    release = api.request(f"releases/{release_id}")
    if not release.get("draft") or marker(tag) not in (release.get("body") or ""):
        raise RuntimeError("Refusing to modify a published release or an unrelated draft.")
    if release.get("target_commitish") != commit:
        raise RuntimeError("Draft target no longer matches this build commit.")
    return release


def find_draft(api: GitHub, tag: str):
    matching = [r for r in api.releases() if r.get("tag_name") == tag or marker(tag) in (r.get("body") or "")]
    if len(matching) > 1:
        raise RuntimeError(f"Multiple releases match {tag}; refusing to choose one.")
    if not matching:
        return None
    release = matching[0]
    if not release.get("draft") or marker(tag) not in (release.get("body") or ""):
        raise RuntimeError(f"{tag} already has a published release or a user-managed draft.")
    return release


def draft_body(api: GitHub, args, status: str, details: str = "") -> str:
    return f"{marker(args.tag)}\n\n**Status: {status}**\n\nSource commit: `{args.commit}`\n\nBuild: {run_url(api.repo)}\n\n{details}\n"


def prepare(api: GitHub, args) -> None:
    assert_tag_target(api, args.tag, args.commit)
    draft = find_draft(api, args.tag)
    payload = {"tag_name": args.tag, "target_commitish": args.commit, "draft": True,
               "name": f"OverExile {args.tag} (building)",
               "body": draft_body(api, args, "building", "Native Linux, Windows, Apple Silicon macOS, and Intel macOS builds are running. This draft is not a released build.")}
    if draft:
        release = api.request(f"releases/{draft['id']}", "PATCH", payload)
    else:
        release = api.request("releases", "POST", payload)
    if not release.get("draft"):
        raise RuntimeError("GitHub did not create an unpublished draft")
    print(f"draft_id={release['id']}")


def file_hash(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def publish(api: GitHub, args) -> None:
    release = owned_draft(api, args.draft_id, args.tag, args.commit)
    assert_tag_target(api, args.tag, args.commit)
    names = expected_assets(args.tag)
    assets = args.assets.resolve()
    if {p.name for p in assets.iterdir() if p.is_file()} != set(names):
        raise RuntimeError("Missing or unexpected release files. Expected four native archives, the Linux Flatpak, and SHA256SUMS.")
    checksums = (assets / "SHA256SUMS").read_text(encoding="ascii").splitlines()
    expected_sums = sorted(f"{file_hash(assets / name)}  {name}" for name in names if name != "SHA256SUMS")
    if sorted(checksums) != expected_sums:
        raise RuntimeError("Local release archive checksum mismatch")
    # On retry, replace only expected files on this workflow's own draft.
    # Never delete unexpected/user-uploaded assets or move an existing tag.
    for asset in release.get("assets", []):
        if asset["name"] not in names:
            raise RuntimeError(f"Draft has unexpected asset {asset['name']}; refusing to change it.")
    existing = {asset["name"]: asset for asset in release.get("assets", [])}
    upload = release["upload_url"].split("{", 1)[0]
    parsed = urllib.parse.urlsplit(upload)
    if parsed.scheme != "https" or parsed.hostname != "uploads.github.com":
        raise RuntimeError("Unexpected GitHub release upload host")
    for name in names:
        path = assets / name
        old = existing.get(name)
        expected = "sha256:" + file_hash(path)
        if old and old.get("state") == "uploaded" and old.get("size") == path.stat().st_size and old.get("digest") == expected:
            continue
        if old:
            api.request(f"releases/assets/{old['id']}", "DELETE")
        result = api.request(upload + "?" + urllib.parse.urlencode({"name": name}), "POST", binary=path.read_bytes())
        if result.get("name") != name or result.get("size") != path.stat().st_size:
            raise RuntimeError(f"Incomplete upload: {name}")
        print(f"Uploaded {name}", flush=True)
    # Verify GitHub's complete draft asset list before publication.
    for _ in range(12):
        release = owned_draft(api, args.draft_id, args.tag, args.commit)
        remote = {asset["name"]: asset for asset in release.get("assets", [])}
        if set(remote) == set(names) and all(remote[n].get("state") == "uploaded" and remote[n]["size"] == (assets/n).stat().st_size
                and (not remote[n].get("digest") or remote[n]["digest"] == "sha256:" + file_hash(assets/n)) for n in names):
            break
        time.sleep(2)
    else:
        raise RuntimeError("GitHub draft asset verification did not complete")
    assert_tag_target(api, args.tag, args.commit)
    changes_path = RELEASE_NOTES / f"{args.tag}.md"
    changes = ""
    if changes_path.is_file():
        changes = changes_path.read_text(encoding="utf-8").removeprefix(f"# OverExile {args.tag}").strip() + "\n\n"
    notes = f"""{marker(args.tag)}

{changes}OverExile brings the Solved Exile planner into Path of Exile 1 and 2. It uses rendered game pixels and public passive tree data.

The archives include the managed updater and system tray controls. Installations without the updater require a manual upgrade. The portable updater checks GitHub Releases. The Flatpak checks its signed update repository.

### Native builds

- **Linux x86-64** (Ubuntu 26.04-compatible): KDE Wayland native Qt helper plus GTK/X11 adapter. Linux/KDE is the locally exercised gameplay environment.
- **Linux Flatpak (x86-64)** uses the GTK overlay for X11 and XWayland. Install the download with `flatpak install --user ./{flatpak_name(args.tag)}` and launch OverExile from your application menu. Fresh installations receive signed Flatpak updates. For a 0.5.7 or 0.5.8 installation, follow the [one-time migration](https://github.com/badhex/OverExile/blob/main/docs/user-guide.md#linux-flatpak).
- **Windows x86-64**: native Windows runner build and automated tests; WebView2 runtime required.
- **macOS arm64 / x86-64**: separate native-runner builds and tests in ad hoc-signed `.app` bundles for macOS 15+. Not notarized.

Windows and macOS gameplay integration remains experimental; successful native builds/tests do not claim live gameplay compatibility. Extract the archive and read its `RUNTIME.md` and `README.md` before launching. Verify files with `SHA256SUMS`.

Linux tests covered PoE2 tree alignment at zoom scales 0.072, 0.117, 0.162 and 0.207, plus a replay at 0.252. If the overlay cannot align the tree at an extreme zoom level, zoom out once. Highlights return when OverExile recognizes the tree.

Built from `{args.commit}`. Native build run: {run_url(api.repo)}.
"""
    result = api.request(f"releases/{args.draft_id}", "PATCH", {"tag_name":args.tag,"target_commitish":args.commit,
        "name":f"OverExile {args.tag}","body":notes,"draft":False,"prerelease":False,"make_latest":"true"})
    if result.get("draft"):
        raise RuntimeError("GitHub left release unpublished")
    assert_tag_target(api, args.tag, args.commit, required=True)
    print(f"Published {result.get('html_url', args.tag)}")


def report_failure(api: GitHub, args) -> None:
    release = api.request(f"releases/{args.draft_id}")
    if not release.get("draft"):
        return # Publication succeeded; never edit a published release.
    owned_draft(api, args.draft_id, args.tag, args.commit)
    statuses = {}
    if args.status_dir.is_dir():
        for file in args.status_dir.glob("*.json"):
            try:
                item = json.loads(file.read_text(encoding="utf-8"))
                if item.get("platform") in PLATFORMS and item.get("status") in ("success", "failure", "cancelled"):
                    statuses[item["platform"]] = item["status"]
            except (ValueError, OSError):
                pass
    details = "No incomplete release has been published.\n\n" + "\n".join(f"- {p}: {statuses.get(p, 'not completed / status unavailable')}" for p in PLATFORMS)
    details += f"\n\nBuild job: {args.build_result}; publication job: {args.publish_result}.\nA new main-branch commit with `[release {args.tag}]` can retry this unpublished draft."
    api.request(f"releases/{args.draft_id}", "PATCH", {"name":f"OverExile {args.tag} (build failed)",
        "body":draft_body(api,args,"failed",details),"draft":True})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command",required=True)
    for command in ("prepare", "publish", "report"):
        p=sub.add_parser(command)
        p.add_argument("--tag",required=True);p.add_argument("--commit",required=True)
        if command!="prepare":p.add_argument("--draft-id",required=True,type=int)
        if command=="publish":p.add_argument("--assets",required=True,type=Path)
        if command=="report":
            p.add_argument("--status-dir",required=True,type=Path)
            p.add_argument("--build-result",required=True);p.add_argument("--publish-result",required=True)
    args=parser.parse_args()
    try:
        validate_identity(args.tag,args.commit)
        api=GitHub()
        {"prepare":prepare,"publish":publish,"report":report_failure}[args.command](api,args)
    except (OSError,RuntimeError,ValueError,KeyError) as error:
        print(f"Release: {error}",file=sys.stderr);return 1
    return 0

if __name__=="__main__":raise SystemExit(main())
