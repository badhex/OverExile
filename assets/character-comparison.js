// Own the reference by account and character. A planner document change only
// invalidates the displayed comparison and never schedules an account request.
function createCharacterComparison(win, game, i18n, switchTrack, fingerprint, library, api = characterProfiles) {
  const doc = win.document, prefix = 'overexile:poe2:current:', {bind,t} = i18n;
  const read = (key, fallback) => { try {return JSON.parse(win.localStorage.getItem(prefix+key)) ?? fallback;} catch {return fallback;} };
  const write = (key,value) => win.localStorage.setItem(prefix+key,JSON.stringify(value));
  const validMinutes = n => n >= 1 && Number.isSafeInteger(n) && Number.isSafeInteger(n * 60000);
  const period = read('minutes',15);
  let minutes = validMinutes(period) ? period : 15, enabled = read('enabled',true) === true;
  let present = false, route = false, timer, started = false, nextAt = 0, blockedUntil = Number(read('blocked',0)) || 0;
  let fetchJob = null, compareJob = null, requestedSkill = '', profile = null, metrics = null;
  let linkChanged = false;
  let section, toggle, interval, refreshButton, link, status, message = '';
  const cells = new Set(), comparisonCache = new Map();
  let calculator, formatter, formattedLocale;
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
    compareJob?.abort(); compareJob=null; requestedSkill=''; metrics=null;
    comparisonCache.clear();
    for (const cell of cells) removeCell(cell);
    cells.clear();
  }
  function useProfile(value) {
    if (profile?.identity === value?.identity && profile?.code === value?.code) {profile=value;return;}
    dropComparison(); profile=value;
  }
  function schedule() {
    win.clearTimeout(timer);
    if (!active() || fetchJob) return;
    const remaining = Math.max(0, Math.max(nextAt,blockedUntil) - win.Date.now());
    // Browser timers take a signed 32-bit delay. Wake long intervals in parts.
    timer = remaining > 2147483647 ? win.setTimeout(schedule,2147483647) : win.setTimeout(() => void refresh(false),remaining);
  }
  function cancel() {
    win.clearTimeout(timer); fetchJob?.abort(); fetchJob=null;
    dropComparison(); profile=null; started=false; message='';linkChanged=false;
  }
  function reconcile() {
    if (!active()) {if (started || fetchJob || profile) cancel();return;}
    if (!started && win.__seModel?.loaded) {started=true;nextAt=0;schedule();}
  }
  function syncSettings() {
    if (!section) return;
    setFlag(section,'hidden',!route);
    if (toggle.getAttribute('aria-checked')!==String(enabled)) toggle.setAttribute('aria-checked',String(enabled));
    setFlag(interval,'disabled',!enabled);
    if (doc.activeElement !== interval && interval.value!==String(minutes)) interval.value=String(minutes);
    setFlag(refreshButton,'disabled',!enabled || !present || !!fetchJob || win.Date.now()<blockedUntil);
    setFlag(link,'hidden',message !== 'link' || !enabled);
    const label=!enabled ? '' : !present ? t('Waiting for PoE2.') : fetchJob ? t('Refreshing character…') :
      messages[message] ? t(messages[message],{time:time(blockedUntil)}) :
      profile ? t('{name} · refreshed at {time}',{name:profile.name,time:time(profile.fetched)}) : '';
    setText(status,label);
  }
  async function refresh(manual) {
    if (!active() || fetchJob || win.Date.now()<blockedUntil) return;
    const controller=new win.AbortController(), signal=controller.signal;
    const relinked = linkChanged;
    linkChanged = false;
    fetchJob=controller; win.clearTimeout(timer); message='';syncSettings();
    const deadline=win.setTimeout(() => controller.abort(),105000);
    try {
      const last = profile || read('last',null);
      const due = !last || win.Date.now() >= last.fetched + minutes * 60000;
      const who = await api.roster(win,signal,manual || due || relinked);
      signal.throwIfAborted();
      // Use the roster identity only. Neither the loaded guide nor its class or
      // selected build name participates in reference selection.
      const accountKey=JSON.stringify([who.account,who.name]);
      if (profile && profile.accountKey !== accountKey) useProfile(null);
      const cached=last;
      if (cached?.accountKey === accountKey && (!who.id || cached.rosterId === who.id) && cached.base && cached.code && Array.isArray(cached.effects)) {
        useProfile(cached);
        if (!manual && win.Date.now() < cached.fetched + minutes*60000) {
          nextAt=cached.fetched+minutes*60000;return;
        }
      } else useProfile(null);
      const c=await api.character(win,who,signal);
      const next=await api.snapshot(win,getEngine(),who,c,signal);
      signal.throwIfAborted();
      next.identity=fingerprint(next.whoKey); delete next.whoKey;
      next.accountKey=accountKey;next.rosterId=who.id || c.id || null;
      await api.save(win,next,signal,library,fingerprint);
      signal.throwIfAborted();
      if (manual && !metrics) {requestedSkill='';comparisonCache.clear();}
      useProfile(next);write('last',next);
      nextAt=next.fetched+minutes*60000;
    } catch (error) {
      if (fetchJob !== controller) return;
      message=Object.hasOwn(messages,error?.code) ? error.code : error?.name==='QuotaExceededError' ? 'storage' : 'fetch';
      if (message==='link' || message==='noCharacter') useProfile(null);
      if (message==='limit') {
        blockedUntil=win.Date.now()+Math.max(60000,error.wait || 60000);
        try {write('blocked',blockedUntil);} catch {}
      }
      nextAt=win.Date.now()+minutes*60000;
    } finally {
      win.clearTimeout(deadline);
      if (fetchJob===controller) {
        fetchJob=null;
        if (linkChanged) nextAt=0;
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
    const label=doc.createElement('label');label.append(i18n.node('Check every (minutes)'));
    interval=doc.createElement('input');interval.type='number';interval.min='1';interval.step='1';label.append(interval);
    interval.onchange=() => {
      const value=interval.valueAsNumber;
      if (!validMinutes(value)) {interval.reportValidity();return;}
      minutes=value;write('minutes',minutes);
      nextAt=(profile?.fetched || win.Date.now())+minutes*60000;schedule();
    };
    refreshButton=doc.createElement('button');refreshButton.type='button';refreshButton.dataset.overexileCharacterRefresh='';
    bind(refreshButton,'textContent','Refresh now');refreshButton.onclick=() => void refresh(true);
    link=doc.createElement('a');link.setAttribute('href','/api/auth/poe/start?returnTo='+encodeURIComponent(win.location.pathname));
    bind(link,'textContent','Connect Path of Exile');
    status=doc.createElement('p');status.setAttribute('role','status');
    section.append(heading,toggle,label,refreshButton,status,link);syncSettings();return section;
  }

  function getMetrics(sel) {
    const key=sel ? JSON.stringify([sel.skill,sel.part]) : '';
    if (requestedSkill===key) return;
    compareJob?.abort();compareJob=null;requestedSkill=key;metrics=null;
    if (!sel || !profile || !profile.effects.some(e=>e.skill===sel.skill)) return;
    if (profile.base.skill===sel.skill && profile.base.part===sel.part) {metrics=profile.base;return;}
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
  function removeCell(el) {
    if (el.dataset.overexileCurrentCell==='headline') el.parentElement?.removeAttribute('data-overexile-current-heading');
    el.remove();
  }
  function cell(parent,header,current,planned,percent,used) {
    let el=Array.from(parent.children).find(child=>child.hasAttribute('data-overexile-current-cell'));
    if (!el) {
      el=doc.createElement('span');el.dataset.overexileCurrentCell=header?'headline':'row';
      if (header) {
        parent.setAttribute('data-overexile-current-heading','');
        const h=doc.createElement('small');bind(h,'textContent','Current');el.append(h);
      }
      el.append(doc.createElement('span'));parent.append(el);cells.add(el);
    }
    used.add(el);
    const delta=Number.isFinite(current)&&Number.isFinite(planned) ? current-planned : null;
    let value='—', sign='';
    if (delta!==null) {
      const n=Math.abs(delta)<0.005?0:delta;
      sign=n>0?'positive':n<0?'negative':'';
      if (formattedLocale!==i18n.locale || !formatter) {
        formattedLocale=i18n.locale;
        formatter=new Intl.NumberFormat(formattedLocale,{maximumFractionDigits:2,signDisplay:'exceptZero'});
      }
      value=formatter.format(n)+(percent?'%':'');
    }
    if (el.dataset.sign!==sign) el.dataset.sign=sign;
    setText(el.lastElementChild,value);
    const title=profile ? t('Current minus planner · {name}',{name:profile.name}) :
      t(messages[message] || 'Current character',{time:time(blockedUntil)});
    if (el.title!==title) el.title=title;
  }

  function render() {
    if (!active()) return;
    const model=win.__seModel, used=new Set();
    const sidebars=doc.querySelectorAll('[data-testid="stats-sidebar"]');
    if (model?.loaded && sidebars.length) {
      const confirmed=!model.pending && !model.error && model.rev===model.replyRev;
      const selection=api.selection(model);getMetrics(selection);
      for (const side of sidebars) {
        const hero=side.querySelector('[data-testid="desk-hero-dps"],[data-testid="sidebar-hero-dps-value"]');
        if (hero) {
          const lane=hero.dataset.lane, full=lane==='full' || hero.closest('[data-headline-source="full"]');
          const out=metrics?.mainMinion ? metrics.minion : metrics?.player;
          const metric=hero.dataset.metric==='average-hit'?'AverageDamage':'CombinedDPS';
          const current=full ? profile?.base.full : lane==='mercenary' ? null : out?.[metric];
          const anchor=hero.closest('[data-testid="sidebar-hero-card"],[data-testid="sidebar-hero-row"]') || hero.parentElement;
          cell(anchor,true,current,confirmed?Number(hero.dataset.dpsValue):null,false,used);
        }
        if (!profile) continue;
        for (const row of side.querySelectorAll('[data-sidebar-stat-row][data-breakdown-shown][data-breakdown-keys]')) {
          const keys=row.dataset.breakdownKeys.split(',');const key=keys[0];
          const actor=row.dataset.row?.startsWith('minion:') ? 'minion':'player';
          const source=metrics || (actor==='player' && independent.test(key) ? profile.base:null);
          const shown=Number(row.dataset.breakdownShown);
          const isPercent=row.querySelector('.desk-sr-n,.se-statrow-value')?.textContent.includes('%');
          cell(row,false,source?.[actor]?.[key],confirmed?shown:null,isPercent,used);
        }
      }
    }
    for (const el of cells) if (!used.has(el)) {removeCell(el);cells.delete(el);}
  }
  function mount() {
    route=game()==='poe2';
    if (route && enabled) getEngine();
    reconcile();syncSettings();render();
  }
  win.addEventListener('se:poe-link-claimed',() => {
    if (!active()) return;
    linkChanged=true; nextAt=0; schedule();
  });
  win.addEventListener('pagehide',()=>{cancel();calculator?.close();calculator=null;});
  return {settings,mount,setPresence(value){present=value===true;mount();}};
}
if (typeof module === 'object' && module.exports) module.exports={createCharacterComparison};
