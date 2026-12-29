'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');
const {rank, evaluate, create} = require('../assets/passive-scoring.js');

const build = {game:'poe2',nodes:[1,2,3,4,5,6,7,8,9]};
const options = {unspent:[2,3,4,5,6,7,8,9],routes:[
  {id:3,path:[2,3]}, {id:9,path:[8,9]}, {id:7,path:[2,3,4,5,6,7]}
]};
const row = (CombinedDPS,TotalEHP) => ({ok:true,outputs:{CombinedDPS,TotalEHP}});
const results = [row(100,1000),row(115,1000),row(101,1200),row(140,990)];
test('priorities compare percentage changes per point and break ties by route length',()=>{
  const best=rank(options.routes,results,'both');
  assert.equal(best.id,9);
  assert.deepEqual(best.gains,{dps:1,defence:20});
  assert.equal(best.score,5.25);
  assert.equal(rank(options.routes,results,'dps').id,3);
  assert.equal(rank(options.routes,results,'defence').id,9);
  assert.equal(rank(options.routes,[row(100,1000),row(115,1000),row(100,1000),row(145,1000)],'both').id,3);
});
test('Best of both rewards balanced routes and counts losses against gains',()=>{
  const routes=[{id:1,path:[1]},{id:2,path:[2]},{id:3,path:[3]},{id:4,path:[4]}];
  const rows=[row(100,1000),row(114,1000),row(100,1160),row(109,1090),row(113,920)];
  assert.equal(rank(routes,rows,'dps').id,1);
  assert.equal(rank(routes,rows,'defence').id,2);
  assert.deepEqual(rank(routes,rows,'both'),{id:3,cost:1,score:9,gains:{dps:9,defence:9}});
  assert.equal(rank([routes[0]],[rows[0],row(109,900)],'both'),null);
  assert.deepEqual(rank([routes[0]],[rows[0],row(109,960)],'both').gains,{dps:9,defence:-4});
  assert.deepEqual(rank([routes[0]],[row(0,1000),row(0,1050)],'both').gains,{defence:5});
});
test('zero, missing, negative and non-finite scores cannot win or invent a gain',()=>{
  assert.equal(rank(options.routes,[row(0,200),row(90,220),row(50,190),row(500,200)],'both').id,3);
  assert.equal(rank(options.routes,[row(0,0),...results.slice(1)],'both'),null);
  assert.equal(rank(options.routes,[row(100,1000),row(100,999),row(95,900),row(Infinity,NaN)],'both'),null);
  assert.equal(rank(options.routes,[row(100,1000),{ok:false},row(100,1100),row(98,920)],'both').id,9);
  assert.equal(rank(options.routes,[...results.slice(0,2)],'both'),null);
});
function fixture(rejectedNode) {
  const doc={game:2,trees:{active:2,specs:[{nodes:[42]},{nodes:[...build.nodes]}]}};
  const model={game:'poe2',loaded:true,rev:1,replyRev:1,docEpoch:1,token:'one',allocatedNodes:build.nodes};
  const win={__seModel:model,AbortController,setTimeout,clearTimeout};
  const calls=[];
  const api={
    async modules(){return ()=>({R:async function exportDoc(){return doc}})},
    engine(){return {close(){},run(signal,task){
      return task(async(op,data)=>{
        signal.throwIfAborted();
        calls.push({op,data});
        if(op==='loadDoc')return {...results[calls.length-1],
          view:{nodes:data.doc.trees.specs[1].nodes.filter(id=>id!==rejectedNode)},main_skill:{minion:false}};
        if(op==='nodePower')return {ok:true,base:{dps:100,ehp:1000},results:[],
          path_results:options.routes.map(({id},i)=>({node:id,dps:results[i+1].outputs.CombinedDPS,ehp:results[i+1].outputs.TotalEHP}))};
        throw Error('Unexpected operation '+op);
      });
    }}}
  };
  return {api,win,doc,model,calls};
}
test('independent calculations retain the spent baseline and all travel steps without editing the open build',async()=>{
  const {api,win,doc,calls}=fixture(),before=JSON.stringify(doc);
  const scores=await evaluate(win,api,build,options,new AbortController().signal);
  assert.deepEqual(calls.map(c=>c.op),['loadDoc','nodePower']);
  assert.deepEqual(calls[0].data.doc.trees.specs,[{nodes:[42]},{nodes:[1]}]);
  assert.deepEqual(calls[1].data.req,{nodes:[3,9,7],paths:options.routes.map(r=>r.path),full:false});
  assert.equal(JSON.stringify(doc),before);
  assert.equal(rank(options.routes,scores,'both').id,9);
});
test('special assignments are preserved on independent active tree copies',async()=>{
  const {api,win,doc,calls}=fixture();
  doc.trees.specs[1].weaponSets={3:1};
  const before=JSON.stringify(doc);
  const scores=await evaluate(win,api,build,options,new AbortController().signal);
  assert.deepEqual(calls.map(c=>c.data.doc.trees.specs[1].nodes),[[1],[1,2,3],[1,8,9],[1,2,3,4,5,6,7]]);
  assert.ok(calls.every(c=>c.data.doc.trees.specs[1].weaponSets[3]===1));
  assert.equal(JSON.stringify(doc),before);
  assert.equal(rank(options.routes,scores,'dps').id,3);
});
function withPerformanceMode(api,extra) {
  const modules=api.modules;
  api.modules=async win=>{
    const load=await modules(win);
    return id=>id===674706 ? {O:['low','balanced','turbo','overdrive'],V:()=>extra} : load(id);
  };
}
test('the planner worker budget bounds batch and assigned routes and keeps out-of-order gains aligned',async()=>{
  for (const assigned of [false,true]) for (const extra of [0,1,2,3,999]) {
    const {api,win,doc}=fixture();
    withPerformanceMode(api,extra);
    if (assigned) doc.trees.specs[1].sockets={2:12};
    const before=structuredClone(doc);
    let active=0,peak=0,closed=0;
    const seen=[],progress=[];
    api.engine=()=>({close(){closed++},async run(signal,task){
      peak=Math.max(peak,++active);
      let busy=false,loaded=false;
      try {
        return await task(async(op,data)=>{
          assert.equal(busy,false,'one request per private calculator');
          busy=true;
          try {
            const nodes=data.doc?.trees.specs[1].nodes;
            if (op==='loadDoc' && nodes.length===1) {
              loaded=true;
              return {...results[0],view:{nodes}};
            }
            const paths=assigned ? [nodes.slice(1)] : data.req.paths;
            assert.equal(op,assigned?'loadDoc':'nodePower');
            if (!assigned) assert.ok(loaded);
            await new Promise(r=>setTimeout(r,paths[0].at(-1)===3?8:0));
            const rows=paths.map(path=>{
              const node=path.at(-1),index=options.routes.findIndex(r=>r.id===node);
              assert.deepEqual(path,options.routes[index].path);
              seen.push(node);
              const {CombinedDPS:dps,TotalEHP:ehp}=results[index+1].outputs;
              return {node,dps,ehp};
            });
            return assigned ? {...row(rows[0].dps,rows[0].ehp),view:{nodes}} :
              {ok:true,base:{dps:100,ehp:1000},path_results:rows};
          } finally {busy=false}
        });
      } finally {active--}
    }});
    const scores=await evaluate(win,api,build,options,new AbortController().signal,n=>progress.push(n));
    assert.equal(peak,extra>3?1:Math.min(extra+1,options.routes.length));
    assert.deepEqual(scores,results);
    assert.deepEqual(seen.sort(),[3,7,9]);
    assert.equal(active,0);
    assert.equal(closed,1);
    assert.deepEqual(doc,before);
    assert.equal(progress.at(-1),options.routes.length);
    assert.ok(progress.every((n,i)=>!i || n>progress[i-1]));
  }
});
test('hidden trees never fan out even when the planner allows four workers',async()=>{
  for (const game of ['poe1','poe2']) for (const state of ['hidden','mounted','closing']) {
    const {win,api,model,doc}=fixture();
    win.document={hidden:state==='hidden'};
    win.__overexileReleaseCapture=state==='mounted';
    if (state==='closing') api.modules=async()=>()=>({R:async function exportDoc(){
      win.document.hidden=true;
      return doc;
    }});
    withPerformanceMode(api,3);
    let active=0,peak=0;
    async function run(fn) {
      peak=Math.max(peak,++active);
      try {await new Promise(r=>setImmediate(r));return await fn();}
      finally {active--;}
    }
    model.probeTreePreview=allocation=>run(()=>{
      if (state==='closing') win.document.hidden=true;
      return {allocation,engineFullDps:1,engineLife:1};
    });
    api.engine=()=>({close(){},run:(signal,task)=>run(()=>task(async(op,data)=>{
      if(op==='loadDoc')return {...results[0],view:{nodes:data.doc.trees.specs[1].nodes}};
      return {ok:true,base:{dps:1,ehp:1},path_results:data.req.nodes.map(node=>({node,dps:2,ehp:2}))};
    }))});
    const rows=await evaluate(win,api,{...build,game},options,new AbortController().signal);
    assert.equal(rows.length,4);
    assert.equal(peak,1,game+' '+state);
  }
});

test('closing the native tree before the timer fires starts no route workers',async()=>{
  const {win,api,model}=fixture();
  let fire,open=true,runs=0;
  win.setTimeout=fn=>{fire=fn;};
  const scorer=create(win,api,()=>{},async()=>{runs++;return results;});
  const read=()=>scorer.read(model,build,options,'both','plan',1,()=>open);
  assert.ok(read().pending);
  open=false;
  await fire();
  assert.equal(runs,0);
  open=true;
  assert.ok(read().pending);
  await fire();
  assert.equal(read().id,9);
  assert.equal(runs,1);
});

test('a mismatched batch makes every route use the same individual calculation',async()=>{
  const {api,win}=fixture(),priced=[];
  withPerformanceMode(api,1);
  api.engine=()=>({close(){},run(signal,task){
    return task(async(op,data)=>{
      if (op==='nodePower') {
        const nodes=data.req.nodes;
        return {ok:true,base:{dps:nodes.includes(3)?100:90,ehp:1000},
          path_results:nodes.map(node=>({node,dps:999,ehp:999}))};
      }
      const nodes=data.doc.trees.specs[1].nodes;
      if (nodes.length>1) priced.push(nodes.at(-1));
      const i=options.routes.findIndex(r=>r.id===nodes.at(-1));
      return {...results[i+1],view:{nodes}};
    });
  }});
  const scores=await evaluate(win,api,build,options,new AbortController().signal);
  assert.deepEqual(scores,results);
  assert.deepEqual(priced.sort(),[3,7,9]);
});
test('a cancelled comparison stops all active workers before another path is started',{timeout:1500},async()=>{
  const {api,win,doc}=fixture(),controller=new AbortController();
  withPerformanceMode(api,1);
  doc.trees.specs[1].weaponSets={3:1};
  let started=0,stopped=0;
  api.engine=()=>({close(){},async run(signal,task){
    try {
      return await task(async(op,data)=>{
        const nodes=data.doc.trees.specs[1].nodes;
        if (nodes.length===1) return {...results[0],view:{nodes}};
        if (++started===2) controller.abort();
        signal.throwIfAborted();
        await new Promise((_,reject)=>signal.addEventListener('abort',()=>reject(signal.reason),{once:true}));
      });
    } finally {stopped++}
  }});
  await assert.rejects(evaluate(win,api,build,options,controller.signal),{name:'AbortError'});
  assert.equal(started,2);
  assert.equal(stopped,2);
});
test('off-build comparisons include spent detours in both baselines without editing the saved tree',async()=>{
  const {api,win,doc,calls,model}=fixture();
  doc.trees.specs[1].attributes={dex:[2]};
  const before=JSON.stringify(doc);
  const nearby={unspent:options.unspent,allocated:[20],routes:[{id:22,path:[21,22]}]};
  const progress=[];
  await evaluate(win,api,build,nearby,new AbortController().signal,n=>progress.push(n));
  assert.deepEqual(calls.map(c=>c.data.doc.trees.specs[1].nodes),[[1,20],[1,20,21,22]]);
  assert.equal(JSON.stringify(doc),before);
  const allocations=[];
  model.probeTreePreview=async allocation=>{
    allocations.push(allocation);
    return {allocation,engineFullDps:111,engineLife:1200};
  };
  await evaluate(win,api,{...build,game:'poe1'},nearby,new AbortController().signal,n=>progress.push(n));
  assert.deepEqual(progress,[1,1]);
  assert.deepEqual(allocations,[[1,20],[1,20,21,22]]);
  assert.deepEqual(build.nodes,[1,2,3,4,5,6,7,8,9]);
});
test('a locked notable cannot win or suppress valid routes and the baseline must remain exact',async()=>{
  // Solved Exile omits a conditional notable when its other prerequisite
  // is on a separate, still unallocated branch.
  const run=id=>{
    const {api,win,doc}=fixture(id);
    doc.trees.specs[1].attributes={dex:[2]};
    return evaluate(win,api,build,options,new AbortController().signal);
  };
  const scores=await run(9);
  assert.equal(scores[2].ok,false);
  assert.equal(rank(options.routes,scores,'both').id,3);
  await assert.rejects(run(1),/allocation/);
});
test('a mismatched guide or calculator result cannot be used to score a path',async()=>{
  const {api,win,doc,calls}=fixture();
  doc.trees.specs[1].nodes=[1,99];
  await assert.rejects(evaluate(win,api,build,options,new AbortController().signal));
  assert.equal(calls.length,0);
});

test('the classic tree preview scores full damage and explicitly identifies life as its defensive measure',async()=>{
  const {win,model,api}=fixture();
  model.game='poe1';
  const calls=[];
  model.probeTreePreview=async allocation=>{
    calls.push(allocation);
    return {allocation,engineFullDps:allocation.includes(3)?150:100,engineLife:allocation.includes(9)?800:400};
  };
  const rows=await evaluate(win,api,{...build,game:'poe1'},options,new AbortController().signal);
  assert.deepEqual(calls,[[1],[1,2,3],[1,8,9],[1,2,3,4,5,6,7]]);
  assert.equal(rank(options.routes,rows,'dps').id,3);
  assert.equal(rank(options.routes,rows,'both').id,9);
  assert.deepEqual(rank(options.routes,rows,'both').gains,{dps:0,life:100});
});
test('classic previews share the same performance limit and keep the original route order',async()=>{
  const {win,model,api}=fixture();
  withPerformanceMode(api,1);
  let active=0,peak=0;
  model.probeTreePreview=async allocation=>{
    peak=Math.max(peak,++active);
    await new Promise(r=>setTimeout(r,allocation.at(-1)===3?8:0));
    active--;
    return {allocation,engineFullDps:allocation.at(-1),engineLife:400};
  };
  const rows=await evaluate(win,api,{...build,game:'poe1'},options,new AbortController().signal);
  assert.equal(peak,2);
  assert.deepEqual(rows.map(r=>r.outputs.CombinedDPS),[1,3,9,7]);
});
test('clicks and transient updates keep progress, while a spend or refund replaces the calculation once',async()=>{
  const {win,model,api}=fixture();
  const runs=[];
  const scorer=create(win,api,()=>{},(w,a,b,c,signal,progress)=>new Promise(resolve=>runs.push({resolve,signal,progress})),0);
  const wait=()=>new Promise(r=>setTimeout(r,10));
  let candidates=options;
  const read=(mode='both')=>scorer.read(model,build,candidates,mode);
  assert.equal(read().pending,true);
  await wait();read();assert.equal(runs.length,1);
  runs[0].progress(1);
  model.rev=2;
  model.pending=true;
  assert.equal(read(),null);
  model.pending=false;
  assert.equal(read(),null);
  model.replyRev=2;
  model.optimistic=true;
  assert.equal(read(),null);
  model.optimistic=false;
  candidates=structuredClone(options);
  candidates.unspent.reverse();
  assert.deepEqual(read('dps'),{pending:true,done:1});
  await wait();
  assert.equal(runs[0].signal.aborted,false);
  assert.equal(runs.length,1);
  candidates.unspent=candidates.unspent.filter(id=>id!==8);
  candidates.routes[1].path=[9];
  read();await wait();assert.equal(runs[0].signal.aborted,true);
  runs[0].resolve(results);await wait();assert.equal(read().pending,true);
  runs[1].resolve(results);await wait();
  assert.equal(read().id,9);
  assert.equal(read('dps').id,3);
  assert.equal(runs.length,2);
  model.pending=true;
  assert.equal(read(),null);
  model.pending=false;
  assert.equal(read().id,9);
  model.rev=model.replyRev=3;
  assert.equal(read().id,9);
  candidates=options;
  read();await wait();
  assert.equal(runs.length,3);
  scorer.reset();assert.equal(runs[2].signal.aborted,true);
});
test('a completed comparison survives closing only for the same guide, player and routes',async()=>{
  const {win,model,api}=fixture();
  let calls=0,ready;
  const scorer=create(win,api,()=>ready(),async()=>{calls++;return results},0);
  let plan='guide A',player=1,routes=options;
  const read=()=>scorer.read(model,build,routes,'both',plan,player);
  async function compare() {
    const done=new Promise(resolve=>ready=resolve);
    assert.equal(read().pending,true);
    await done;
    assert.equal(read().id,9);
    scorer.suspend();
  }
  await compare();
  assert.equal(read().id,9);
  assert.equal(calls,1);
  plan='guide B';await compare();
  player=2;await compare();
  model.docEpoch++;await compare();
  model.token='another';await compare();
  routes=structuredClone(options);
  routes.unspent=routes.unspent.filter(id=>id!==8);
  routes.routes[1].path=[9];
  await compare();
  assert.equal(calls,6);
});
test('a suspended calculation cannot restore a late result or keep a calculator failure',async()=>{
  const {win,model,api}=fixture();
  const runs=[];
  const scorer=create(win,api,()=>{},(w,a,b,c,signal)=>new Promise((resolve,reject)=>runs.push({resolve,reject,signal})),0);
  const read=()=>scorer.read(model,build,options,'both');
  const wait=()=>new Promise(r=>setTimeout(r,10));
  read();await wait();
  scorer.suspend();
  assert.equal(runs[0].signal.aborted,true);
  runs[0].resolve(results);
  await wait();
  assert.equal(read().pending,true);
  await wait();
  runs[1].reject(Error('offline'));
  await wait();
  assert.equal(read().nearest,true);
  scorer.suspend();
  assert.equal(read().pending,true);
  scorer.reset();
});
test('off build never recommends the first nearby notable without a measured gain',async()=>{
  const {win,model,api}=fixture();
  const nearby={unspent:options.unspent,allocated:[],routes:[
    {id:5777,path:[58651,5777]},{id:6898,path:[43,6898]}
  ]};
  let fire,calls=0;
  win.setTimeout=fn=>{fire=fn;};
  const scorer=create(win,api,()=>{},async()=>{
    if (++calls===1) throw Error('offline');
    return [row(100,1000),row(100,1000),row(100,1050)];
  });
  const read=priority=>scorer.read(model,build,nearby,priority);
  assert.equal(read('dps').pending,true);
  await fire();
  assert.deepEqual(read('dps'),{unavailable:true});
  scorer.suspend();
  assert.equal(read('dps').pending,true);
  await fire();
  assert.deepEqual(read('dps'),{noGain:true});
  assert.equal(read('defence').id,6898);
  assert.equal(read('both').id,6898);
  assert.equal(calls,2);
});
test('on build keeps a reachable guide target without claiming DPS if the calculator fails',async()=>{
  const {win,model,api}=fixture();
  const scorer=create(win,api,()=>{},async()=>{throw Error('offline')},0);
  scorer.read(model,build,options,'both');
  await new Promise(r=>setTimeout(r,15));
  assert.deepEqual(scorer.read(model,build,options,'both'),{id:3,nearest:true});
  assert.equal(scorer.read(model,build,{routes:[]},'both'),null);
});
