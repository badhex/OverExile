'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const bridgePath = path.join(__dirname, '../assets/bridge.js');
const load = () => require(bridgePath);
const KEY = 'solved_exile_poe2_';

const characters = require('../assets/character-profile.js');
const {createCharacterComparison} = require('../assets/character-comparison.js');

test('Current contains only signed differences in the units and precision shown by the planner', () => {
  const {currentStat} = require('../assets/character-comparison.js');
  const statDifference=(...args)=>currentStat(...args)?.difference || '';
  const delta = (a,b,fmt,flags={}) => statDifference(a,b,{fmt,...flags},'en');
  assert.equal(delta(8650.2498,1469.1103,'.0f'),'+7,181');
  assert.equal(delta(2.88,2.35,'.0f%%',{pc:true}),'+53');
  assert.equal(delta(1.28,1.261,'+.1f%%',{mod:true}),'+1.9');
  assert.equal(delta(2.8,3,'.1fm'),'-0.2');
  assert.equal(delta(3.1009,3.099,'.1fm'),'');
  assert.equal(delta(0,0,'d%%'),'');
  assert.equal(delta(undefined,11,'d'),'');
  assert.equal(delta(11,null,'d'),'');
  assert.equal(delta(150,100,'unknown'),'');
  assert.equal(statDifference(3.1,2.8,{fmt:'.1fm'},'de'),'+0,3');
});

test('character module registration retries failures and timeouts and shares successful loads',async()=>{
  for(const failure of ['throw','timeout','reject']){
    let attempt=0,timer;
    const win={setTimeout:fn=>{timer=fn;},clearTimeout(){},TURBOPACK:{push(chunk){
      if(chunk.length===3){
        attempt++;
        if(attempt===1){
          if(failure==='throw')throw Error('runtime is loading');
          return;
        }
        chunk[2]({i:id=>'module '+id});
      } else if(attempt===1 && failure==='reject') return Promise.reject(Error('registration failed'));
    }}};
    const failed=characters.modules(win);
    if(failure==='timeout')timer();
    assert.equal(await failed,null);
    const loaded=characters.modules(win);
    assert.equal(loaded,characters.modules(win));
    assert.equal(typeof await loaded,'function');
    assert.equal((await characters.modules(win))(7),'module 7');
    assert.equal(attempt,2);
  }
});

test('Current retries missing presentation data without requesting it on every render', async () => {
  let now=1000, start, attempts=0;
  const win={Date:{now:()=>now},AbortController,addEventListener(){},clearTimeout(){},
    setTimeout(fn,delay){if (!delay) start=fn;},localStorage:{getItem:()=>null,setItem(){}},
    document:{querySelectorAll:()=>[{querySelector:()=>null}]},__seModel:{loaded:true}};
  const ui=createCharacterComparison(win,()=>'poe2',{},null,s=>s,{},{
    engine:()=>({}),roster:async()=>({active:{account:'account',name:'name'},characters:[]}),
    character:async()=>({}),snapshot:async()=>({name:'name',code:'a',base:{},effects:[],fetched:now}),
    save:async()=>{},selection:()=>null,presentation:async()=>{
      attempts++;
      if(attempts===1) return null;
      if(attempts===2) throw Error('missing module');
      return {player:[]};
    }
  });
  const flush=()=>new Promise(resolve=>setImmediate(resolve));
  ui.setPresence(true);start();await flush();
  for(const count of [1,2,3,3]){
    for(let i=0;i<10;i++)ui.mount();
    await flush();
    assert.equal(attempts,count);
    now+=10000;
  }
});

test('Current uses the planner formatter for both operands and respects the separate DPS precision', async () => {
  const {rowStat,headlineStat} = require('../assets/character-comparison.js');
  const seen=[];
  const definitions=[{stat:'AverageHit',fmt:'.1f'}];
  const modules={
    440301:{S:definitions,B:[]},764763:{T:()=>{}},789259:{X:()=>{}},993889:{R:()=>{}},
    280270:{w(value,digits) {
      seen.push([value,digits]);
      // The planner rounds exact halfway values to the nearest even digit.
      return value===1.25?'1.2':value.toFixed(digits);
    }}
  };
  const win={setTimeout,clearTimeout,TURBOPACK:{push(chunk){
    if (chunk.length===3) chunk[2]({i:id=>modules[id]});
  }}};
  const display=await characters.presentation(win);
  const row={actor:'player',key:'AverageHit',value:1.25};
  const stat=value=>rowStat(row,display.player[0],{player:{AverageHit:value}},'en',display.fixed);
  assert.equal(stat(1.2).difference,'');
  assert.deepEqual(seen,[[1.2,1],[1.25,1]]);
  assert.equal(stat(1.25).display,'1.2');
  assert.equal(stat(1.35).difference,'+0.2');
  assert.equal(headlineStat(0.015,0.02,'en').difference,'');
  assert.equal(headlineStat(0.345,0.005,'de').difference,'+0,34');
  assert.equal(headlineStat(10401.9018,32663.3956,'en').difference,'-22,261');
});

test('Current reports resistance over the cap separately from the effective difference', () => {
  const {rowStat} = require('../assets/character-comparison.js');
  const def={stat:'LightningResist',fmt:'d%%',overCapStat:'LightningResistOverCap'};
  const compare=(value,extra)=>rowStat({actor:'player',key:def.stat,value},def,
    {player:{LightningResist:75,LightningResistOverCap:extra}},'en');
  assert.deepEqual(compare(28,14),{value:75,display:'75% (+14%)',difference:'+47'});
  assert.equal(compare(75,14).difference,'');
  assert.equal(compare(75,0).display,'75%');
  assert.equal(compare(75,undefined).display,'75%');
});

test('Current reads the displayed stat and actor instead of the first breakdown alias', () => {
  const {rowStat} = require('../assets/character-comparison.js');
  const rowDifference=(...args)=>rowStat(...args)?.difference || '';
  const outputs={player:{AreaOfEffectRadius:28,AreaOfEffectRadiusMetres:2.8,MHAccuracy:17},minion:{MHAccuracy:20}};
  const row={actor:'player',key:'AreaOfEffectRadiusMetres',keys:['AreaOfEffectRadius'],value:3};
  assert.equal(rowDifference(row,{stat:row.key,fmt:'.1fm'},outputs,'en'),'-0.2');
  assert.equal(rowDifference(row,{stat:'AreaOfEffectRadius',fmt:'d'},outputs,'en'),'');
  assert.equal(rowDifference({actor:'minion',key:'MainHand',value:17},{stat:'MainHand',childStat:'Accuracy',fmt:'d'},outputs,'en'),'+3');
});

test('character comparisons select and verify the guide weapon set in their private calculator', async () => {
  const model={mainSocketGroup:1,secondWeaponSet:true,skillGroups:[{main_active_skill:1,active_skills:[{skill_id:'vines',gem_index:0}]}]};
  const sel=characters.selection(model);
  assert.deepEqual(sel,{skill:'vines',part:1,weapon:2});
  const effect={skill:'vines',index:1,gem:1,group:1,part:1};
  const profile={effects:[{...effect,weapons:[1]},{...effect,group:2,weapons:[2]}],base:{skill:'vines',part:1,weapon:1},
    code:require('node:zlib').deflateSync('<PathOfBuilding2/>').toString('base64url')};
  const calls=[];
  const calc={run:async (signal,fn)=>fn(async (op,args)=>{
    if (op==='loadXml') return {view:{weapon_set:1}};
    calls.push(...args.edits);
    return {outputs:{CombinedDPS:350},view:{weapon_set:2,active_effects:[{group:2,index:1,granted_effect:'vines'}]},
      main_skill:{group:2,active_index:1,stat_set:1}};
  })};
  const output=await characters.compareSkill(globalThis,calc,profile,sel,new AbortController().signal);
  assert.equal(output?.player.CombinedDPS,350);
  assert.ok(calls.some(e=>e.op==='active_weapon_set' && e.value===2));
  assert.ok(calls.some(e=>e.op==='main_group' && e.group===2));
  assert.equal(await characters.compareSkill(globalThis,calc,{...profile,effects:[effect,{...effect,group:3}]},sel,new AbortController().signal),null);
});

test('Current tooltips keep the character total when the displayed difference is zero', () => {
  const {currentStat} = require('../assets/character-comparison.js');
  const result=currentStat(2.88,2.879,{fmt:'.0f%%',pc:true},'en');
  assert.deepEqual(result,{value:2.88,display:'288%',difference:''});
  assert.deepEqual(currentStat(1.28,1.1,{fmt:'+.1f%%',mod:true},'de'),
    {value:1.28,display:'+28,0%',difference:'+18'});
  assert.equal(currentStat(2.8,3,{fmt:'.1fm'},'en').display,'2.8m');
  assert.equal(currentStat(0,12,{fmt:'d'},'en').display,'0');
  assert.equal(currentStat(null,12,{fmt:'d'},'en'),null);
});

test('character breakdowns use the snapshot group, active effect, part and weapon for the private Calcs read', async () => {
  const code=require('node:zlib').deflateSync('<PathOfBuilding2/>').toString('base64url');
  const stats={skill:'Vines',group:2,part:2,weapon:2,player:{CombinedDPS:87}};
  const effect={group:2,gem:1,index:3,skill:'Vines',part:1,weapons:[2]};
  const profile={code,effects:[effect],base:{skill:'Spark',group:1,part:1,weapon:1}};
  const calls=[], calc={run:async (_,task)=>task(async(op,data)=>{
    calls.push([op,data]);
    if (op==='loadXml') return {view:{weapon_set:1}};
    if (op==='apply') return {main_skill:{group:2,active_index:3,stat_set:2},
      view:{weapon_set:2,active_effects:[{group:2,index:3,granted_effect:'Vines'}]}};
    return {ok:true,group:2,skill:{effect:'Vines',stat_set:2},outputs:{CombinedDPS:87}};
  })};
  const sheet={queries:[{names:['Damage']}],decode:async raw=>raw.outputs};
  assert.deepEqual(await characters.breakdowns(globalThis,calc,profile,stats,new AbortController().signal,sheet),{CombinedDPS:87});
  assert.deepEqual(calls.map(c=>c[0]),['loadXml','apply','calcs']);
  assert.deepEqual(calls[2][1].req,{mode:'EFFECTIVE',group:2,active:3,stat_set:2,queries:sheet.queries});
  assert.ok(calls[1][1].edits.some(e=>e.op==='active_weapon_set'&&e.value===2));
  assert.equal(await characters.breakdowns(globalThis,calc,profile,{...stats,skill:'Other'},new AbortController().signal,sheet),null);
});

test('the official account selection is independent of planner and roster order', async () => {
  let reply;
  const seen=[];
  const win={fetch:async (path,opts)=>{seen.push(path);assert.equal(opts.credentials,'same-origin');return reply.clone();}};
  const signal=new AbortController().signal;
  const send=(data,status=200,headers={})=>{reply=new Response(JSON.stringify(data),{status,headers});};
  const who={account:'Account#1234',name:'Playing',id:'b'};
  send({accountName:who.account,characters:[{name:'Guide name'},{name:'Old',current:true,deleted:true},
    {name:who.name,id:'b',realm:'poe2',current:true}]});
  const roster=await characters.roster(win,signal,true);
  assert.deepEqual(roster.active,who);
  assert.deepEqual(roster.characters.map(c=>c.name),['Guide name','Playing']);
  assert.equal(seen[0],'/api/poe/me/characters?realm=poe2&refresh=1');
  send({accountName:who.account,characters:[{name:'Old',lastActive:true},{name:who.name,id:'b',current:true},
    {name:'Expired',expired:true},{name:'Classic',realm:'pc',current:true}]});
  assert.deepEqual((await characters.roster(win,signal,true)).active,who);
  send({accountName:who.account,characters:[{name:who.name,id:'b',lastActive:true}]});
  assert.deepEqual((await characters.roster(win,signal,true)).active,who);
  send({accountName:who.account,characters:[{name:'No current flag'}]});
  assert.equal((await characters.roster(win,signal,false)).active,null);
  send({accountName:who.account,characters:[{name:'A',current:true},{name:'B',current:true}]});
  assert.equal((await characters.roster(win,signal,false)).active,null);
  send({},401);await assert.rejects(characters.roster(win,signal,false),{code:'link'});
  send({retryAfter:5},429,{'Retry-After':'120'});await assert.rejects(characters.roster(win,signal,true),{code:'limit',wait:120000});
  send({character:{id:'c',name:who.name,level:15,passives:{}}});
  await assert.rejects(characters.character(win,who,signal),{code:'noCharacter'});
  await assert.rejects(characters.character(win,who,signal,true),{code:'noCharacter'});
  send({character:{id:'b',name:who.name,current:false,level:15,passives:{}}});
  await assert.rejects(characters.character(win,who,signal),{code:'noCharacter'});
  assert.equal((await characters.character(win,who,signal,true)).name,who.name);
  send({character:{id:'b',name:who.name,level:15,passives:{hashes:[123]},skills:[{typeLine:'Spark',socketedItems:[{typeLine:'Support'}]}]}});
  const result=await characters.character(win,who,signal);
  assert.deepEqual(result.passives.hashes,[123]);assert.deepEqual(result.jewels,[]);
  assert.equal(result.skills[0].socketedItems[0].ilvl,0);
});

test('a signed-in Solved Exile account can read both character endpoints after claiming its PoE link', async () => {
  const signal = new AbortController().signal, reads = [], factories = new Map();
  const current = {id:'p', name:'Playing', realm:'poe2', current:true, level:74, passives:{}};
  const json = (value, status=200) => new Response(JSON.stringify(value),{status});
  const reader = async (path, options) => {
    assert.equal(options.signal,signal);
    assert.equal(options.mode,'same-origin');
    assert.equal(options.redirect,'error');
    assert.equal(options.headers,undefined);
    reads.push(path);
    return json(path.includes('/characters?') ? {accountName:'Linked',characters:[current]} : {character:current});
  };
  let registrations=0, bare=0;
  const win={setTimeout,clearTimeout,fetch:async()=>{bare++;return json({},401);}, TURBOPACK:{push(chunk) {
    if (chunk.length===3) {factories.set(chunk[1],chunk[2]);registrations++;return;}
    for (const entry of chunk[1].runtimeModuleIds) factories.get(entry)({i:()=>({z:reader,_:()=>{}})});
  }}};
  const {active:who}=await characters.roster(win,signal,true);
  assert.equal((await characters.character(win,who,signal)).name,current.name);
  assert.deepEqual(reads,['/api/poe/me/characters?realm=poe2&refresh=1','/api/poe/me/character?realm=poe2&name=Playing']);
  assert.equal(registrations,1);
  assert.equal(bare,0);
});

test('character refresh preserves unrelated, edited, renamed, and open device builds', () => {
  let id=0;
  const profile={identity:'account/character',name:'Same name',code:'first snapshot',fetched:1000};
  const user={id:'user',name:profile.name,code:'my own guide',savedAt:1};
  const merge=(rows,code,active=[],binding=null)=>characters.merge(rows,{...profile,code},binding,
    new Set(active),r=>r.code,()=>String(++id),s=>s);
  const first=merge([user],profile.code), unchanged=merge(first.rows,profile.code);
  assert.deepEqual(first.rows[1],user);assert.equal(unchanged.changed,false);
  const next=merge(first.rows,'new snapshot');
  assert.equal(next.id,first.id);assert.equal(next.rows.length,2);assert.equal(next.rows[1],user);
  for (const edit of [{code:'user changes'}, {name:'My edited character'}]) {
    const keep={...next.row,...edit}, updated=merge([keep,user],'newer snapshot');
    assert.notEqual(updated.id,keep.id);assert.equal(updated.rows[1],keep);assert.equal(updated.rows[2],user);
  }
  const held=merge(next.rows,'newer snapshot',[next.id]);
  assert.notEqual(held.id,next.id);assert.equal(held.rows[1],next.row);
  const {overexileCharacter,...siteCopy}=next.row;
  const rebound=merge([siteCopy,user],'newer snapshot',[],{id:next.id,name:next.row.name,mark:next.mark});
  assert.equal(rebound.id,next.id);assert.equal(rebound.rows.length,2);
});

test('hidden refreshes only import changed character inputs and defer sidebar work until the tree opens',async()=>{
  let now=1000,imports=0,comparisons=0,reads=0,next,fail=false;
  const who={account:'account',id:'one',name:'Hero'};
  const data={level:20,experience:10,passives:{hashes:[1,2],specialisations:{a:1,b:2}},
    equipment:[{name:'Boots'}],skills:[],jewels:[]};
  const win={Date:{now:()=>now},AbortController,addEventListener(){},clearTimeout(){},
    setTimeout(fn,delay){if(delay!==105000) next=fn;},localStorage:{getItem:()=>null,setItem(){}},
    document:{querySelectorAll:()=>[{querySelector:()=>null}]},__seModel:{loaded:true}};
  const ui=createCharacterComparison(win,()=>'poe2',{t:s=>s},null,s=>s,{},{
    engine:()=>({}),roster:async()=>({active:who,characters:[who]}),
    character:async()=>{reads++;return structuredClone(data)},
    snapshot:async()=>{
      imports++;
      if (fail) throw Error('failed import');
      return {name:who.name,whoKey:who.id,code:String(imports),base:{},effects:[{skill:'Spark'}],fetched:now,
        passives:{tree_version:100,nodes:[...data.passives.hashes].sort()}};
    },
    save:async()=>{},selection:()=>({skill:'Spark'}),compareSkill:async()=>{comparisons++;return {}},
  });
  const tick=async()=>{now+=15*60000;next();await new Promise(r=>setImmediate(r))};
  ui.mount(false);ui.setPresence(true);await tick();
  const initial=ui.guidanceState().profile,tree=ui.playerPassives();
  assert.equal(imports,1);
  data.experience++;data.passives.hashes.reverse();data.passives.specialisations={b:2,a:1};
  await tick();
  assert.equal(reads,2);
  assert.equal(imports,1,'unchanged refresh must skip worker startup');
  assert.equal(ui.guidanceState().profile,initial);
  assert.equal(initial.fetched,now);
  assert.deepEqual(ui.playerPassives(),tree);
  await ui.refreshNow();
  assert.equal(imports,1);
  assert.equal(comparisons,0,'a hidden sidebar must not start a second calculator');
  data.passives.hashes.push(3);
  await tick();await tick();
  assert.equal(imports,2);
  assert.deepEqual(ui.playerPassives(),{...tree,nodes:[1,2,3]});
  data.equipment[0].name='Gloves';
  fail=true;await tick();fail=false;await tick();await tick();
  assert.equal(imports,4,'the next refresh retries a failed import once');
  data.jewels.push({name:'Jewel'});await tick();
  data.skills.push({name:'Spark'});await tick();
  data.level++;await tick();
  assert.equal(imports,7);
  assert.equal(comparisons,0);
  ui.mount(true);await tick();
  assert.equal(comparisons,1);
  assert.equal(imports,7);
  who.id='two';await tick();
  assert.equal(imports,8,'a replacement character needs a fresh snapshot');
});

test('changing guides does not fetch a new character, and the timer, switch and manual refresh share one request', async () => {
  class Element {
    constructor(tag) {this.tag=tag;this.children=[];this.attrs={};this.dataset={};this.textContent='';}
    append(...children) {this.children.push(...children);}
    replaceChildren(...children) {this.children=children;}
    setAttribute(k,v) {this.attrs[k]=v;}
    getAttribute(k) {return this.attrs[k];}
  }
  let now=1000,seq=0,accountCalls=0,characterCalls=0,name='PlayerA',pause,account='A';
  const tasks=new Map(),data=new Map(),saved=[],events=new Map();
  const win={Date:{now:()=>now},AbortController,location:{pathname:'/poe2'},localStorage:{getItem:k=>data.get(k),setItem:(k,v)=>data.set(k,v)},
    document:{createElement:t=>new Element(t),querySelectorAll:()=>[]},addEventListener:(key,fn)=>events.set(key,fn),
    setTimeout(fn,ms){const id=++seq;tasks.set(id,{fn,at:now+ms});return id;},clearTimeout:id=>tasks.delete(id),
    __seModel:{loaded:true,docEpoch:1}};
  const flush=()=>new Promise(resolve=>setImmediate(resolve));
  async function advance(ms) {
    now+=ms;
    for (const [id,job] of [...tasks]) if (job.at<=now) {tasks.delete(id);job.fn();await flush();}
  }
  const ui=createCharacterComparison(win,()=>'poe2',{t:s=>s,bind:(e,k,s)=>e[k]=s,node:s=>s,locale:'en'},()=>new Element('span'),s=>s,{},{
    engine:()=>({}),failure:characters.failure,roster:async()=>{accountCalls++;if(pause) await pause;
      const characters=[...new Set([name,'PlayerA','PlayerB'])].filter(Boolean).map(name=>({account,name,id:name}));
      return {active:characters.find(c=>c.name===name) || null,characters};},
    character:async(w,who)=>{characterCalls++;return {id:who.id};},
    snapshot:async(w,engine,who)=>({name:who.name,whoKey:who.name,code:who.name,base:{},effects:[],fetched:now,
      passives:{tree_version:100,nodes:who.name==='PlayerA'?[1,2]:[3]},
      gems:{groups:[{name:who.name+' skill',supports:[]}]}}),
    save:async(w,p,s)=>{s.throwIfAborted();saved.push(p.name);}});
  ui.mount();await advance(0);assert.equal(accountCalls,0);
  ui.setPresence(true);await advance(0);assert.deepEqual(saved,['PlayerA']);
  assert.equal(ui.gemState().gems.groups[0].name,'PlayerA skill');
  const firstTree=ui.playerPassives();
  assert.ok(Number.isSafeInteger(firstTree.session));
  assert.deepEqual(firstTree,{session:firstTree.session,tree_version:100,nodes:[1,2]});
  assert.equal(ui.gemState().code,undefined);
  win.__seModel.docEpoch++;ui.mount();await advance(14*60000);assert.equal(accountCalls,1);
  name='PlayerB';await advance(60000);assert.deepEqual(saved,['PlayerA','PlayerB']);
  const nextTree=ui.playerPassives();
  assert.notEqual(nextTree.session,firstTree.session);
  assert.deepEqual(nextTree.nodes,[3]);
  assert.equal(ui.gemState().gems.groups[0].name,'PlayerB skill');
  const settings=ui.settings(), refresh=settings.children.find(e=>e.dataset?.overexileCharacterRefresh!==undefined);
  const toggle=settings.children.find(e=>e.dataset?.overexileCharacterEnabled!==undefined);
  const input=settings.children.find(e=>e.tag==='label').children.find(e=>e.tag==='input');
  input.valueAsNumber=2;input.onchange();await advance(119999);assert.equal(accountCalls,2);
  await advance(1);assert.equal(accountCalls,3);
  assert.deepEqual(ui.playerPassives(),nextTree);
  let release;pause=new Promise(r=>{release=r;});
  refresh.onclick();refresh.onclick();assert.equal(accountCalls,4);
  assert.equal(ui.gemState().gems,null);
  toggle.onclick();release();await flush();await advance(900000);
  assert.equal(ui.gemState().gems,null);
  assert.equal(characterCalls,3);assert.deepEqual(saved,['PlayerA','PlayerB']);
  assert.equal(JSON.parse(data.get('overexile:poe2:current:enabled')),false);
  assert.equal(ui.playerPassives(),null);
  events.get('se:poe-link-claimed')?.();await advance(0);
  assert.equal(accountCalls,4);
  pause=null;toggle.onclick();await advance(0);
  const afterEnable=accountCalls;
  name='NewlyLinked';events.get('se:poe-link-claimed')?.();await advance(0);
  assert.equal(accountCalls,afterEnable+1);
  assert.equal(saved.at(-1),'NewlyLinked');
  const picker=settings.children.find(e=>e.tag==='select');
  assert.deepEqual(picker.children.map(e=>e.value),['','NewlyLinked','PlayerA','PlayerB']);
  picker.value='PlayerA';picker.onchange();await flush();
  assert.equal(accountCalls,afterEnable+1);
  assert.equal(ui.playerPassives(),null,'a comparison with another character cannot seed the game tree');
  assert.equal(saved.at(-1),'PlayerA');
  name=null;refresh.onclick();await flush();assert.equal(picker.value,'PlayerA');
  name='NewlyLinked';
  refresh.onclick();await flush();assert.equal(saved.at(-1),'PlayerA');
  await advance(120000);assert.equal(saved.at(-1),'PlayerA');
  name='PlayerB';await advance(120000);
  assert.equal(saved.at(-1),'PlayerB');assert.equal(picker.value,'');
  picker.value='PlayerA';picker.onchange();await flush();
  account='B';events.get('se:poe-link-claimed')();await advance(0);
  assert.equal(saved.at(-1),'PlayerB');assert.equal(picker.value,'');
  name=null;const beforeAmbiguous=characterCalls;
  refresh.onclick();await flush();assert.equal(characterCalls,beforeAmbiguous);
  assert.equal(ui.gemState().gems,null);
  picker.value='PlayerA';picker.onchange();await flush();assert.equal(saved.at(-1),'PlayerA');
  picker.value='';picker.onchange();await flush();assert.equal(characterCalls,beforeAmbiguous+1);
});

test('bug reports distinguish the loaded planner build from the published version', async () => {
  const {bugReportVersions}=load();
  const flight='self.__next_f.push('+JSON.stringify([1,'0:'+JSON.stringify({b:'loaded_Web-123',q:'private-build'})+'\n'])+')';
  const win={document:{querySelector:()=>null,querySelectorAll:()=>[{textContent:flight}]},
    setTimeout,clearTimeout,fetch:async (path,options)=>{
      assert.equal(path,'/version.json'); assert.equal(options.credentials,'omit');
      return {ok:true,json:async()=>({version:'0123456789',account:'private-account'})};
    }};
  assert.deepEqual(await bugReportVersions(win),{web_build:'loaded_Web-123',published_version:'0123456789'});
  win.fetch=async()=>{throw Error('offline')};
  assert.deepEqual(await bugReportVersions(win),{web_build:'loaded_Web-123'});
  win.document.querySelector=selector=>selector.includes('pob-version')?{textContent:'Version : 1234abcd'}:null;
  assert.deepEqual(await bugReportVersions(win),{solved_version:'1234abcd'});
});

test('each Solved Exile UI language supplies the same controls, guide help and named substitutions', () => {
  const locales = require('../assets/overlay-locales.json');
  const sources = require('../assets/guide-sources.json');
  const keys = Object.keys(locales.fr).sort();
  const tracker=fs.readFileSync(path.join(__dirname,'../assets/missing-gems.js'),'utf8');
  for (const [,key] of tracker.matchAll(/\bt\('([^']+)'/g)) assert.ok(keys.includes(key),key);
  const guidance=fs.readFileSync(path.join(__dirname,'../assets/guidance.js'),'utf8');
  for (const [,key] of guidance.matchAll(/\bt\('([^']+)'/g)) assert.ok(keys.includes(key),key);
  const passiveCard=fs.readFileSync(bridgePath,'utf8').split('function paintPassiveCard()')[1].split('function positionPassiveCard(')[0];
  for (const [,key] of passiveCard.matchAll(/\bt\('([^']+)'/g)) assert.ok(keys.includes(key),key);
  const parameters = text => [...text.matchAll(/\{(\w+)\}/g)].map(match => match[1]).sort();
  assert.deepEqual(Object.keys(locales).sort(), ['de','es','fr','ja','ko','pt-BR','ru','th','tr','zh-CN','zh-TW']);
  for (const source of sources) {
    for (const message of [source.help, source.poe1].filter(Boolean)) assert.ok(keys.includes(message),message);
  }
  for (const [locale, messages] of Object.entries(locales)) {
    assert.deepEqual(Object.keys(messages).sort(),keys,locale);
    for (const [source, translation] of Object.entries(messages)) {
      assert.ok(typeof translation==='string' && translation.trim(),locale+' / '+source);
      assert.deepEqual(parameters(translation),parameters(source),locale+' / '+source);
    }
  }
});

test('localized messages preserve user input and follow only the planner interface language', () => {
  const locales = require('../assets/overlay-locales.json');
  const listeners = new Map();
  const win = {
    document:{documentElement:{lang:'en'}},
    localStorage:{getItem:key=>key==='se:locale'?'de':null},
    MutationObserver:class { observe() {} },
    addEventListener:(event, listener)=>listeners.set(event,listener)
  };
  const i18n=load().createOverlayText(win,locales,()=>{});
  assert.equal(i18n.locale,'de');
  const node={textContent:''}, title='$& <Trade> {title}';
  i18n.bind(node,'textContent','Opening “{title}”…',{title});
  assert.equal(node.textContent,locales.de['Opening “{title}”…'].replace('{title}',()=>title));
  assert.equal(listeners.has('se:gamelocalechange'),false);
  const diagnostic=i18n.diagnostic('Import failed','upstream error $1');
  assert.equal(diagnostic(),locales.de['Import failed']+' · upstream error $1');
  const linked='Could not import the linked build '+title+'.';
  assert.equal(i18n.diagnostic('Import failed',linked)(),
    locales.de['Could not import the linked build {label}.'].replace('{label}',()=>title));
  assert.equal(i18n.diagnostic('Import failed','Both linked builds must be for PoE2.')(),
    locales.de['Both linked builds must be for {game}.'].replace('{game}','PoE2'));
  listeners.get('se:localechange')({detail:'en'});
  assert.equal(node.textContent,'Opening “'+title+'”…');
  assert.equal(diagnostic(),'upstream error $1');
  listeners.get('se:localechange')({detail:'zh-Hant-HK'});
  assert.equal(i18n.locale,'zh-TW');
  listeners.get('se:localechange')({detail:'unsupported'});
  assert.equal(i18n.locale,'en');
});

test('panel opacity is independent, bounded and defaults to full opacity for older profiles', () => {
  const {panelOpacity,adjustPanelOpacity}=load();
  const defaults=panelOpacity(null);
  assert.ok(Object.keys(defaults).length>=20 && Object.values(defaults).every(v=>v===100));
  for (const raw of [null,'{}','null','[]','broken']) assert.deepEqual(panelOpacity(raw),defaults);
  assert.deepEqual(panelOpacity('{"left":-3,"right":28.7,"tabs":140,"build":"10","other":0}'),
    {...defaults,left:0,right:29});
  const saved=panelOpacity('{"left":35,"right":8,"config":88}');
  const down=adjustPanelOpacity(saved,'global',90);
  assert.deepEqual([down.left,down.right,down.config,down.global],[25,0,78,90]);
  const up=adjustPanelOpacity(adjustPanelOpacity(down,'left',99),'global',92);
  assert.deepEqual([up.left,up.right,up.config,up.global],[100,2,80,92]);
  assert.deepEqual(panelOpacity(JSON.stringify(up)),up);
});

test('retired Planner tree opacity cannot be restored by a saved profile or a global adjustment', () => {
  const {panelOpacity,adjustPanelOpacity}=load();
  const saved=panelOpacity('{"global":80,"passives":0,"atlas":70,"projection":65}');
  assert.equal(Object.hasOwn(saved,'passives'),false);
  const next=adjustPanelOpacity(saved,'global',60);
  assert.equal(Object.hasOwn(next,'passives'),false);
  assert.deepEqual([next.atlas,next.projection],[50,45]);
});

test('item trade uses the selected game league and only unambiguous catalogue affixes', () => {
  const {tradeLeague,tradeStats}=load();
  const store={getItem:key=>key==='se:lab:trade'?'{"league":"Legacy","leagues":{"poe2":"Hardcore"}}':null};
  assert.equal(tradeLeague(store,'poe2'), 'Hardcore');
  assert.equal(tradeLeague(store,'poe1'), 'Legacy');
  assert.equal(tradeLeague(store,'poe2','Standard'), 'Standard');
  assert.equal(tradeLeague({getItem:()=>null},'poe1'), null);
  const mods=[{id:'explicit.stat_1',t:'+# to maximum Life'},{id:'implicit.stat_2',t:'+# to maximum Life'},
    {id:'explicit.stat_3',t:'Adds # to # Cold Damage'},{id:'explicit.stat_4',t:'+# to Dexterity'},
    {id:'explicit.stat_5',t:'+# to Dexterity'}];
  assert.deepEqual(tradeStats(mods,[['explicit','+40 to maximum Life'],['implicit','+10 to maximum Life'],
    ['explicit','+40 to maximum Life'],['explicit','Adds 4 to 8 Cold Damage'],['explicit','+20 to Dexterity']]),
    [{id:'explicit.stat_1',value:{min:40}},{id:'implicit.stat_2',value:{min:10}},{id:'explicit.stat_3'}]);
});

test('trade distinguishes local critical chance and translates flask and charm rolls', () => {
  const {tradeStats}=load();
  const mods=[
    {id:'explicit.stat_2375316951',t:'#% increased Critical Hit Chance',c:{Dagger:[10,66]}},
    {id:'explicit.stat_587431675',t:'#% increased Critical Hit Chance',c:{AnyJewel:[5,15],Amulet:[10,38]}},
    {id:'explicit.stat_388617051',t:'#% increased Charges per use'},
    {id:'explicit.stat_1366840608',t:'#% increased maximum Charges'},
    {id:'explicit.stat_828533480',t:'#% Chance to gain a charge when you kill an enemy'},
    {id:'implicit.stat_1416292992',t:'Has # Charm Slot'},
    {id:'enchant.stat_2954116742|50562',t:'Allocates Barbaric Strength'},
  ];
  assert.deepEqual(tradeStats(mods,[['explicit','13% increased Critical Hit Chance']],[],'Jewel'),
    [{id:'explicit.stat_587431675',value:{min:13}}]);
  assert.deepEqual(tradeStats(mods,[['explicit','21% reduced Charges per use'],['explicit','34% increased Charges']],[],'Flask'),
    [{id:'explicit.stat_388617051',value:{max:-21}},{id:'explicit.stat_1366840608',value:{min:34}}]);
  assert.deepEqual(tradeStats(mods,[['explicit','25% Chance to gain a Charges when you kill an enemy']],[],'Charm'),
    [{id:'explicit.stat_828533480',value:{min:25}}]);
  assert.deepEqual(tradeStats(mods,[['implicit','Has 2 Charm Slots']],[],'Belt'),
    [{id:'implicit.stat_1416292992',value:{min:2}}]);
  assert.deepEqual(tradeStats(mods,[['enchant','Allocates Barbaric Strength']],[],'Amulet'),
    [{id:'enchant.stat_2954116742|50562'}]);
});

test('safe mode reports trusted releases and vertical wheel input once from the planner', () => {
  const listeners = new Map(), releases = [];
  const win={
    addEventListener(type, callback, options) {
      assert.deepEqual(options, {capture:true, passive:true});
      listeners.set(type, callback);
    }
  };
  load().listenForReleases(win, (...args) => releases.push(args));
  const fire = (type, fields) => listeners.get(type)?.({type,...fields});
  for (const type of ['mouseover','pointermove','mousemove','focus','input','click'])
    fire(type,{isTrusted:true});
  fire('keyup', {isTrusted:false});
  fire('mouseup', {isTrusted:false});
  fire('pointerup', {isTrusted:false, pointerType:'mouse'});
  fire('keyup', {isTrusted:true, repeat:true});
  fire('wheel', {isTrusted:false, deltaY:-120});
  fire('wheel', {isTrusted:true, deltaX:120, deltaY:0});
  fire('wheel', {isTrusted:true, deltaY:2, momentum:true});
  fire('keyup', {isTrusted:true, key:'a'});
  fire('mouseup', {isTrusted:true, button:0});
  fire('keydown', {isTrusted:true, key:'a'});
  fire('blur', {isTrusted:true, target:win});
  fire('keyup', {isTrusted:true, key:'a'});
  assert.equal(releases.length, 0);
  fire('keydown', {isTrusted:true, key:'a'});
  fire('keyup', {isTrusted:true, key:'a'});
  fire('pointerdown', {isTrusted:true, pointerType:'mouse', button:0});
  fire('mousedown', {isTrusted:true, button:0});
  fire('pointerup', {isTrusted:true, pointerType:'mouse', button:0, timeStamp:10});
  fire('mouseup', {isTrusted:true, button:0, timeStamp:12});
  fire('pointerdown', {isTrusted:true, pointerType:'mouse', button:0});
  fire('pointercancel', {isTrusted:true, pointerType:'mouse'});
  fire('pointerup', {isTrusted:true, pointerType:'mouse', button:0, timeStamp:18});
  fire('mousedown', {isTrusted:true, button:2});
  fire('mouseup', {isTrusted:true, button:2, timeStamp:22});
  fire('wheel', {isTrusted:true, deltaY:-120});
  fire('wheel', {isTrusted:true, deltaY:0.25});
  assert.deepEqual(releases, [[false], [false], [false], [true], [true]]);
});

test('only a drag starting on a tree surface hides highlights; mouse-up ends it before refreshing', () => {
  const handlers = new Map(), sent = [];
  const win = {addEventListener(type, callback) {
    if (!handlers.has(type)) handlers.set(type, []);
    handlers.get(type).push(callback);
  }};
  const tree = {closest: selector => selector.includes('tree-input-surface') && tree};
  const panel = {closest: () => null};
  const fire = (type, fields = {}) => {
    const event = {type, isTrusted:true, pointerType:'mouse', pointerId:3, button:0,
      buttons:1, clientX:10, clientY:15, target:tree, ...fields};
    for (const handler of handlers.get(type) || []) handler(event);
  };
  load().listenForTreeDrags(win, active => sent.push(active ? 'hide' : 'end'));
  load().listenForReleases(win, () => sent.push('release'));
  fire('pointerdown', {target:panel});
  fire('pointermove', {clientX:40});
  fire('pointerdown');
  fire('pointermove');
  fire('pointermove', {clientX:40, isTrusted:false});
  assert.deepEqual(sent, []);
  fire('pointermove', {clientX:40});
  fire('pointermove', {clientX:50});
  fire('blur', {isTrusted:false});
  assert.deepEqual(sent, ['hide']);
  fire('pointerup', {buttons:0, timeStamp:20});
  fire('mouseup', {buttons:0, timeStamp:20});
  assert.deepEqual(sent, ['hide','end','release']);
  fire('pointerdown');
  fire('pointermove', {clientY:20});
  fire('pointercancel');
  assert.deepEqual(sent.slice(3), ['hide','end']);
});

test('planner chrome reports trusted entry anywhere along the four game edges', () => {
  const listeners = {};
  const win = {innerWidth:1600, innerHeight:900, addEventListener(type, cb) { listeners[type]=cb; }};
  let open=false, entries=0;
  load().listenForPanEdges(win, () => open, () => { entries++; });
  const move=(clientX,clientY,fields={})=>listeners.pointermove(
    {clientX,clientY,isTrusted:true,pointerType:'mouse',...fields});
  move(0,450);
  open=true;
  move(9,450); move(800,9); move(1590,450); move(800,890);
  move(1600,450); move(-1,450); move(800,900); move(800,-1);
  move(0,450,{isTrusted:false}); move(800,0,{pointerType:'touch'});
  assert.equal(entries,0);
  for (const [x,y] of [[8,450],[800,8],[1591,450],[800,891],[0,0],[1599,0],[0,899],[1599,899]]) {
    move(x,y); move(x,y); move(800,450);
  }
  assert.equal(entries,8);
  // Sliding along an edge or around a corner is still the same visit.
  move(0,450); move(0,899); move(800,899);
  assert.equal(entries,9);
  listeners.pointerout({isTrusted:true,pointerType:'mouse',relatedTarget:null});
  move(1599,450);
  assert.equal(entries,10);
});

test('only valid saved highlight colors override their individual defaults', () => {
  const {readHighlightColors} = load();
  const defaults = {missing:'#00e5ff', incorrect:'#ff3545', completed:'#68b8c4', search:'#ff6767'};
  for (const raw of [null, '', 'null', '{', '[]', 'x'.repeat(4096)]) {
    assert.deepEqual(readHighlightColors(raw), defaults);
  }
  assert.deepEqual(readHighlightColors(JSON.stringify({
    missing:'#123ABC', incorrect:'#abc', completed:'red', search:'#123456', extra:'#ffffff'
  })), {...defaults, missing:'#123abc', search:'#123456'});
});

test('ascendancy reference accepts only bounded normalized guide geometry', () => {
  const {normalizeAscendancyGuide}=load();
  const guide={
    name:'Fixture ascendancy',
    nodes:[
      {x:.2,y:.3,name:'Start',selected:false,start:true,notable:false},
      {x:.8,y:.7,name:'Planned notable',selected:true,start:false,notable:true}
    ],
    paths:[{points:[[.2,.3],[.8,.7]],selected:true}]
  };
  assert.deepEqual(normalizeAscendancyGuide(guide),guide);
  assert.equal(normalizeAscendancyGuide(null),null);
  for(const invalid of [
    {...guide,name:''},
    {...guide,nodes:[{...guide.nodes[0],x:Infinity}]},
    {...guide,nodes:[{...guide.nodes[0],y:-.01}]},
    {...guide,nodes:Array(65).fill(guide.nodes[0])},
    {...guide,paths:[{points:[[.2,.3],[2,.7]],selected:true}]},
    {...guide,paths:[{points:[[.2,.3]],selected:true}]},
    {...guide,nodes:[{...guide.nodes[0],selected:'yes'}]}
  ]) assert.equal(normalizeAscendancyGuide(invalid),null);
});

// This synthetic fixture follows the observed Solved Exile local-build,
// model, and display records. The opaque strings stand in for calculation
// state; they are deliberately not passed through the native interface.
function fixture() {
  const values = {
    active_build: {
      id: 'b_test', name: 'Fixture build', scope: 'local',
      sourceValue: 'code:synthetic-fingerprint', libraryCode: 'SEB1:fixture'
    },
    builds_v1: [{id: 'b_test', code: 'SEB1:fixture', name: 'Fixture build',
      savedAt: 5, createdAt: 1, summary: {ascendancy: 'Gemling Legionnaire', level: 74}}],
    model_v1: {
      v: 1, game: 'poe2', identity: 'model-identity',
      savedSource: 'code:synthetic-fingerprint', token: 'model-state-A',
      item_view: 'item-state-A', saved: true, savedClean: true
    },
    display_v1: {
      v: 1, token: 'model-state-A', item_view: 'item-state-A',
      shown: {outputs: {reply: 'outputs'}, view: {
        reply: 'view', game: 2, class: 9, ascend: 3, level: 74,
        tree_version: 5, nodes: [19, 11, 42], node_modes: [[19, 0, 3], [11, 1, 0], [42, 2, 1]]
      }}
    }
  };
  return {
    values,
    storage: {getItem(key) {
      if (!key.startsWith(KEY)) throw Error('Unexpected storage access');
      const value = values[key.slice(KEY.length)];
      return value === undefined ? null : JSON.stringify(value);
    }},
    ui: {name: 'Fixture build', ascendancy: 'Gemling Legionnaire', loading: false}
  };
}

test('older Author loadouts require a unique newer counterpart in the same verified tree', () => {
  const {readSelection}=load(), f=fixture();
  const view=f.values.display_v1.shown.view;
  const specs=[[1,'Author — Early mapping'],[2,'Author — Endgame'],[3,'early mapping'],
    [4,'Endgame'],[7,'Author — Unique'],[8,'Author — Newer'],[9,'Newer']];
  f.values.model_v1.meta={meta:{specs}};
  Object.assign(view,{specs:7,spec_ids:[3,2,1,4,7,8,9],spec_tree_versions:[100,100,5,100,5,100,5]});
  const hidden=()=>{
    const guide={};
    const build=readSelection(f.storage,f.ui,null,'/poe2',null,guide);
    assert.ok(!JSON.stringify(build).includes('Author'));
    return [...(guide.olderLoadouts || [])];
  };
  assert.deepEqual(hidden(),[['Author — Early mapping','early mapping']]);
  for(const invalid of [0,undefined,'5',101,100]){
    view.spec_tree_versions[2]=invalid;
    assert.deepEqual(hidden(),[]);
  }
  view.spec_tree_versions[2]=5;
  specs[4][1]='Early mapping';
  assert.deepEqual(hidden(),[]);
  specs[4][1]='Author — Unique';
  view.spec_ids.pop();
  assert.deepEqual(hidden(),[]);
  view.spec_ids.push(9);
  f.values.display_v1.token='stale';
  assert.deepEqual(hidden(),[]);
});

test('the injected script does not touch the wrong origin or embedded frames', () => {
  // Observe actual script behavior; wrong-origin execution must never even
  // read browser storage or install an IPC/control interface.
  const source = fs.readFileSync(bridgePath, 'utf8');
  for (const {origin, framed} of [
    {origin: 'http://app.solvedexile.com', framed: false},
    {origin: 'https://app.solvedexile.com.attacker.test', framed: false},
    {origin: 'https://app.solvedexile.com', framed: true}
  ]) {
    const window = {location: {origin, pathname: '/poe2'}};
    window.top = framed ? {} : window;
    Object.defineProperty(window, 'localStorage', {get() {
      throw Error('Unexpected access to storage in ineligible page');
    }});
    Object.defineProperty(window, 'document', {get() {
      throw Error('Unexpected DOM access in ineligible page');
    }});
    vm.runInNewContext(source, {window});
    assert.equal(window.__overexile, undefined);
  }
});

const socket=(name,level=1,id=name)=>({id,name,level});
const link=(name,supports=[],level=1)=>({...socket(name,level),supports:supports.map(s=>socket(s))});
test('missing gems reserves each correct link before moving a spare or proposing a cut',()=>{
  const {compare}=require('../assets/missing-gems.js');
  const guide={groups:[link('Spark',['Tempo','Pierce']),link('Arc',['Tempo']),link('Frost Bomb',['Pierce'])]};
  const owned={groups:[link('Arc',['Tempo']),link('Spark'),link('Nova',['Pierce'])]};
  const result=compare(guide,owned);
  assert.equal(result.count,4);
  assert.deepEqual(result.groups,[
    {skill:'Spark',changes:[{kind:'support',name:'Tempo'},{kind:'move',name:'Pierce',from:'Nova'}]},
    {skill:'Frost Bomb',changes:[{kind:'skill',name:'Frost Bomb'},{kind:'support',name:'Pierce'}]},
  ]);
  assert.equal(compare(guide,guide).count,0);
  assert.equal(compare(guide,owned).count,4,'a comparison must not consume the saved sockets');
});

test('missing gems keeps duplicate skill groups separate and checks only known base levels',()=>{
  const {compare}=require('../assets/missing-gems.js');
  const guide={groups:[link('Spark',['Tempo'],9),link('Spark',['Pierce'],5)]};
  const owned={groups:[link('Spark',['Pierce'],8),link('Spark',['Tempo'],8)]};
  const result=compare(guide,owned);
  assert.equal(result.count,1);
  assert.deepEqual(result.groups,[{skill:'Spark',changes:[{kind:'level',name:'Spark',current:8,target:9}]}]);
  owned.groups[1].level=null;
  assert.equal(compare(guide,owned).count,0);
  assert.equal(compare(guide,owned).partial,true);
  assert.equal(compare(null,owned),null);
  assert.equal(compare(guide,null),null);
  assert.equal(compare(guide,{groups:[]}),null,'an empty cached refresh cannot prove every gem is missing');
  assert.equal(compare(guide,{groups:[{}]}),null,'ignore malformed cached comparisons');
});

test('repeated skills keep the maximum number of useful links and sufficient levels',()=>{
  const {compare}=require('../assets/missing-gems.js');
  const guide={groups:[link('Spark',['Tempo','Pierce']),link('Spark',['Tempo'])]};
  const owned={groups:[link('Spark',['Tempo']),link('Spark',['Pierce'])]};
  assert.deepEqual(compare(guide,owned).groups,[{skill:'Spark',changes:[{kind:'support',name:'Tempo'}]}]);
  assert.equal(compare({groups:[link('Arc',[],6),link('Arc',[],10)]},
    {groups:[link('Arc',[],9),link('Arc',[],13)]}).count,0);
});

test('meta skills retain their socketed spells without changing native Gemcutting',()=>{
  const {readSelection,nativeGemCatalogue}=load(), {compare}=require('../assets/missing-gems.js');
  const catalogue=nativeGemCatalogue({game:'poe2',native:{spaces:{'import/selector':['',
    'Metadata/Items/Gems/SkillGemCastOnCritical','Metadata/Items/Gems/SkillGemSpark']}},
    gems:[{id:206,gameId:1,skillId:'MetaCastOnCritPlayer',label:'Cast on Critical',support:false,tags:{meta:true}},
      {id:1011,gameId:2,skillId:'Spark',label:'Spark',support:false}]});
  const f=fixture(), guide={};
  Object.assign(f.values.display_v1.shown.view,{groups:[[1,0,2]],gems:[[206,2,0,1],[1011,1,0,1]]});
  const build=readSelection(f.storage,f.ui,null,'/poe2',catalogue,guide);
  assert.deepEqual(build.skills,[{id:'Metadata/Items/Gems/SkillGemSpark'}]);
  const owned={groups:[{...socket('Cast on Critical',2,'MetaCastOnCritPlayer'),supports:[]}]};
  assert.deepEqual(compare(guide.gems,owned).groups,[{skill:'Cast on Critical',changes:[{kind:'linkedSkill',name:'Spark'}]}]);
  owned.groups[0].supports.push(socket('Spark'));
  assert.equal(compare(guide.gems,owned).count,0);
});

test('character snapshots retain only gem identities, links and confirmed levels',async()=>{
  const skills=[{typeLine:'Lightning Arrow',ilvl:81,privateField:'secret',
    properties:[{type:5,name:'Level',values:[['9 (Max)',0]]}],socketedItems:[{typeLine:'Multishot I'}]}];
  const groups=[{enabled:true,index:1,gems:[
    {name:'Lightning Arrow',skill_id:'LightningArrowPlayer',level:9,evaluated_level:15},
    {name:'Multishot I',skill_id:'SupportMultishotPlayer',level:1}]}];
  const calculator={run:(_signal,task)=>task(async op=>op==='importCharacter'?{view:{groups}}:{xml:'<PathOfBuilding2></PathOfBuilding2>'})};
  const read=async skills=>(await characters.snapshot(globalThis,calculator,{name:'Fixture',account:'A'},{skills,level:80},new AbortController().signal)).gems;
  assert.deepEqual((await read(skills)).groups,[{...socket('Lightning Arrow',9,'LightningArrowPlayer'),
    supports:[socket('Multishot I',null,'SupportMultishotPlayer')]}]);
  delete skills[0].properties;
  assert.equal((await read(skills)).groups[0].level,null,'a planner default or item level is not a gem level');
  assert.equal(await read(undefined),null);
  assert.equal(await read(Array(257).fill(skills[0])),null);
});

test('the tracker uses the verified active skill set without changing the native filter',()=>{
  const {readSelection,nativeGemCatalogue}=load();
  const names=['Spark','Pierce','Nova'],ids=['SkillGemSpark','SupportGemPierce','SkillGemNova'];
  const catalogue=nativeGemCatalogue({game:'poe2',native:{spaces:{'import/selector':['',...ids.map(id=>'Metadata/Items/Gems/'+id)]}},
    gems:names.map((label,i)=>({id:i+1,gameId:i+1,skillId:label,label,support:i===1}))});
  const f=fixture(), view=f.values.display_v1.shown.view;
  Object.assign(view,{active_skill_set:1,groups:[[1,0,2],[0,2,1]],gems:[[1,9,0,1],[2,1,0,0],[3,7,0,1]]});
  const read=()=>{const guide={};const build=readSelection(f.storage,f.ui,null,'/poe2',catalogue,guide);return {build,guide};};
  assert.deepEqual(read().guide.gems.groups,[link('Spark',[],9)]);
  assert.equal(read().build.skills.length,2);
  assert.equal(read().build.gems,undefined);
  Object.assign(view,{active_skill_set:2,groups:[[1,2,1]]});
  assert.deepEqual(read().guide.gems.groups,[link('Nova',[],7)]);
  // A bow's basic attack and Dodge Roll are granted groups. The latter
  // even shares its numeric index with a support in the gem catalogue.
  view.groups.push([33,3,1,3400],[33,4,1,0],[2,5,1]);
  view.gems.push([999,1,0,1],[2,1,0,9],[1,1,0,1]);
  assert.deepEqual(read().guide.gems,{groups:[link('Nova',[],7)],partial:false});
  view.groups=[[1,0,2]];view.gems[1]=[9999,1,0,1];
  assert.equal(read().guide.gems.partial,true);
  f.values.display_v1.token='pending';
  assert.equal(read().guide.gems,undefined);
});

test('character support aliases match even when the worker omits a socket',()=>{
  const {character,compare}=require('../assets/missing-gems.js');
  const skills=[{baseType:'Skill Gem',typeLine:'Spark',socketedItems:[{typeLine:'Scattershot'}]}];
  const owned=character(skills,[{gems:[{skill_id:'SparkPlayer',name:'Spark'}]}]);
  const plan={groups:[{...socket('Spark',1,'SparkPlayer'),supports:[socket('Multishot I',1,'SupportMultishotPlayer')]}]};
  assert.equal(compare(plan,owned).count,0);
});

test('numeric tiers in former character support names resolve like the guide importer',()=>{
  const {character,compare}=require('../assets/missing-gems.js');
  const skills=[{typeLine:'Entangle',socketedItems:[{typeLine:'Accelerated  Growth 2 Support'}]}];
  const owned=character(skills,[{gems:[{skill_id:'Entangle',name:'Entangle'}]}]);
  const renamed=socket('Malignant Growth',1,'SupportExplosiveGrowthPlayerTwo');
  assert.equal(compare({groups:[{...link('Entangle'),supports:[renamed]}]},owned).count,0);
});

test('spells moving into or out of a meta skill are already owned and can only be used once',()=>{
  const {compare}=require('../assets/missing-gems.js');
  const cast=link('Cast on Critical'), spark=link('Spark');
  const linked={...cast,supports:[{...socket('Spark'),linkedSkill:true}]};
  const separate={groups:[cast,spark]}, together={groups:[linked]};
  assert.deepEqual(compare(together,separate).groups,[{skill:cast.name,changes:[{name:'Spark',kind:'link'}]}]);
  assert.deepEqual(compare(separate,together).groups,[{skill:'Spark',changes:[{name:'Spark',kind:'move',from:cast.name}]}]);
  assert.deepEqual(compare({groups:[linked,spark]},separate).groups,
    [{skill:cast.name,changes:[{name:'Spark',kind:'linkedSkill'}]}]);
  assert.equal(compare({groups:[linked,linked]},separate).groups.flatMap(g=>g.changes).filter(c=>c.kind==='link').length,1);
});

test('linked spell levels break ties between duplicate meta skills and duplicate links',()=>{
  const {compare}=require('../assets/missing-gems.js');
  const cast=(...levels)=>({...link('Cast on Critical'),supports:levels.map(n=>({...socket('Spark',n),linkedSkill:true}))});
  assert.equal(compare({groups:[cast(5),cast(10)]},{groups:[cast(10),cast(5)]}).count,0);
  assert.equal(compare({groups:[cast(5,10)]},{groups:[cast(10,5)]}).count,0);
});

test('saved Act 5&6 guide resolves renamed supports after granted groups move', () => {
  const {readSelection,nativeGemCatalogue}=load();
  const aliases=['Malignant Growth','Pure Brutality'].map(name=>
    require('../assets/poe2-support-aliases.json').find(gem=>gem.name===name));
  const dir='Metadata/Items/Gems/', entangle=dir+'SkillGemEntangle', bone=dir+'SkillGemBoneProjectile';
  const selectors=['',entangle,bone,...aliases.map(a=>a.gemId)];
  const catalogue=nativeGemCatalogue({game:'poe2',native:{spaces:{'import/selector':selectors}},gems:[
    {id:10,gameId:1,support:false,skillId:'Entangle',label:'Entangle'},{id:11,gameId:2,support:false,skillId:'Bone',label:'Bone'},
    ...aliases.map((a,i)=>({id:i+20,gameId:i+3,skillId:a.skillId,support:true,label:a.name}))]});
  const f=fixture(),view=f.values.display_v1.shown.view, result={};
  f.values.model_v1.meta={meta:{skill_sets:[[1,'Earlier'],[6,'Act 5&6']],_poe2:{skills:[
    [[0,0],'label',{label:33}],[[0,0,1],'nameSpec',{text:'Brutality III'}],
    [[1,0],'label',{label:33}],[[1,0,1],'nameSpec',{text:'Accelerated  Growth 2 Support'}],
    [[1,6],'label',{label:39}],[[1,6,1],'nameSpec',{text:'Brutality III'}]]}}};
  const unresolved=selector=>Object.assign([0],{11:selector});
  Object.assign(view,{active_skill_set:6,groups:[[1,0,2,0,0,1,1,33],[1,2,2,0,0,1,1,39]],gems:[[10],unresolved(6173),[11],unresolved(5932)]});
  const select=()=>readSelection(f.storage,f.ui,null,'/poe2',catalogue,result);
  assert.deepEqual(select().skills,[{id:entangle,support_skills:[aliases[0].gemId]},{id:bone,support_skills:[aliases[1].gemId]}]);
  assert.deepEqual([...result.renamed.values()].map(g=>[g.group,g.slot,g.label]),[[0,1,'Malignant Growth'],[1,1,'Pure Brutality']]);
  assert.equal(result.gems.groups[0].supports[0].id,aliases[0].skillId);
  const {compare}=require('../assets/missing-gems.js');
  assert.equal(compare(result.gems,{groups:result.gems.groups.map((g,i)=>({...g,
    supports:[socket(aliases[i].formerNames[0],1,aliases[i].skillId)]}))}).count,0);
  view.gems[1]=[21];
  assert.deepEqual(select().skills[0].support_skills,[aliases[1].gemId],'keep an edited socket');
  view.gems[1]=[0];
  assert.deepEqual(select().skills[0],{id:entangle},'keep a cleared socket empty');
  view.active_skill_set=1;
  assert.deepEqual(select().skills[1],{id:bone},'a different stage cannot fill a missing support');
});

test('the active skill set exports native gem IDs and their linked supports without changing its passives', () => {
  const {readSelection, nativeGemCatalogue} = load();
  const dir='Metadata/Items/Gems/', entangle='Metadata/Items/Gem/SkillGemEntangle';
  const rapid=dir+'SupportGemArcaneTempo', spark=dir+'SkillGemSpark';
  const selectors=['',entangle,rapid,spark,dir+'SkillGemCastOnCritical',dir+'SkillGemPlayerDefaultBow'];
  const gems=selectors.slice(1).map((_,i)=>({id:i+11,gameId:i+1,support:i===1,tags:i===3?{meta:true}:{}}));
  const catalogue=nativeGemCatalogue({game:'poe2',gems,native:{spaces:{'import/selector':selectors}}});
  const f=fixture(), view=f.values.display_v1.shown.view;
  view.groups=[[1,0,3],[1,3,2],[1,5,1],[1,6,1],[1,7,1]];
  view.gems=[[11],[12],[12],[11],[999],[14],[15],[12]];
  const selected=()=>readSelection(f.storage,f.ui,null,'/poe2',catalogue);
  const first=selected();
  assert.deepEqual(first.skills,[{id:entangle,support_skills:[rapid]}]);
  view.groups=[[1,0,1]];view.gems=[[13]];
  assert.deepEqual(selected().skills,[{id:spark}]);
  assert.deepEqual(selected().nodes,first.nodes);
  delete f.values.active_build;
  delete f.values.model_v1.savedSource;
  view.nodes=[]; view.node_modes=[]; view.points_used=0; view.main_group=1;
  Object.assign(f.ui,{draft:true,pointsUsed:0,level:view.level,skillGroup:1});
  assert.deepEqual(selected().skills,[{id:spark}], 'a verified skill-only draft can guide Gemcutting');
  view.groups=[[1,6,2]];
  assert.equal(selected(),null);
  f.values.display_v1.token='another-calculation';
  view.groups=[[1,0,1]];
  assert.equal(selected(),null);
});

test('native gem resolution uses the current public display file and retries from its descriptor on a cold start', async () => {
  const {loadNativeGemCatalogue}=load();
  const origin='https://app.solvedexile.com', hash='a'.repeat(64);
  const filename='poe2-display.'+hash+'.json', pin='0123456789';
  const manifestUrl=origin+'/data/poe2/e4-display.json', assetUrl=origin+'/e4/'+pin+'/'+filename;
  const id='Metadata/Items/Gems/SkillGemSpark';
  const display={game:'poe2',pin,gems:[{id:42,gameId:1,support:false}],native:{spaces:{'import/selector':['',id]}}};
  const manifest={game:'poe2',pin,filename,sha256:hash};
  const recent=[],requests=[];
  const browser={performance:{getEntriesByType:()=>recent},fetch:async (url,opts)=>{
    requests.push(url);
    assert.equal(opts.credentials,'omit');
    return new Response(JSON.stringify(url===manifestUrl?manifest:display));
  }};
  recent.push({name:'https://elsewhere.example/e4/'+pin+'/'+filename});
  assert.equal((await loadNativeGemCatalogue(browser)).get(42).id,id);
  assert.deepEqual(requests,[manifestUrl,assetUrl]);
  recent.push({name:assetUrl}); requests.length=0;
  assert.equal((await loadNativeGemCatalogue(browser)).get(42).id,id);
  assert.deepEqual(requests,[assetUrl]);
  display.pin='different';
  await assert.rejects(loadNativeGemCatalogue(browser),/Unrecognized/);
  recent.length=0; manifest.filename='../another-file.json';
  await assert.rejects(loadNativeGemCatalogue(browser),/descriptor/);
});

test('selected build snapshot uses the linked calculation and weapon-set assignment, not attribute choice', () => {
  const {readSelection} = load();
  const f = fixture();
  assert.deepEqual(readSelection(f.storage, f.ui), {
    game: 'poe2', id: 'b_test', name: 'Fixture build', tree_version: 5,
    nodes: [11, 19, 42],
    weapon_sets: [{id: 11, set: 1}, {id: 42, set: 2}],
    ascendancy: 'Gemling Legionnaire', search_ids: [], selected_ids: []
  });
});

test('unchanged storage is decoded once while edits and visible build switches are checked immediately', () => {
  const f = fixture();
  let parses = 0;
  const context = {module: {exports: {}}, JSON: {
    parse(text) { parses++; return JSON.parse(text); },
    stringify: JSON.stringify
  }};
  vm.runInNewContext(fs.readFileSync(bridgePath, 'utf8'), context);
  const read = () => context.module.exports.readSelection(f.storage, f.ui);
  const initial = read();
  assert.deepEqual(Array.from(initial.nodes), [11, 19, 42]);
  assert.equal(parses, 4);
  initial.nodes.length = 0;
  assert.deepEqual(Array.from(read().nodes), [11, 19, 42]);
  assert.equal(parses, 4);
  f.ui.name = 'Next build';
  assert.equal(read(), null);
  assert.equal(parses, 4);
  f.ui.name = 'Fixture build';
  f.values.display_v1.shown.view.nodes.push(72);
  assert.deepEqual(Array.from(read().nodes), [11, 19, 42, 72]);
  assert.equal(parses, 5);
  f.values.builds_v1[0].code = 'SEB1:replaced';
  assert.equal(read(), null);
  assert.equal(parses, 6);
});

test('a cross-game navigation returns to the host planner before the other document mounts', () => {
  const source = fs.readFileSync(bridgePath, 'utf8');
  const origin = 'https://app.solvedexile.com';
  for (const [game,path,home] of [['poe1','/poe2/ptr','/poe1'],['poe2','/poe1','/poe2/ptr']]) {
    const redirects = [], reads = [];
    const window = {__overexileGame:game, __overexilePlannerUrl:origin+home,
      location:{origin,pathname:path,replace:dest=>redirects.push(dest)},
      document:{readyState:'loading',addEventListener(){}},
      localStorage:{getItem:key=>{reads.push(key);return null;}}};
    window.top=window;
    vm.runInNewContext(source,{window});
    assert.deepEqual(redirects,[home]);
    assert.deepEqual(reads,[]);
  }
});

test('pending selection never exports the old calculation', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.active_build = {...f.values.active_build, id: 'b_new',
    name: 'New build', sourceValue: 'code:next', libraryCode: 'SEB1:next'};
  f.values.builds_v1.push({id: 'b_new', name: 'New build', code: 'SEB1:next'});
  f.ui.name = 'New build';
  assert.equal(readSelection(f.storage, f.ui), null);
  f.values.model_v1.savedSource = 'code:next';
  f.values.model_v1.token = 'state-B';
  assert.equal(readSelection(f.storage, f.ui), null); // old display remains
  f.values.display_v1.token = 'state-B';
  f.values.display_v1.shown.view.nodes = [88];
  f.values.display_v1.shown.view.node_modes = [];
  assert.deepEqual(readSelection(f.storage, f.ui).nodes, [88]);
});

test('linked dirty build keeps its identity when the live title changes', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.active_build.autoNamed = true;
  // The site retains a saved calculation object as the baseline of a
  // dirty edit. Its generated title can now describe the current skill
  // rather than the saved library title.
  f.values.model_v1.saved = {token:'model-state-A', item_view:'item-state-A'};
  f.values.model_v1.token = 'model-state-edited';
  f.values.display_v1.token = 'model-state-edited';
  f.values.display_v1.shown.view.nodes = [11, 19, 42, 88];
  f.values.display_v1.shown.view.main_group = 6;
  f.ui.name = 'Spark Gemling Legionnaire';
  f.ui.skillGroup = 6;
  const selected = readSelection(f.storage, f.ui);
  assert.equal(selected.id, 'b_test');
  assert.equal(selected.name, 'Spark Gemling Legionnaire');
  assert.deepEqual(selected.nodes, [11,19,42,88]);
  f.ui.skillGroup = 2;
  assert.equal(readSelection(f.storage, f.ui), null);
  f.ui.skillGroup = 6;

  // Dirty title tolerance must not bypass the calculation or library
  // identity checks on a pending build change.
  f.values.model_v1.savedSource = 'code:another-build';
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('a guide saved in the SEJ1 format stays active only while its library identity matches', () => {
  const {readSelection} = load();
  const f = fixture();
  const code = 'SEJ1:H4sIAAAAAAAAA81VUW_b';
  f.values.active_build.libraryCode = code;
  f.values.builds_v1[0].code = code;
  assert.equal(readSelection(f.storage, f.ui)?.id, 'b_test');
  f.values.builds_v1[0].code = 'SEJ1:other';
  assert.equal(readSelection(f.storage, f.ui), null);
  f.values.builds_v1 = undefined; // The saved row lives in IndexedDB.
  assert.equal(readSelection(f.storage, f.ui)?.id, 'b_test');
  f.values.active_build.libraryCode = 'SEJ1:';
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('the currently linked guide survives sign-in removing its local library row', () => {
  const {readSelection} = load();
  for (const library of [[], undefined, [{id:'another_build',code:'SEB1:other'}]]) {
    const f = fixture();
    const before = readSelection(f.storage, f.ui);
    f.values.builds_v1 = library;
    assert.deepEqual(readSelection(f.storage, f.ui), before);
  }
});

test('a cloud selection uses its own linked calculation, not the local library', () => {
  const {readSelection} = load();
  const f = fixture();
  const before = readSelection(f.storage, f.ui);
  f.values.active_build.scope = 'cloud';
  // A local record with the same ID belongs to a different library.
  f.values.builds_v1[0].code = 'SEB1:local';
  assert.deepEqual(readSelection(f.storage, f.ui), before);
});

// A cloud save keeps its source linkage but does not store libraryCode.
function cloudFixture() {
  const f = fixture();
  f.values.active_build = {
    id:'b_test', name:'Fixture build', scope:'cloud',
    sourceValue:'code:cloud-fixture', cloudUpdatedAt:5, autoNamed:true
  };
  f.values.model_v1.savedSource = 'code:cloud-fixture';
  Object.assign(f.values.display_v1.shown.view, {points_used:3, main_group:6});
  Object.assign(f.ui, {pointsUsed:3, level:74, skillGroup:6});
  return f;
}

function telosFixture() {
  const f = cloudFixture();
  const {model_v1:model, display_v1:display} = f.values;
  model.token = display.token = 'telos:fixture.0.poe2_identity';
  model.pair = {buildId:'fixture-release'};
  display.engine = 'poe2|poe2|fixture-release';
  delete model.item_view;
  delete display.item_view;
  delete display.shown.view.reply;
  display.shown.view.tree_version = 100;
  return f;
}

const compressedRecord = value => 'z1:' + require('node:zlib').deflateSync(JSON.stringify(value)).toString('base64url');

async function waitForSelection(read) {
  const deadline = Date.now() + 1500;
  let build;
  while (!(build = read()) && Date.now() < deadline)
    await new Promise(resolve => setTimeout(resolve, 5));
  assert.ok(build, 'the current calculation should yield a verified selection');
  return build;
}

test('compressed Solved Exile calculations supply the passive overlay and native skill guide', async () => {
  const {readSelection} = load();
  const f = telosFixture();
  const {model_v1:model, display_v1:display} = f.values;
  const skill = 'Metadata/Items/Gems/SkillGemSpark';
  const catalogue = new Map([[11,{id:skill,support:false}]]);
  Object.assign(display.shown.view,{groups:[[1,0,1]],gems:[[11]]});
  model.savedSource = f.values.active_build.sourceValue = 'code:étape-二';
  const records = new Map([[KEY+'model_v1',compressedRecord(model)],[KEY+'display_v1',compressedRecord(display)]]);
  const store = {getItem:key=>records.get(key) ?? f.storage.getItem(key)};
  const read = () => readSelection(store,f.ui,null,'/poe2',catalogue);
  const build = await waitForSelection(read);
  assert.deepEqual(build.nodes,[11,19,42]);
  assert.deepEqual(build.weapon_sets,[{id:11,set:1},{id:42,set:2}]);
  assert.deepEqual(build.skills,[{id:skill}]);
  assert.equal(build.tree_version,100);
  f.ui.pointsUsed++;
  assert.equal(read(),null,'cached records still require live UI agreement');
});

test('a compressed tab change never reuses a previous or global guide', async () => {
  const {readSelection} = load();
  const f = telosFixture(), global = telosFixture();
  const {model_v1:model,display_v1:display} = f.values;
  const records = new Map([[KEY+'model_v1',compressedRecord(model)]]);
  const tab = {getItem:key=>records.get(key) ?? f.storage.getItem(key)};
  const read = () => readSelection(global.storage,f.ui,tab);
  assert.deepEqual((await waitForSelection(read)).nodes,[11,19,42]);
  display.shown.view.nodes = [77];
  records.set(KEY+'display_v1',compressedRecord(display));
  assert.equal(read(),null,'wait for the new display');
  display.shown.view.nodes = [88];
  records.set(KEY+'display_v1',compressedRecord(display));
  assert.deepEqual((await waitForSelection(read)).nodes,[88]);
  records.set(KEY+'model_v1','z1:not-valid!');
  assert.equal(read(),null);
  records.set(KEY+'model_v1',compressedRecord({...model,token:'telos:stale'}));
  records.set(KEY+'display_v1',compressedRecord({...display,token:'telos:other'}));
  assert.equal(read(),null);
  records.set(KEY+'model_v1',compressedRecord({...model,token:'telos:other'}));
  assert.deepEqual((await waitForSelection(read)).nodes,[88]);
});

test('the current PoE2 Telos calculation exports planned passives, weapon sets and socketed gems', () => {
  const {readSelection} = load();
  const f = telosFixture();
  const {model_v1:model, display_v1:display} = f.values;
  const view = display.shown.view;
  const skill = 'Metadata/Items/Gems/SkillGemSpark', support = 'Metadata/Items/Gems/SupportGemArcaneTempo';
  const catalogue = new Map([[11,{id:skill,support:false}], [12,{id:support,support:true}]]);
  Object.assign(view,{groups:[[1,0,2]],gems:[[11],[12]]});
  const read = () => readSelection(f.storage,f.ui,null,'/poe2',catalogue);
  assert.deepEqual(read(), {
    game:'poe2', id:'b_test', name:'Fixture build', tree_version:100, nodes:[11,19,42],
    weapon_sets:[{id:11,set:1},{id:42,set:2}], skills:[{id:skill,support_skills:[support]}],
    ascendancy:'Gemling Legionnaire', search_ids:[], selected_ids:[]
  });
  model.saved = {token:model.token};
  model.savedClean = false;
  model.token = 'telos:fixture.1.poe2_identity';
  f.ui.name = 'Edited skill';
  assert.equal(read(),null, 'wait for the display to catch up after the edit');
  display.token = model.token;
  view.nodes.push(88);
  assert.deepEqual(read()?.nodes,[11,19,42,88]);
});

test('an incomplete, stale or unrecognized calculation cannot replace the current PoE2 plan', () => {
  for (const [name, change] of [
    ['old calculation without an item view', (m,d) => { m.token=d.token='old-model'; d.shown.view.reply='view'; }],
    ['old calculation without its reply tag', (m,d) => { m.token=d.token='old-model'; m.item_view=d.item_view='items'; }],
    ['different item view', (m,d) => { d.item_view='previous'; }],
    ['different inactive trees', (m,d) => { m.inactive='new'; d.inactive='old'; }],
    ['different engine release', (m,d) => { d.engine='poe2|poe2|old-release'; }],
    ['different reply type', (m,d) => { d.shown.view.reply='error'; }],
    ['missing calculation outputs', (m,d) => { delete d.shown.outputs; }]
  ]) {
    const f=telosFixture();
    change(f.values.model_v1, f.values.display_v1);
    assert.equal(load().readSelection(f.storage, f.ui),null,name);
  }
});

test('a saved cloud selection without a local library code exports its linked guide', () => {
  const {readSelection} = load();
  const f = cloudFixture();
  assert.deepEqual(readSelection(f.storage, f.ui), {
    game:'poe2', id:'b_test', name:'Fixture build', tree_version:5,
    nodes:[11,19,42], weapon_sets:[{id:11,set:1},{id:42,set:2}],
    ascendancy:'Gemling Legionnaire', search_ids:[], selected_ids:[]
  });
});

test('a dirty cloud selection without a library code still requires its current source and visible skill', () => {
  const {readSelection} = load();
  const f = cloudFixture();
  f.values.model_v1.saved = {token:'model-state-A', item_view:'item-state-A'};
  f.values.model_v1.savedClean = false;
  f.values.model_v1.token = 'edited-state';
  f.values.display_v1.token = 'edited-state';
  f.values.display_v1.shown.view.nodes.push(88);
  f.values.display_v1.shown.view.points_used = 4;
  f.ui.name = 'Renamed from current skill';
  f.ui.pointsUsed = 4;
  const selected = readSelection(f.storage, f.ui);
  assert.equal(selected?.id, 'b_test');
  assert.equal(selected.name, 'Renamed from current skill');
  assert.deepEqual(selected.nodes, [11,19,42,88]);
  f.ui.skillGroup = 2;
  assert.equal(readSelection(f.storage, f.ui), null);
  delete f.ui.skillGroup;
  assert.equal(readSelection(f.storage, f.ui), null);
  f.ui.skillGroup = 6;
  f.values.model_v1.savedSource = 'code:another-build';
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('optional cloud library codes do not authorize malformed or stale selections', () => {
  const {readSelection} = load();
  for (const [name, corrupt] of [
    ['local scope', f => f.values.active_build.scope = 'local'],
    ['unknown scope', f => f.values.active_build.scope = 'unknown'],
    ['invalid ID', f => f.values.active_build.id = 'bad id'],
    ['missing source', f => delete f.values.active_build.sourceValue],
    ['non-string source', f => f.values.active_build.sourceValue = {}],
    ['present null library code', f => f.values.active_build.libraryCode = null],
    ['present non-string library code', f => f.values.active_build.libraryCode = {}],
    ['present wrong library code', f => f.values.active_build.libraryCode = 'malformed'],
    ['different source', f => f.values.model_v1.savedSource = 'code:another'],
    ['non-string model source', f => f.values.model_v1.savedSource = {}],
    ['stale calculation', f => f.values.display_v1.token = 'stale'],
    ['stale item view', f => f.values.display_v1.item_view = 'stale'],
    ['clean title switch', f => f.ui.name = 'Pending clean build switch'],
    ['missing visible title', f => delete f.ui.name],
    ['missing saved title', f => delete f.values.active_build.name],
    ['different points', f => f.ui.pointsUsed = 4],
    ['different level', f => f.ui.level = 73],
    ['different skill', f => f.ui.skillGroup = 2],
    ['loading', f => f.ui.loading = true]
  ]) {
    const f = cloudFixture();
    corrupt(f);
    assert.equal(readSelection(f.storage, f.ui), null, name);
  }
});

test('a linked dirty guide still follows edits after sign-in migrates the library', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.builds_v1 = [];
  f.values.model_v1.saved = {token:'model-state-A', item_view:'item-state-A'};
  f.values.model_v1.token = 'edited-state';
  f.values.display_v1.token = 'edited-state';
  f.values.display_v1.shown.view.main_group = 6;
  f.values.display_v1.shown.view.nodes.push(88);
  f.ui.name = 'Renamed from current skill';
  f.ui.skillGroup = 6;
  const selected = readSelection(f.storage, f.ui);
  assert.equal(selected.id, 'b_test');
  assert.equal(selected.name, f.ui.name);
  assert.deepEqual(selected.nodes, [11,19,42,88]);
  f.ui.skillGroup = 2;
  assert.equal(readSelection(f.storage, f.ui), null);
  delete f.ui.skillGroup;
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('missing local rows do not allow stale, unrelated or unverified build calculations', () => {
  const {readSelection} = load();
  for (const corrupt of [
    f => f.values.active_build.scope = 'unknown',
    f => delete f.values.active_build.libraryCode,
    f => f.values.model_v1.savedSource = 'code:another',
    f => f.values.display_v1.token = 'stale',
    f => f.values.display_v1.item_view = 'stale',
    f => f.ui.name = 'Pending clean build switch',
    f => { delete f.ui.name; delete f.values.active_build.name; },
    f => f.ui.loading = true
  ]) {
    const f = fixture();
    f.values.builds_v1 = [];
    corrupt(f);
    assert.equal(readSelection(f.storage, f.ui), null);
  }
});

test('an unreadable library cannot be mistaken for an absent, migrated library', () => {
  const {readSelection} = load();
  for (const raw of ['null', '{broken', '', 'x'.repeat(2*1024*1024+1), undefined]) {
    const f=fixture();
    const storage={getItem(key) {
      if (key!==KEY+'builds_v1') return f.storage.getItem(key);
      if (raw===undefined) throw Error('Storage unavailable');
      return raw;
    }};
    assert.equal(readSelection(storage, f.ui), null);
  }
});

test('the imported active ID paired with a default draft cannot become a guide', () => {
  const {readSelection} = load();
  const f = fixture();
  // Observed in an isolated profile immediately after first-run import.
  delete f.values.model_v1.savedSource;
  f.values.display_v1.shown.view.nodes = [];
  f.ui.name = 'Default character';
  assert.equal(readSelection(f.storage, f.ui), null);
});

// These are the live fields seen after importing a nonempty PoB code in
// an isolated Solved Exile planner (no save/library row is necessary).
function unsavedImport() {
  const f = fixture();
  delete f.values.active_build;
  delete f.values.model_v1.savedSource;
  f.values.model_v1.savedClean = false;
  Object.assign(f.values.display_v1.shown.view, {
    nodes: [11,19,42], points_used: 3, main_group: 6, level: 69
  });
  Object.assign(f.ui, {name:'Imported build',draft:true,pointsUsed:3,level:69,skillGroup:6});
  return f;
}

test('a current nonempty unsaved import projects without saving a library build', () => {
  const {readSelection} = load();
  const f=unsavedImport();
  const guide=readSelection(f.storage,f.ui);
  assert.equal(guide.id,'overexile-current-draft');
  assert.equal(guide.name,'Imported build');
  assert.deepEqual(guide.nodes,[11,19,42]);
  assert.deepEqual(Object.keys(guide).sort(), [
    'ascendancy','game','id','name','nodes','search_ids','selected_ids','tree_version','weapon_sets'
  ]);
  // A fresh edited draft reports savedClean=true; it is still the
  // real nonempty current plan when its visible calculation agrees.
  f.values.model_v1.savedClean=true;
  assert.deepEqual(readSelection(f.storage,f.ui),guide);
});

test('a proven new unnamed draft is not blocked by an older retained active record', () => {
  const {readSelection} = load();
  const old=fixture(),f=unsavedImport();
  f.values.active_build=old.values.active_build;
  const guide=readSelection(f.storage,f.ui);
  assert.equal(guide.id,'overexile-current-draft');
  assert.deepEqual(guide.nodes,[11,19,42]);
  f.ui.draft=false;
  assert.equal(readSelection(f.storage,f.ui),null);
});

test('unlinked drafts require all live calculation evidence, not merely a coherent stored pair', () => {
  const {readSelection} = load();
  for (const corrupt of [
    f=>{f.ui.pointsUsed=2;}, f=>{delete f.ui.pointsUsed;},
    f=>{f.ui.level=70;}, f=>{delete f.ui.level;},
    f=>{f.ui.skillGroup=5;}, f=>{delete f.ui.skillGroup;},
    f=>{f.ui.name='';}, f=>{f.ui.loading=true;},
    f=>{f.values.display_v1.shown.view.nodes=[];},
    f=>{f.values.display_v1.token='stale';},
    f=>{f.values.display_v1.item_view='stale';},
    f=>{f.values.model_v1.savedSource='code:old';f.values.active_build=fixture().values.active_build;},
    f=>{f.values.active_build={};}
  ]) {
    const f=unsavedImport();corrupt(f);
    assert.equal(readSelection(f.storage,f.ui),null);
  }
});

// A plan loaded from an external build source can retain its savedSource
// without an active saved-library selection, even after an edit.
function sourceBackedPlan() {
  const f=unsavedImport();
  delete f.values.builds_v1;
  Object.assign(f.values.model_v1,{
    savedSource:'code:external-fixture',saved:true,savedClean:false
  });
  Object.assign(f.ui,{name:'Current external plan',draft:false});
  return f;
}

test('a coherent source-backed plan without a library selection exports the verified current nodes', () => {
  const {readSelection}=load();
  const f=sourceBackedPlan();
  const guide=readSelection(f.storage,f.ui);
  assert.deepEqual(guide,{
    game:'poe2',id:'overexile-current-draft',name:'Current external plan',tree_version:5,
    nodes:[11,19,42],weapon_sets:[{id:11,set:1},{id:42,set:2}],
    ascendancy:'Gemling Legionnaire',search_ids:[],selected_ids:[]
  });
  // An older persisted saved build must not override a current tab plan.
  assert.deepEqual(readSelection(fixture().storage,f.ui,f.storage),guide);
});

test('source-backed plans without library identity still require complete current view evidence', () => {
  const {readSelection}=load();
  for (const corrupt of [
    f=>{f.ui.pointsUsed=2;},f=>{delete f.ui.pointsUsed;},
    f=>{f.ui.level=70;},f=>{delete f.ui.level;},
    f=>{f.ui.skillGroup=5;},f=>{delete f.ui.skillGroup;},
    f=>{f.ui.name='';},f=>{f.ui.loading=true;},
    f=>{f.values.display_v1.token='stale';},
    f=>{f.values.display_v1.item_view='stale';},
    f=>{f.values.display_v1.shown.view.nodes=[];},
    f=>{f.values.model_v1.savedSource={};}
  ]) {
    const f=sourceBackedPlan();corrupt(f);
    assert.equal(readSelection(f.storage,f.ui),null);
  }
});

test('a saved local PoB export retains its exact linked guide after library migration', () => {
  const {readSelection}=load();
  const f=fixture();
  // A real planner can load a compressed PoB code from its device
  // library. A migrated library no longer exposes rows in localStorage.
  // This small synthetic compressed XML is not a user's build.
  const code='eJyzCUgsyfBPcyrNzEnJzEu3swkpSk21swkuSE1WyMtPSS22VTI01DG01DExUtK3s9GHSOuj6QIAM40Wvw==';
  f.values.active_build.libraryCode=code;
  f.values.active_build.sourceValue='code:9a421a146aefdf7a';
  f.values.model_v1.savedSource='code:9a421a146aefdf7a';
  f.values.builds_v1[0].code=code;
  const expected={
    game:'poe2',id:'b_test',name:'Fixture build',tree_version:5,
    nodes:[11,19,42],weapon_sets:[{id:11,set:1},{id:42,set:2}],
    ascendancy:'Gemling Legionnaire',search_ids:[],selected_ids:[]
  };
  assert.deepEqual(readSelection(f.storage,f.ui),expected);
  f.values.builds_v1[0].code='SEB1:other';
  assert.equal(readSelection(f.storage,f.ui),null);
  delete f.values.builds_v1;
  assert.deepEqual(readSelection(f.storage,f.ui),expected);
  f.values.active_build.libraryCode='malformed';
  assert.equal(readSelection(f.storage,f.ui),null);
});

function firstLocalSaveFixture() {
  const f=unsavedImport();
  Object.assign(f.values.model_v1,{savedSource:'code:597ebbc0bf0afade',saved:true,savedClean:true});
  f.values.active_build={scope:'local',id:'b_first_save',name:'Saved fixture',sourceValue:'code:597ebbc0bf0afade'};
  f.values.builds_v1=[{id:'b_first_save',name:'Saved fixture',code:'SEB1:fixture-new'}];
  Object.assign(f.ui,{name:'Saved fixture',draft:false});
  return f;
}

test('a first local save can publish its active source before its library code', () => {
  const {readSelection}=load();
  // The current save flow writes the active pointer before attaching its
  // libraryCode. The local library may also have migrated to IndexedDB.
  for (const migrated of [false,true]) {
    const f=firstLocalSaveFixture();
    if(migrated)delete f.values.builds_v1;
    const expected={
      game:'poe2',id:'b_first_save',name:'Saved fixture',tree_version:5,
      nodes:[11,19,42],weapon_sets:[{id:11,set:1},{id:42,set:2}],
      ascendancy:'Gemling Legionnaire',search_ids:[],selected_ids:[]
    };
    assert.deepEqual(readSelection(f.storage,f.ui),expected);
    f.values.active_build.libraryCode='SEB1:fixture-new';
    assert.deepEqual(readSelection(f.storage,f.ui),expected);
  }
});

function importOverFixture(f, rows, preserveActive=true) {
  const data=new Map(Object.entries(f.values).map(([key,value])=>[KEY+key,JSON.stringify(value)]));
  const localStorage={
    getItem:key=>data.get(key)??null,
    setItem:(key,value)=>data.set(key,String(value)),
    removeItem:key=>data.delete(key)
  };
  const location={origin:'https://app.solvedexile.com',pathname:'/poe2'};
  const window={location,localStorage};
  window.top=window;
  const source=['browser-import/device-library.js','assets/import-builds.js']
    .map(file=>fs.readFileSync(path.join(__dirname,'..',file),'utf8')).join('\n');
  const importBuilds=vm.runInNewContext(source+'\nimportPlannerBuilds',{window,location,localStorage,TextEncoder});
  importBuilds({game:'poe2',force:true,preserveActive,run:'first-save'},{
    [KEY+'builds_v1']:JSON.stringify(rows)
  });
  assert.equal(window.__overexileImportError,'');
  return localStorage;
}

test('browser import preserves the first local save and its selection before libraryCode arrives', () => {
  const {readSelection}=load();
  const f=firstLocalSaveFixture();
  const [current]=f.values.builds_v1;
  current.savedAt=1;
  const before=readSelection(f.storage,f.ui);
  assert.equal(before?.id,'b_first_save');
  const added={id:'b_added',name:'Other build',code:'SEB1:added',savedAt:99};
  const storage=importOverFixture(f,[{...current,code:'SEB1:other',savedAt:99},added]);
  assert.deepEqual(JSON.parse(storage.getItem(KEY+'builds_v1')),[current,added]);
  assert.equal(storage.getItem(KEY+'active_build'),f.storage.getItem(KEY+'active_build'));
  assert.deepEqual(readSelection(storage,f.ui),before);
});

test('browser import still merges newer rows when the first save is not the retained local build', () => {
  for (const [change,preserve] of [
    [{scope:'cloud'},true],
    [{sourceValue:'code:0000000000000000'},true],
    [{},false]
  ]) {
    const f=firstLocalSaveFixture();
    Object.assign(f.values.active_build,change);
    const newer={...f.values.builds_v1[0],code:'SEB1:other',savedAt:99};
    const storage=importOverFixture(f,[newer],preserve);
    assert.deepEqual(JSON.parse(storage.getItem(KEY+'builds_v1')),[newer]);
  }
});

test('an incomplete local save pointer cannot authorize another calculation or library row', () => {
  const {readSelection}=load();
  for(const corrupt of [
    f=>{delete f.ui.pointsUsed;},
    f=>{f.ui.level=70;},
    f=>{f.ui.name='Different named build';},
    f=>{f.values.model_v1.savedSource='code:other';},
    f=>{f.values.display_v1.token='stale';},
    f=>{f.values.display_v1.item_view='stale';},
    f=>{f.values.builds_v1[0].code='SEB1:other';},
    f=>{f.values.builds_v1.push({...f.values.builds_v1[0]});},
    f=>{f.values.active_build.libraryCode=null;},
    f=>{f.values.active_build.libraryCode='SEB1:other';}
  ]) {
    const f=firstLocalSaveFixture();corrupt(f);
    assert.equal(readSelection(f.storage,f.ui),null);
  }
});

function savedBaselineFixture(scope) {
  const f=unsavedImport();
  // Saving while later edits are pending can retain the source-less
  // baseline's build: identity rather than a code: identity. The
  // current model/display pair still contains the later planned nodes.
  f.values.model_v1.saved={
    token:'baseline-state',item_view:'baseline-items',inactive:'inactive-fixture',
    meta:{prefix:'fixture',meta:{labels:['Fixture'],specs:[{nodes:[11,19]}]}}
  };
  f.values.model_v1.savedClean=true;
  f.values.active_build={
    scope,id:'b_saved_during_edits',name:'Saved during edits',
    sourceValue:'build:da7bd49ee4ad47f8283215ba'
  };
  delete f.values.builds_v1;
  Object.assign(f.ui,{name:'Saved during edits',draft:false});
  return f;
}

test('local and cloud saves retain a verified current edit linked to the saved baseline', () => {
  const {readSelection}=load();
  for(const scope of ['local','cloud']) {
    const f=savedBaselineFixture(scope);
    const before=readSelection(f.storage,f.ui);
    assert.equal(before?.id,'b_saved_during_edits');
    assert.deepEqual(before.nodes,[11,19,42]);
    if(scope==='local')f.values.active_build.libraryCode='SEB1:fixture-new';
    assert.deepEqual(readSelection(f.storage,f.ui),before);
  }
});

test('a local save racing later edits can precede library-code attachment', () => {
  const {readSelection}=load();
  const f=savedBaselineFixture('local');
  // A build: identity describes the saved baseline, not the new export
  // in the local library. The row code cannot share that fingerprint.
  f.values.builds_v1=[{id:'b_saved_during_edits',name:'Saved during edits',code:'SEB1:new-export'}];
  assert.deepEqual(readSelection(f.storage,f.ui)?.nodes,[11,19,42]);
  f.values.builds_v1[0].name='Unrelated row';
  assert.equal(readSelection(f.storage,f.ui),null);
  f.values.builds_v1[0].name='Saved during edits';
  f.values.model_v1.saved.token='different-baseline';
  assert.equal(readSelection(f.storage,f.ui),null);
});

test('browser import preserves the named local baseline while later edits are pending', () => {
  const {readSelection}=load();
  const f=savedBaselineFixture('local');
  const {id,name}=f.values.active_build;
  const current={id,name,code:'SEB1:new-export',savedAt:1};
  f.values.builds_v1=[current];
  const before=readSelection(f.storage,f.ui);
  assert.equal(before?.id,id);
  const storage=importOverFixture(f,[{...current,name:'Another build',code:'SEB1:other',savedAt:99}]);
  assert.deepEqual(JSON.parse(storage.getItem(KEY+'builds_v1')),[current]);
  assert.deepEqual(readSelection(storage,f.ui),before);
});

test('a source-less current saved baseline requires its exact identity and all visible counters', () => {
  const {readSelection}=load();
  const f=savedBaselineFixture('cloud');
  const m=f.values.model_v1;
  m.saved=true;
  m.meta={prefix:'fixture',meta:{labels:['Fixture'],specs:[{nodes:[11,19]}]}};
  f.values.active_build.sourceValue='build:d9ab0e90811c9dc5283215ba';
  assert.deepEqual(readSelection(f.storage,f.ui)?.nodes,[11,19,42]);
  for(const corrupt of [
    f=>{f.values.active_build.sourceValue='build:da7bd49ee4ad47f8283215bb';},
    f=>{f.values.model_v1.saved.token='wrong-baseline';},
    f=>{f.values.model_v1.saved.inactive='wrong-state';},
    f=>{f.values.model_v1.saved.meta.meta.labels=['Different'];},
    f=>{f.values.model_v1.savedSource='code:another-build';},
    f=>{f.values.model_v1.savedSource=null;},
    f=>{f.values.model_v1.savedSource='';},
    f=>{f.values.model_v1.saved=null;},
    f=>{f.values.display_v1.token='stale';},
    f=>{f.values.display_v1.item_view='stale';},
    f=>{delete f.ui.skillGroup;},
    f=>{f.ui.pointsUsed=2;},
    f=>{f.ui.loading=true;}
  ]) {
    const other=savedBaselineFixture('cloud');corrupt(other);
    assert.equal(readSelection(other.storage,other.ui),null);
  }
});

test('a clean auto-named save may have a different generated live title', () => {
  const {readSelection}=load();
  for(const scope of ['cloud','local']) {
    const f=cloudFixture();
    f.values.active_build.scope=scope;
    if(scope==='local')f.values.active_build.libraryCode='SEB1:fixture';
    Object.assign(f.ui,{name:'Generated current skill name',draft:true,savedIndicator:true});
    assert.equal(readSelection(f.storage,f.ui)?.name,'Generated current skill name');
    // An unnamed title alone could instead be the next draft whose
    // visible counters happen to coincide with the old calculation.
    f.ui.savedIndicator=false;
    assert.equal(readSelection(f.storage,f.ui),null);
    f.ui.savedIndicator=true;
    f.ui.draft=false;
    assert.equal(readSelection(f.storage,f.ui),null);
    f.ui.draft=true;delete f.ui.pointsUsed;
    assert.equal(readSelection(f.storage,f.ui),null);
    f.ui.pointsUsed=3;f.values.active_build.autoNamed=false;
    assert.equal(readSelection(f.storage,f.ui),null);
  }
});

test('Gemcutting keeps Unearth from the active cloud build while the matching Tree HUD is parked', () => {
  const {readSelection, nativeGemCatalogue} = load();
  const f = cloudFixture(), view = f.values.display_v1.shown.view;
  const id = 'Metadata/Items/Gem/SkillGemUnearth';
  const catalogue = nativeGemCatalogue({game:'poe2', gems:[{id:1125, gameId:1, support:false,skillId:'UnearthPlayer'}],
    native:{spaces:{'import/selector':['',id]}}});
  Object.assign(view, {active_spec:1, specs:3, active_skill_set:3, main_group:1, groups:[[1,0,1]], gems:[[1125]]});
  Object.assign(f.ui, {name:'Generated current skill name',draft:true,savedIndicator:true,
    skillGroup:1,pointsUsed:undefined,parkedTree:{index:1,count:3,points:3}});
  const current = () => readSelection(f.storage, f.ui, null, '/poe2', catalogue);
  assert.deepEqual(current()?.skills, [{id}]);
  f.ui.parkedTree.points = 2;
  assert.equal(current(), null);
  f.ui.parkedTree.points = 3;
  view.active_spec = 0;
  assert.equal(current(), null);
  view.active_spec = 1;
  delete f.ui.parkedTree;
  Object.assign(f.ui, {offTreeMainSkill:'UnearthPlayer',skillSetTitle:'ACT 2'});
  f.values.model_v1.meta = {meta:{skill_sets:[[1,'Guide'],[2,'ACT 1'],[3,'ACT 2']]}};
  assert.deepEqual(current()?.skills, [{id}], 'cold start directly into Gemcutting');
  f.ui.offTreeMainSkill='EntanglePlayer';
  assert.equal(current(), null);
  f.ui.offTreeMainSkill='UnearthPlayer';
  f.ui.skillSetTitle='ACT 1';
  assert.equal(current(), null);
  f.ui.skillSetTitle='ACT 2';
  f.values.model_v1.savedSource = 'code:another-build';
  assert.equal(current(), null);
});

test('an unlinked source-backed plan must not bypass a mismatched or invalid active selection', () => {
  const {readSelection}=load();
  const old=fixture(),f=sourceBackedPlan();
  f.values.active_build=old.values.active_build;
  f.values.builds_v1=old.values.builds_v1;
  assert.equal(readSelection(f.storage,f.ui),null);
  // Even an unnamed live title is not proof of a different saved source.
  f.ui.draft=true;
  assert.equal(readSelection(f.storage,f.ui),null);
  f.values.active_build={};
  assert.equal(readSelection(f.storage,f.ui),null);
});

test('coherent but older saved model must not project against another live point count', () => {
  const {readSelection} = load();
  const f=fixture();
  Object.assign(f.values.display_v1.shown.view,{points_used:100,main_group:6,level:69});
  Object.assign(f.ui,{pointsUsed:52,level:69,skillGroup:6});
  assert.equal(readSelection(f.storage,f.ui),null);
});

test('a current tab calculation takes precedence over a persisted old local model', () => {
  const {readSelection} = load();
  const old=fixture(),current=unsavedImport();
  assert.equal(readSelection(old.storage,current.ui,current.storage).id,'overexile-current-draft');
  // A partial tab transition must not fall back to the old global
  // model, even when it happens to share the visible title.
  delete current.values.display_v1;
  assert.equal(readSelection(old.storage,old.ui,current.storage),null);
  // Legacy profiles without tab-local calculation state still work.
  assert.deepEqual(readSelection(old.storage,old.ui,{getItem:()=>null}),
                   readSelection(old.storage,old.ui));
});

function realmStorage(live,ptr) {
  return {getItem(key) {
    const prefix=key.startsWith(KEY+'ptr_')?KEY+'ptr_':KEY;
    if (!key.startsWith(prefix)) throw Error('Unexpected storage access');
    const values=prefix===KEY?live:ptr;
    const value=values?.[key.slice(prefix.length)];
    return value===undefined?null:JSON.stringify(value);
  }};
}

function multigameStorage(entries) {
  const stored = new Map();
  for (const [prefix, values] of entries)
    for (const [key, value] of Object.entries(values))
      stored.set(prefix + key, JSON.stringify(value));
  return {getItem: key => stored.get(key) ?? null};
}

test('PoE1 uses its own current calculation and same-ID library row', () => {
  const {readSelection} = load();
  const two = fixture(), one = fixture();
  one.values.model_v1.game = 'poe1';
  one.values.model_v1.savedSource = one.values.active_build.sourceValue = 'code:poe1';
  one.values.active_build.libraryCode = one.values.builds_v1[0].code = 'SEB1:poe1';
  // The PoE1 engine omits view.game and node_modes, and calls 3.30 tree version 330.
  one.values.display_v1.shown.view = {reply:'view', tree_version:330, nodes:[5296, 1234], ascend:0};
  const local = multigameStorage([[KEY, two.values], ['solved_exile_', one.values]]);
  const tab = multigameStorage([['solved_exile_', {active_build:one.values.active_build,
    model_v1:one.values.model_v1, display_v1:one.values.display_v1}]]);
  assert.deepEqual(readSelection(local, one.ui, tab, '/poe1'), {
    game:'poe1', id:'b_test', name:'Fixture build', tree_version:330, nodes:[1234, 5296],
    weapon_sets:[], search_ids:[], selected_ids:[]
  });
  assert.deepEqual(readSelection(local, two.ui, tab, '/poe2').nodes, [11, 19, 42]);
  assert.deepEqual(readSelection(local, {...one.ui, game:'poe1'}, tab, '/').nodes, [1234, 5296]);
  assert.equal(readSelection(local, two.ui, null, '/'), null);
  assert.equal(readSelection(multigameStorage([[KEY, two.values]]), two.ui, null, '/poe1'), null);
  assert.equal(readSelection(local, two.ui, null, '/poe10'), null);
  assert.equal(readSelection(local, two.ui, null, '/account'), null);
  assert.equal(readSelection(local, one.ui, null, '/poe1/ptr'), null);
  const mismatch = {...one.values, model_v1:two.values.model_v1};
  assert.equal(readSelection(multigameStorage([['solved_exile_', mismatch]]), one.ui, null, '/poe1'), null);
  one.values.display_v1.shown.view.game = 2;
  assert.equal(readSelection(multigameStorage([['solved_exile_', one.values]]), one.ui, null, '/poe1'), null);
});

test('a PoE1 device save links its compressed active source to the verified model fingerprint', () => {
  const {readSelection}=load(), one=fixture();
  const code='eJyzCUgsyfBPcyrNzEnJzEu3swkpSk21swkuSE1WyMtPSS22VTI01DG01DExUtK3s9GHSOuj6QIAM40Wvw==';
  // A device save stores the full PoB as both active fields while the model
  // stores its fingerprint. The library itself may have moved to IndexedDB.
  one.values.active_build.sourceValue=one.values.active_build.libraryCode=code;
  one.values.model_v1.game='poe1';
  one.values.model_v1.savedSource='code:9a421a146aefdf7a';
  one.values.display_v1.shown.view={reply:'view',tree_version:330,nodes:[1234],ascend:0};
  delete one.values.builds_v1;
  const selected=()=>readSelection(multigameStorage([['solved_exile_',one.values]]),one.ui,null,'/poe1');
  assert.deepEqual(selected()?.nodes,[1234]);
  // A classic XML import can be converted when opening the device row.
  // The selection still names the exact imported source fingerprint.
  one.values.active_build.libraryCode='SEB1:classic-row';
  assert.deepEqual(selected()?.nodes,[1234]);
  one.values.active_build.libraryCode=code;
  one.values.active_build.sourceValue=code+'x';
  assert.equal(selected(),null);
  one.values.active_build.sourceValue=code;
  one.values.model_v1.savedSource='code:unrelated';
  assert.equal(selected(),null);
});

test('PTR uses only its current realm model and display, not the older Live build', () => {
  const {readSelection}=load();
  const live=fixture(),ptr=unsavedImport();
  Object.assign(live.values.display_v1.shown.view,{
    points_used:100,main_group:6,level:69,nodes:Array.from({length:109},(_,i)=>i+1)
  });
  Object.assign(ptr.values.display_v1.shown.view,{
    points_used:52,main_group:3,level:69,nodes:Array.from({length:56},(_,i)=>200+i)
  });
  // Current PTR views can contain combined weapon-set mode 3 alongside
  // shared/attribute-choice rows. None of these nodes may disappear.
  ptr.values.display_v1.shown.view.node_modes=Array.from({length:24},(_,i)=>[200+i,i<17?0:3,i%3]);
  Object.assign(ptr.ui,{name:'Current PTR draft',pointsUsed:52,skillGroup:3,level:69});
  const store=realmStorage(live.values,ptr.values);
  const tab=realmStorage(null,ptr.values);
  const guide=readSelection(store,ptr.ui,tab,'/poe2/ptr');
  assert.equal(guide.id,'overexile-current-draft');
  assert.equal(guide.nodes.length,56);
  assert.deepEqual(guide.weapon_sets,[]);
  assert.equal(guide.tree_version,5);
  assert.equal(readSelection(store,ptr.ui,tab,'/poe2'),null);
  assert.equal(readSelection(realmStorage(live.values,null),live.ui,null,'/poe2/ptr'),null);
  assert.equal(readSelection(store,live.ui,null,'/poe2').nodes.length,109);
});

test('saved PTR selection checks the PTR library rather than a same-ID Live row', () => {
  const {readSelection}=load();
  const live=fixture(),ptr=fixture();
  ptr.values.active_build.sourceValue='code:ptr';
  ptr.values.active_build.libraryCode='SEB1:ptr';
  ptr.values.model_v1.savedSource='code:ptr';
  ptr.values.builds_v1[0].code='SEB1:ptr';
  ptr.values.display_v1.shown.view.nodes=[88];
  ptr.values.display_v1.shown.view.node_modes=[];
  const local=realmStorage(live.values,ptr.values);
  const tab=realmStorage(null,{
    active_build:ptr.values.active_build,model_v1:ptr.values.model_v1,display_v1:ptr.values.display_v1
  });
  assert.deepEqual(readSelection(local,ptr.ui,tab,'/poe2/ptr').nodes,[88]);
  ptr.values.builds_v1[0].code='SEB1:unrelated';
  assert.equal(readSelection(local,ptr.ui,tab,'/poe2/ptr'),null);
});

test('no snapshot is sent when the item/calculation pair, library identity or game is incompatible', () => {
  const {readSelection} = load();
  for (const corrupt of [
    f => f.values.display_v1.item_view = 'stale-items',
    f => f.values.builds_v1[0].code = 'SEB1:different',
    f => f.values.builds_v1.push({...f.values.builds_v1[0]}),
    f => f.values.builds_v1 = {},
    f => f.values.display_v1.shown.view.game = 1,
    f => f.values.display_v1.shown.view.tree_version = 0,
    f => f.values.display_v1.shown.view.nodes = [1, 'bad'],
    f => f.ui.name = 'A different current build',
    f => f.ui.loading = true
  ]) {
    const f = fixture();
    corrupt(f);
    assert.equal(readSelection(f.storage, f.ui), null);
  }
});

test('only valid planned node IDs and bounded explicitly exposed highlights reach IPC', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.display_v1.shown.view.nodes.push(19);
  f.values.display_v1.shown.view.node_modes.push([900, 1, 3]);
  f.values.display_v1.shown.view.node_modes.push([19, 0, 1]);
  f.ui.searchIds = [51, 51, -1, NaN, '12'];
  f.ui.selectedIds = [19, 0, 4294967296];
  const selection = readSelection(f.storage, f.ui);
  assert.deepEqual(selection.nodes, [11, 19, 42]);
  assert.deepEqual(selection.weapon_sets, [{id: 11, set: 1}, {id: 42, set: 2}]);
  assert.deepEqual(selection.search_ids, [51]);
  assert.deepEqual(selection.selected_ids, [19]);
  assert.deepEqual(Object.keys(selection).sort(),
    ['ascendancy','game','id','name','nodes','search_ids','selected_ids','tree_version','weapon_sets']);
  assert.equal(readSelection({getItem: () => '{malformed'},{name:'Fixture build'}), null);
  assert.equal(readSelection({getItem: () => 'x'.repeat(2 * 1024 * 1024 + 1)},{}), null);
});

test('a three-set planner distinguishes exclusive set III from combined mode', () => {
  const {readSelection}=load();
  const f=fixture(),view=f.values.display_v1.shown.view;
  Object.assign(view,{tree_version:100,weapon_set_count:3});
  view.node_modes.push([19,3,0]);
  assert.deepEqual(readSelection(f.storage,f.ui).weapon_sets,[{id:11,set:1},{id:19,set:3},{id:42,set:2}]);
  view.weapon_set_count=2;
  assert.deepEqual(readSelection(f.storage,f.ui).weapon_sets,[{id:11,set:1},{id:42,set:2}]);
});

test('combined weapon-set mode keeps planned nodes without an exclusive native assignment', () => {
  const {readSelection}=load();
  const f=fixture(),view=f.values.display_v1.shown.view;
  view.nodes.push(88);
  view.node_modes.push([88,3,0],[88,3,1],[88,0,3]);
  const guide=readSelection(f.storage,f.ui);
  assert.deepEqual(guide.nodes,[11,19,42,88]);
  assert.deepEqual(guide.weapon_sets,[{id:11,set:1},{id:42,set:2}]);
  view.node_modes.push([88,2,0]);
  assert.equal(readSelection(f.storage,f.ui),null); // conflicting nonzero modes
  view.node_modes.pop();
  view.node_modes.push([88,4,0]);
  assert.equal(readSelection(f.storage,f.ui),null); // unknown mode
});

test('an implausibly large plan fails closed rather than overrunning the native IPC budget', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.display_v1.shown.view.nodes = Array.from({length: 4097}, (_, i) => i + 1);
  f.values.display_v1.shown.view.node_modes = [];
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('logical regions are clipped to viewport edges and reject empty or non-finite bounds', () => {
  const {clipRect} = load();
  assert.deepEqual(clipRect({x: -8, y: 10.2, width: 108, height: 100.1}, [100,100]),
    {x: 0, y: 10, width: 100, height: 90});
  assert.equal(clipRect({x: 105, y: 0, width: 20, height: 30}, [100,100]), null);
  assert.equal(clipRect({x: 0, y:0, width:NaN,height:10}, [100,100]), null);
});

test('markers contain only bounded paint data and invalid coordinates are discarded', () => {
  const {normalizeMarkers} = load();
  assert.deepEqual(normalizeMarkers([
    {x: 20, y: 30, r: 7, color: '#aabbcc', label: 'Node', payload: 'discard'},
    {x: NaN, y: 8, r: 5, color: '#aabbcc'},
    {x: 9, y: 8, r: -1, color: '#aabbcc'},
    {x: 9, y: 8, r: 6, color: 'url(https://other.test/x)'},
    {x: 10001, y: 8, r: 5, color: '#aabbcc'}
  ], [100,100]), [
    {x:20, y:30, r:7, color:'#aabbcc', label:'Node'}
  ]);
});

test('planning hit targets are validated and the nearest unambiguous node wins', () => {
  const {normalizePlanTargets, nearestPlanTarget} = load();
  const targets = normalizePlanTargets([
    {id: 12, x: 220, y: 210, r: 12, extra: 'ignore'},
    {id: 13, x: 240, y: 210, r: 12},
    {id: 14, x: 20, y: 20, r: 12}, // outside stage
    {id: 15, x: 250, y: 210, r: -3},
    {id: 0, x: 260, y: 210, r: 8}
  ], {x: 100, y: 100, width: 250, height: 250});
  assert.deepEqual(targets, [
    {id: 12, x: 220, y: 210, r: 12},
    {id: 13, x: 240, y: 210, r: 12}
  ]);
  assert.equal(nearestPlanTarget(targets, 225, 210)?.id, 12);
  assert.equal(nearestPlanTarget(targets, 230, 210), null); // overlapping tie
  assert.equal(nearestPlanTarget(targets, 280, 210), null);
});

test('planning center is covered except for actual website control rectangles', () => {
  const {subtractRects} = load();
  const pieces = subtractRects({x:100,y:100,width:300,height:300},[
    {x:110,y:110,width:70,height:40},
    {x:230,y:120,width:90,height:80}
  ]);
  const covers=(x,y)=>pieces.filter(r=>x>=r.x&&x<r.x+r.width&&y>=r.y&&y<r.y+r.height).length;
  assert.equal(covers(200,300),1);
  assert.equal(covers(120,130),0);
  assert.equal(covers(280,150),0);
  assert.equal(covers(100,100),1);
  assert.equal(pieces.reduce((sum,r)=>sum+r.width*r.height,0),90000-2800-7200);
});

test('node power extraction preserves actual colored pixels and labeled rings but discards grayscale tree art', () => {
  const {extractNodePowerPixels} = load();
  const width=80,height=64,pixels=new Uint8ClampedArray(width*height*4);
  const put=(x,y,rgba)=>pixels.set(rgba,(y*width+x)*4);
  const at=(data,x,y)=>[...data.slice((y*width+x)*4,(y*width+x)*4+4)];
  for(let y=5;y<58;y++)for(let x=5;x<75;x++)put(x,y,[60,60,60,110]);
  put(12,12,[238,54,30,198]); // real colored power dot
  for(let y=10;y<=16;y++)for(let x=35;x<=40;x++)put(x,y,[51,255,119,255]); // green label
  put(37,27,[243,244,238,255]); // associated white ring pixel
  put(36,27,[125,125,125,160]); // its actual antialias edge
  put(70,50,[245,245,245,255]); // unrelated bright grayscale art
  const out=extractNodePowerPixels(pixels,width,height,1,1);
  assert.deepEqual(at(out,12,12),[238,54,30,198]);
  assert.deepEqual(at(out,37,12),[51,255,119,255]);
  assert.deepEqual(at(out,37,27),[243,244,238,255]);
  assert.deepEqual(at(out,36,27),[125,125,125,160]);
  assert.deepEqual(at(out,70,50),[0,0,0,0]);
  assert.deepEqual(at(out,20,20),[0,0,0,0]);

  // A normal colored tree is not a valid Node power layer.
  for(let y=5;y<58;y++)for(let x=5;x<75;x++)put(x,y,[120,70,200,255]);
  assert.equal(extractNodePowerPixels(pixels,width,height,1,1),null);
});

function guideCheckFixture() {
  const {createGuideChecks,guideKey} = require('../assets/guide-tracking.js');
  const values = new Map(), messages = [];
  const clock = {now:1600000000000};
  const win = {
    localStorage: {get length(){return values.size;}, key:i=>[...values.keys()][i],
      getItem:k=>values.get(k)??null, setItem:(k,v)=>values.set(k,v), removeItem:k=>values.delete(k)},
    crypto:require('node:crypto').webcrypto, Date:{now:()=>clock.now}, addEventListener(){},
    setTimeout:(fn,ms)=>{if(ms!==90000) clock.next={fn,ms}; return 1;}, clearTimeout(){}
  };
  const checks=createGuideChecks(win, msg=>{messages.push(msg);return true;},()=>{});
  return {checks,guideKey,messages,clock};
}

test('only a supported guide URL alone on the first Notes line controls tracking', () => {
  const {guideNoteUrl, readGuideNotes, writeGuideNotes} = require('../assets/guide-tracking.js');
  const sources = require('../assets/guide-sources.json');
  const url = 'https://mobalytics.gg/poe-2/builds/druid?variant=early';
  const next = 'https://pobb.in/Campaign';
  const allowed = value => guideNoteUrl({URL}, sources, 'poe2', value);
  const body = '**Progress**\r\n\r\nKeep the ring.\r\n' + next + '\r\n';
  for (const original of [body, '\n' + body, url + ' see notes\n' + body, 'https://mobalytics.gg/\n' + body,
                          'https://outside.test/build\n' + body, 'My source\n' + url]) {
    assert.deepEqual(readGuideNotes(original, allowed), {url:null, body:original});
    const linked = writeGuideNotes(original, url, allowed);
    assert.equal(linked, url + '\n\n' + original);
    assert.equal(writeGuideNotes(linked, null, allowed), original);
  }
  assert.equal(guideNoteUrl({URL}, sources, 'poe1', url), false);
  assert.equal(guideNoteUrl({URL}, sources, 'poe1', next), true);
  assert.equal(writeGuideNotes('', next, allowed), next);
  assert.deepEqual(readGuideNotes(url + '\r\n\r\n' + body, allowed), {url, body});
  assert.equal(writeGuideNotes(url + '\n' + body, next, allowed), next + '\n\n' + body);
  assert.equal(writeGuideNotes(url + '\n\n' + body, url, allowed), url + '\n\n' + body);
});

test('a URL recovered from Notes establishes a fresh baseline and leaves newer checks intact', async () => {
  const {checks,guideKey,messages,clock} = guideCheckFixture();
  const key=guideKey('realm','local','saved'), url='https://pobb.in/Campaign', target={kind:'full'};
  const base='a'.repeat(64), newer='b'.repeat(64);
  checks.start();
  checks.restore(key,'poe2',url);
  assert.equal(clock.next.ms,0);
  const first=clock.next.fn();
  await new Promise(setImmediate);
  assert.deepEqual(messages[0].tracking,{target:{kind:'preferred'}, includeCode:false});
  checks.receive({game:'poe2',request:messages[0].request,revision:base,target,title:'Campaign'});
  await first;
  const baseline=checks.read(key);
  assert.equal(baseline.latest,base);
  assert.equal(baseline.applied,base);
  clock.now+=clock.next.ms;
  const poll=clock.next.fn();
  await new Promise(setImmediate);
  checks.receive({game:'poe2',request:messages[1].request,revision:newer,target,title:'Campaign'});
  await poll;
  checks.restore(key,'poe2',url);
  assert.equal(checks.read(key).id,baseline.id);
  assert.equal(checks.read(key).applied,base);
  assert.equal(checks.read(key).latest,newer);
});

test('Notes recovery matches the planner’s cloud bundle or saved local identity before linking', () => {
  const {matchesGuideBuild} = require('../assets/guide-tracking.js');
  const ctx={game:'poe1',scope:'cloud',sourceValue:'SEB1:abc'};
  const codeSource=s=>'code:'+s.slice(5), baseline=m=>m.baseline;
  const model={game:'poe1',savedSource:'code:abc'};
  const matches=(active,state)=>matchesGuideBuild(active,state,codeSource,baseline);
  assert.equal(matches(ctx,model),true);
  assert.equal(matches({...ctx,sourceValue:'SEJ1:abc'},model),true);
  assert.equal(matches({...ctx,sourceValue:'SEJ1:other'},model),false);
  assert.equal(matches({...ctx,sourceValue:'SEB1:other'},model),false);
  assert.equal(matches({...ctx,scope:'local'},model),false);
  assert.equal(matches({...ctx,scope:'local',libraryCode:'SEB1:abc'},model),true);
  assert.equal(matches(ctx,{...model,game:'poe2'}),false);
  assert.equal(matches({...ctx,sourceValue:'build:saved'},{game:'poe1',baseline:'build:saved'}),true);
});

test('a title-only PoE1 guide update can leave an exact saved baseline object', () => {
  const {guideSaveConfirmed}=require('../assets/guide-tracking.js');
  const snapshot={token:'same build',inactive:'other tree',item_view:'inventory',jewels:[1,2],
    meta:{prefix:'PathOfBuilding',meta:{display:{notes:'https://pobb.in/Example\n\nLatest notes'}}}};
  const state={...snapshot,savedClean:true,saved:structuredClone(snapshot)};
  assert.equal(guideSaveConfirmed(state),true);
  for (const key of Object.keys(snapshot)) {
    const edited={...state,[key]:{edited:true}};
    assert.equal(guideSaveConfirmed(edited),false,key);
  }
  assert.equal(guideSaveConfirmed({...state,savedClean:false}),false);
  assert.equal(guideSaveConfirmed({...snapshot,saved:true}),true);
  assert.equal(guideSaveConfirmed({savedClean:true,saved:{}}),false);
});

test('tracked guides detect a change at 15 minutes and only apply to the original library entry', async () => {
  const {checks,guideKey,messages,clock}=guideCheckFixture();
  const base='a'.repeat(64), newer='b'.repeat(64), target={kind:'variant',id:'a1',name:'Act I'};
  const url='https://mobalytics.gg/poe-2/builds/example', key=guideKey('live','local','one');
  checks.track(key,'poe2',url,{target,revision:base,title:'Campaign'},true);
  checks.start();
  assert.equal(checks.minutes(),15);
  assert.equal(clock.next.ms,15*60000);
  clock.now+=clock.next.ms;
  const poll=clock.next.fn();
  await new Promise(setImmediate);
  assert.equal(messages.length,1);
  assert.deepEqual(messages[0].tracking,{target,includeCode:false});
  checks.receive({game:'poe2',request:messages[0].request,revision:newer,target,title:'Campaign'});
  await poll;
  const changed=checks.read(key);
  assert.equal(changed.applied,base);
  assert.equal(changed.latest,newer);
  assert.equal(changed.foundAt,clock.now);
  checks.setMinutes(60);
  assert.equal(clock.next.ms,60*60000);
  checks.setMinutes(30*24*60);
  assert.equal(clock.next.ms,2147483647);
  clock.now+=clock.next.ms;
  clock.next.fn();
  assert.equal(clock.next.ms,30*24*60*60000-2147483647);
  checks.track(key,'poe2',url,{target,revision:base,title:'New link'},true);
  assert.equal(checks.applied(key,changed.id,{revision:newer,target,title:'Campaign'}),false);
  assert.equal(checks.read(key).latest,base);
  assert.notEqual(guideKey('live','cloud','one'),key);
  checks.remove(key);
  assert.equal(checks.read(key),null);
});

test('failed and late source replies preserve pending updates and leave replacement links intact', async () => {
  const {checks,guideKey,messages,clock}=guideCheckFixture();
  const key=guideKey('realm','cloud','saved'), target={kind:'full'};
  const first='a'.repeat(64), next='b'.repeat(64);
  const oldUrl='https://pobb.in/first', newUrl='https://pobb.in/second';
  checks.track(key,'poe1',oldUrl,{target,revision:first,title:'Guide'},true);
  async function begin() {
    const done=checks.check(key);
    await new Promise(setImmediate);
    return {done,request:messages.at(-1).request};
  }
  const changed=await begin();
  checks.receive({game:'poe2',request:changed.request,target,revision:first});
  checks.receive({game:'poe1',request:changed.request,target,revision:next,title:'New version'});
  await changed.done;
  clock.now+=60000;
  const offline=await begin();
  checks.receive({game:'poe1',request:offline.request,error:'Source unavailable'});
  await offline.done;
  assert.equal(checks.read(key).error,'Source unavailable');
  assert.equal(checks.read(key).latest,next);
  assert.equal(checks.read(key).applied,first);
  const late=await begin();
  checks.track(key,'poe1',newUrl,{target,revision:first,title:'Second guide'},false);
  checks.receive({game:'poe1',request:late.request,target,revision:next,title:'Stale'});
  await late.done;
  assert.equal(checks.read(key).url,newUrl);
  assert.equal(checks.read(key).title,'Second guide');
  assert.equal(checks.read(key).applied,null);
  assert.throws(()=>checks.setMinutes(0));
  assert.throws(()=>checks.setMinutes(1.5));
  assert.equal(checks.minutes(),15);
});
