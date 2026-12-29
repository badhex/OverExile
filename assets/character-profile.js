// The reference is a separate Solved Exile document. Never send an import or an edit
// to the worker that owns the open planner, even temporarily.
const characterProfiles = (() => {
  const libraryKey = 'solved_exile_poe2_builds_v1';
  const ownerField = 'overexileCharacter';
  const sizeLimit = 2 * 1024 * 1024;
  const text = value => typeof value === 'string' && value.trim() && value.length <= 256;
  const plannerModules = new WeakMap();

  function failure(code, wait = 0) {
    return Object.assign(new Error(code), {code, wait});
  }

  // Use the same account reader, sidebar definitions and DPS selector as the
  // loaded planner. The registered entry and its loader stay private here.
  function modules(win) {
    const runtime = win.TURBOPACK;
    if (!runtime?.push || Array.isArray(runtime)) return null;
    if (plannerModules.has(win)) return plannerModules.get(win);
    const ready = new Promise(resolve => {
      const entry = 'overexile:character';
      const chunk = 'static/chunks/overexile-character.js';
      const timer = win.setTimeout(() => resolve(null), 3000);
      function finish(load) { win.clearTimeout(timer); resolve(load); }
      try {
        runtime.push([chunk,entry,context => finish(id => context.i(id))]);
        Promise.resolve(runtime.push([chunk,{otherChunks:[],runtimeModuleIds:[entry]}])).catch(() => finish(null));
      } catch { finish(null); }
    });
    plannerModules.set(win,ready);
    ready.then(load=>{
      if (!load && plannerModules.get(win)===ready) plannerModules.delete(win);
    });
    return ready;
  }

  async function presentation(win) {
    const load=await modules(win);
    if (!load) return null;
    let definitions;
    try { definitions=load(336853); } catch { /* Older planner bundle. */ }
    if (!Array.isArray(definitions?.S) || !Array.isArray(definitions?.B)) definitions=load(440301);
    const project=load(764763).T, select=load(789259).X;
    if (!Array.isArray(definitions.S) || !Array.isArray(definitions.B) ||
        typeof project!=='function' || typeof select!=='function') return null;
    // Solved Exile's PoE2 stat rows use a fixed-point formatter with ties to even.
    let fixed;
    try { fixed=load(280270).w; } catch { /* Keep the rest of the sidebar usable across releases. */ }
    return {player:definitions.S,minion:definitions.B,fixed,dpsFormat:load(993889).R,dpsKeys:load(789259).R,headline(metrics,full) {
      if (!full && ![metrics.player,metrics.minion].some(actor=>Number.isFinite(actor?.CombinedDPS) || Number.isFinite(actor?.TotalDPS))) return null;
      const stats=project(metrics.player,metrics.minion);
      const hero=select(stats,full);
      if (hero.isFullDps!==full || hero.promoted) return null;
      const playerDps=stats.selected_combined_dps??stats.selected_display_dps??stats.combined_dps??stats.total_dps??0;
      return {...hero,actor:!full && playerDps<=0 && hero.value>0?'minion':'player'};
    }};
  }

  async function request(win, path, signal) {
    const load = await modules(win);
    let reader;
    try {
      const http=load?.(951987);
      if (typeof http?.z==='function' && typeof http._==='function') reader=http.z;
    } catch { /* The website may be loading a new release. */ }
    signal.throwIfAborted();
    const options = {credentials:'same-origin', mode:'same-origin', redirect:'error', cache:'no-store', signal};
    const response = reader ? await reader(path,options) : await win.fetch(path,options);
    const result = await response.json().catch(() => null);
    if (response.status === 401 || response.status === 403) throw failure(!reader && win.TURBOPACK ? 'fetch' : 'link');
    if (response.status === 429 || result?.rateLimited || result?.rateLimit?.blocked && !response.ok) {
      const header = response.headers.get('Retry-After');
      const seconds = Number(header) || (header ? (Date.parse(header) - Date.now()) / 1000 : 0);
      throw failure('limit', Math.max(60, seconds || 0, Number(result?.retryAfter) || 0, Number(result?.rateLimit?.retryAfter) || 0) * 1000);
    }
    if (!response.ok || !result) throw failure('fetch');
    return result;
  }

  async function roster(win, signal, fresh) {
    const reply = await request(win, '/api/poe/me/characters?realm=poe2' + (fresh ? '&refresh=1' : ''), signal);
    if (!text(reply.accountName) || !Array.isArray(reply.characters)) throw failure('noCharacter');
    const rows = reply.characters.filter(c => c && text(c.name) && !c.deleted && !c.expired &&
      (!c.realm || c.realm === 'poe2'));
    const current = rows.filter(c => c.current === true);
    const marked = current.length ? current : rows.filter(c => c.current !== false && c.lastActive === true);
    const identity = c => ({account:reply.accountName, name:c.name, id:c.id || null});
    return {active:marked.length === 1 ? identity(marked[0]) : null, characters:rows.map(identity)};
  }

  async function character(win, who, signal, selected = false) {
    const reply = await request(win, '/api/poe/me/character?realm=poe2&name=' + encodeURIComponent(who.name), signal);
    const c = reply.character;
    if (!c || c.name !== who.name || (who.id && c.id && c.id !== who.id) ||
        (reply.accountName && reply.accountName !== who.account) || (c.realm && c.realm !== 'poe2') ||
        c.deleted || c.expired || (!selected && c.current === false) ||
        !Number.isInteger(c.level) || !c.passives) throw failure('noCharacter');
    // GGG omits empty collections. The planner importer expects arrays and
    // dictionaries even for a new character with no jewels, gear or passives.
    const normalizedItem = item => {
      if (!item || typeof item !== 'object') throw failure('fetch');
      return {...item, ilvl:Number.isFinite(item.ilvl) ? item.ilvl : 0,
        ...(Array.isArray(item.socketedItems) ? {socketedItems:item.socketedItems.map(normalizedItem)} : {})};
    };
    const items = key => (c[key] ?? []).map(normalizedItem);
    return {...c, equipment:items('equipment'), jewels:items('jewels'), skills:items('skills'),
      passives:{hashes:[], mastery_effects:{}, specialisations:{}, skill_overrides:{}, jewel_data:{}, quest_stats:[], ...c.passives}};
  }

  // Resource Timing supplies the exact worker URL (including the release's chunk
  // parameters). The private worker must acknowledge the planner boot protocol.
  function engine(win) {
    const candidates = new Set();
    function remember(entry) {
      if (!entry.name.includes('turbopack-worker-')) return;
      try {
        const u = new URL(entry.name);
        if (u.origin === win.location.origin && u.pathname.startsWith('/_next/static/') && u.pathname.endsWith('.js')) {
          candidates.add(u.href);
          if (candidates.size > 8) candidates.delete(candidates.values().next().value);
        }
      } catch {}
    }
    let observer;
    try {
      observer = new win.PerformanceObserver(list => list.getEntries().forEach(remember));
      observer.observe({type:'resource', buffered:true});
    } catch {}
    return {close:() => observer?.disconnect(), async run(signal, task) {
      if (!candidates.size) win.performance.getEntriesByType('resource').forEach(remember);
      for (const url of candidates) {
        signal.throwIfAborted();
        const worker = new win.Worker(url,{name:'overexile-character'});
        // The calculator returns the authored document beside the result.
        // Keep it private to this worker, including during parallel sweeps.
        let serial = 0, booted = false, current;
        function send(op, data = {}) {
          const id = ++serial;
          return new Promise((resolve,reject) => {
            function finish(action,value) {
              win.clearTimeout(timer);
              signal.removeEventListener('abort',abort);
              worker.onmessage = worker.onerror = null;
              action(value);
            }
            const abort = () => finish(reject, failure('aborted'));
            const timer = win.setTimeout(() => finish(reject,failure('engine')), op ? 45000 : 6000);
            signal.addEventListener('abort',abort,{once:true});
            worker.onerror = () => finish(reject,failure('engine'));
            worker.onmessage = ({data:reply}) => {
              if (!op && reply?.op === 'booted') finish(resolve);
              else if (op && reply?.id === id) {
                if (reply.ok && reply.devDoc?.game===2)
                  current={devDoc:reply.devDoc,devDocRevision:id};
                finish(reply.ok ? resolve : reject, reply.ok ? reply.result : failure('engine'));
              }
            };
            if (signal.aborted) abort();
            else if (op) {
              if (op==='loadDoc' || op==='loadXml' || op==='importCharacter') current=undefined;
              worker.postMessage({id,op,...data,...current});
            }
          });
        }
        try {
          await send(null);
          booted = true;
          return await task(send);
        } catch (error) {
          if (booted || signal.aborted) throw error;
        } finally { worker.terminate(); }
      }
      throw failure('engine');
    }};
  }

  async function pack(win, xml) {
    if (typeof xml !== 'string' || !xml.includes('<PathOfBuilding2>') || xml.length > sizeLimit * 4) throw failure('engine');
    const stream = new win.Blob([xml]).stream().pipeThrough(new win.CompressionStream('deflate'));
    const bytes = new Uint8Array(await new win.Response(stream).arrayBuffer());
    if (!bytes.length || bytes.length * 4 / 3 > sizeLimit) throw failure('storage');
    let binary = '';
    for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i,i+8192));
    return win.btoa(binary).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
  }

  async function unpack(win, code) {
    const binary = win.atob(code.replace(/-/g,'+').replace(/_/g,'/'));
    const bytes = Uint8Array.from(binary,ch => ch.charCodeAt(0));
    return new win.Response(new win.Blob([bytes]).stream().pipeThrough(new win.DecompressionStream('deflate'))).text();
  }

  function numbers(outputs) {
    return Object.fromEntries(Object.entries(outputs || {}).filter(([,v]) => Number.isFinite(v)));
  }

  function resultSelection(result) {
    const main = result.main_skill;
    const effects = result.view?.active_effects || [];
    const selected = effects.find(e => e.group === main?.group && e.index === main?.active_index);
    return {skill:selected?.granted_effect || '',group:main?.group,
      part:main?.stat_set || 1, weapon:result.view?.weapon_set ?? (result.view?.second_weapon_set ? 2:1)};
  }

  function resultStats(result) {
    const player=numbers(result.outputs);
    if (typeof result.outputs?.SeMainSkillShowAverage==='boolean') player.SeMainSkillShowAverage=result.outputs.SeMainSkillShowAverage;
    return {player,minion:numbers(result.minion),...resultSelection(result)};
  }

  // The character importer resolves weapon sets and replacement IDs. Its
  // view lacks a tree version, so verify it against that same worker’s export.
  function importedPassives(result,doc) {
    const spec=doc?.trees?.specs?.[doc.trees.active-1], nodes=spec?.nodes;
    const version=/^(\d+)_(\d{1,2})$/.exec(spec?.treeVersion);
    const tree_version=version && Number(version[1])*100+Number(version[2]);
    const view=result.view?.nodes;
    if (!result.ok || doc?.game!==2 || !tree_version || tree_version>0xffffffff ||
        !Array.isArray(nodes) || nodes.length>512 || !Array.isArray(view) || nodes.length!==view.length ||
        !nodes.every(id=>Number.isInteger(id) && id>0 && id<=0xffffffff)) return null;
    const ids=new Set(view);
    if (ids.size!==nodes.length || !nodes.every(id=>ids.delete(id))) return null;
    return {tree_version,nodes:[...nodes].sort((a,b)=>a-b)};
  }

  async function snapshot(win, calculator, who, c, signal) {
    return calculator.run(signal, async send => {
      const result = await send('importCharacter',{req:{character:{character:c},fresh:true,part:'all'}});
      const {xml} = await send('exportXml');
      const code = await pack(win,xml);
      let passives=null;
      try {passives=importedPassives(result,await send('exportDoc'));}
      catch {signal.throwIfAborted();} // Preserve stats and gems if the tree format changes.
      const groups=new Map((result.view?.groups || []).filter(g=>g.enabled).map(g=>[g.index,g]));
      const effects = (result.view?.active_effects || []).filter(e => e.enabled && text(e.granted_effect) && groups.has(e.group)).map(e => {
        const group=groups.get(e.group);
        const weapons=[1,2,3].filter(n=>group['set'+n] && group['valid'+n]!==false);
        return {skill:e.granted_effect,group:e.group,gem:e.gem,index:e.index,part:e.stat_set || 1,
          ...(typeof group.set1==='boolean' ? {weapons} : {})};
      });
      const summary = {level:c.level, className:result.view?.class || c.class, mainSkill:result.main_skill?.name};
      if (result.view?.ascend && result.view.ascend !== 'None') summary.ascendancy = result.view.ascend;
      const reader=typeof missingGems!=='undefined' ? missingGems :
        (typeof module==='object' && module.exports ? require('./missing-gems.js') : null);
      const gems=reader?.character(c.skills,result.view?.groups) ?? null;
      return {name:who.name, code, effects, base:resultStats(result), summary, gems, passives,
        fetched:win.Date.now(), whoKey:JSON.stringify([who.account, who.id || c.id || who.name])};
    });
  }

  function selection(model) {
    const group = model?.skillGroups?.[model.mainSocketGroup - 1];
    const active = group?.active_skills?.[(group.main_active_skill || 1)-1];
    if (!active?.skill_id) return null;
    const sets=group.gems?.[active.gem_index]?.stat_sets;
    const set=Array.isArray(sets) ? sets.find(s=>s.effect_id===active.skill_id) : null;
    return {skill:active.skill_id, part:set?.selected || 1, weapon:model.weaponSet || (model.secondWeaponSet ? 2:1)};
  }

  async function compareSkill(win, calculator, profile, sel, signal) {
    const matches=profile.effects.filter(e => e.skill===sel.skill && (!e.weapons || e.weapons.includes(sel.weapon)));
    if (matches.length!==1) return null;
    const fx=matches[0];
    if (profile.base.skill===sel.skill && profile.base.part===sel.part && profile.base.weapon===sel.weapon &&
        profile.base.group===fx.group) return profile.base;
    return readCharacterSkill(win,calculator,profile,{...sel,group:fx.group},fx,signal,(_,result)=>resultStats(result));
  }

  async function readCharacterSkill(win, calculator, profile, sel, fx, signal, read) {
    const xml=await unpack(win,profile.code);
    return calculator.run(signal, async send => {
      let result=await send('loadXml',{xml});
      const group=result.view?.groups?.find(g=>g.index===sel.group);
      if (group?.['set'+sel.weapon]===false || group?.['valid'+sel.weapon]===false) return null;
      const matches=()=>{
        const stats=resultSelection(result);
        return stats.skill===sel.skill && stats.part===sel.part && stats.group===sel.group && stats.weapon===sel.weapon;
      };
      if (!matches()) {
        if (!fx) return null;
        const edits=[{op:'main_group',group:fx.group},{op:'main_active',group:fx.group,index:fx.index}];
        if (result.view?.weapon_set!==sel.weapon) edits.unshift({op:'active_weapon_set',value:sel.weapon});
        if (fx.part!==sel.part) edits.push({op:'stat_set',group:fx.group,gem:fx.gem,index:sel.part,granted_effect:sel.skill});
        result=await send('apply',{edits});
        if (!matches()) return null;
      }
      return read(send,result,xml);
    });
  }

  async function breakdowns(win, calculator, profile, stats, signal, sheet) {
    const fx=profile.effects.find(e=>e.skill===stats.skill && e.group===stats.group);
    if (!fx && stats!==profile.base) return null;
    sheet ??= await characterTooltip.sheet(await modules(win));
    signal.throwIfAborted();
    return readCharacterSkill(win,calculator,profile,stats,fx,signal,async (send,result,xml)=>{
      const req={mode:'EFFECTIVE',group:stats.group,active:result.main_skill?.active_index,stat_set:stats.part,queries:sheet.queries};
      const raw=await send('calcs',{req});
      if (!raw.ok || (stats.skill && (raw.skill?.effect!==stats.skill || raw.group!==stats.group || raw.skill.stat_set!==stats.part))) return null;
      return sheet.decode(raw,result,xml);
    });
  }

  function activeIds(win) {
    const ids = new Set();
    for (const store of [win.localStorage,win.sessionStorage]) for (const prefix of ['solved_exile_poe2_','solved_exile_poe2_ptr_']) {
      const raw = store.getItem(prefix+'active_build');
      if (!raw) continue;
      const a = JSON.parse(raw);
      if (a?.scope === 'local') ids.add(a.id);
    }
    return ids;
  }

  // Only an intact row created by this feature can be refreshed. If the player
  // edited or opened it, preserve that copy and give the new snapshot its own ID.
  function merge(rows, profile, binding, selected, codeOf, newId, fingerprint) {
    if (!Array.isArray(rows)) throw failure('storage');
    const mark = fingerprint(profile.code);
    const owner = row => row[ownerField]?.key === profile.identity ? row[ownerField] :
      (row.id === binding?.id ? binding : null);
    const intact = rows.find(row => {
      const meta = owner(row);
      if (!meta || row.name !== meta.name) return false;
      const code=codeOf(row);
      return typeof code === 'string' && fingerprint(code) === meta.mark;
    });
    if (intact && codeOf(intact) === profile.code && intact.name === profile.name)
      return {rows,id:intact.id,mark,changed:false};
    const old = intact && !selected.has(intact.id) ? intact : null;
    const id = old?.id || newId();
    if (!old && rows.some(row => row.id === id)) throw failure('storage');
    const metadata = {key:profile.identity, name:profile.name, mark};
    const row = {...old,id,name:profile.name,createdAt:old?.createdAt || profile.fetched,savedAt:profile.fetched,
      summary:{...old?.summary,...profile.summary},code:profile.code,[ownerField]:metadata};
    return {rows:old ? rows.map(r => r === old ? row : r) : [row,...rows], id, mark, changed:true, row};
  }

  async function save(win, profile, signal, helpers, fingerprint) {
    const key = 'overexile:character:owner:'+profile.identity;
    const binding = JSON.parse(win.localStorage.getItem(key) || 'null');
    const newId = () => win.crypto.randomUUID();
    const mergeRows = (rows, codeOf) => {
      signal.throwIfAborted();
      return merge(rows,profile,binding,activeIds(win),codeOf,newId,fingerprint);
    };
    const db = await helpers.openDeviceLibrary(win.indexedDB);
    let plan;
    if (db) {
      try {
        plan = await new Promise((resolve,reject) => {
          const tx = db.transaction('libraries','readwrite'), store = tx.objectStore('libraries');
          let update;
          const abort = () => {try { tx.abort(); } catch {}};
          signal.addEventListener('abort',abort,{once:true});
          tx.oncomplete = () => {signal.removeEventListener('abort',abort); resolve(update);};
          tx.onabort = tx.onerror = () => {signal.removeEventListener('abort',abort); reject(failure('storage'));};
          const req = store.get(libraryKey);
          req.onsuccess = () => {
            try {
              const record = req.result;
              if (!record && win.localStorage.getItem(libraryKey)) return; // Legacy rows still await website migration.
              update = mergeRows(record ? record.rows : [], r => helpers.deviceBuildCode(r.codeBytes,sizeLimit));
              if (!update.changed) return;
              const {code,...metadata} = update.row;
              const bytes = new TextEncoder().encode(code), codeBytes = new Uint8Array(bytes.length+1);
              codeBytes[0]=1; codeBytes.set(bytes,1);
              store.put({...record, rows:update.rows.map(r => r === update.row ? {...metadata,codeBytes} : r),updatedAt:profile.fetched},libraryKey);
            } catch { abort(); }
          };
        });
      } finally { db.close(); }
    }
    if (!plan) {
      const rows = JSON.parse(win.localStorage.getItem(libraryKey) || '[]');
      plan = mergeRows(rows,r => r.code);
      if (plan.changed) win.localStorage.setItem(libraryKey,JSON.stringify(plan.rows));
    }
    win.localStorage.setItem(key,JSON.stringify({id:plan.id,name:profile.name,mark:plan.mark}));
    if (plan.changed && win.BroadcastChannel) {
      const channel = new win.BroadcastChannel('solved_exile_local_builds_v1');
      channel.postMessage({kind:'library',key:libraryKey});channel.close();
    }
    return plan.id;
  }

  return {roster,character,engine,snapshot,selection,compareSkill,breakdowns,presentation,modules,merge,save,failure,unpack};
})();
if (typeof module === 'object' && module.exports) module.exports = characterProfiles;
