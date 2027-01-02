// Adapt the character's private Telos Calcs reply to Solved Exile's read-only
// stat cards. Its own taxonomy, decoder and source attribution are shared with
// the guide, including the modifier queries for the installed game version.
const characterTooltip = (() => {
  const plans=new WeakMap();
  const kinds=['BASE','INC','MORE','FLAG','OVERRIDE'];

  async function prepareSheet(load) {
    const tables=load(804030), calcs=load(77101), taxonomy=load(710702).B('poe2');
    const [plan,assets]=await Promise.all([
      load(3379).G('poe2','EFFECTIVE',tables.R(taxonomy).lua,tables.T(taxonomy).lua),calcs.V('poe2'),
    ]);
    const spaces=assets.display.spaces, cfgNames=load(292988).j;
    const queries=plan.op.steps.find(step=>step.read?.queries)?.read.queries.map(q=>({
      names:q.stat_names || q.stats.map(id=>spaces.names_stat[id]),kind:kinds[q.mod_kind],tabulate:q.fold===4,
      minion:q.store===3 || q.store===4,enemy:q.store===1 || q.store===4,
      cfg:q.cfg?.rawName ?? cfgNames[q.cfg?.name],source:spaces.names_sym[q.cfg?.source],
      actor:['player','enemy','skill'][q.cfg?.actor],
    }));
    if (!queries || queries.length!==plan.queries) throw Error('Character Calcs query plan unavailable');

    async function decode(raw, result, xml) {
      const bytes=new DataView(new ArrayBuffer(8)), sources=[], sourceIds=new Map();
      // The planner's modifier decoder reads IEEE-754 bits as decimal strings.
      function scalar(value) {
        if (typeof value==='boolean') return ['b',value];
        bytes.setFloat64(0,Number.isFinite(value)?value:0);
        return ['n',bytes.getBigUint64(0).toString()];
      }
      function sourceId(name) {
        if (!sourceIds.has(name)) {sourceIds.set(name,sources.length);sources.push(name);}
        return sourceIds.get(name);
      }
      const mods=queries.map((query,index)=>{
        const answer=raw.answers?.[index];
        if (!answer || answer.refused) return {reply:'refused',detail:answer?.refused};
        const value=query.tabulate ? ['t',(answer.rows || []).map((row,i)=>[
          i,scalar(row.value),row.name,kinds.indexOf(row.type),scalar(row.raw),row.flags,row.keywords,sourceId(row.source || 'Base'),0,[],
        ])] : scalar(answer.value ?? 0);
        return {reply:'mod_query',answer:value};
      });
      const rows=[];
      for (const [actor,map] of [['player',raw.breakdowns],['minion',raw.minion_breakdowns]])
        for (const [key,value] of Object.entries(map || {})) rows.push([actor,key,value]);
      const output={reply:'calcs_output',cells:[],named:raw.outputs,skill_flags:[],skill_data:[],
        named_flags:raw.skill?.flags,named_data:raw.skill?.data,
        ...(raw.minion ? {minion_cells:[],minion_named:raw.minion,minion_flags:raw.minion_skill?.flags,minion_data:raw.minion_skill?.data} : {})};
      const batch={reply:'many',items:[{reply:'edited'},{reply:'edited'},
        {reply:'breakdowns',structured:true,rows,refused:[]},output,{reply:'many',items:mods,sources}]};
      const version=/\btreeVersion="([^"]{1,32})"/.exec(xml)?.[1];
      let tree;
      if (version) {
        // Node labels are optional. A missing tree loader must not discard
        // the character's modifier and calculation breakdowns.
        try { tree=await load(212252).c(version,'poe2'); } catch { /* No source labels. */ }
      }
      const decoded=await calcs.Y(batch,plan,assets,{nodeName:id=>tree?.nodes?.get(String(id))?.name});
      const map=load(959213).f(decoded,taxonomy).breakdowns;
      return {map:load(883153).$(map,raw.outputs,'poe2'),values:{...raw.outputs,...Object.fromEntries(Object.entries(raw.minion || {}).map(([key,v])=>['Minion'+key,v]))},full:result.full_dps};
    }
    return {queries,decode};
  }

  function sheet(load) {
    if (!plans.has(load)) plans.set(load,prepareSheet(load).catch(error=>{plans.delete(load);throw error;}));
    return plans.get(load);
  }

  // The native ladder and source components format the same rows as a guide
  // hover. Read-only contexts keep source labels independent of the open build.
  function cardRenderer(load) {
    const h=load(271645).createElement,createRoot=load(146480).createRoot;
    const styles=load(754001).default,parts=load(262027),layout=load(620327),rollups=load(14639);
    const formatStep=typeof parts.t==='function'?parts.t:(number,mult)=>parts.s(number,{mult});
    const tr=load(216499).f;
    const game=load(184176).e,view=load(17628).B;
    let model;
    try { model=load(85872).u; } catch { /* Older planner bundle. */ }
    if (!model?.Provider) model=load(678718).u;
    const empty=load(203712).s('poe2','overexile-current');
    const store={get:empty.get,subscribe:empty.subscribe};
    function content(spec,sheet,expanded,pin) {
      const prefix=spec.actor==='minion'?'Minion':'';
      const keys=spec.keys.map(k=>prefix && !k.startsWith(prefix)?prefix+k:k);
      const values=[spec.value,...Number.isFinite(spec.alt)?[spec.alt]:[]];
      const data=sheet && rollups.r(sheet.map,keys,values,spec.display);
      const calc=data?.calculation,ladder=calc && layout.r(calc,tr);
      let steps=ladder?.rows || layout.U(data?.steps || [],formatStep);
      if (!steps.length && spec.full && sheet?.full?.combined_dps===spec.value) {
        steps=(sheet.full.skills || []).filter(s=>s.name && Number.isFinite(s.dps)).map((s,i)=>({
          id:String(i),label:(s.count>1?s.count+' × ':'')+s.name,
          value:load(993889).R(s.dps*(s.count??1)),op:'',tone:'value',
        }));
      }
      const caption=[ladder?.caption || layout.h(data?.steps || []),ladder?.rule].filter(s=>s && s!==spec.label && !layout.I(s)).map(s=>tr(s)).join(' · ');
      const sources=data?.sources || [];
      // The native resolver sometimes has no equation for a sidebar value,
      // although Calcs has attributed modifier rows for the exact output.
      const matchedKey=keys.find(k=>sheet?.values?.[k]===spec.value && sheet.map[k]?.sourcesV2?.length);
      const attrs=sources.length?sources.map(s=>s.attribution):rollups.W(sheet?.map[matchedKey]?.sourcesV2);
      const grouped=attrs.length && attrs.every(Boolean)?layout.w(attrs,calc):null;
      const summary=grouped?.length?layout.o(grouped,calc):null;
      const top=summary && layout.q(summary,steps.length>5?5:8);
      const total=(summary?.total??sources.length)+(data?.hiddenSources||0);
      const shown=summary?summary.groups.reduce((n,g)=>n+g.rows.filter(r=>top.has(r)).length,0)+
        summary.limits.filter(l=>l.binding).reduce((n,l)=>n+l.rows.length,0):sources.length;
      const body=h(game,{gameId:'poe2'},h(model.Provider,{value:{store}},h(view.Provider,{value:{}},
        steps.length>0 && h('section',{className:styles.section},h('h3',{className:styles.shead},tr('Calculation')),
          h(parts.Z,{rows:steps,total:spec.display})),
        total>0 && h('section',{className:styles.section,'data-testid':'stat-rollup-sources'},
          h('h3',{className:styles.shead},tr('Sources'),' ',h('span',{className:styles.gcount},total)),
          summary ? h(parts.r,{summary,show:expanded?null:top,expanded,navigable:false}) :
            h('div',{className:styles.group},sources.map((src,i)=>h(parts.W,{src,navigable:false,key:i})))),
        summary && (expanded || shown<total) && h('div',{className:styles.foot},h('button',{
          type:'button',className:'desk-btn compact se-action-button','data-testid':'stat-rollup-pin',onClick:pin,
        },expanded?tr('Show top sources'):tr('Show all {count}',{count:total}))),
        !steps.length && !total && !caption && h('div',{className:styles.section},tr('No breakdown for this stat.')),
      )));
      return {body,caption};
    }
    return {styles,tr,createRoot,content};
  }

  function controller(win,i18n,loadRenderer=()=>characterProfiles.modules(win).then(cardRenderer)) {
    const doc=win.document,entries=new WeakMap();
    let current,preparing,closeTimer,renderer;
    const unavailable=()=>i18n.t('The character calculator is unavailable. Try refreshing again.');
    function cancelClose(){win.clearTimeout(closeTimer);}
    function leave(){cancelClose();if (!current?.pinned) closeTimer=win.setTimeout(close,150);}
    function close() {
      cancelClose();
      if (!current) return;
      const {el,card,root,events,observer}=current;current=null;
      events.abort();observer?.disconnect();el.removeAttribute('aria-describedby');
      doc.documentElement.removeAttribute('data-overexile-current-tip-open');
      root?.unmount();card.remove();
    }
    function position() {
      if (!current) return;
      const {el,card}=current,anchor=el.getBoundingClientRect();
      if (!anchor.width || !anchor.height || !el.isConnected || el.closest('[inert],[hidden]')) {close();return;}
      const edge=el.closest('.desk-side-pane[data-open]')?.getBoundingClientRect().right;
      const right=Math.max(anchor.right+10,edge==null?0:edge+16);
      const left=right+card.offsetWidth<=win.innerWidth-8?right:anchor.left-card.offsetWidth-10;
      card.style.left=Math.max(8,Math.min(left,win.innerWidth-card.offsetWidth-8))+'px';
      card.style.top=Math.max(8,Math.min(anchor.top+(anchor.height-card.offsetHeight)/2,win.innerHeight-card.offsetHeight-8))+'px';
    }
    function draw(entry) {
      if (current!==entry) return;
      const {spec,body}=entry;
      if (!renderer) {if (entry.ready) body.textContent=unavailable();return;}
      entry.label.textContent=renderer.tr(spec.label);
      entry.card.className=renderer.styles.card;entry.head.className=renderer.styles.head;
      entry.heading.className=renderer.styles.headText;entry.label.className=renderer.styles.label;
      entry.value.className=renderer.styles.value;entry.dismiss.className=renderer.styles.close;
      entry.caption.className=renderer.styles.caption;
      entry.dismiss.setAttribute('aria-label',renderer.tr('Close'));
      if (entry.failed) {body.textContent=unavailable();position();return;}
      if (!entry.ready) {body.textContent=renderer.tr('Loading…');position();return;}
      const content=renderer.content(spec,entry.sheet,entry.expanded,()=>{
        pin(entry);entry.expanded=!entry.expanded;draw(entry);
      });
      entry.caption.textContent=content.caption || '';entry.caption.hidden=!content.caption;
      entry.root ||= renderer.createRoot(body);
      entry.root.render(content.body);
      position();
    }
    function pin(entry) {
      entry.pinned=true;entry.dismiss.hidden=false;entry.card.dataset.pinned='';
    }
    function open(el,pinned=false) {
      const info=entries.get(el);
      if (!info) return;
      cancelClose();
      if (current?.el===el) {if (pinned) pin(current);return;}
      if (current?.pinned && !pinned) return;
      close();
      const card=doc.createElement('div'),head=doc.createElement('div'),heading=doc.createElement('div');
      const label=doc.createElement('span'),value=doc.createElement('span'),caption=doc.createElement('span');
      const body=doc.createElement('div'),dismiss=doc.createElement('button');
      card.id='overexile-current-tooltip';card.dataset.overexileCurrentTip='';card.dataset.rollupCard='';
      card.setAttribute('role','tooltip');card.setAttribute('translate','no');
      head.dataset.testid='stat-rollup-total';label.textContent=info.spec.label;value.textContent=info.spec.display;
      caption.hidden=true;value.dataset.overexileCurrentActual='';
      const nativeNumber=el.parentElement?.querySelector('.desk-sr-n,[data-testid="desk-hero-dps"],[data-testid="sidebar-hero-dps-value"]');
      if (nativeNumber) value.style.color=win.getComputedStyle(nativeNumber).color;
      dismiss.type='button';dismiss.textContent='×';dismiss.hidden=true;dismiss.onclick=close;
      heading.append(label,value,caption);head.append(heading,dismiss);card.append(head,body);doc.body.append(card);
      doc.documentElement.setAttribute('data-overexile-current-tip-open','');
      el.setAttribute('aria-describedby',card.id);
      const events=new win.AbortController(),listen={capture:true,signal:events.signal};
      const entry=current={el,card,head,heading,label,value,caption,body,dismiss,events,spec:info.spec,pinned:false,expanded:false};
      if (pinned) pin(entry);
      card.onpointerenter=cancelClose;card.onpointerleave=leave;
      doc.addEventListener('pointerdown',e=>{if (!el.contains(e.target)&&!card.contains(e.target)) close();},listen);
      win.addEventListener('keydown',e=>{if (e.key==='Escape') {e.stopImmediatePropagation();e.preventDefault();close();}},listen);
      doc.addEventListener('scroll',e=>{if (!card.contains(e.target)) close();},listen);
      doc.addEventListener('visibilitychange',()=>{if (doc.hidden) close();},listen);
      win.addEventListener('resize',position,listen);
      if (win.ResizeObserver) {entry.observer=new win.ResizeObserver(position);entry.observer.observe(card);}
      position();
      if (!preparing) preparing=loadRenderer().then(r=>renderer=r).catch(()=>{preparing=null;});
      preparing.then(()=>draw(entry));
      info.fetch(info.spec.source).then(sheet=>{entry.sheet=sheet;}).catch(()=>{entry.failed=true;}).finally(()=>{
        entry.ready=true;draw(entry);
      });
    }
    function forget(el) {
      if (current?.el===el) close();
      if (!entries.delete(el)) return;
      el.removeAttribute('tabindex');el.removeAttribute('role');el.removeAttribute('aria-label');
      el.onpointerenter=el.onpointerleave=el.onfocus=el.onblur=el.onclick=el.onkeydown=null;
    }
    function bind(el,spec,fetch,name) {
      if (!spec?.source) {forget(el);return;}
      const last=entries.get(el)?.spec;
      if (last?.source===spec.source && last.value===spec.value && last.display===spec.display && entries.get(el).locale===i18n.locale &&
          last.label===spec.label && last.actor===spec.actor && last.keys.join()===spec.keys.join()) return;
      if (current?.el===el) close();
      entries.set(el,{spec,fetch,locale:i18n.locale});
      el.tabIndex=0;el.setAttribute('role','button');
      el.setAttribute('aria-label',[i18n.t('Current'),name,renderer?.tr(spec.label) || spec.label,spec.display].filter(Boolean).join(' · '));
      el.onpointerenter=e=>{if (e.pointerType!=='touch' && !e.buttons) open(el);};el.onpointerleave=leave;
      el.onfocus=()=>{if (el.matches(':focus-visible')) open(el);};el.onblur=e=>{if (!current?.card.contains(e.relatedTarget)) leave();};
      el.onclick=e=>{e.stopPropagation();if (current?.el===el && current.pinned) close();else open(el,true);};
      el.onkeydown=e=>{if (e.key==='Enter'||e.key===' ') {e.stopPropagation();e.preventDefault();el.click();}};
    }
    return {bind,forget,close};
  }

  return {sheet,controller};
})();
