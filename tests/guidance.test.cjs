'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const {changes,simulate,rank,progress,guideSelection}=require('../assets/guidance.js');

const gem=(name,level=1)=>({nameSpec:name,skillId:name,enabled:true,level,quality:0});
function fixture(guide) {
  return {game:2,build:{className:'Monk',level:guide?98:70,autoLevel:true,mainSocketGroup:1},
    trees:{active:1,specs:[{treeVersion:'1_0',title:'Maps',classInternalId:'Monk',
      nodes:guide?[1,2,3,4,5]:[1,2,99],attributes:{dex:guide?[3]:[]},weaponSets:{1:guide?[4]:[]}}]},
    skills:{activeSet:7,sets:[{id:5,title:'Campaign',groups:[]},{id:7,title:'Maps',groups:[
      {enabled:true,gems:[gem('Ice Shot',guide?17:15),gem(guide?'Pierce':'Fork'),gem('Cold',guide?1:2)]}]}]},
    items:{activeSet:6,sets:[{id:6,title:'Maps',slots:[{name:'Helmet',itemId:1},{name:'Gloves',itemId:2}]}],
      list:[{id:1,raw:'Rarity: RARE\n'+(guide?'Crown':'Cap')+'\nIron Hat'},{id:2,raw:'Rarity: NORMAL\nGloves'}]}};
}
const edges=[[2,'Owned',[0]],[3,'Dexterity',[2]],[4,'Arrow',[2]],[5,'Far',[3]]];
const target={nodes:[1,2,3,4,5],tree_version:100};
const stage={tree:1,skills:7,items:6,title:'Maps'};
const scored=(dps,ehp)=>({dps,defence:ehp});
test('Guidance follows the active set IDs and rejects a stale or mixed loadout',()=>{
  const guide=fixture(true);
  assert.equal(guideSelection(guide,target,stage).title,'Maps');
  for (const stale of [{tree:2},{skills:6},{items:7}])
    assert.throws(()=>guideSelection(guide,target,{...stage,...stale}));
  assert.throws(()=>guideSelection(guide,{...target,nodes:[1]},stage));
  guide.skills.sets[1].title='Campaign';
  assert.throws(()=>guideSelection(guide,target,stage));
});

test('generate independent upgrades, retaining unplanned points and better gems',()=>{
  const owned=fixture(false), guide=fixture(true), before=JSON.stringify([owned,guide]);
  const list=changes(owned,guide,edges).list;
  const of=k=>list.filter(x=>x.kind===k);
  assert.deepEqual(of('passive').map(p=>p.name),['Dexterity','Arrow']);
  assert.deepEqual(of('gear').map(p=>p.name),['Crown']);
  assert.deepEqual(of('gem').map(p=>p.name),['Ice Shot','Pierce']);
  const edits=name=>list.find(x=>x.name===name).edits;
  assert.deepEqual(edits('Dexterity'),[{op:'alloc_node',node:3},{op:'node_attribute',node:3,attribute:2}]);
  assert.deepEqual(edits('Arrow'),[{op:'weapon_alloc',node:4,mode:1}]);
  assert.deepEqual(edits('Ice Shot'),[{op:'gem_level',group:1,gem:1,value:16}]);
  assert.deepEqual(edits('Pierce'),[{op:'gem_remove',group:1,gem:2},
    {op:'gem_add',group:1,index:2,name:'Pierce',skill_id:'Pierce',level:1,quality:0}]);
  assert.deepEqual(edits('Crown'),[{op:'item_add',slot:'Helmet',raw:guide.items.list[0].raw}]);
  assert.equal(JSON.stringify([owned,guide]),before);
  assert.equal(changes(guide,guide,edges).list.length,0);
  guide.trees.specs[0].treeVersion='0_5';
  assert.equal(changes(owned,guide,edges).list.some(x=>x.kind==='passive'),false);
});

test('rank positive changes on the same scale, with tradeoffs and no invented gains',()=>{
  const list=[{name:'Bow',gains:scored(30,-17)},{name:'Life',gains:scored(0,25)},
    {name:'Cold',gains:scored(14,16)},{name:'Loss',gains:scored(-5,0)},{name:'Unknown',gains:scored(null,null)}];
  assert.deepEqual(rank(list,'dps').map(x=>x.name),['Bow','Cold']);
  assert.deepEqual(rank(list,'defence').map(x=>x.name),['Life','Cold']);
  assert.deepEqual(rank(list,'both').map(x=>x.name),['Cold','Life','Bow']);
  assert.equal(rank([{gains:scored(10,null)}],'both').length,0);
});

test('save dismissals and completed steps for this character, build, realm and stage only',()=>{
  const data=new Map(), store={setItem:(k,v)=>data.set(k,v),getItem:k=>data.get(k)};
  const key=['live','char-1','guide-1','maps'];
  const open=(scope=key)=>progress(store,scope,JSON.stringify);
  assert.equal(open().set('bow','dismissed'),true);
  open().set('gem','done');
  assert.equal(open().get('bow'),'dismissed');
  assert.equal(open().get('gem'),'done');
  for(const i of key.keys())assert.equal(open(key.with(i,'other')).get('bow'),undefined);
  open().set('bow',null);
  assert.equal(open().get('bow'),undefined);
});

const signal=()=>new AbortController().signal;
const nativeRow=(CombinedDPS,TotalEHP,stats={})=>({ok:true,outputs:{CombinedDPS,TotalEHP,...stats}});
function native(reply,read=()=>{}) {
  return async (op,data)=>{
    read(op,data);
    if (op==='loadDoc') return {...nativeRow(100,400),main_skill:{group:1,name:'Ice Shot'},
      view:{level:70,nodes:[1,2,99]}};
    assert.equal(op,'evalCandidates');
    return reply(data.candidates);
  };
}
test('native preview sends one fixed-level character and a batch of independent guide edits',async()=>{
  const calls=[];
  const engine=native(batch=>({ok:true,results:batch.map((_,i)=>nativeRow(100+i,400-i))}),
    (op,data)=>calls.push({op,data}));
  const res=await simulate(engine,fixture(false),fixture(true),edges,signal());
  assert.deepEqual(calls.map(x=>x.op),['loadDoc','evalCandidates']);
  assert.equal(calls[0].data.doc.build.autoLevel,false);
  assert.equal(calls[0].data.doc.build.level,70);
  assert.equal(calls[1].data.full,true);
  assert.deepEqual(calls[1].data.candidates.map(actions=>actions[0].op),
    ['alloc_node','weapon_alloc','item_add','gem_level','gem_remove']);
  assert.deepEqual(res.rows.at(-1).gains,scored(4,-1));
  assert.equal(rank(res.rows,'dps')[0].name,'Pierce');
  assert.equal(rank(res.rows,'defence').length,0);
});

test('native preview refuses changed batch shapes, never assigns a score to a different row',async()=>{
  for(const reply of [null,{ok:true,results:[]},{ok:true,results:[nativeRow(100,100)]},{ok:true,items:[]}])
    await assert.rejects(simulate(native(()=>reply),fixture(false),fixture(true),edges,signal()),/candidate/);
  const broken=[{ok:false},{ok:true,outputs:{DPS:10}},nativeRow(500,400,{ReqDexUnmet:true}),
    nativeRow(110,400,{SpiritUnreserved:-10}),nativeRow(101,400)];
  const result=await simulate(native(()=>({ok:true,results:broken})),fixture(false),fixture(true),edges,signal());
  assert.equal(result.partial,true);
  assert.deepEqual(rank(result.rows,'both').map(x=>x.name),['Pierce']);
});

test('no guide skill means no DPS comparison, EHP can still be evaluated',async()=>{
  const guide=fixture(true);
  guide.skills.sets[1].groups[0].gems[0]=gem('Barrage');
  const result=await simulate(native(batch=>({ok:true,results:batch.map(()=>nativeRow(999,410))})),
    fixture(false),guide,edges,signal());
  assert.equal(result.skill,null);
  assert.equal(rank(result.rows,'dps').length,0);
  assert.equal(rank(result.rows,'defence').length,3);
  assert.equal(result.rows.find(r=>r.name==='Barrage').detail.missing,true);
});

test('native guide reader rejects a replaced export function and aborts a stale calculation',async()=>{
  const {evaluate}=require('../assets/guidance.js');
  const win={}, input={profile:{code:'fixture'},build:target,stage,steps:edges};
  let closed=0;
  const control=new AbortController();
  const api={
    modules:async()=>()=>({R:async function unrelated(){throw Error('must not call')}}),
    unpack:async()=>'<PathOfBuilding2/>',
    engine:()=>({close(){closed++;},run:(_,fn)=>fn(async(op,data)=>{
      if(op==='loadXml')return {ok:true,view:{nodes:[1,2,99]}};
      if(op==='exportDoc')return fixture(false);
      if(op==='evalCandidates')control.abort();
      return native(()=>({ok:true,results:[]}))(op,data);
    })})
  };
  await assert.rejects(evaluate(win,api,input,signal()),/export/);
  assert.equal(closed,0);
  api.modules=async()=>()=>({R:async function exportDoc(){return fixture(true)}});
  await assert.rejects(evaluate(win,api,input,control.signal),{name:'AbortError'});
  assert.equal(closed,1);
});

test('zero gain, unmet level and missing metrics cannot become the best recommendation',async()=>{
  const engine=native(batch=>({ok:true,results:batch.map(()=>nativeRow(100,400))}));
  const result=await simulate(engine,fixture(false),fixture(true),edges,signal(),null,
    [{item_id:1,assigned_slots:['Helmet'],level_req:75}]);
  assert.equal(result.rows.find(r=>r.kind==='gear').requiredLevel,75);
  assert.equal(rank(result.rows,'both').length,0);
});

test('the saved character worker imports all parts, exports XML, and is always terminated',async()=>{
  const profiles=require('../assets/character-profile.js');
  const calls=[], resources=['https://app.solvedexile.com/_next/static/chunks/turbopack-worker-guide.js'];
  let stopped=0;
  class Worker {
    constructor(url){assert.equal(url,resources[0]);queueMicrotask(()=>this.onmessage({data:{op:'booted'}}));}
    postMessage(msg){
      calls.push(msg);
      const result=msg.op==='importCharacter'?{ok:true,outputs:{CombinedDPS:33},view:{
        class:'Monk',ascend:'Acolyte of Chayula',nodes:[52,12],groups:[{enabled:true,index:1}],
        active_effects:[{enabled:true,group:1,index:1,granted_effect:'Spark'}]},
        main_skill:{name:'Spark',group:1,active_index:1}}:msg.op==='exportDoc'?
          {game:2,trees:{active:2,specs:[{nodes:[100]},{treeVersion:'1_0',nodes:[12,52]}]}}:
          {xml:'<PathOfBuilding2><Tree/></PathOfBuilding2>'};
      this.onmessage({data:{id:msg.id,ok:true,result}});
    }
    terminate(){stopped++;}
  }
  const win={Worker,performance:{getEntriesByType:()=>resources.map(name=>({name}))},
    location:new URL('https://app.solvedexile.com/poe2'),setTimeout,clearTimeout,Blob,CompressionStream,Response,Date,btoa};
  const engine=profiles.engine(win), hero={level:35,skills:[]};
  const profile=await profiles.snapshot(win,engine,{name:'Player',account:'Account'},hero,signal());
  assert.deepEqual(calls,[{id:2,op:'importCharacter',req:{character:{character:hero},fresh:true,part:'all'}},
    {id:3,op:'exportXml'},{id:4,op:'exportDoc'}]);
  assert.deepEqual(profile.passives,{tree_version:100,nodes:[12,52]});
  assert.equal(profile.summary.ascendancy,'Acolyte of Chayula');
  assert.equal(profile.base.skill,'Spark');
  assert.equal(profile.base.player.CombinedDPS,33);
  assert.equal(await profiles.unpack(globalThis,profile.code),'<PathOfBuilding2><Tree/></PathOfBuilding2>');
  assert.equal(stopped,1);
  await assert.rejects(engine.run(signal(),async()=>{throw Error('contract');}),/contract/);
  assert.equal(stopped,2);
  engine.close();
});

test('each private calculator carries its own document revision across reads and edits',async()=>{
  const profiles=require('../assets/character-profile.js');
  class Worker {
    constructor(){queueMicrotask(()=>this.onmessage({data:{op:'booted'}}));}
    postMessage({op,id,doc,devDoc,devDocRevision}){
      const updated=op==='loadDoc'?doc:op==='apply'?{...devDoc,edited:true}:null;
      this.onmessage({data:{id,op,ok:true,devDoc:updated,result:{devDoc,devDocRevision}}});
    }
    terminate(){}
  }
  const engine=profiles.engine({Worker,location:new URL('https://app.solvedexile.com/poe2'),
    performance:{getEntriesByType:()=>[{name:'https://app.solvedexile.com/_next/static/chunks/turbopack-worker-guide.js'}]},
    setTimeout,clearTimeout});
  try {
    await Promise.all(['left','right'].map(name=>engine.run(signal(),async send=>{
      const doc={game:2,name};
      assert.equal((await send('loadDoc',{doc})).devDoc,undefined);
      assert.deepEqual(await send('nodePower'),{devDoc:doc,devDocRevision:2});
      assert.deepEqual(await send('apply'),{devDoc:doc,devDocRevision:2});
      assert.deepEqual(await send('exportDoc'),{devDoc:{...doc,edited:true},devDocRevision:4});
      assert.equal((await send('loadDoc',{doc})).devDoc,undefined);
      assert.deepEqual(await send('calcs'),{devDoc:doc,devDocRevision:6});
    })));
  } finally {engine.close();}
});

test('character passive memory rejects mixed snapshots without losing the comparison',async()=>{
  const api=require('../assets/character-profile.js');
  const read=async(nodes,treeVersion='0_5',view=[21])=>{
    const engine={run:(_,task)=>task(async op=>{
      if(op==='importCharacter')return {ok:true,view:{nodes:view},outputs:{Life:90}};
      if(op==='exportXml')return {xml:'<PathOfBuilding2><Tree/></PathOfBuilding2>'};
      if(op==='exportDoc')return {game:2,trees:{active:1,specs:[{treeVersion,nodes}]}};
    })};
    const result=await api.snapshot(globalThis,engine,{name:'Fixture',account:'A'},{level:20},signal());
    assert.equal(result.base.player.Life,90);
    return result.passives;
  };
  assert.deepEqual(await read([21]),{tree_version:5,nodes:[21]});
  assert.equal(await read([55]),null);
  assert.equal(await read([21],'bad'),null);
  for(const nodes of [[0],[21,21],[-1],['12'],[2**32],Array.from({length:513},(_,i)=>i+1)])
    assert.equal(await read(nodes,'1_0',nodes),null);
});
