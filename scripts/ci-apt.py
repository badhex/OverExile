#!/usr/bin/env python3
"""Prefetch the exact .deb files selected by APT on the hosted Linux runner."""
import concurrent.futures
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import urllib.parse


def plan(packages):
    # An empty archive directory includes packages already present in our Actions
    # cache. Ubuntu indices can use SHA512 or SHA256 depending on the release.
    result = {}
    with tempfile.TemporaryDirectory() as empty:
        for algorithm in ("SHA512", "SHA256"):
            command = ["apt-get", "-qq", "--print-uris", "-y", "--no-install-recommends",
                       "-o", f"Dir::Cache::archives={empty}", "-o", f"Acquire::ForceHash={algorithm}",
                       "install", *packages]
            lines = subprocess.check_output(command, text=True).splitlines()
            for line in lines:
                if not line.startswith("'"):
                    continue
                url, name, size, *digest = shlex.split(line)
                if Path(name).name != name or not name.endswith(".deb"):
                    raise ValueError("Unexpected APT archive name")
                # APT URI-escapes the epoch in its cache filename.
                entry = result.setdefault(name, dict(name=name, url=url, size=int(size), digest=None))
                if digest and digest[0].startswith(algorithm + ":"):
                    entry["digest"] = digest[0]
            if all(entry["digest"] for entry in result.values()):
                return sorted(result.values(), key=lambda item: item["name"])
    raise ValueError("APT did not provide a strong hash for every archive")


def archive_sources(uri):
    url = urllib.parse.urlsplit(uri)
    sources = [uri]
    if url.scheme == "mirror+file":
        # GitHub's Ubuntu runners return the mirror list and archive path as a
        # single APT URI. curl needs one of the concrete archive URLs.
        mirror_list, separator, archive = url.path.partition("/pool/")
        if not separator:
            raise ValueError(f"Missing archive path in {uri}")
        sources = []
        for line in Path(urllib.parse.unquote(mirror_list)).read_text().splitlines():
            fields = line.split()
            if fields and fields[0].startswith(("http://", "https://")):
                sources.append(f"{fields[0].rstrip('/')}/pool/{archive}")
    if sources:
        first = urllib.parse.urlsplit(sources[0])
        if first.hostname and first.hostname.endswith(".ubuntu.com") and first.path.startswith("/ubuntu/pool/"):
            mirror = "us.archive.ubuntu.com" if first.hostname == "archive.ubuntu.com" else "archive.ubuntu.com"
            sources.insert(1, first._replace(scheme="https", netloc=mirror).geturl())
    return list(dict.fromkeys(sources))


def acquire(cache, item):
    path = cache / item["name"]
    algorithm, digest = item["digest"].split(":")
    def verified(file):
        if not file.is_file() or file.stat().st_size != item["size"]:
            return False
        with file.open("rb") as stream:
            return hashlib.file_digest(stream, algorithm.lower()).hexdigest() == digest.lower()

    if verified(path):
        return False
    with tempfile.NamedTemporaryFile(dir=cache, prefix=".fetch-", delete=False) as stream:
        part = Path(stream.name)
    try:
        for source in archive_sources(item["url"]):
            # Switch mirrors if a runner gets a connection like the 50 kB/s
            # Azure Qt download. APT's normal installer remains the fallback.
            fetched = subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location",
                                      "--connect-timeout", "8", "--speed-limit", "200000", "--speed-time", "12",
                                      "--max-time", str(max(45, item["size"] // 200000 + 20)),
                                      "--output", part, source], check=False)
            if fetched.returncode == 0 and verified(part):
                part.chmod(0o644)
                part.replace(path)
                return True
        raise RuntimeError(f"Could not download and verify {path.name}")
    finally:
        part.unlink(missing_ok=True)


if __name__ == "__main__":
    operation, manifest, *args = sys.argv[1:]
    if operation == "plan":
        packages = plan(args)
        data = json.dumps(packages, sort_keys=True).encode()
        Path(manifest).write_bytes(data)
        print("digest=" + hashlib.sha256(data).hexdigest())
    elif operation == "fetch":
        cache = Path(args[0])
        cache.mkdir(exist_ok=True, parents=True)
        packages = json.loads(Path(manifest).read_bytes())
        # A partial Actions cache hit can contain older versions or release-only tools.
        selected = {item["name"] for item in packages}
        for archive in cache.glob("*.deb"):
            if archive.name not in selected:
                archive.unlink()
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as workers:
            downloaded = sum(workers.map(lambda item: acquire(cache, item), packages))
        print(f"Verified {len(packages)} Ubuntu packages ({downloaded} downloaded, {len(packages)-downloaded} cached)")
    else:
        raise SystemExit("Expected plan or fetch")
