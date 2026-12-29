// Compare complete routes on a private copy of the live Solved Exile calculation.
// Only the chosen spatial node ID goes back to the native overlay.
const passiveScoring = (() => {
  function rank(routes, results, priority) {
    if (!Array.isArray(results) || results.length !== routes.length+1 || !results[0]?.ok) return null;
    const classic=results[0].classic;
    const stats = [
      ['dps',row=>row.outputs?.CombinedDPS ?? row.outputs?.TotalDPS],
      ['defence',row=>classic?row.outputs?.Life:row.outputs?.TotalEHP]
    ].filter(([metric,read])=> (priority==='both' || priority===metric) &&
      Number.isFinite(read(results[0])) && read(results[0])>0);
    if (!stats.length) return null;
    let best=null;
    for (const [i,route] of routes.entries()) {
      const row=results[i+1], cost=route.path.length;
      if (!row?.ok || !cost) continue;
      // Use the same measurable stats for every route. In combined mode
      // a loss in one stat offsets a gain in the other.
      const gains={};
      let total=0;
      for (const [metric,read] of stats) {
        const before=read(results[0]), after=read(row);
        if (!Number.isFinite(after) || after<0) {total=NaN;break;}
        const gain=100*(after-before)/before;
        gains[classic&&metric==='defence'?'life':metric]=gain;
        total+=gain;
      }
      const score=total/stats.length/cost;
      if (!Number.isFinite(score) || score<=0) continue;
      if (!best || score>best.score || (score===best.score && cost<best.cost))
        best={id:route.id,gains,score,cost};
    }
    return best;
  }

  function sameNodes(nodes, expected) {
    if (!Array.isArray(nodes) || nodes.length!==expected.length) return false;
    const ids=new Set(nodes);
    return ids.size===expected.length && expected.every(id=>ids.has(id));
  }

  function spentNodes(nodes,options) {
    const unspent=new Set(options.unspent);
    return nodes.filter(id=>!unspent.has(id)).concat(options.allocated||[]);
  }

  function sameCandidates(a,b) {
    return a===b || (Array.isArray(a.allocated)===Array.isArray(b.allocated) &&
      sameNodes(a.unspent,b.unspent) && sameNodes(a.allocated||[],b.allocated||[]) &&
      a.routes.length===b.routes.length && a.routes.every(({id,path},i)=>{
        const other=b.routes[i];
        return id===other.id && path.length===other.path.length && path.every((node,j)=>node===other.path[j]);
      }));
  }

  async function workerCount(win,api,paths,treeOpen) {
    if (paths.length<2 || win.document?.hidden || !treeOpen()) return 1;
    try {
      // The planner reports *additional* workers for its current Performance
      // mode, taking CPU and memory limits into account. Recheck each sweep.
      const load=await api.modules(win);
      if (win.document?.hidden || !treeOpen()) return 1;
      const mode=load?.(674706);
      if (Array.isArray(mode?.O) && mode.O.join(',')==='low,balanced,turbo,overdrive' &&
          typeof mode.V==='function') {
        const extra=mode.V();
        if (Number.isInteger(extra) && extra>=0 && extra<mode.O.length)
          return Math.min(paths.length,1+extra);
      }
    } catch { /* A site release can change the module or its exports. */ }
    return 1;
  }

  // A worker handles one request at a time. Keep scores in route order even
  // if another worker finishes first, and report progress in completion order.
  function workQueue(paths,results,signal,progress) {
    let next=0,done=0;
    return async preview=>{
      while (next<paths.length) {
        signal.throwIfAborted();
        const index=next++;
        results[index+1]=await preview(paths[index]);
        signal.throwIfAborted();
        progress?.(++done);
      }
    };
  }

  // Classic exposes a read-only allocation preview. Its defence value is
  // maximum Life, so keep that label distinct from the PoE2 EHP calculation.
  async function classicPreview(win,base,paths,signal,progress,workers) {
    const model=win.__seModel;
    async function preview(path) {
      signal.throwIfAborted();
      const allocation=base.concat(path);
      const row=await model.probeTreePreview(allocation);
      if (!sameNodes(row?.allocation,allocation)) throw Error('preview');
      return {ok:true,classic:true,outputs:{CombinedDPS:row.engineFullDps,Life:row.engineLife}};
    }
    const results=[await preview([])];
    const count=await workers();
    signal.throwIfAborted();
    const work=workQueue(paths,results,signal,progress);
    await Promise.all(Array.from({length:count},()=>work(preview)));
    return results;
  }

  async function guideDocument(win,api,build,signal) {
    const load=await api.modules(win);
    const exportDoc=load?.(172393)?.R;
    // Module IDs can change between site releases. Only call the recognized
    // read-only exporter. All hypothetical edits belong to private workers.
    if (typeof exportDoc!=='function'||!String(exportDoc).includes('exportDoc')) throw Error('export');
    signal.throwIfAborted();
    const doc=await exportDoc();
    signal.throwIfAborted();
    const index=doc?.trees?.active-1, spec=doc?.trees?.specs?.[index];
    if (doc?.game!==2 || !sameNodes(spec?.nodes,build.nodes)) throw Error('stage');
    return doc;
  }

  async function evaluate(win,api,build,options,parent,progress,treeOpen=()=>!win.__overexileReleaseCapture) {
    parent.throwIfAborted();
    const controller=new win.AbortController(),signal=controller.signal;
    const stop=()=>controller.abort();
    parent.addEventListener('abort',stop,{once:true});
    try {
      const paths=options.routes.map(r=>r.path);
      // Visibility may change during the initial preview or document export.
      const workers=()=>workerCount(win,api,paths,treeOpen);
      if (build.game==='poe1') return await classicPreview(win,spentNodes(build.nodes,options),paths,signal,progress,workers);
      return await compareGuide(win,api,build,options,paths,signal,progress,workers);
    } finally {
      // A failed worker also cancels any siblings still pricing routes.
      parent.removeEventListener('abort',stop);
      stop();
    }
  }

  function score(row) {
    // A notable can require an unspent node on a second branch.
    // Ignore the incomplete preview without losing other valid paths.
    if (!row) return {ok:false};
    const actor=row.main_skill?.minion ? row.minion : row.outputs;
    return {ok:true,outputs:{CombinedDPS:actor?.CombinedDPS??actor?.TotalDPS,TotalEHP:row.outputs?.TotalEHP}};
  }

  async function compareGuide(win,api,build,options,paths,signal,progress,workers) {
    const doc=await guideDocument(win,api,build,signal);
    const index=doc.trees.active-1, spec=doc.trees.specs[index];
    const base=spentNodes(spec.nodes,options);
    const assigned=[spec.weaponSets,spec.attributes,spec.sockets,spec.masteries]
      .some(value=>value && Object.keys(value).length);
    async function loadNodes(send,nodes) {
      signal.throwIfAborted();
      const specs=doc.trees.specs.slice();
      specs[index]={...spec,nodes};
      const row=await send('loadDoc',{doc:{...doc,trees:{...doc.trees,specs}}});
      return row?.ok && sameNodes(row.view?.nodes,nodes) ? row : null;
    }

    // Boot the private calculators together. Each owns its own document and
    // can take another path as soon as it finishes the previous preview.
    const results=[];
    const work=workQueue(paths,results,signal,progress);
    const individual=send=>work(async path=>score(await loadNodes(send,base.concat(path))));
    const calculator=api.engine(win);
    const parallel=async task=>{
      const count=await workers();
      signal.throwIfAborted();
      return Promise.all(Array.from({length:count},(_,i)=>
        calculator.run(signal,send=>task(send,i,count))));
    };
    try {
      const batches=await parallel(async(send,i,count)=>{
        const loaded=await loadNodes(send,base);
        if (!loaded) throw Error('allocation');
        if (!i) results[0]=score(loaded);
        // Path-only requests cannot preserve special assignments or minion DPS.
        if (assigned || loaded.main_skill?.minion) return individual(send);

        const chunk=paths.slice(Math.floor(i*paths.length/count),Math.floor((i+1)*paths.length/count));
        const nodes=chunk.map(path=>path.at(-1));
        const out=await send('nodePower',{req:{nodes,paths:chunk,full:false}});
        const rows=out?.path_results;
        // Standalone node scores omit travel passives.
        if (out?.ok && out.base && Array.isArray(rows) && rows.length===nodes.length &&
            rows.every((row,j)=>row?.node===nodes[j])) return out;
        return null;
      });
      if (batches.every(b=>b===undefined)) return results;
      const baseline=batches[0]?.base;
      if (baseline && batches.every(b=>b && b.base.dps===baseline.dps && b.base.ehp===baseline.ehp)) {
        progress?.(paths.length);
        return [baseline,...batches.flatMap(b=>b.path_results)]
          .map(row=>({ok:true,outputs:{CombinedDPS:row.dps,TotalEHP:row.ehp}}));
      }
      // Never mix rows from incomplete or inconsistent batches.
      await parallel(individual);
      return results;
    } finally {calculator.close();}
  }

  function create(win,api,refresh,calculate=evaluate,delay=220) {
    let job=null;
    function reset() {
      if (!job) return;
      win.clearTimeout(job.timer);
      job.controller.abort();
      job=null;
    }
    // A camera replacement can keep work in flight. Hiding the tree or
    // pausing guidance cancels work and retains only completed scores.
    function suspend({keepPending=false}={}) {
      if (job && (job.pending ? !keepPending :
          !job.results?.[0]?.ok || job.results.length!==job.options.routes.length+1)) reset();
    }
    function read(model,build,options,priority,plan,player,treeOpen) {
      if (!options?.routes.length) {suspend();return null;}
      // A revision tells us whether the reply is current. It can change on
      // a click without changing the document or any route. Withhold the
      // marker during a transition and compare only verified inputs.
      if (!build || !model?.loaded || model.pending || model.error ||
          model.game!==build.game || model.rev!==model.replyRev || model.optimistic) return null;
      if (!job || job.plan!==plan || job.player!==player || !sameCandidates(job.options,options) ||
          job.epoch!==model.docEpoch || job.token!==model.token) {
        reset();
        const item=job={options,plan,player,epoch:model.docEpoch,token:model.token,
          controller:new win.AbortController(),pending:true};
        item.timer=win.setTimeout(async()=>{
          if (job!==item) return;
          if (win.document?.hidden || (treeOpen && !treeOpen())) {reset();return;}
          try {
            item.results=await calculate(win,api,build,options,item.controller.signal,done=>{
              if (job!==item || done===options.routes.length) return;
              item.done=done;
              refresh();
            },treeOpen);
          } catch { /* The guide remains navigable without a calculator. */ }
          if (job!==item) return;
          item.pending=false;
          refresh();
        },delay);
      }
      if (job.pending) return {pending:true,done:job.done};
      if (job.priority!==priority) {
        job.priority=priority;
        job.choice=rank(options.routes,job.results,priority);
        // Only on-build routes have a guide destination worth reaching
        // without a measured gain. Nearby ties are ordered by node ID.
        if (!job.choice) {
          if (!Array.isArray(options.allocated)) job.choice={id:options.routes[0].id,nearest:true};
          else job.choice=job.results?.[0]?.ok ? {noGain:true} : {unavailable:true};
        }
      }
      return job.choice;
    }
    return {read,reset,suspend};
  }
  return {create,rank,evaluate,guideDocument,sameNodes};
})();
if (typeof module==='object' && module.exports) module.exports=passiveScoring;
