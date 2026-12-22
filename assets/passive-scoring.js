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

  // Classic exposes a read-only allocation preview. Its defence value is
  // maximum Life, so keep that label distinct from the PoE2 EHP calculation.
  async function classicPreview(win,build,options,signal,progress) {
    const model=win.__seModel;
    const base=spentNodes(build.nodes,options);
    const results=[];
    for (const path of [[],...options.routes.map(r=>r.path)]) {
      signal.throwIfAborted();
      const allocation=base.concat(path);
      const row=await model.probeTreePreview(allocation);
      if (!sameNodes(row?.allocation,allocation)) throw Error('preview');
      results.push({ok:true,classic:true,outputs:{CombinedDPS:row.engineFullDps,Life:row.engineLife}});
      if (path.length) progress?.(results.length-1);
    }
    return results;
  }

  async function guideDocument(win,api,build,signal) {
    const load=await api.modules(win);
    const exportDoc=load?.(172393)?.R;
    // Module IDs can change between site releases. Only call the recognized
    // read-only exporter. All hypothetical edits belong to the second worker.
    if (typeof exportDoc!=='function'||!String(exportDoc).includes('exportDoc')) throw Error('export');
    signal.throwIfAborted();
    const doc=await exportDoc();
    signal.throwIfAborted();
    const index=doc?.trees?.active-1, spec=doc?.trees?.specs?.[index];
    if (doc?.game!==2 || !sameNodes(spec?.nodes,build.nodes)) throw Error('stage');
    return doc;
  }

  async function evaluate(win,api,build,options,signal,progress) {
    if (build.game==='poe1') return classicPreview(win,build,options,signal,progress);
    const doc=await guideDocument(win,api,build,signal);
    const index=doc.trees.active-1, spec=doc.trees.specs[index];
    const base=spentNodes(spec.nodes,options);
    const paths=options.routes.map(r=>r.path);
    const calculator=api.engine(win);
    try {
      return await calculator.run(signal,async send=>{
        async function loadNodes(nodes) {
          signal.throwIfAborted();
          const specs=doc.trees.specs.slice();
          specs[index]={...spec,nodes};
          const row=await send('loadDoc',{doc:{...doc,trees:{...doc.trees,specs}}});
          return row?.ok && sameNodes(row.view?.nodes,nodes) ? row : null;
        }
        const loaded=await loadNodes(base);
        if (!loaded) throw Error('allocation');
        // The planner can price all paths at once. Its standalone node
        // results omit travel passives, so only accept matched path results.
        const assigned=[spec.weaponSets,spec.attributes,spec.sockets,spec.masteries]
          .some(value=>value && Object.keys(value).length);
        if (!assigned && !loaded.main_skill?.minion) {
          const nodes=paths.map(path=>path.at(-1));
          const out=await send('nodePower',{req:{nodes,paths,full:false}});
          const rows=out?.path_results;
          if (out?.ok && out.base && Array.isArray(rows) && rows.length===nodes.length &&
              rows.every((row,i)=>row?.node===nodes[i])) {
            return [out.base,...rows].map(row=>({ok:true,outputs:{CombinedDPS:row.dps,TotalEHP:row.ehp}}));
          }
        }
        // Keep weapon sets, attribute choices and socket assignments on
        // independent copies when paths alone cannot describe the build.
        function score(row) {
          // A notable can require an unspent node on a second branch.
          // Ignore the incomplete preview without losing other valid paths.
          if (!row) return {ok:false};
          const actor=row.main_skill?.minion ? row.minion : row.outputs;
          return {ok:true,outputs:{CombinedDPS:actor?.CombinedDPS??actor?.TotalDPS,TotalEHP:row.outputs?.TotalEHP}};
        }
        const results=[score(loaded)];
        for (const path of paths) {
          results.push(score(await loadNodes(base.concat(path))));
          progress?.(results.length-1);
        }
        return results;
      });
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
    // Keep one completed comparison per scope while the tree is hidden.
    // A cancelled preview or calculator failure should retry on reopen.
    function suspend() {
      if (job && (job.pending || !job.results?.[0]?.ok || job.results.length!==job.options.routes.length+1)) reset();
    }
    function read(model,build,options,priority,plan,player) {
      if (!options?.routes.length || !build || !model?.loaded || model.pending || model.error ||
          model.game!==build.game || model.rev!==model.replyRev || model.optimistic) {
        suspend();
        return null;
      }
      // A selection, search or pan can change the overlay revision without
      // changing the underlying model or the set of available allocations.
      if (!job || job.plan!==plan || job.player!==player || job.options!==options ||
          job.epoch!==model.docEpoch || job.token!==model.token || job.rev!==model.rev) {
        reset();
        const item=job={options,plan,player,epoch:model.docEpoch,token:model.token,rev:model.rev,
          controller:new win.AbortController(),pending:true};
        item.timer=win.setTimeout(async()=>{
          try {
            item.results=await calculate(win,api,build,options,item.controller.signal,done=>{
              if (job!==item || done===options.routes.length) return;
              item.done=done;
              refresh();
            });
          } catch { /* The guide remains navigable without a calculator. */ }
          if (job!==item) return;
          item.pending=false;
          refresh();
        },delay);
      }
      if (job.pending) return {pending:true,done:job.done};
      if (job.priority!==priority) {
        job.priority=priority;
        job.choice=rank(options.routes,job.results,priority) || {id:options.routes[0].id,nearest:true};
      }
      return job.choice;
    }
    return {read,reset,suspend};
  }
  return {create,rank,evaluate,guideDocument,sameNodes};
})();
if (typeof module==='object' && module.exports) module.exports=passiveScoring;
