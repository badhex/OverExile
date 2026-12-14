#!/usr/bin/env python3
"""Sign a tested Flatpak bundle and export its update repository for GitHub Pages."""
import argparse
import base64
import os
from pathlib import Path
import re
import subprocess
import tempfile

APP_ID = "io.github.badhex.OverExile"
ROOT = Path(__file__).resolve().parents[1]
RUNTIME_REPO = "https://dl.flathub.org/repo/flathub.flatpakrepo"


def sign_bundle(bundle: Path, repo: Path, version: str, url: str, fingerprint: str, key: str):
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version):
        raise ValueError("Invalid Flatpak release version")
    if not re.fullmatch(r"[A-F0-9]{40}", fingerprint) or not key:
        raise ValueError("Configure the Flatpak signing key and fingerprint before publishing")
    repo.mkdir(parents=True, exist_ok=False)
    subprocess.run(["ostree", f"--repo={repo}", "init", "--mode=archive-z2"], check=True)
    with tempfile.TemporaryDirectory(prefix=".flatpak-sign-", dir=bundle.parent) as temporary:
        work = Path(temporary)
        home = work / "gnupg"
        home.mkdir(mode=0o700)
        gpg = ["gpg", "--homedir", home, "--batch"]
        try:
            subprocess.run([*gpg, "--import"], input=key.encode(), check=True)
            public = subprocess.check_output([*gpg, "--export", fingerprint])
            if not public:
                raise ValueError("The release key does not match the trusted fingerprint")
            pubkey = work / "public.gpg"
            pubkey.write_bytes(public)
            signing = [f"--gpg-homedir={home}", f"--gpg-sign={fingerprint}"]
            subprocess.run(["flatpak", "build-import-bundle", *signing, "--no-update-summary",
                            repo, bundle], check=True)
            subprocess.run(["flatpak", "build-update-repo", *signing, "--no-summary-index",
                            "--title=OverExile", "--default-branch=stable", repo], check=True)
            signed = work / bundle.name
            subprocess.run(["flatpak", "build-bundle", "--arch=x86_64", f"--repo-url={url}",
                            f"--gpg-keys={pubkey}", f"--runtime-repo={RUNTIME_REPO}",
                            repo, signed, APP_ID, "stable"], check=True)
            (repo / "overexile.flatpakrepo").write_text(
                f"[Flatpak Repo]\nVersion=1\nTitle=OverExile\nUrl={url}\nDefaultBranch=stable\n"
                f"GPGKey={base64.b64encode(public).decode()}\n", encoding="utf-8")
            (repo / "version").write_text(version + "\n", encoding="ascii")
            signed.replace(bundle)
        finally:
            subprocess.run(["gpgconf", "--homedir", home, "--kill", "gpg-agent"], check=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--repo", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--url", default=(ROOT / "packaging/flatpak/repository-url").read_text().strip())
    args = parser.parse_args()
    sign_bundle(args.bundle.resolve(strict=True), args.repo.resolve(), args.version, args.url,
                os.environ["FLATPAK_SIGNING_FINGERPRINT"], os.environ.pop("FLATPAK_SIGNING_KEY"))
