"""Download names shared by the packager and the release publisher."""

PLATFORMS = ("linux-x86_64", "windows-x86_64", "macos-arm64", "macos-x86_64")


def archive_name(tag: str, platform: str) -> str:
    extension = ".tar.gz" if platform == "linux-x86_64" else ".zip"
    return f"overexile-{tag}-{platform}{extension}"


def flatpak_name(tag: str) -> str:
    return f"overexile-{tag}-linux-x86_64.flatpak"


def expected_assets(tag: str) -> list[str]:
    return [archive_name(tag, platform) for platform in PLATFORMS] + [flatpak_name(tag), "SHA256SUMS"]
