#!/usr/bin/env python3
"""Offline tests for release targeting, completeness and safe draft retries."""
from __future__ import annotations
import copy
import hashlib
import importlib.util
import json
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest
import urllib.parse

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
    def test_release_marker(self):
        with tempfile.TemporaryDirectory() as tmp:
            event=Path(tmp)/'event.json';event.write_text(json.dumps({'head_commit':{'message':f'Prepare release [release {TAG}]'}}))
            self.assertEqual(pack.release_version(pack.requested_version('',event))[1],TAG)
            event.write_text(json.dumps({'head_commit':{'message':f'[release {TAG}] [release {TAG}]'}}))
            with self.assertRaises(ValueError):pack.requested_version('',event)
            with self.assertRaises(ValueError):pack.release_version('v99.0.0')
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
            release.publish(api,self.args(NEXT,assets=directory))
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

    def test_companion_packaging_contains_only_public_exporter_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            stage=Path(tmp)
            pack.copy_browser_companion(stage)
            folder=stage/'browser-import'
            self.assertEqual({p.name for p in folder.iterdir()},
                {'manifest.json','collect.js','popup.html','popup.css','popup.js','README.md'})
            manifest=json.loads((folder/'manifest.json').read_text())
            self.assertEqual(set(manifest['permissions']),{'activeTab','scripting'})
            self.assertNotIn('host_permissions',manifest)

if __name__=='__main__':unittest.main()
