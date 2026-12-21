'use strict';
const assert=require('node:assert/strict');
const test=require('node:test');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');
const extension=path.join(__dirname,'../browser-import');
const {collectLocalBuilds}=require(path.join(extension,'collect.js'));
const fixture=JSON.parse(fs.readFileSync(path.join(__dirname,'fixtures/browser-build-bundle.json'),'utf8'));
const LIB='solved_exile_poe2_builds_v1', ACTIVE='solved_exile_poe2_active_build';

const ONE_LIB='solved_exile_builds_v1', ONE_ACTIVE='solved_exile_active_build';
async function run(values={}, {origin=fixture.origin,pathname='/poe2',framed=false,toolbarGame,tab}={}){
  const reads=[];
  const window={location:{origin,pathname}};
  window.top=framed?{}:window;
  if(tab)window.sessionStorage={getItem:key=>tab[key]??null};
  window.document={querySelector(){return toolbarGame?{dataset:{testid:'header-game-'+toolbarGame}}:null;}};
  window.localStorage={
    getItem(key){reads.push(key);assert.ok([LIB,ACTIVE,ONE_LIB,ONE_ACTIVE].includes(key),'Unexpected storage read');return values[key]??null;},
    setItem(){throw Error('Must not write browser storage');},
    key(){throw Error('Must not enumerate browser storage');},
    get length(){throw Error('Must not enumerate browser storage');}
  };
  const shared=fs.readFileSync(path.join(extension,'device-library.js'),'utf8');
  const result=await vm.runInNewContext(shared+'\n('+collectLocalBuilds.toString()+')()', {window,TextEncoder});
  return {result:JSON.parse(JSON.stringify(result)),reads};
}
const values=()=>({[LIB]:JSON.stringify(fixture.builds),[ACTIVE]:JSON.stringify(fixture.active)});

test('companion uses only user-triggered active-tab scripting, no persistent host access',()=>{
  const manifest=JSON.parse(fs.readFileSync(path.join(extension,'manifest.json'),'utf8'));
  assert.equal(manifest.manifest_version,3);
  assert.deepEqual([...manifest.permissions].sort(),['activeTab','scripting']);
  for(const key of ['host_permissions','optional_host_permissions','background','content_scripts','externally_connectable'])
    assert.equal(manifest[key],undefined,key);
  assert.equal(manifest.action.default_popup,'popup.html');
});

test('wrong origin, route or frame cannot read storage',async()=>{
  for(const options of [
    {origin:'http://app.solvedexile.com'},
    {origin:'https://app.solvedexile.com.evil.invalid'},
    {pathname:'/poe10'}, {pathname:'/account'}, {pathname:'/'}, {pathname:'/poe1/ptr'}, {framed:true}
  ]){
    const {result,reads}=await run(values(),options);
    assert.ok(result.error);
    assert.deepEqual(reads,[]);
  }
});

test('export preserves only code-backed local build metadata and the verified active record',async()=>{
  const builds=structuredClone(fixture.builds);
  builds[0].authToken='not-exported';
  builds[0].summary.access_token='not-exported';
  builds[0].unknownPrivateField='not-exported';
  builds.push({id:'b_opaque',name:'Draft',model:{token:'not-exported'}});
  builds.push({id:'b_cloud',scope:'cloud',name:'Account',code:'SEB1:example'});
  const active={...fixture.active,token:'not-exported'};
  const {result,reads}=await run({[LIB]:JSON.stringify(builds),[ACTIVE]:JSON.stringify(active)});
  assert.deepEqual(reads,[LIB,ACTIVE]);
  assert.deepEqual(result.bundle,{...fixture,game:'poe2'});
  assert.equal(result.skipped,2);
  assert.ok(!JSON.stringify(result).includes('not-exported'));
});

test('the PoE1 planner exports only its own library and same-game active build',async()=>{
  const one={...fixture.builds[0],name:'PoE1 build',code:'SEB1:one'};
  const active={...fixture.active,name:one.name,libraryCode:one.code};
  const stored={...values(),[ONE_LIB]:JSON.stringify([one]),[ONE_ACTIVE]:JSON.stringify(active)};
  for(const options of [{pathname:'/poe1'},{pathname:'/',toolbarGame:'poe1'}]){
    const {result,reads}=await run(stored,options);
    assert.deepEqual(reads,[ONE_LIB,ONE_ACTIVE]);
    assert.deepEqual(result.bundle,{...fixture,game:'poe1',builds:[one],active});
  }
});

test('the current tab selects its own saved build and never falls back to another tab during a transition',async()=>{
  const prefix='solved_exile_poe2_';
  const second=fixture.builds[1];
  const active={scope:'local',id:second.id,name:second.name,libraryCode:second.code,sourceValue:'code:second'};
  const tab={[prefix+'tab_build_v1']:'1',[prefix+'model_v1']:'{}',[prefix+'display_v1']:'{}',[ACTIVE]:JSON.stringify(active)};
  const bundle=async session=>(await run(values(),{tab:session})).result.bundle;
  const current=await bundle(tab);
  assert.deepEqual(current.builds,fixture.builds);
  assert.deepEqual(current.active,active);
  for(const raw of [undefined,'null','{',JSON.stringify({...active,libraryCode:'SEB1:stale'}),JSON.stringify({...active,scope:'cloud'})]){
    assert.equal((await bundle({...tab,[ACTIVE]:raw})).active,null);
  }
  assert.equal((await bundle({[prefix+'model_v1']:'{}'})).active,null);
  assert.deepEqual((await bundle({[ACTIVE]:tab[ACTIVE]})).active,fixture.active);
});

test('missing or stale local selection never becomes an exported active record',async()=>{
  for(const active of [
    undefined, '{malformed', JSON.stringify({...fixture.active,scope:'cloud'}),
    JSON.stringify({...fixture.active,id:'b_missing'}),
    JSON.stringify({...fixture.active,libraryCode:'SEB1:old'}),
    JSON.stringify({...fixture.active,sourceValue:'opaque-model'})
  ]){
    const {result}=await run({[LIB]:JSON.stringify(fixture.builds),[ACTIVE]:active});
    assert.deepEqual(result.bundle.builds,fixture.builds);
    assert.equal(result.bundle.active,null);
  }
});

test('invalid, oversized, empty or duplicate libraries fail before reading active',async()=>{
  for(const library of [undefined,'null','{}','[broken','[]','x'.repeat(2*1024*1024+1),
    JSON.stringify([fixture.builds[0],fixture.builds[0]]),
    JSON.stringify([{id:'b_model',name:'Unbacked draft'}])]){
    const {result,reads}=await run({[LIB]:library,[ACTIVE]:JSON.stringify(fixture.active)});
    assert.ok(result.error);
    assert.deepEqual(reads,[LIB]);
  }
});

test('a valid library without optional metadata still preserves the complete saved code',async()=>{
  for (const code of ['SEB1:complete-code','SEJ1:H4sIAAAAAAAAA81VUW_b']) {
    const row={id:'b_simple',name:'Simple',code};
    const {result}=await run({[LIB]:JSON.stringify([row])});
    assert.deepEqual(result.bundle?.builds,[row]);
  }
});

test('popup requires a trusted click, checks the active route, and prepares a real download',async()=>{
  for (const namespace of ['browser','chrome']) {
    const calls=[],listeners={};
    const tab={id:7,url:'https://other.invalid/poe2'};
    const prepare={disabled:false,addEventListener(type,listener){listeners[type]=listener;}};
    const status={textContent:'',toggleAttribute(_key,enabled){this.failed=enabled;}};
    const download={hidden:true,removeAttribute(key){delete this[key];}};
    const elements={prepare,status,download};
    let captured;
    class TestURL extends URL {
      static createObjectURL(blob){captured=blob;return 'blob:fixture';}
      static revokeObjectURL(){}
    }
    const api={
      tabs:{async query(query){calls.push(['tabs',query]);return [tab];}},
      scripting:{async executeScript(options){calls.push(['script',options]);return [{frameId:0,result:{bundle:fixture,skipped:0}}];}}
    };
    vm.runInNewContext(fs.readFileSync(path.join(extension,'popup.js'),'utf8'),{
      [namespace]:api,document:{getElementById:id=>elements[id]},URL:TestURL,Blob,collectLocalBuilds
    });
    await listeners.click({isTrusted:false});
    assert.equal(calls.length,0);
    await listeners.click({isTrusted:true});
    assert.equal(calls.length,1); // no script access to another site
    assert.equal(download.hidden,true);
    assert.equal(status.failed,true);
    tab.url=fixture.origin+(namespace==='chrome'?'/poe1':'/poe2');
    await listeners.click({isTrusted:true});
    assert.equal(calls.length,3);
    assert.deepEqual(JSON.parse(JSON.stringify(calls[2][1].target)),{tabId:7,frameIds:[0]});
    assert.deepEqual(Array.from(calls[2][1].files),['device-library.js','collect.js']);
    assert.deepEqual(JSON.parse(await captured.text()),fixture);
    assert.equal(download.href,'blob:fixture');
    assert.equal(download.hidden,false);
    assert.equal(status.failed,false);
  }
});
