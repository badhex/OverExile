#!/usr/bin/env python3
"""Offline tests for release packaging, completeness and safe draft retries."""
from __future__ import annotations
import copy
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tarfile
from types import SimpleNamespace
import tempfile
import unittest
from unittest.mock import patch
import urllib.parse
import zipfile

HERE = Path(__file__).resolve().parent

def load(name):
    spec=importlib.util.spec_from_file_location(name.replace('-','_'),HERE/(name+'.py'))
    module=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

pack=load('package-release')
release=load('publish-release')
TAG='v'+pack.tomllib.loads((pack.ROOT/'Cargo.toml').read_text())['package']['version']
COMMIT='a'*64
NEXT='b'*64

class FakeGitHub:
    repo='owner/private-repo'
    def __init__(self):
        self.items={};self.tags={};self.next_asset=10
    def releases(self):return copy.deepcopy(list(self.items.values()))
    def request(self,path,method='GET',payload=None,binary=None,missing=False):
        if path.startswith('git/ref/tags/'):
            tag=urllib.parse.unquote(path.rsplit('/',1)[1]);commit=self.tags.get(tag)
            if commit:return {'object':{'type':'commit','sha':commit}}
            if missing:return None
            raise RuntimeError('missing tag')
        if path=='releases' and method=='POST':
            item={'id':1,'assets':[],'upload_url':'https://uploads.github.com/repos/owner/private-repo/releases/1/assets{?name,label}',**payload}
            self.items[1]=item;return copy.deepcopy(item)
        if path.startswith('https://uploads.github.com/'):
            name=urllib.parse.parse_qs(urllib.parse.urlsplit(path).query)['name'][0]
            asset={'id':self.next_asset,'name':name,'size':len(binary),'state':'uploaded','digest':'sha256:'+hashlib.sha256(binary).hexdigest()}
            self.next_asset+=1;self.items[1]['assets'].append(asset);return copy.deepcopy(asset)
        if path.startswith('releases/assets/') and method=='DELETE':
            aid=int(path.rsplit('/',1)[1]);self.items[1]['assets']=[a for a in self.items[1]['assets'] if a['id']!=aid];return None
        if path.startswith('releases/'):
            rid=int(path.rsplit('/',1)[1]);item=self.items[rid]
            if method=='PATCH':
                item.update(payload)
                if not item['draft']:self.tags[item['tag_name']]=item['target_commitish']
            return copy.deepcopy(item)
        raise AssertionError((path,method))

class ReleaseTests(unittest.TestCase):
    def args(self,commit=COMMIT,**kwargs):return SimpleNamespace(tag=TAG,commit=commit,draft_id=1,**kwargs)
    def files(self,directory,complete=True):
        names=release.expected_assets(TAG)[:-1]
        for name in names if complete else names[:2]:
            (directory/name).write_bytes(('mock artifact: '+name).encode())
        if complete:pack.checksums(SimpleNamespace(version=TAG,output=directory))
    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux runner package script")
    def test_linux_runner_packages_are_valid(self):
        # Capture the exact apt arguments without installing anything or
        # running sudo on the developer's machine.
        with tempfile.TemporaryDirectory() as tmp:
            directory=Path(tmp)
            log=directory/"sudo.jsonl"
            sudo=directory/"sudo"
            sudo.write_text(
                f"#!{sys.executable}\n"
                "import json,os,sys\n"
                "with open(os.environ['OE_TEST_PACKAGE_LOG'],'a') as stream:\n"
                "    stream.write(json.dumps(sys.argv[1:])+'\\n')\n"
            )
            sudo.chmod(0o700)
            env=dict(os.environ,PATH=str(directory)+os.pathsep+os.environ["PATH"],
                     GITHUB_ACTIONS="false",OE_TEST_PACKAGE_LOG=str(log))
            script=["bash",str(HERE/"ci-linux-deps.sh")]
            self.assertNotEqual(subprocess.run(script,env=env,capture_output=True).returncode,0)
            self.assertFalse(log.exists())
            env["GITHUB_ACTIONS"]="true"
            self.assertEqual(subprocess.run([*script, "--unknown"], env=env, capture_output=True).returncode, 2)
            self.assertFalse(log.exists())
            subprocess.run(script,env=env,check=True,capture_output=True)
            calls=[json.loads(line) for line in log.read_text().splitlines()]
            self.assertEqual(len(calls),2)
            self.assertEqual(calls[0],["apt-get","update"])
            self.assertEqual(calls[1][:4],["apt-get","install","-y","--no-install-recommends"])
            packages=calls[1][4:]
            self.assertEqual([p for p in packages if not re.fullmatch(r"[a-z0-9][a-z0-9+.-]*",p)],[])
            for name in ("dbus-x11","python3-dbus","python3-gi","x11-utils"):
                self.assertIn(name,packages)
            for name in ("qml6-module-qtquick-controls","qml6-module-qtquick-dialogs","qml6-module-qtquick-templates"):
                self.assertIn(name,packages)
                self.assertIn(name,pack.LINUX_RUNTIME)
            log.unlink()
            subprocess.run([*script, "--flatpak"], env=env, check=True, capture_output=True)
            setup = [json.loads(line) for line in log.read_text().splitlines()][1:]
            self.assertIn("flatpak", setup[0])
            self.assertIn("appstream-compose", setup[0])
            self.assertIn("ostree", setup[0])
            self.assertEqual(len(setup), 1)
    def test_apt_cache_verifies_content_and_falls_back_to_an_official_mirror(self):
        apt = load("ci-apt")
        payload = b"verified package"
        item = dict(name="test.deb", size=len(payload), digest="SHA512:" + hashlib.sha512(payload).hexdigest(),
                    url="http://azure.archive.ubuntu.com/ubuntu/pool/test.deb")
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / item["name"]
            path.write_bytes(b"x" * len(payload))
            def download(command, **kwargs):
                source = command[-1]
                if "azure.archive" in source:
                    return SimpleNamespace(returncode=28)
                self.assertEqual(source, "https://archive.ubuntu.com/ubuntu/pool/test.deb")
                Path(command[command.index("--output") + 1]).write_bytes(payload)
                return SimpleNamespace(returncode=0)
            with patch.object(apt.subprocess, "run", side_effect=download) as curl:
                self.assertTrue(apt.acquire(path.parent, item))
                self.assertFalse(apt.acquire(path.parent, item))
                self.assertEqual(curl.call_count, 2)

    def test_apt_cache_resolves_hosted_runner_mirror_list(self):
        apt = load("ci-apt")
        with tempfile.TemporaryDirectory() as tmp:
            mirror_list = Path(tmp) / "apt-mirrors.txt"
            mirror_list.write_text("# Ubuntu runners\n\nhttp://azure.archive.ubuntu.com/ubuntu/\tpriority:1\n"
                                   "https://archive.ubuntu.com/ubuntu\tpriority:2\n")
            archive = "/pool/main/q/qt6-webengine/qt6_1.0_amd64v3.deb"
            sources = apt.archive_sources("mirror+" + mirror_list.as_uri() + archive)
            self.assertEqual(sources, ["http://azure.archive.ubuntu.com/ubuntu" + archive,
                                       "https://archive.ubuntu.com/ubuntu" + archive])

    def test_release_marker(self):
        with tempfile.TemporaryDirectory() as tmp:
            event=Path(tmp)/'event.json';event.write_text(json.dumps({'head_commit':{'message':f'Prepare release [release {TAG}]'}}))
            self.assertEqual(pack.release_version(pack.requested_version('',event))[1],TAG)
            event.write_text(json.dumps({'head_commit':{'message':f'[release {TAG}] [release {TAG}]'}}))
            with self.assertRaises(ValueError):pack.requested_version('',event)
            with self.assertRaises(ValueError):pack.release_version('v99.0.0')
    def test_published_tag_can_become_visible_after_publication(self):
        api = FakeGitHub()
        with patch.object(release.time, "sleep", side_effect=lambda _: api.tags.update({TAG: COMMIT})):
            release.assert_tag_target(api, TAG, COMMIT, required=True)

    def test_published_tag_must_eventually_match_the_release_commit(self):
        api = FakeGitHub()
        with patch.object(release.time, "sleep"):
            with self.assertRaisesRegex(RuntimeError, "tag"):
                release.assert_tag_target(api, TAG, COMMIT, required=True)
        api.tags[TAG] = NEXT
        with patch.object(release.time, "sleep", side_effect=AssertionError("wrong target must fail immediately")):
            with self.assertRaisesRegex(RuntimeError, "points elsewhere"):
                release.assert_tag_target(api, TAG, COMMIT, required=True)

    def test_failed_draft_retry_then_complete_publish(self):
        api=FakeGitHub();release.prepare(api,self.args())
        self.assertTrue(api.items[1]['draft']);self.assertFalse(api.tags)
        with tempfile.TemporaryDirectory() as tmp:
            directory=Path(tmp);self.files(directory,complete=False)
            with self.assertRaises(RuntimeError):release.publish(api,self.args(assets=directory))
            self.assertTrue(api.items[1]['draft']);self.assertFalse(api.tags)
            statuses=directory/'statuses';statuses.mkdir()
            (statuses/'linux.json').write_text(json.dumps({'platform':'linux-x86_64','status':'success'}))
            (statuses/'mac.json').write_text(json.dumps({'platform':'macos-arm64','status':'failure'}))
            release.report_failure(api,self.args(status_dir=statuses,build_result='failure',publish_result='skipped'))
            self.assertIn('macos-arm64: failure',api.items[1]['body']);self.assertTrue(api.items[1]['draft'])
        release.prepare(api,self.args(NEXT))
        self.assertEqual(api.items[1]['target_commitish'],NEXT);self.assertEqual(len(api.items),1)
        with tempfile.TemporaryDirectory() as tmp:
            directory=Path(tmp);self.files(directory)
            notes_dir = directory / 'notes'
            notes_dir.mkdir()
            bullets = '- First release change.\n- Second release change.'
            (notes_dir / f'{TAG}.md').write_text(f'# OverExile {TAG}\n\n{bullets}\n', encoding='utf-8')
            with patch.object(release, 'RELEASE_NOTES', notes_dir):
                release.publish(api,self.args(NEXT,assets=directory))
        visible, _, details = api.items[1]['body'].partition('<details>')
        self.assertEqual(visible.strip(), f'{release.marker(TAG)}\n\n{bullets}')
        self.assertIn(f'Built from `{NEXT}`. Native build run: {release.run_url(api.repo)}.', details.splitlines())
        self.assertTrue(details.rstrip().endswith('</details>'))
        self.assertFalse(api.items[1]['draft']);self.assertEqual(api.tags[TAG],NEXT)
        self.assertEqual({a['name'] for a in api.items[1]['assets']},set(release.expected_assets(TAG)))
        with self.assertRaises(RuntimeError):release.prepare(api,self.args(COMMIT))
    def test_foreign_draft_and_unexpected_asset_untouched(self):
        api=FakeGitHub();api.items[1]={'id':1,'tag_name':TAG,'draft':True,'body':'User draft','target_commitish':COMMIT,'assets':[]}
        with self.assertRaises(RuntimeError):release.prepare(api,self.args())
        self.assertEqual(api.items[1]['body'],'User draft')
        api=FakeGitHub();release.prepare(api,self.args())
        api.items[1]['assets']=[{'id':99,'name':'user-file.zip'}]
        with tempfile.TemporaryDirectory() as tmp:
            directory=Path(tmp);self.files(directory)
            with self.assertRaises(RuntimeError):release.publish(api,self.args(assets=directory))
        self.assertEqual(api.items[1]['assets'],[{'id':99,'name':'user-file.zip'}]);self.assertFalse(api.tags)
    def test_checksums_require_all_platforms(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory=Path(tmp);self.files(directory,complete=False)
            with self.assertRaises(ValueError):pack.checksums(SimpleNamespace(version=TAG,output=directory))
            self.assertFalse((directory/'SHA256SUMS').exists())

    def test_linux_tarball_without_flatpak_cannot_be_published(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            self.files(directory)
            bundle = directory / f"overexile-{TAG}-linux-x86_64.flatpak"
            self.assertIn(bundle.name, (directory / "SHA256SUMS").read_text())
            bundle.unlink()
            api = FakeGitHub()
            release.prepare(api, self.args())
            with self.assertRaises(RuntimeError):
                release.publish(api, self.args(assets=directory))
            self.assertTrue(api.items[1]["draft"])
            (directory / "SHA256SUMS").unlink()
            with self.assertRaisesRegex(ValueError, "flatpak"):
                pack.checksums(self.args(version=TAG, output=directory))

    def test_companion_packaging_contains_only_public_exporter_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            stage=Path(tmp)
            pack.copy_browser_companion(stage)
            folder=stage/'browser-import'
            self.assertEqual({p.name for p in folder.iterdir()},
                {'manifest.json','device-library.js','collect.js','popup.html','popup.css','popup.js','README.md'})
            manifest=json.loads((folder/'manifest.json').read_text())
            self.assertEqual(set(manifest['permissions']),{'activeTab','scripting'})
            self.assertNotIn('host_permissions',manifest)


class PackageTests(unittest.TestCase):
    # Hand-enumerated package contents, independent of the packager's list.
    PORTABLE_FILES = {
        "README.md", "LICENSE", "RUNTIME.md",
        "docs/user-guide.md", "docs/development.md",
        "assets/README.md", "assets/overexile-icon.svg",
        "assets/overexile-banner.svg", "assets/buy-me-a-coffee.png",
        "assets/overexile-live-node-power.png",
        "browser-import/README.md", "browser-import/manifest.json",
        "browser-import/device-library.js", "browser-import/collect.js", "browser-import/popup.html",
        "browser-import/popup.css", "browser-import/popup.js",
    }
    APP_FILES = {
        "Contents/Info.plist", "Contents/MacOS/overexile",
        "Contents/MacOS/overexile-updater",
        "Contents/_CodeSignature/CodeResources",
    }

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        source = self.directory / "source"
        source.mkdir()
        (source / "Cargo.toml").write_text(f'[package]\nversion = "{TAG[1:]}"\n')
        (source / "README.md").write_text("Public README")
        (source / "LICENSE").write_text("Public license")
        guides = source / "docs"
        guides.mkdir()
        for name in ("user-guide.md", "development.md"):
            (guides / name).write_text(f"Public guide {name}")
        (guides / "private-notes.md").write_text("Private working notes")
        branding = source / "assets"
        branding.mkdir()
        for name in ("README.md", "overexile-icon.svg", "overexile-banner.svg",
                     "buy-me-a-coffee.png", "overexile-live-node-power.png"):
            (branding / name).write_bytes(f"Public branding asset {name}".encode())
        (branding / "private-preview.png").write_bytes(b"Private screenshot")
        companion = source / "browser-import"
        companion.mkdir()
        for name in ("manifest.json", "device-library.js", "collect.js", "popup.html", "popup.css", "popup.js", "README.md"):
            (companion / name).write_text(f"Public companion file {name}")
        (companion / "private-export.json").write_text("Private build export")
        (source / "profile.json").write_text("Private planner profile")
        licenses = source / "scripts" / "licenses"
        licenses.mkdir(parents=True)
        for name in ("WebView2-LICENSE.txt", "WebView2-NOTICE.txt"):
            (licenses / name).write_text(f"Public license document {name}")
        source_patch = patch.object(pack, "ROOT", source)
        source_patch.start()
        self.addCleanup(source_patch.stop)
        self.build = self.directory / "build"
        self.build.mkdir()
        (self.build / "user-profile.json").write_text("Private user data")

    def binary(self, path, platform):
        # Minimal headers exercise the real executable architecture check.
        # The separate native smoke test is replaced with an offline response.
        header = bytearray(72)
        if platform == "linux-x86_64":
            header[:6] = b"\x7fELF\x02\x01"
            struct.pack_into("<H", header, 18, 62)
        elif platform == "windows-x86_64":
            header[:2] = b"MZ"
            struct.pack_into("<I", header, 60, 64)
            header[64:68] = b"PE\0\0"
            struct.pack_into("<H", header, 68, 0x8664)
        else:
            header[:4] = b"\xcf\xfa\xed\xfe"
            struct.pack_into("<I", header, 4,
                             0x0100000C if platform == "macos-arm64" else 0x01000007)
        path.write_bytes(header + path.name.encode())
        return path

    def package_args(self, platform, missing_updater=False):
        suffix = ".exe" if platform.startswith("windows-") else ""
        main = self.binary(self.build / f"overexile{suffix}", platform)
        if not missing_updater:
            self.binary(self.build / f"overexile-updater{suffix}", platform)
        helper = loader = None
        if platform.startswith("linux-"):
            helper = self.binary(self.build / "overexile-kde-host", platform)
        elif platform.startswith("windows-"):
            loader = self.binary(self.build / "WebView2Loader.dll", platform)
            loader_patch = patch.object(pack, "WEBVIEW2_LOADER_SHA256",
                                        hashlib.sha256(loader.read_bytes()).hexdigest())
            loader_patch.start()
            self.addCleanup(loader_patch.stop)
        return SimpleNamespace(version=TAG, platform=platform, binary=main,
                               updater=None, kde_helper=helper, linux_baseline="26.04",
                               webview2_loader=loader, skip_smoke_test=False,
                               output=self.directory / "dist")

    def archive_path(self, args):
        extension = ".tar.gz" if args.platform.startswith("linux-") else ".zip"
        return args.output / f"overexile-{TAG}-{args.platform}{extension}"

    def archive_files(self, args):
        root = f"overexile-{TAG}-{args.platform}/"
        files = {}
        if args.platform.startswith("linux-"):
            with tarfile.open(self.archive_path(args)) as archive:
                for member in archive:
                    self.assertTrue(member.isfile() or member.isdir())
                    if member.isfile():
                        self.assertTrue(member.name.startswith(root))
                        files[member.name.removeprefix(root)] = archive.extractfile(member).read()
                        if member.name.removeprefix(root) in {
                            "overexile", "overexile-kde-host", "overexile-updater",
                        }:
                            self.assertTrue(member.mode & 0o111)
        else:
            with zipfile.ZipFile(self.archive_path(args)) as archive:
                for member in archive.infolist():
                    if not member.is_dir():
                        self.assertTrue(member.filename.startswith(root))
                        files[member.filename.removeprefix(root)] = archive.read(member)
        return files

    def assert_manifest(self, files, marker, platform, expected):
        self.assertIn(marker, files)
        self.assertEqual(set(files), expected | {marker})
        self.assertEqual(json.loads(files[marker]), {
            "schema": 1, "version": TAG[1:], "platform": platform,
            "files": sorted(expected),
        })

    def native_smoke(self, command, **kwargs):
        executable = Path(command[0])
        self.assertTrue(executable.is_file())
        if command[1:] == ["--help"]:
            return subprocess.CompletedProcess(command, 0, stdout="")
        self.assertEqual(command[1:], ["--version"])
        name = "OverExile updater" if executable.stem == "overexile-updater" else "OverExile"
        return subprocess.CompletedProcess(command, 0, stdout=f"{name} {TAG[1:]}\n")

    def test_linux_managed_archive(self):
        args = self.package_args("linux-x86_64")
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            pack.package(args)
        files = self.archive_files(args)
        self.assert_manifest(files, "overexile-release.json", args.platform,
                             self.PORTABLE_FILES | {
                                 "overexile", "overexile-updater", "overexile-kde-host",
                             })
        self.assertEqual(files["overexile-updater"],
                         (self.build / "overexile-updater").read_bytes())

    def test_linux_tar_has_no_extended_headers(self):
        args = self.package_args("linux-x86_64")
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            pack.package(args)
        with tarfile.open(self.archive_path(args)) as archive:
            for member in archive:
                # The updater accepts standard ustar entries, not extension
                # records used for fractional mtimes or long paths.
                self.assertEqual(member.pax_headers, {})

    def test_windows_managed_archive(self):
        args = self.package_args("windows-x86_64")
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            pack.package(args)
        files = self.archive_files(args)
        self.assert_manifest(files, "overexile-release.json", args.platform,
                             self.PORTABLE_FILES | {
                                 "overexile.exe", "overexile-updater.exe", "WebView2Loader.dll",
                                 "WebView2-LICENSE.txt", "WebView2-NOTICE.txt",
                             })
        self.assertEqual(files["overexile-updater.exe"],
                         (self.build / "overexile-updater.exe").read_bytes())

    def windows_loader_in_cargo_output(self, build_dir):
        args = self.package_args("windows-x86_64")
        loader = self.build / "build" / build_dir / "out" / "x64" / "WebView2Loader.dll"
        loader.parent.mkdir(parents=True)
        loader.write_bytes(args.webview2_loader.read_bytes())
        args.webview2_loader = None
        return args, loader

    def test_windows_loader_discovery_legacy_cargo_layout(self):
        args, loader = self.windows_loader_in_cargo_output("webview2-com-sys-0123456789abcdef")
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            pack.package(args)
        self.assertEqual(self.archive_files(args)["WebView2Loader.dll"], loader.read_bytes())

    def test_windows_loader_discovery_current_cargo_layout(self):
        args, loader = self.windows_loader_in_cargo_output("webview2-com-sys/0123456789abcdef")
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            pack.package(args)
        self.assertEqual(self.archive_files(args)["WebView2Loader.dll"], loader.read_bytes())

    def test_windows_discovered_loader_requires_pinned_digest(self):
        args, loader = self.windows_loader_in_cargo_output("webview2-com-sys/0123456789abcdef")
        loader.write_bytes(loader.read_bytes() + b"different SDK")
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            with self.assertRaisesRegex(ValueError, "differs from the licensed SDK"):
                pack.package(args)
        self.assertFalse(self.archive_path(args).exists())

    def test_missing_updater_rejected(self):
        args = self.package_args("linux-x86_64", missing_updater=True)
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            with self.assertRaisesRegex(ValueError, "overexile-updater"):
                pack.package(args)
        self.assertFalse(self.archive_path(args).exists())

    def test_wrong_architecture_updater_rejected(self):
        args = self.package_args("linux-x86_64")
        self.binary(self.build / "overexile-updater", "windows-x86_64")
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            with self.assertRaisesRegex(ValueError, "not a native linux-x86_64"):
                pack.package(args)
        self.assertFalse(self.archive_path(args).exists())

    def test_explicit_updater_path(self):
        args = self.package_args("linux-x86_64", missing_updater=True)
        args.updater = self.binary(self.directory / "custom-built-updater", args.platform)
        with patch.object(pack.subprocess, "run", side_effect=self.native_smoke):
            pack.package(args)
        files = self.archive_files(args)
        self.assertEqual(files.get("overexile-updater"), args.updater.read_bytes())

    def test_wrong_version_rejected_in_native_smoke(self):
        for name in ("overexile", "overexile-updater"):
            with self.subTest(executable=name):
                args = self.package_args("linux-x86_64")
                args.output = self.directory / name

                def wrong_version(command, **kwargs):
                    if Path(command[0]).name == name and command[1:] == ["--version"]:
                        return subprocess.CompletedProcess(command, 0, stdout="Unexpected version")
                    return self.native_smoke(command, **kwargs)

                with patch.object(pack.subprocess, "run", side_effect=wrong_version):
                    with self.assertRaisesRegex(ValueError, "version"):
                        pack.package(args)
                self.assertFalse(self.archive_path(args).exists())

    def test_native_smoke_cannot_add_unmanaged_file(self):
        args = self.package_args("linux-x86_64")

        def writes_private_data(command, **kwargs):
            (kwargs["cwd"] / "unexpected-profile.json").write_text("Private runtime data")
            return self.native_smoke(command, **kwargs)

        with patch.object(pack.subprocess, "run", side_effect=writes_private_data):
            with self.assertRaisesRegex(ValueError, "inventory"):
                pack.package(args)
        self.assertFalse(self.archive_path(args).exists())

    @unittest.skipIf(sys.platform == "win32", "Windows native packaging must smoke-test")
    def test_windows_cross_build_smoke_skip_keeps_inventory(self):
        args = self.package_args("windows-x86_64")
        args.skip_smoke_test = True
        with patch.object(pack.subprocess, "run", side_effect=AssertionError("Cross-built executable ran")):
            pack.package(args)
        files = self.archive_files(args)
        self.assertIn(b"cross-built", files["RUNTIME.md"])
        self.assert_manifest(files, "overexile-release.json", args.platform,
                             self.PORTABLE_FILES | {
                                 "overexile.exe", "overexile-updater.exe", "WebView2Loader.dll",
                                 "WebView2-LICENSE.txt", "WebView2-NOTICE.txt",
                             })

    def mac_tools(self, arch, extra_signature_file=False, invalid_worker_signature=False):
        # Native signing/ditto/lipo are available only on Mac. Keep all real
        # bundle assembly and inventory validation; simulate their file effects.
        def run(command, **kwargs):
            tool = command[0]
            if tool == "plutil":
                return subprocess.CompletedProcess(command, 0, stdout="")
            if tool == "lipo":
                return subprocess.CompletedProcess(command, 0, stdout=arch)
            if tool == "codesign":
                signed = Path(command[-1])
                if "--sign" in command:
                    if signed.is_dir():
                        marker = signed / "Contents/Resources/overexile-release.json"
                        worker = signed / "Contents/MacOS/overexile-updater"
                        signature = signed / "Contents/_CodeSignature/CodeResources"
                        signature.parent.mkdir()
                        signature.write_text(json.dumps({
                            "marker_hash": hashlib.sha256(marker.read_bytes()).hexdigest()
                            if marker.is_file() else None,
                            "worker_signed": worker.is_file() and
                            worker.read_bytes().endswith(b"signed-worker"),
                        }))
                        if extra_signature_file:
                            (signature.parent / "unexpected").write_bytes(b"extra signature file")
                    else:
                        with signed.open("ab") as stream:
                            stream.write(b"signed-worker")
                elif "--verify" in command and signed.name == "overexile-updater":
                    if invalid_worker_signature:
                        raise subprocess.CalledProcessError(1, command)
                return subprocess.CompletedProcess(command, 0, stdout="")
            if tool == "ditto":
                stage, archive = map(Path, command[-2:])
                with zipfile.ZipFile(archive, "w") as output:
                    for file in stage.rglob("*"):
                        if file.is_file():
                            output.write(file, file.relative_to(stage.parent).as_posix())
                return subprocess.CompletedProcess(command, 0, stdout="")
            return self.native_smoke(command, **kwargs)
        return run

    def test_mac_managed_bundle_and_marker_signed(self):
        for arch in ("arm64", "x86_64"):
            with self.subTest(architecture=arch):
                args = self.package_args(f"macos-{arch}")
                with patch.object(pack.sys, "platform", "darwin"), \
                        patch.object(pack.subprocess, "run", side_effect=self.mac_tools(arch)):
                    pack.package(args)
                files = self.archive_files(args)
                prefix = "OverExile.app/"
                app_files = {name.removeprefix(prefix): content for name, content in files.items()
                             if name.startswith(prefix)}
                marker = "Contents/Resources/overexile-release.json"
                self.assert_manifest(app_files, marker, args.platform, self.APP_FILES)
                self.assertEqual(set(files) - {prefix + name for name in app_files}, self.PORTABLE_FILES)
                signature = json.loads(app_files["Contents/_CodeSignature/CodeResources"])
                self.assertEqual(signature, {
                    "marker_hash": hashlib.sha256(app_files[marker]).hexdigest(),
                    "worker_signed": True,
                })

    def test_mac_unexpected_final_signature_inventory_rejected(self):
        args = self.package_args("macos-arm64")
        with patch.object(pack.sys, "platform", "darwin"), \
                patch.object(pack.subprocess, "run", side_effect=self.mac_tools("arm64", extra_signature_file=True)):
            with self.assertRaisesRegex(ValueError, "inventory"):
                pack.package(args)
        self.assertFalse(self.archive_path(args).exists())

    def test_mac_invalid_worker_signature_rejected(self):
        args = self.package_args("macos-arm64")
        with patch.object(pack.sys, "platform", "darwin"), \
                patch.object(pack.subprocess, "run", side_effect=self.mac_tools("arm64", invalid_worker_signature=True)):
            with self.assertRaises(subprocess.CalledProcessError):
                pack.package(args)
        self.assertFalse(self.archive_path(args).exists())


if __name__=='__main__':unittest.main()
