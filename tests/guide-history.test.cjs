'use strict';
const assert = require('node:assert/strict');
const test = require('node:test');
const fs = require('node:fs');
const path = require('node:path');

// Use the same shared browser helpers as the desktop and WebKit bridges.
const sources = ['browser-import/device-library.js','assets/character-profile.js','assets/guide-history.js','assets/guide-tracking.js']
  .map(file=>fs.readFileSync(path.join(__dirname,'..',file),'utf8')).join('\n');
const {guideChanges,guideSavedCode,createGuideHistory,createGuideChecks,guideKey} =
  new Function('module',sources+'\nreturn {guideChanges,guideSavedCode,createGuideHistory,createGuideChecks,guideKey}')();

const stage = {name:'Late',nodes:[1,2],groups:[['Spark','Scattershot']],slots:{Boots:'old'}};
const before = {version:1,title:'Campaign',variant:'Acts',notes:['first',null],stages:[stage]};
const after = {...before,notes:['second',null],stages:[{...stage,nodes:[2,3,4],
  groups:[['Spark','Arcane Tempo']],slots:{Boots:'new'}}]};
test('guide changes show stage, links, passives, changed gear and notes without exposing raw text',()=>{
  assert.equal(guideChanges(null, after),null);
  const lines = guideChanges(before,after);
  assert.deepEqual(lines[0],{key:'Passives   +{added}  −{removed}',values:{added:2,removed:1},stage:'Late'});
  const text=JSON.stringify(lines);
  for(const name of ['Spark','Scattershot','Arcane Tempo','Boots','Guide notes changed'])assert.ok(text.includes(name),name);
  assert.ok(!text.includes('second'));
  const renamed=guideChanges(before,{...after,stages:[{...stage,name:'Final'}]});
  assert.deepEqual(renamed.map(line=>line.key),['Stage removed','Stage added','Guide notes changed']);
  const duplicate=guideChanges(before,{...before,stages:[stage,stage]});
  assert.equal(duplicate.length,1);
  assert.equal(duplicate[0].key,'Other guide details changed');
  assert.equal(guideChanges(before,{...before,title:'Edited'})[0].key,'Guide title changed');
});
test('comparison limits output and handles missing or malformed author data',()=>{
  const many = Array.from({length:50},(_,i)=>({...stage,name:'Act '+i}));
  const lines=guideChanges(before,{...after,stages:many});
  assert.equal(lines.length,21);
  assert.equal(lines.at(-1).key,'More changes');
  assert.equal(guideChanges({...before,version:2},after),null);
  assert.doesNotThrow(()=>guideChanges(before,{...after,stages:[null]}));
});
const saved='SEJ1:savedFixture', codeSource=code=>'code:'+code.slice(5);
const ctx={game:'poe2',id:'b',name:'Mine',scope:'local',realm:'live_',sourceValue:codeSource(saved),libraryCode:saved,
  codeSource,savedBaselineSource:()=>''};
const model={game:'poe2',savedSource:ctx.sourceValue};
test('only a linked saved device row or verified cloud bundle is a usable backup',async()=>{
  let rows=[{id:'b',name:'Mine',code:saved}];
  const win={localStorage:{getItem:key=>key==='live_builds_v1'?JSON.stringify(rows):null}};
  assert.equal(await guideSavedCode(win,ctx,model),saved);
  assert.equal(await guideSavedCode(win,{...ctx,libraryCode:undefined},model),saved);
  assert.equal(await guideSavedCode(win,ctx,{...model,game:'poe1'}),null);
  const stale={...ctx,sourceValue:'code:unknown'};
  assert.equal(await guideSavedCode(win,stale,model),null);
  rows[0].code='SEJ1:anotherTab';
  assert.equal(await guideSavedCode(win,ctx,model),null);
  rows=[];
  assert.equal(await guideSavedCode(win,ctx,model),null);
  const cloud={...ctx,scope:'cloud',libraryCode:undefined};
  assert.equal(await guideSavedCode(win,cloud,model),null);
  assert.equal(await guideSavedCode(win,{...cloud,sourceValue:saved},model),saved);
  assert.equal(await guideSavedCode(win,{...cloud,libraryCode:'SEJ1:wrong'},model),null);
  assert.equal(await guideSavedCode(win,{...cloud,sourceValue:'SEJ1:'+'x'.repeat(2097152)},model),null);
});
test('a cloud reference reads the exact saved revision through the planner and never uses a device row',async()=>{
  const source='code:4a538dd11e00bb53', updatedAt='2026-12-20T04:00:00.000Z';
  const cloud={...ctx,scope:'cloud',sourceValue:source,libraryCode:undefined,cloudUpdatedAt:updatedAt,
    codeSource:value=>value===saved?source:'code:other'};
  const state={...model,savedSource:source};
  const savedRow={id:cloud.id,name:cloud.name,gameId:'poe2',code:saved,updatedAt};
  let row=savedRow;
  const reads=[],modules=new Map();
  const win={setTimeout,clearTimeout,AbortController,AbortSignal,TURBOPACK:{push(chunk){
    if (chunk.length===3) {modules.set(chunk[1],chunk[2]);return;}
    for(const key of chunk[1].runtimeModuleIds) modules.get(key)({i:id=>id===756629?{
      Q:async(id,game,signal)=>{
        reads.push([id,game,signal instanceof AbortSignal]);
        if (row instanceof Error) throw row;
        return row;
      },
      k:()=>{},X:()=>{}
    }:null});
  }}};
  assert.equal(await guideSavedCode(win,cloud,state),saved);
  assert.deepEqual(reads,[[cloud.id,'poe2',true]]);
  assert.equal(await guideSavedCode(win,cloud,{...state,savedSource:'code:unrelated'}),null);
  assert.equal(await guideSavedCode(win,{...cloud,cloudUpdatedAt:null},state),null);
  assert.equal(reads.length,1);
  // A Notes save can recalculate the cloud title while the open tab still
  // carries the title generated for the previous main skill.
  const auto={...cloud,name:'Lightning Arrow Acolyte of Chayula',autoNamed:true};
  row={...savedRow,name:'Ice Shot Acolyte of Chayula',autoNamed:true};
  assert.equal(await guideSavedCode(win,auto,state),saved);
  assert.equal(await guideSavedCode(win,cloud,state),null);
  for(const changes of [{autoNamed:false},{name:''},{updatedAt:'newer'},{id:'other'},
    {gameId:'poe1'},{code:'SEJ1:other'}]){
    row={...savedRow,name:'Ice Shot Acolyte of Chayula',autoNamed:true,...changes};
    assert.equal(await guideSavedCode(win,auto,state),null);
  }
  for(const changes of [{id:'other'},{name:'Renamed'},{gameId:'poe1'},{updatedAt:'newer'},
    {code:'SEJ1:different'},{code:''},{code:'SEJ1:'+'a'.repeat(2097152)}]){
    row={...savedRow,...changes};
    assert.equal(await guideSavedCode(win,cloud,state),null);
  }
  for(const unavailable of [null,new Error('offline')]){
    row=unavailable;
    assert.equal(await guideSavedCode(win,{...cloud,libraryCode:saved},state),null);
  }
  assert.equal(await guideSavedCode({},cloud,state),null);
  row={...savedRow,gameId:'poe1'};
  assert.equal(await guideSavedCode(win,{...cloud,game:'poe1'},{...state,game:'poe1'}),saved);
  assert.equal(reads.at(-1)[1],'poe1');
});
test('aborted history writes and stale operations cannot consume a confirmed snapshot', async()=>{
  let value={confirmed:{code:saved}},fail=false;
  const indexedDB={open(){
    const db={close(){},transaction(){
      const tx={objectStore:()=>({
        get(){const request={result:structuredClone(value)};queueMicrotask(()=>{
          request.onsuccess();
          if(!tx.failed)tx.oncomplete();
        });return request},
        put(data){if(fail)tx.abort();else value=data},delete(){value=null}
      }),abort(){tx.failed=true;tx.onabort()}};
      return tx;
    }};
    const req={result:db};queueMicrotask(()=>req.onsuccess());return req;
  }};
  const store=createGuideHistory({indexedDB});
  const original=await store.read('key');
  fail=true;
  await assert.rejects(store.change('key',h=>({...h,pending:{code:'wrong'}})));
  assert.deepEqual(await store.read('key'),original);
  fail=false;
  await assert.rejects(store.change('key',()=>{throw new Error('stale')}));
  assert.deepEqual(await store.read('key'),original);
  await store.change('key',s=>({...s,pending:{code:'new'}}));
  assert.deepEqual((await store.read('key')).confirmed,original.confirmed);
  await store.change('key',()=>null);
  assert.equal(await store.read('key'),null);
});

test('undo restores only the matching version, keeps newer checks and can reverse a first apply', async()=>{
  const storage = new Map(), messages=[];
  const win={crypto:require('node:crypto').webcrypto,Date,localStorage:{
    getItem:k=>storage.get(k),setItem:(k,v)=>storage.set(k,v),removeItem:k=>storage.delete(k)},
    setTimeout,clearTimeout};
  const checks=createGuideChecks(win,m=>messages.push(m),()=>{});
  const key=guideKey('live','local','test'),target={kind:'variant',id:'acts',name:'Acts'};
  const previous='1'.repeat(64),updated='2'.repeat(64),newest='3'.repeat(64);
  const result={target,title:'Campaign',revision:previous},url='https://pobb.in/example';
  checks.track(key,'poe2',url,result,true);
  const old=checks.read(key);
  assert.ok(checks.applied(key,old.id,{...result,revision:updated}));
  const promise=checks.check(key);
  await new Promise(setImmediate);
  checks.receive({game:'poe2',request:messages[0].request,...result,revision:newest});
  await promise;
  assert.equal(checks.rollback(key,old.id,previous,old),false);
  assert.equal(checks.rollback(key,'wrong',updated,old),false);
  assert.ok(checks.rollback(key,old.id,updated,old));
  assert.equal(checks.read(key).applied,previous);
  assert.equal(checks.read(key).latest,newest);
  checks.track(key,'poe2',url,result,false);
  const manual=checks.read(key);
  checks.applied(key,manual.id,result);
  assert.ok(checks.rollback(key,manual.id,previous,manual));
  assert.equal(checks.read(key).applied,null);
  assert.equal(checks.read(key).latest,previous);
  assert.equal(messages.length,1);
});

test('a prepared update promotes only after a confirmed save, rotates once, and reverts the prior author baseline',()=>{
  const {finishGuideHistory,guideRecovery} = new Function('module',sources+
    '\nreturn {finishGuideHistory,guideRecovery}')();
  const previous={applied:'one',target:{kind:'full'}};
  const pending={code:saved,previous,result:{revision:'two',summary:after},stamp:'expected',start:'first'};
  const state={id:'link',baseline:before,revision:'one',confirmed:{code:'older'},pending};
  assert.equal(guideRecovery(pending,'other','unrelated'),'ambiguous');
  assert.equal(guideRecovery(pending,'first','unrelated'),'cancel');
  assert.equal(guideRecovery(pending,'second','expected'),'commit');
  const updated=finishGuideHistory(state,'second');
  assert.equal(updated.confirmed.code,saved);
  assert.equal(updated.confirmed.after,'second');
  assert.equal(updated.confirmed.previous.applied,'one');
  assert.equal(updated.pending,undefined);
  assert.deepEqual(updated.baseline,after);
  assert.deepEqual(updated.confirmed.changes,guideChanges(before,after));
  const undo=finishGuideHistory({...updated,pending:{undo:true}},'new-code');
  assert.deepEqual(undo.baseline,before);
  assert.equal(undo.revision,'one');
  assert.ok(!undo.confirmed);
});

test('guide history actions, explanations and comparisons are translated in every overlay language',()=>{
  const locales=require('../assets/overlay-locales.json');
  const keys=['View changes','Undo last update','Available update','Last update','Restoring build…',
    'Restored the previous build.','No earlier guide details are available for comparison.',
    'This build has changed since the update. Undo is unavailable.',
    'Could not verify the saved build. Save or reopen it and try again.',
    'The last guide update was interrupted. Check your saved build before trying again.',
    'Could not back up this build. Check local storage and try again.',
    'Other guide details changed','Stage removed','Stage added','Guide title changed','More changes',
    ...guideChanges(before,after).map(d=>d.key)];
  for(const [language,dict] of Object.entries(locales))
    for(const key of keys)assert.ok(dict[key],language+' / '+key);
});

test('a new document epoch can still expose the prior saved calculation until the planner persists it',()=>{
  const {guideModelReady}=new Function('module',sources+'\nreturn {guideModelReady}')();
  const live={token:'new',notes:'Updated Gear',rev:3,replyRev:3};
  const active={token:'new'};
  assert.equal(guideModelReady(live,{token:'old'},'Late Gear'),false);
  assert.equal(guideModelReady(live,{token:'old'},'Updated Gear'),false);
  assert.equal(guideModelReady(live,active,'Late Gear'),false);
  assert.equal(guideModelReady(live,active,'Updated Gear'),true);
  assert.equal(guideModelReady({...live,pending:true},active,'Updated Gear'),false);
  assert.equal(guideModelReady({...live,notesMarkdown:'New notes'},active,'Updated Gear'),false);
});

test('a blocked storage API gives players an actionable backup error', async()=>{
  const history=createGuideHistory({indexedDB:{open(){throw new Error('blocked')}}});
  await assert.rejects(history.read('key'),/Could not back up this build/);
});

test('interrupted replacements wait for a verified document and require save evidence for an identical build',()=>{
  const {guideRecovery}=new Function('module',sources+'\nreturn {guideRecovery}')();
  const pending={start:'old',stamp:'next'};
  assert.equal(guideRecovery(pending,null,null),'wait');
  assert.equal(guideRecovery(pending,'old','next'),'cancel');
  assert.equal(guideRecovery({...pending,after:'old'},'old','next'),'commit');
});

test('a source-less first save cannot authenticate a newer row with the same name',async()=>{
  const baseline='build:da7bd49ee4ad47f8283215ba';
  const pending={...ctx,libraryCode:undefined,sourceValue:baseline,savedBaselineSource:()=>baseline};
  const win={localStorage:{getItem:()=>JSON.stringify([{id:ctx.id,name:ctx.name,code:'SEJ1:newer'}])}};
  assert.equal(await guideSavedCode(win,pending,{game:ctx.game}),null);
});

test('moving just one section to a new stage never reports a false swap or removal',()=>{
  for(const [field,part] of [['slots','ItemSet'],['nodes','Spec'],['groups','SkillSet']]) {
    const full={...stage,sections:['Spec','SkillSet','ItemSet']};
    const original={...before,stages:[full]};
    const split={...full,sections:full.sections.filter(s=>s!==part),[field]:field==='slots'?{}:[]};
    const moved={name:'Final',sections:[part],slots:{},groups:[],nodes:[],[field]:full[field]};
    const changed={...before,stages:[split,moved]};
    for (const lines of [guideChanges(original,changed),guideChanges(changed,original)]) {
      assert.ok(lines.some(line=>line.stage==='Final'));
      assert.ok(!lines.some(line=>line.stage==='Late'),field);
    }
  }
});

test('withdrawn revisions refresh the notice without consuming a prior undo point',()=>{
  const map=new Map();
  const win={crypto:require('node:crypto').webcrypto,Date,clearTimeout,localStorage:{
    getItem:k=>map.get(k),setItem:(k,v)=>map.set(k,v)}};
  const checks=createGuideChecks(win,()=>{},()=>{});
  const key=guideKey('live','local','b'),target={kind:'full'},revision='1'.repeat(64);
  const result={target,revision,title:'A'};
  checks.track(key,'poe2','https://pobb.in/Guide',result,true);
  const pending={...checks.read(key),latest:'2'.repeat(64)};
  map.set(key,JSON.stringify(pending));
  assert.equal(checks.withdrawn(key,pending,result),true);
  assert.equal(checks.read(key).latest,revision);
  assert.equal(checks.read(key).applied,revision);
  assert.equal(checks.withdrawn(key,pending,{...result,revision:'3'.repeat(64)}),false);
  map.set(key,JSON.stringify({...pending,latest:'4'.repeat(64)}));
  assert.equal(checks.withdrawn(key,pending,result),true);
  assert.equal(checks.read(key).latest,'4'.repeat(64));
});
