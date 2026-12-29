// Compare independent, single changes on the current character. The guide
// and the saved character are inputs only. No edits go to the planner.
const upgradeGuidance = (() => {
  const scoring=typeof passiveScoring!=='undefined' ? passiveScoring : require('./passive-scoring.js');
  const active=part=>part.sets.find(set=>set.id===part.activeSet);
  const tree=doc=>doc.trees.specs[doc.trees.active-1];
  const groupId=group=>group?.enabled!==false && !group?.source && gemId(group?.gems?.[0]);
  const gemId=g=>g?.enabled!==false && (g?.skillId || g?.gemId || g?.nameSpec);
  const positive=n=>Number.isSafeInteger(n) && n>0;
  const version=spec=>{
    const pair=/^(\d+)_(\d+)$/.exec(spec?.treeVersion);
    return pair ? Number(pair[1])*100+Number(pair[2]) : null;
  };

  function guideSelection(doc,build,stage) {
    const spec=tree(doc), gear=active(doc.items), skills=active(doc.skills);
    if (doc.game!==2 || !spec || !gear || !skills || version(spec)!==build.tree_version ||
        !scoring.sameNodes(spec.nodes,build.nodes) ||
        (stage.tree!=null && doc.trees.active!==stage.tree) ||
        (stage.skills!=null && skills.id!==stage.skills) ||
        (stage.items!=null && gear.id!==stage.items)) throw Error('selection');
    // Loadout order is independent of tree, skill and item set IDs.
    const title=stage.title || spec.title || '';
    if (stage.title && [spec,gear,skills].some(s=>s.title && s.title!==title)) throw Error('selection');
    return {title,key:[spec.title,doc.trees.active,skills.id,gear.id]};
  }

  function changes(owned,guide,steps,items=[]) {
    const list=[];
    let partial=false;
    const current=tree(owned), target=tree(guide);
    function add(kind,name,key,detail,edits) {
      if (!name || list.length>=128) {partial=true;return;}
      list.push({kind,name,key:JSON.stringify([kind,...key]),detail,edits});
    }

    // Only price one legal next point, carrying its guide weapon set and
    // attribute choice. Do not remove off-guide allocations to improve a score.
    const allocated=new Set(current.nodes);
    const assigned=(spec,k,id)=>Object.entries(spec[k]||{}).find(([,a])=>Array.isArray(a)&&a.includes(id))?.[0];
    if (!steps?.length || !version(current) || version(current)!==version(target) ||
        current.classInternalId==null || current.classInternalId!==target.classInternalId) partial=true;
    else for (const [id,name,parents] of steps) {
      if (!target.nodes.includes(id) || allocated.has(id)) continue;
      const set=assigned(target,'weaponSets',id), attr=assigned(target,'attributes',id);
      if (!parents.some(p=>p===0 || (allocated.has(p) &&
          (!assigned(current,'weaponSets',p) || assigned(current,'weaponSets',p)===set)))) continue;
      const edits=[set ? {op:'weapon_alloc',node:id,mode:Number(set)} : {op:'alloc_node',node:id}];
      if (attr) edits.push({op:'node_attribute',node:id,attribute:{str:1,dex:2,int:3}[attr]});
      add('passive',name,[id,attr,set],{id,set,attr},edits);
    }

    const currentItems=active(owned.items), goalItems=active(guide.items);
    const item=(doc,id)=>doc.items.list.find(entry=>entry.id===id);
    const label=i=>i?.raw?.split(/\r?\n/,2)[1]?.trim();
    for (const slot of goalItems.slots) {
      if (!positive(slot.itemId)) continue;
      const name=slot.name, desired=item(guide,slot.itemId);
      const previous=currentItems.slots.find(s=>s.name===name), from=item(owned,previous?.itemId);
      if (!desired?.raw || !previous) {partial=true;continue;}
      if (from?.raw===desired.raw) continue;
      // Inactive swap weapons cannot affect the current skill.
      if (/^Weapon /.test(name) && (/ Swap$/.test(name)?2:/ Set 3$/.test(name)?3:1)!==(currentItems.weaponSet||1)) continue;
      const level=items.find(i=>i.item_id===slot.itemId && i.assigned_slots?.includes(name))?.level_req;
      add('gear',label(desired),[name,desired.raw],{slot:name,from:label(from),level},
        [{op:'item_add',slot:name,raw:desired.raw}]);
    }

    const groups=active(owned.skills).groups, wanted=active(guide.skills).groups;
    const unique=(array,id)=>array.filter(g=>groupId(g)===id).length===1;
    for (const goal of wanted) {
      const id=groupId(goal);
      if (!id) continue;
      const index=groups.findIndex(g=>groupId(g)===id), skill=goal.gems[0].nameSpec;
      if (!unique(wanted,id) || (index>=0 && !unique(groups,id))) {partial=true;continue;}
      // A missing primary skill has no comparable DPS baseline.
      if (index<0) {add('gem',skill,[id,'missing'],{missing:true});continue;}
      const before=groups[index].gems;
      const remaining=new Set(before.map((g,j)=>gemId(g)?j:-1).filter(j=>j>=0));
      const missing=[];
      for (const gem of goal.gems) {
        const match=gemId(gem);
        if (!match) continue;
        const j=[...remaining].find(n=>gemId(before[n])===match);
        if (j===undefined) {missing.push(gem);continue;}
        remaining.delete(j);
        const have=before[j];
        if (!positive(have.level) || !(have.level<gem.level)) continue;
        const level=have.level+1;
        add('gem',gem.nameSpec,[id,match,j,level],{skill,current:have.level,target:level},
          [{op:'gem_level',group:index+1,gem:j+1,value:level}]);
      }
      // Each preview edits exactly one socket. Never displace a support that
      // the target already uses, or silently borrow one from another skill.
      for (const gem of missing) {
        const j=remaining.values().next().value ?? before.length;
        remaining.delete(j);
        const key=[id,gemId(gem),j];
        const info={skill,from:before[j]?.nameSpec};
        if (j>=6 || groups.some((g,n)=>n!==index && groupId(g) &&
            g.gems.slice(1).some(other=>gemId(other)===gemId(gem)))) {
          add('gem',gem.nameSpec,key,info);
          continue;
        }
        const group=index+1, edits=[];
        if (before[j]) edits.push({op:'gem_remove',group,gem:j+1});
        edits.push({op:'gem_add',group,...(before[j]?{index:j+1}:{}),name:gem.nameSpec,
          ...(gem.gemId?{gem_id:gem.gemId}:{}),...(gem.skillId?{skill_id:gem.skillId}:{}),
          level:gem.level,quality:gem.quality});
        add('gem',gem.nameSpec,key,info,edits);
      }
    }
    return {list,partial};
  }

  function rank(list,priority) {
    const score=({gains})=>{
      if (!gains) return null;
      if (priority!=='both') return gains[priority];
      return Number.isFinite(gains.dps) && Number.isFinite(gains.defence) ? (gains.dps+gains.defence)/2 : null;
    };
    return list.filter(c=>Number.isFinite(score(c)) && score(c)>0).sort((a,b)=>score(b)-score(a));
  }

  function progress(storage,scope,hash) {
    const key='overexile:guidance:'+hash(JSON.stringify(scope));
    let records={};
    try {
      const saved=JSON.parse(storage.getItem(key));
      if (saved && typeof saved==='object' && !Array.isArray(saved)) records=saved;
    } catch {}
    return {
      get(id){const value=records[hash(id)];return ['done','dismissed'].includes(value)?value:undefined;},
      set(id,value) {
        const k=hash(id);
        if (value) records[k]=value;
        else delete records[k];
        try {storage.setItem(key,JSON.stringify(records));return true;} catch {return false;}
      }
    };
  }

  // Compare a fixed active skill and fixed character level. Adding a point
  // must not also earn a simulated level from the planner's auto-level option.
  function gain(a,b) {
    return Number.isFinite(a) && a>0 && Number.isFinite(b) && b>=0 ? 100*(b-a)/a : null;
  }
  function dps(row,minion) {
    const output=minion ? row.minion : row.outputs;
    return output?.CombinedDPS ?? output?.TotalDPS;
  }
  function usable(before,after) {
    const now=after.outputs, base=before.outputs;
    for (const stat of ['Str','Dex','Int']) {
      const req='Req'+stat;
      if (now[req+'Unmet'] && (!base[req+'Unmet'] || now[req]-now[stat]>base[req]-base[stat])) return false;
    }
    return ['SpiritUnreserved','ManaUnreserved','LifeUnreserved'].every(key=>
      !(now[key]<0 && now[key]<Math.min(base[key]??0,0)));
  }

  async function simulate(send,owned,guide,steps,signal,report,items) {
    if (owned?.game!==2 || !positive(owned.build.level)) throw Error('character');
    const main=active(guide.skills).groups[guide.build.mainSocketGroup-1];
    const groups=active(owned.skills).groups;
    const matches=groups.map((g,i)=>groupId(main) && groupId(g)===groupId(main) ? i : -1).filter(i=>i>=0);
    const comparable=matches.length===1;
    const base={...owned,build:{...owned.build,autoLevel:false}};
    if (comparable) base.build.mainSocketGroup=matches[0]+1;
    signal.throwIfAborted();
    const before=await send('loadDoc',{doc:base});
    if (!before?.ok || !before.outputs || before.view?.level!==base.build.level ||
        !scoring.sameNodes(before.view.nodes,tree(base).nodes)) throw Error('baseline');
    const canScore=comparable && before.main_skill?.group===base.build.mainSocketGroup;
    const {list:rows,partial}=changes(base,guide,steps,items);
    const result={partial,skill:canScore?before.main_skill.name:null,rows};
    const minion=before.main_skill?.minion;
    const pending=rows.filter(row=>{
      if (row.detail.level>base.build.level) row.requiredLevel=row.detail.level;
      return row.edits && !row.requiredLevel;
    });
    // Solved Exile applies each edit list independently to the same baseline.
    // Bound each batch so changing loadouts can interrupt a long comparison.
    for (let i=0;i<pending.length;i+=8) {
      signal.throwIfAborted();
      const batch=pending.slice(i,i+8), candidates=batch.map(row=>row.edits);
      const reply=await send('evalCandidates',{candidates,full:true});
      signal.throwIfAborted();
      if (!reply?.ok || !Array.isArray(reply.results) || reply.results.length!==batch.length)
        throw Error('candidate batch');
      batch.forEach((row,index)=>{
        const after=reply.results[index];
        if (!after?.ok || !after.outputs) {result.partial=true;return;}
        if (!usable(before,after)) {row.requirements=true;return;}
        row.gains={dps:canScore?gain(dps(before,minion),dps(after,minion)):null,
          defence:gain(before.outputs.TotalEHP,after.outputs.TotalEHP)};
        if (row.gains.defence==null || (canScore && row.gains.dps==null)) result.partial=true;
      });
      report?.(i+batch.length,pending.length);
    }
    return result;
  }

  async function evaluate(win,api,{profile,build,stage,steps},signal,report) {
    const guide=await scoring.guideDocument(win,api,build,signal);
    const selected=guideSelection(guide,build,stage);
    const items=win.__seModel?.items;
    const xml=await api.unpack(win,profile.code);
    signal.throwIfAborted();
    const calculator=api.engine(win);
    try {
      return await calculator.run(signal,async send=>{
        const loaded=await send('loadXml',{xml});
        if (!loaded?.ok) throw Error('profile');
        const owned=await send('exportDoc');
        if (!scoring.sameNodes(loaded.view?.nodes,tree(owned).nodes)) throw Error('character');
        const result=await simulate(send,owned,guide,steps,signal,report,Array.isArray(items)?items:[]);
        return {...result,selected};
      });
    } finally {calculator.close();}
  }
  return {changes,rank,simulate,guideSelection,progress,evaluate};
})();
if (typeof module==='object' && module.exports) module.exports=upgradeGuidance;

// Share one panel and calculation between the right sidebar and its dialog.
// A target or character change invalidates even a late worker response.
function createGuidancePanel(win,i18n,character,schedule,hash,calculate=upgradeGuidance.evaluate) {
  const doc=win.document,{t}=i18n;
  const el=(tag,text,cls)=>{
    const node=doc.createElement(tag);
    if (text) node.textContent=text;
    if (cls) node.className=cls;
    return node;
  };
  const button=(label,action)=>{
    const node=el('button',label);
    node.type='button';
    node.addEventListener('click',action);
    return node;
  };
  const tab=button('',()=>{
    if (open) return;
    previous=tab.parentElement.querySelector('button[aria-selected="true"]');
    previous?.setAttribute('aria-selected','false');
    tab.setAttribute('aria-selected','true');
    open=true;
    schedule();
  });
  tab.dataset.overexileGuidanceTab='';
  tab.setAttribute('role','tab');
  tab.id='oe-guidance-tab';
  tab.setAttribute('aria-controls','oe-guidance');
  tab.setAttribute('aria-selected','false');
  const label=el('span');
  tab.append(label);
  const panel=el('section');
  panel.id='oe-guidance';
  panel.setAttribute('role','tabpanel');
  panel.setAttribute('data-overexile-guidance','');
  panel.setAttribute('aria-labelledby',tab.id);
  const dialog=el('dialog');
  dialog.dataset.overexileGuidanceFullscreen='';
  dialog.setAttribute('aria-labelledby','oe-guidance-title');
  let open=false, job, lastPaint='', priority='both', kept=false, storage, body, previous;
  const pref='overexile:guidance-priority';
  try {
    storage=win.localStorage;
    const stored=storage.getItem(pref);
    if (['dps','defence','both'].includes(stored)) priority=stored;
  } catch {}
  function reset() {
    if (job) {
      win.clearTimeout(job.timer);
      job.controller.abort();
      job=null;
    }
    kept=false;
    lastPaint='';
  }
  function fullscreen(show) {
    const scroll=panel.querySelector('.oe-guidance-list'), offset=scroll?.scrollTop;
    if (show) {
      doc.body.append(dialog);
      dialog.append(panel);
      dialog.showModal();
      panel.querySelector('[data-guidance-close]')?.focus();
    } else {
      if (dialog.open) dialog.close();
      if (open && body?.isConnected) body.after(panel);
      dialog.remove();
      panel.querySelector('[data-guidance-fullscreen]')?.focus();
    }
    if (scroll) scroll.scrollTop=offset;
    schedule();
  }
  function close() {
    open=false;
    if (dialog.open) fullscreen(false);
    reset();
    panel.remove();
    tab.setAttribute('aria-selected','false');
    if (!tab.parentElement?.querySelector('button[aria-selected="true"]'))
      previous?.setAttribute('aria-selected','true');
    previous=null;
    schedule();
  }
  dialog.addEventListener('cancel',event=>{event.preventDefault();fullscreen(false);});
  dialog.addEventListener('click',event=>{if(event.target===dialog) fullscreen(false);});
  win.addEventListener('keydown',event=>{
    if (dialog.open && event.key==='Escape') {
      event.preventDefault();event.stopImmediatePropagation();fullscreen(false);
    }
  },true);
  doc.addEventListener('click',event=>{
    if (open && event.target.closest?.('[data-testid^="desk-rp-tab-"]')) close();
  },true);

  function mount(right) {
    const notes=right?.querySelector('[data-testid="desk-rp-tab-notes"]');
    body=right?.querySelector(':scope > .desk-rp-body');
    if (!notes || !body) {
      if (open) close();
      tab.remove();
      return;
    }
    if (tab.className!==notes.className) tab.className=notes.className;
    if (label.textContent!==t('Guidance')) label.textContent=t('Guidance');
    if (tab.previousElementSibling!==notes) notes.after(tab);
    if (open && !dialog.open && panel.previousElementSibling!==body) body.after(panel);
  }

  function begin(key,data) {
    reset();
    const item=job={key,profile:data.profile,controller:new win.AbortController()};
    item.timer=win.setTimeout(async()=>{
      const {signal}=item.controller;
      try {
        const result=await calculate(win,characterProfiles,data,signal,(done,total)=>{
          if (job===item) {item.count={done,total};schedule();}
        });
        if (job!==item) return;
        const scope=[data.realm,data.profile.identity || hash(data.profile.accountKey),data.build.id,result.selected.key];
        // Drafts share an ID, so scope them to the current document.
        if (data.build.id==='overexile-current-draft') scope.push(data.epoch,data.build.name,hash(data.token||''));
        item.progress=upgradeGuidance.progress(storage,scope,hash);
        item.result=result;
      } catch {
        if (job===item) item.failed=true;
      }
      schedule();
    },260);
  }

  function rowNode(row,saved,first) {
    const node=el('div','',first?'oe-upgrade oe-next':'oe-upgrade');
    const body=el('div'), detail=row.detail;
    const type=row.kind==='gear'?detail.slot : row.kind==='gem'?
      (detail.missing?t('Missing skill'):detail.skill || t('Skills')):t('Next passive');
    const title=detail.from ? detail.from+' → '+row.name : row.name;
    const suffix=detail.current ? t('Level {current} → {target}',detail) :
      row.kind==='passive' ? ['#'+detail.id,detail.attr?.toUpperCase(),detail.set && t('Weapon set {set}',detail)].filter(Boolean).join(' · ') : '';
    body.append(el('small',[first && t('Next upgrade'),type,suffix].filter(Boolean).join(' · ')),el('strong',title));
    const stats=el('div','','oe-upgrade-stats');
    const fmt=new Intl.NumberFormat(i18n.locale,{maximumFractionDigits:2,signDisplay:'exceptZero'});
    for (const [key,label] of [['dps','DPS'],['defence','EHP']]) {
      const value=row.gains?.[key];
      if (Number.isFinite(value)) stats.append(el('span',fmt.format(value)+'% '+label,
        value>0?'oe-gain':value<0?'oe-loss':''));
    }
    if (!stats.childNodes.length) stats.textContent=row.requiredLevel?t('Requires level {level}',{level:row.requiredLevel}):
      row.requirements?t('Requirements not met'):t('Unavailable');
    body.append(stats);
    const actions=el('div','','oe-upgrade-actions');
    const mark=value=>{
      job.unsaved=!job.progress.set(row.key,value);
      lastPaint='';
      schedule();
    };
    if (saved) actions.append(el('small',saved==='done'?t('Done'):t('Dismissed')),button(t('Restore'),()=>mark(null)));
    else actions.append(button(t('Done'),()=>mark('done')),button(t('Dismiss'),()=>mark('dismissed')));
    node.append(body,actions);
    return node;
  }

  function render(state,build,stage) {
    const result=job?.result;
    const paint=JSON.stringify([i18n.locale,priority,kept,state.status,state.canRefresh,build?.name,stage,
      job?.key,job?.failed,job?.count,!!result]);
    if (paint===lastPaint) return;
    lastPaint=paint;
    const heading=el('div','','oe-guidance-heading'), title=el('strong',t('Guidance'));
    title.id='oe-guidance-title';
    const refresh=button(t('Refresh now'),()=>{void character.refreshNow();schedule();});
    refresh.disabled=!state.canRefresh;
    const expand=button('',()=>fullscreen(true));
    expand.dataset.guidanceFullscreen='';
    expand.title=t('Full screen');
    expand.setAttribute('aria-label',expand.title);
    const icon=doc.createElementNS('http://www.w3.org/2000/svg','svg');
    icon.setAttribute('viewBox','0 0 24 24');
    icon.setAttribute('aria-hidden','true');
    const path=doc.createElementNS(icon.namespaceURI,'path');
    path.setAttribute('d','M15 3H21V9 M21 3L14 10 M9 21H3V15 M3 21L10 14');
    path.setAttribute('stroke','currentColor');
    path.setAttribute('stroke-width','2');
    path.setAttribute('fill','none');
    icon.append(path);expand.append(icon);
    const exit=button('×',()=>dialog.open?fullscreen(false):close());
    exit.dataset.guidanceClose='';
    exit.setAttribute('aria-label',t('Close guidance'));
    heading.append(title,refresh,expand,exit);
    const modes=el('div','','oe-guidance-modes');
    for (const [key,label] of [['dps','DPS'],['defence',t('Defenses')],['both',t('Best of both')]]) {
      const mode=button(label,()=>{
        priority=key;
        try {storage.setItem(pref,key);} catch {}
        schedule();
      });
      mode.dataset.guidancePriority=key;
      mode.setAttribute('aria-pressed',String(priority===key));
      modes.append(mode);
    }
    const context=el('div','','oe-guidance-context');
    if (state.status) context.append(el('small',state.status));
    if (build) context.append(el('div',[build.name,result?.selected.title || stage?.title].filter(Boolean).join(' → ')));
    panel.replaceChildren(heading,context,modes);
    const message=text=>panel.append(el('p',text));
    if (!state.profile) {
      if (!state.enabled) message(t('Character tracking is off.'));
      else if (!state.status) message(t('Refresh your character in Settings → OverExile → Current character.'));
      return;
    }
    if (!job) return message(t('Select a guide loadout.'));
    if (job.failed) {
      message(t('Could not compare this loadout.'));
      panel.append(button(t('Retry'),()=>{reset();schedule();}));
      return;
    }
    if (!result) {
      message(t('Checking upgrades…')+(job.count?' '+job.count.done+' / '+job.count.total:''));
      return;
    }
    const hidden=result.rows.filter(row=>job.progress.get(row.key));
    const available=result.rows.filter(row=>!job.progress.get(row.key));
    const ranked=upgradeGuidance.rank(available,priority);
    const others=available.filter(row=>!ranked.includes(row));
    const bar=el('div','','oe-guidance-heading');
    bar.append(el('small',result.skill ? result.skill+' · DPS / EHP' : t('Guide skill unavailable')));
    if (hidden.length) bar.append(button(kept?t('Back'):t('Done or dismissed · {count}',{count:hidden.length}),()=>{
      kept=!kept;schedule();
    }));
    else kept=false;
    panel.append(bar);
    if (job.unsaved) message(t('Could not save progress.'));
    if (result.partial) message(t('Some changes could not be checked.'));
    const list=el('div','','oe-guidance-list');
    panel.append(list);
    if (kept) {
      for (const item of hidden) list.append(rowNode(item,job.progress.get(item.key)));
      return;
    }
    if (!ranked.length) list.append(el('p',t('No measured upgrade for this priority.')));
    for (const [i,item] of ranked.entries()) list.append(rowNode(item,null,i===0));
    if (others.length) {
      const more=el('details');
      more.append(el('summary',t('Other guide changes · {count}',{count:others.length})));
      for (const item of others) more.append(rowNode(item));
      list.append(more);
    }
  }

  function sync(build,stage,steps,model,realm,visible=true) {
    if (!open || !panel.isConnected) return null;
    // The native overlay keeps the planner mounted between game screens.
    if (!visible) {
      if (job && !job.result) reset();
      return null;
    }
    const state=character.guidanceState(), profile=state.profile;
    const ready=profile && build?.game==='poe2' && stage && model?.loaded && model.game===build.game &&
      !model.pending && !model.error && !model.optimistic && model.rev===model.replyRev;
    if (!ready) {
      // The comparison hides the profile during a refresh. Reuse its results
      // if the refresh confirms the same profile and loadout.
      if (job && !state.refreshing) reset();
    } else {
      const key=JSON.stringify([realm,build.id,build.tree_version,build.nodes,stage,steps,model.docEpoch,model.rev,model.token]);
      if (job?.key!==key || job.profile!==profile)
        begin(key,{build,profile,stage,steps,realm,epoch:model.docEpoch,token:model.token});
    }
    render(state,build,stage);
    return panel;
  }
  return {mount,sync,get open(){return open;}};
}
