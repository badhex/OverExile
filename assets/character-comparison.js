const currentFormats=new Map();
function currentStat(current, planned, definition, locale, fixed) {
  if (!Number.isFinite(current) || !Number.isFinite(planned)) return null;
  const format=/^(\+)?(?:\.(\d+))?([df])(%%|[ms])?$/.exec(definition?.fmt || '');
  if (!format) return null;
  const digits=format[3]==='d'?0:Number(format[2]??6);
  const displayed=n=>{
    const value=n*(definition.pc || definition.mod ? 100:1)-(definition.mod ? 100:0);
    if (format[3]==='d') return Math.trunc(value) || 0;
    return Number(typeof fixed==='function' ? fixed(value,digits) : value.toFixed(digits));
  };
  const actual=displayed(current),delta=actual-displayed(planned);
  if (!Number.isFinite(delta)) return null;
  function number(n,places,signed) {
    const key=JSON.stringify([locale,places,signed]);
    if (!currentFormats.has(key)) currentFormats.set(key,new Intl.NumberFormat(locale,{
      minimumFractionDigits:places??0,maximumFractionDigits:places??6,signDisplay:signed,
    }));
    return currentFormats.get(key).format(n);
  }
  return {value:current,display:number(actual,digits,format[1]?'always':'auto')+(format[4]||'').replace('%%','%'),
    difference:delta?number(delta,null,'exceptZero'):''};
}

// The DPS headline uses Intl rounding, with hundredths only below one.
// Keep its numeric comparison independent of the chosen decimal separator.
const smallDps=new Intl.NumberFormat('en-US',{maximumFractionDigits:2});
function headlineStat(current, planned, locale) {
  const rounded=n=>Math.abs(n)<1 ? Number(smallDps.format(n)) : Math.round(n);
  return currentStat(rounded(current),rounded(planned),{fmt:'.2f'},locale);
}

function rowStat(row, definition, metrics, locale, fixed) {
  if (!definition?.stat || definition.stat!==row?.key) return null;
  const hand=definition.stat==='MainHand'?'MH':definition.stat==='OffHand'?'OH':null;
  const key=definition.childStat ? hand && hand+definition.childStat : definition.stat;
  const outputs=metrics?.[row.actor];
  const result=currentStat(outputs?.[key],row.value,definition,locale,fixed);
  const excess=outputs?.[definition.overCapStat];
  if (result && Number.isFinite(excess) && excess>0) result.display+=' (+'+Math.trunc(excess)+'%)';
  return result;
}

// Own the reference by account and character. A planner document change only
// invalidates the displayed comparison and never schedules an account request.
function createCharacterComparison(win, game, i18n, switchTrack, fingerprint, library, api = characterProfiles) {
  const doc = win.document, prefix = 'overexile:poe2:current:', {bind,t} = i18n;
  const read = (key, fallback) => { try {return JSON.parse(win.localStorage.getItem(prefix+key)) ?? fallback;} catch {return fallback;} };
  const write = (key,value) => win.localStorage.setItem(prefix+key,JSON.stringify(value));
  const validMinutes = n => n >= 1 && Number.isSafeInteger(n) && Number.isSafeInteger(n * 60000);
  const period = read('minutes',15);
  let minutes = validMinutes(period) ? period : 15, enabled = read('enabled',true) === true;
  let collapsed=read('collapsed',false)===true;
  let present = false, route = false, timer, started = false, nextAt = 0, blockedUntil = Number(read('blocked',0)) || 0;
  let fetchJob = null, compareJob = null, requestedSkill = '', profile = null, metrics = null;
  let sidebarVisible=true;
  let linkChanged = false;
  let roster = null, choice = null;
  // The host needs to notice a different character, never the account,
  // character ID, name or the persistent library fingerprint.
  let playerSession=win.Date.now();
  let section, toggle, picker, interval, refreshButton, link, status, message = '';
  const elements = new Set(), comparisonCache = new Map(), toggleIcons = new WeakMap();
  let calculator, presentation, loadingPresentation, lastRows, rowsById, rowsByStat;
  let retryPresentationAt=0;
  const headlines=new WeakMap();
  const tooltip=typeof characterTooltip!=='undefined' ? characterTooltip.controller(win,i18n) : null;
  let sheetJob;
  function clearSheet() {
    tooltip?.close();
    sheetJob?.controller.abort();sheetJob=null;
  }
  function fetchSheet(source) {
    if (sheetJob?.source===source) return sheetJob.promise;
    sheetJob?.controller.abort();
    const controller=new win.AbortController();
    const promise=api.breakdowns(win,getEngine(),profile,source,controller.signal).catch(error=>{
      if (sheetJob?.controller===controller) sheetJob=null;
      throw error;
    });
    sheetJob={source,controller,promise};
    return promise;
  }
  const getEngine = () => calculator ||= api.engine(win);
  const messages = {link:'Connect Path of Exile in Builds → Import to refresh your character.',
    noCharacter:'The account has no active PoE2 character.', limit:'Path of Exile asked us to wait. Try again after {time}.',
    fetch:'Character refresh failed. Try again.', storage:'The browser could not save the character profile.',
    engine:'The character calculator is unavailable. Try refreshing again.'};
  const time = n => new Date(n).toLocaleTimeString(i18n.locale,{hour:'2-digit',minute:'2-digit'});
  const setText = (el,value) => { if (el.textContent !== value) el.textContent = value; };
  const setFlag = (el,key,value) => { if (el[key] !== value) el[key]=value; };
  const active = () => route && present && enabled;

  function dropComparison() {
    clearSheet();
    compareJob?.abort(); compareJob=null; requestedSkill=''; metrics=null;
    comparisonCache.clear();
    for (const el of elements) removeElement(el);
    elements.clear();
  }
  function useProfile(value) {
    if (value && (profile?.identity!==value.identity || profile?.accountKey!==value.accountKey ||
        profile?.rosterId!==value.rosterId)) playerSession++;
    if (profile?.identity === value?.identity && profile?.code === value?.code && profile?.base?.weapon===value?.base?.weapon) {profile=value;return;}
    dropComparison(); profile=value;
  }
  const sameCharacter = (a,b) => a?.account===b?.account && a?.name===b?.name && a?.id===b?.id;
  function showRoster() {
    if (!picker) return;
    const automatic=doc.createElement('option');
    automatic.value='';bind(automatic,'textContent','Automatic (last played)');
    picker.replaceChildren(automatic);
    for (const who of roster?.characters || []) {
      const option=doc.createElement('option');
      option.value=option.textContent=who.name;picker.append(option);
    }
    picker.value=choice?.character.name || '';
    picker.hidden=!roster?.characters.length || (roster.characters.length===1 && !!roster.active);
  }
  function setRoster(next) {
    // A manual choice bridges a delayed last-played flag. Resume following the
    // account on its next switch, and never carry a choice into another account.
    if (choice && (!next?.characters.some(c=>sameCharacter(c,choice.character)) ||
        (next.active && !sameCharacter(next.active,choice.lastPlayed)))) choice=null;
    roster=next;
    showRoster();
  }
  function schedule() {
    win.clearTimeout(timer);
    if (!active() || fetchJob) return;
    const remaining = Math.max(0, Math.max(nextAt,blockedUntil) - win.Date.now());
    // Browser timers take a signed 32-bit delay. Wake long intervals in parts.
    timer = remaining > 2147483647 ? win.setTimeout(schedule,2147483647) : win.setTimeout(() => void refresh('timer'),remaining);
  }
  function cancel() {
    win.clearTimeout(timer); fetchJob?.abort(); fetchJob=null;
    setRoster(null);
    dropComparison(); profile=null; started=false; message='';linkChanged=false;
  }
  function reconcile() {
    if (!active()) {if (started || fetchJob || profile) cancel();return;}
    if (!started && win.__seModel?.loaded) {started=true;nextAt=0;schedule();}
  }
  function characterStatus() {
    return !enabled ? '' : !present ? t('Waiting for PoE2.') : fetchJob ? t('Refreshing character…') :
      messages[message] ? t(messages[message],{time:time(blockedUntil)}) :
      profile ? t('{name} · refreshed at {time}',{name:profile.name,time:time(profile.fetched)}) : '';
  }
  function lastPlayedAscendancy() {
    if (!active() || fetchJob || message || !profile || !roster?.active ||
        win.Date.now()>=profile.fetched+minutes*60000 ||
        profile.accountKey!==JSON.stringify([roster.active.account,roster.active.name])) return null;
    return profile.summary?.ascendancy || null;
  }
  function playerPassives() {
    const who=roster?.active, tree=profile?.passives;
    if (!active() || message || !tree || !who || profile.accountKey!==JSON.stringify([who.account,who.name]) ||
        (who.id && profile.rosterId!==who.id) || !Number.isInteger(tree.tree_version) ||
        tree.tree_version<=0 || tree.tree_version>0xffffffff || !Array.isArray(tree.nodes) ||
        tree.nodes.length>512 || !tree.nodes.every((n,i)=>Number.isInteger(n) && n>0 && n<=0xffffffff &&
          (i===0 || n>tree.nodes[i-1]))) return null;
    return {session:playerSession,tree_version:tree.tree_version,nodes:tree.nodes};
  }
  function guidanceState() {
    // The roster may have changed even when the previous profile is still
    // cached for the stats sidebar. Never label those gems as current.
    const ready=active() && !fetchJob && !message && win.Date.now()>=blockedUntil;
    return {enabled,status:characterStatus(),profile:ready ? profile : null,refreshing:!!fetchJob,
      canRefresh:active() && !fetchJob && win.Date.now()>=blockedUntil};
  }
  function gemState() {
    const {enabled,status,profile}=guidanceState();
    return {enabled,status,gems:profile?.gems ?? null};
  }
  function syncSettings() {
    if (!section) return;
    setFlag(section,'hidden',!route);
    if (toggle.getAttribute('aria-checked')!==String(enabled)) toggle.setAttribute('aria-checked',String(enabled));
    setFlag(interval,'disabled',!enabled);
    if (doc.activeElement !== interval && interval.value!==String(minutes)) interval.value=String(minutes);
    setFlag(refreshButton,'disabled',!enabled || !present || !!fetchJob || win.Date.now()<blockedUntil);
    setFlag(picker,'disabled',refreshButton.disabled);
    setFlag(link,'hidden',message !== 'link' || !enabled);
    setText(status,characterStatus());
  }
  function characterInputs(c) {
    // Experience and presence change throughout a zone without changing the
    // build. Passive hashes are a set, but skill and socket order matters.
    const {experience,current,lastActive,online,...inputs}=c;
    if (Array.isArray(inputs.passives?.hashes)) inputs.passives={...inputs.passives,
      hashes:[...inputs.passives.hashes].sort((a,b)=>a-b)};
    // The API can return object members in any order. Only store the compact
    // fingerprint alongside the local profile, never the raw API response.
    return fingerprint(JSON.stringify(inputs,(_,value)=>
      value && typeof value==='object' && !Array.isArray(value)
        ? Object.fromEntries(Object.keys(value).sort().map(k=>[k,value[k]])) : value));
  }
  async function refresh(reason) {
    if (!active() || fetchJob || win.Date.now()<blockedUntil) return;
    const controller=new win.AbortController(), signal=controller.signal;
    const manual = reason !== 'timer' || linkChanged;
    if (manual) retryPresentationAt=0;
    linkChanged = false;
    fetchJob=controller; win.clearTimeout(timer); message='';syncSettings();
    const deadline=win.setTimeout(() => controller.abort(),105000);
    try {
      const last = profile || read('last',null);
      const due = !last || win.Date.now() >= last.fetched + minutes * 60000;
      if (reason !== 'choice') {
        const nextRoster=await api.roster(win,signal,manual || due);
        signal.throwIfAborted();
        setRoster(nextRoster);
      }
      const who = choice?.character || roster?.active;
      if (!who) throw api.failure('noCharacter');
      // Use the roster identity only. Neither the loaded guide nor its class or
      // selected build name participates in reference selection.
      const accountKey=JSON.stringify([who.account,who.name]);
      if (profile && profile.accountKey !== accountKey) useProfile(null);
      const cached=last;
      if (cached?.accountKey === accountKey && (!who.id || cached.rosterId === who.id) && cached.base && cached.code && Array.isArray(cached.effects)) {
        useProfile(cached);
        if (!manual && Object.hasOwn(cached,'passives') && win.Date.now() < cached.fetched + minutes*60000) {
          nextAt=cached.fetched+minutes*60000;return;
        }
      } else useProfile(null);
      const c=await api.character(win,who,signal,!!choice);
      signal.throwIfAborted();
      const inputKey=characterInputs(c);
      const rosterId=who.id || c.id || null;
      if (profile && profile.accountKey===accountKey && profile.rosterId===rosterId && profile.inputKey===inputKey) {
        // Keep the profile identity, skill cache and guidance scores intact.
        // A manual refresh can still restore a missing device-library copy.
        if (manual) await api.save(win,profile,signal,library,fingerprint);
        signal.throwIfAborted();
        profile.fetched=win.Date.now();
        write('last',profile);
        nextAt=profile.fetched+minutes*60000;
        return;
      }
      const next=await api.snapshot(win,getEngine(),who,c,signal);
      signal.throwIfAborted();
      next.identity=fingerprint(next.whoKey); delete next.whoKey;
      next.accountKey=accountKey;next.rosterId=rosterId;next.inputKey=inputKey;
      await api.save(win,next,signal,library,fingerprint);
      signal.throwIfAborted();
      if (manual && !metrics) {requestedSkill='';comparisonCache.clear();}
      useProfile(next);write('last',next);
      nextAt=next.fetched+minutes*60000;
    } catch (error) {
      if (fetchJob !== controller) return;
      message=Object.hasOwn(messages,error?.code) ? error.code : error?.name==='QuotaExceededError' ? 'storage' : 'fetch';
      if (message==='link' || message==='noCharacter') useProfile(null);
      if (message==='link') setRoster(null);
      if (message==='limit') {
        blockedUntil=win.Date.now()+Math.max(60000,error.wait || 60000);
        try {write('blocked',blockedUntil);} catch {}
      }
      nextAt=win.Date.now()+minutes*60000;
    } finally {
      win.clearTimeout(deadline);
      if (fetchJob===controller) {
        fetchJob=null;
        syncSettings();render();schedule();
      }
    }
  }

  function settings() {
    if (section) return section;
    section=doc.createElement('div');section.dataset.overexileCharacterSettings='';
    const heading=doc.createElement('h4');bind(heading,'textContent','Current character');
    toggle=doc.createElement('button');toggle.type='button';toggle.setAttribute('role','switch');
    toggle.dataset.overexileCharacterEnabled='';
    toggle.append(switchTrack(),i18n.node('Track active PoE2 character'));
    toggle.onclick=() => {
      enabled=!enabled;write('enabled',enabled);
      reconcile();syncSettings();render();
    };
    picker=doc.createElement('select');picker.dataset.overexileCharacterChoice='';
    bind(picker,'aria-label','Current character');
    picker.onchange=()=>{
      if (!active() || picker.disabled || !roster) return;
      const character=roster.characters.find(c=>c.name===picker.value);
      choice=character ? {character,lastPlayed:roster.active} : null;
      void refresh('choice');
    };
    showRoster();
    const label=doc.createElement('label');label.append(i18n.node('Check every (minutes)'));
    interval=doc.createElement('input');interval.type='number';interval.min='1';interval.step='1';label.append(interval);
    interval.onchange=() => {
      const value=interval.valueAsNumber;
      if (!validMinutes(value)) {interval.reportValidity();return;}
      minutes=value;write('minutes',minutes);
      nextAt=(profile?.fetched || win.Date.now())+minutes*60000;schedule();
    };
    refreshButton=doc.createElement('button');refreshButton.type='button';refreshButton.dataset.overexileCharacterRefresh='';
    bind(refreshButton,'textContent','Refresh now');refreshButton.onclick=() => void refresh('button');
    link=doc.createElement('a');link.setAttribute('href','/api/auth/poe/start?returnTo='+encodeURIComponent(win.location.pathname));
    bind(link,'textContent','Connect Path of Exile');
    status=doc.createElement('p');status.setAttribute('role','status');
    section.append(heading,toggle,picker,label,refreshButton,status,link);syncSettings();return section;
  }

  function getMetrics(sel) {
    const key=sel ? JSON.stringify([sel.skill,sel.part,sel.weapon]) : '';
    if (requestedSkill===key) return;
    clearSheet();
    compareJob?.abort();compareJob=null;requestedSkill=key;metrics=null;
    if (!sel || !profile || !profile.effects.some(e=>e.skill===sel.skill)) return;
    if (comparisonCache.has(key)) {metrics=comparisonCache.get(key);return;}
    const controller=new win.AbortController();compareJob=controller;
    api.compareSkill(win,getEngine(),profile,sel,controller.signal).then(result=>{
      if (compareJob!==controller) return;
      if (comparisonCache.size>=24) comparisonCache.delete(comparisonCache.keys().next().value);
      comparisonCache.set(key,result);metrics=result;
    }).catch(()=>{}).finally(()=>{
      if (compareJob===controller) {compareJob=null;render();}
    });
  }

  // These defenses and attributes are meaningful even if the chosen guide
  // skill is absent. Offensive rows must belong to the same skill and part.
  const independent=/^(?:Str|Dex|Int|Life|Mana|Spirit|EnergyShield|Armour|Evasion|FireResist|ColdResist|LightningResist|ChaosResist|TotalEHP|EffectiveHitPool|MovementSpeedMod|PhysicalDamageReduction|BlockChance|SpellBlockChance)(?:$|Unreserved$|Reserved$|Regen(?:Rate)?$|Max$)/;
  function removeElement(el) {
    tooltip?.forget(el);
    if (el.dataset.overexileCurrentCell==='headline') {
      el.parentElement?.removeAttribute('data-overexile-current-heading');
      el.parentElement?.removeAttribute('data-overexile-current-anchor');
    }
    el.remove();
  }

  function columnButton(anchor, used) {
    const heading=anchor.querySelector('.desk-hd-top') ||
      (anchor.matches('[data-testid="pob-main-skill"]') && anchor.querySelector('p')?.parentElement) || anchor;
    let button=heading.querySelector(':scope > [data-overexile-current-toggle]');
    if (!button) {
      button=doc.createElement('button');button.type='button';button.dataset.overexileCurrentToggle='';
      button.onclick=event=>{
        event.stopPropagation();
        collapsed=!collapsed;
        if (collapsed) clearSheet();
        try {write('collapsed',collapsed);} catch {}
        render();
      };
      heading.append(button);elements.add(button);
    }
    used.add(button);
    const native=doc.querySelector('button[data-testid="desk-toggle-side"]'), icon=native?.querySelector('svg');
    const classes=native?.className || '';
    if (button.className!==classes) button.className=classes;
    if (!button.firstElementChild || toggleIcons.get(button)!==icon) {
      if (icon) button.replaceChildren(icon.cloneNode(true));
      // The PoB and drawer layouts can render without the desktop toolbar.
      else button.innerHTML='<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="2"/><path d="M9 3v18"/></svg>';
      toggleIcons.set(button,icon);
    }
    const expanded=String(!collapsed), label=t(collapsed?'Expand Current column':'Collapse Current column');
    if (button.getAttribute('aria-expanded')!==expanded) {
      button.setAttribute('aria-expanded',expanded);button.setAttribute('aria-pressed',expanded);
    }
    if (button.title!==label) {button.title=label;button.setAttribute('aria-label',label);}
  }

  function cell(parent,header,stat,used) {
    let el=Array.from(parent.children).find(child=>child.hasAttribute('data-overexile-current-cell'));
    if (!el) {
      el=doc.createElement('span');el.dataset.overexileCurrentCell=header?'headline':'row';
      if (header) {
        parent.setAttribute('data-overexile-current-anchor','');
        const h=doc.createElement('small');bind(h,'textContent','Current');
        el.append(h);
      }
      el.append(doc.createElement('span'));
      // Some themes target the native number with :last-child.
      parent.insertBefore(el,header ? null : parent.children[1] || null);elements.add(el);
    }
    used.add(el);
    if (header) {
      parent.toggleAttribute('data-overexile-current-heading',!collapsed);
      columnButton(parent,used);
    }
    const value=stat?.difference || '',sign=value ? (value.includes('+')?'positive':'negative') : '';
    if (el.dataset.sign!==sign) el.dataset.sign=sign;
    setText(el.lastElementChild,value);
    if (tooltip) tooltip.bind(el,stat,fetchSheet,profile?.name);
  }

  function heroStat(hero) {
    if (!presentation || !metrics || !hero.dataset.dpsValue || hero.textContent.trim()==='—' ||
        hero.dataset.lane==='mercenary' || hero.closest('[data-headline-source="mercenary"],[data-headline-stale="true"],[data-merc-working="true"]')) return '';
    const full=hero.dataset.lane==='full' || !!hero.closest('[data-breakdown-keys="FullDPS"]');
    let modes=headlines.get(metrics);
    if (!modes) {modes=new Map();headlines.set(metrics,modes);}
    if (!modes.has(full)) {
      try {modes.set(full,presentation.headline(metrics,full));} catch {modes.set(full,null);}
    }
    const current=modes.get(full);
    const average=hero.dataset.metric==='average-hit' || !!hero.closest('[data-breakdown-keys="AverageHit"]');
    if (!current || !!current.averageHit!==average) return '';
    const planned=Number(hero.dataset.dpsValue);
    const stat=headlineStat(current.value,planned,i18n.locale);
    if (!stat) return null;
    return {...stat,value:current.value,display:presentation.dpsFormat(current.value),source:metrics,actor:current.actor,
      label:full?'Full DPS':average?'Average hit':'Skill DPS',keys:full?['FullDPS']:presentation.dpsKeys(average),
      full,alt:current.dotCap?.capped};
  }

  // Classic identifies regular rows by calculation ID. Compact rows and
  // Nostalgia instead identify the stat on the row, its label or its wrapper.
  const compactStats={
    'sidebar-attr-str':'Str','sidebar-attr-dex':'Dex','sidebar-attr-int':'Int',
    'sidebar-vital-life':'Life','sidebar-vital-mana':'Mana','sidebar-vital-spirit':'Spirit',
    'sidebar-vital-es':'EnergyShield','var(--wb-fire)':'FireResist','var(--wb-cold)':'ColdResist',
    'var(--wb-light)':'LightningResist','var(--wb-chaos)':'ChaosResist'
  };
  function compactStat(row) {
    const id=row.closest('[data-testid^="sidebar-poe2-"]')?.dataset.testid;
    if (id) return id.slice('sidebar-poe2-'.length);
    const attribute=row.querySelector('[data-sidebar-attribute-value]')?.dataset.testid;
    const resist=row.querySelector('[data-resist-label]')?.style.getPropertyValue('--row-ink').trim();
    return compactStats[attribute || resist || row.dataset.testid] || row.dataset.breakdownKeys;
  }

  function render() {
    if (!active() || !sidebarVisible) return;
    const model=win.__seModel, used=new Set();
    const sidebars=doc.querySelectorAll('[data-testid="stats-sidebar"]');
    if (profile && model?.loaded && sidebars.length) {
      if (!presentation && !loadingPresentation && api.presentation && win.Date.now()>=retryPresentationAt) {
        loadingPresentation=api.presentation(win).catch(()=>null).then(value=>{
          loadingPresentation=null;
          if (!value) {
            retryPresentationAt=win.Date.now()+5000;
            return;
          }
          presentation=value;
          render();
        });
      }
      const confirmed=!model.pending && !model.error && model.rev===model.replyRev;
      const selection=api.selection(model);
      if (!collapsed) getMetrics(selection);
      const rows=model.stats?.poe2_display_stats;
      if (rows!==lastRows) {
        rowsById=new Map();rowsByStat=new Map();lastRows=rows;
        for (const row of Array.isArray(rows)?rows:[]) {
          rowsById.set(row.id,row);
          if (row.actor==='player') rowsByStat.set(row.key,rowsByStat.has(row.key)?null:row);
        }
      }
      for (const side of sidebars) {
        const hero=side.querySelector('[data-testid="desk-hero-dps"],[data-testid="sidebar-hero-dps-value"]');
        const anchor=hero?.closest('[data-testid="sidebar-hero-card"],[data-testid="sidebar-hero-row"]') ||
          hero?.parentElement || side.querySelector('[data-testid="pob-main-skill"]');
        if (!anchor) continue;
        cell(anchor,true,!collapsed && confirmed && hero?heroStat(hero):null,used);
        if (collapsed) continue;
        for (const row of side.querySelectorAll('[data-sidebar-stat-row]')) {
          const calculated=rowsById?.get(row.dataset.row);
          const identity=calculated?.key || compactStat(row);
          const shown=Number(row.dataset.breakdownShown ?? row.dataset.value);
          const named=rowsByStat?.get(identity);
          const descriptor=calculated || (named && (!Number.isFinite(shown) || named.value===shown) ? named:null);
          const key=descriptor?.key || identity;
          if (!key) continue;
          const source=metrics || ((!selection || profile.base.weapon===selection.weapon) && independent.test(key) ? profile.base:null);
          let stat=null;
          if (confirmed && descriptor) {
            const definition=presentation?.[descriptor.actor]?.[descriptor.id.split(':')[1]];
            stat=rowStat(descriptor,definition,source,i18n.locale,presentation?.fixed);
          } else if (confirmed && /^(?:Str|Dex|Int|Life|Mana|Spirit|EnergyShield|(?:Fire|Cold|Lightning|Chaos)Resist)$/.test(key) && Number.isFinite(shown)) {
            stat=currentStat(source?.player?.[key],shown,{fmt:key.endsWith('Resist')?'d%%':'d'},i18n.locale);
          }
          cell(row,false,stat && {...stat,source,actor:descriptor?.actor || 'player',
            label:row.dataset.breakdownLabel || descriptor?.label || key,
            keys:row.dataset.breakdownKeys?.split(',') || (Array.isArray(descriptor?.keys) && descriptor.keys.length ? descriptor.keys : [key])},used);
        }
      }
    }
    for (const el of elements) if (!used.has(el)) {removeElement(el);elements.delete(el);}
  }
  function mount(visible=sidebarVisible) {
    if (!visible && sidebarVisible) {
      clearSheet();
      if (compareJob) {compareJob.abort();compareJob=null;requestedSkill='';}
    }
    sidebarVisible=visible;
    route=game()==='poe2';
    if (route && enabled) getEngine();
    reconcile();syncSettings();render();
  }
  win.addEventListener('se:poe-link-claimed',() => {
    if (!active()) return;
    cancel();linkChanged=true;reconcile();syncSettings();
  });
  win.addEventListener('pagehide',()=>{cancel();calculator?.close();calculator=null;});
  return {settings,mount,gemState,guidanceState,refreshNow:()=>refresh('manual'),lastPlayedAscendancy,playerPassives,
    setPresence(value){present=value===true;mount();}};
}
if (typeof module === 'object' && module.exports) module.exports={createCharacterComparison,currentStat,rowStat,headlineStat};
