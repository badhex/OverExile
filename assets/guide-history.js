// Author summaries contain display names and fingerprints, never the player's build.
function guideChanges(before, after) {
  if (before?.version !== 1 || after?.version !== 1) return null;
  const lines = [];
  const add = (stage,key,values) => {
    if (lines.length < 20) lines.push({stage,key,values});
    else if (lines.length === 20) lines.push({key:'More changes'});
  };
  function byName(stages) {
    if (!Array.isArray(stages) || stages.length > 64) return null;
    const index = new Map();
    for (const stage of stages) {
      if (typeof stage?.name !== 'string' || index.has(stage.name) ||
          (stage.sections !== undefined && !Array.isArray(stage.sections)) ||
          !Array.isArray(stage.nodes) || !Array.isArray(stage.groups) ||
          !stage.groups.every(g=>Array.isArray(g) && g.every(s=>typeof s==='string')) ||
          !stage.slots || typeof stage.slots !== 'object') return null;
      index.set(stage.name,stage);
    }
    return index;
  }
  const old = byName(before.stages), next = byName(after.stages);
  if (old && next) {
    for (const name of old.keys()) if (!next.has(name)) add(name,'Stage removed');
    for (const [name,b] of next) {
      const a = old.get(name);
      if (!a) { add(name,'Stage added'); continue; }
      // One set can be renamed independently of the tree and the other sets.
      // Missing sections are not evidence that all their contents were removed.
      const matched = kind=>[a,b].every(s=>!s.sections || s.sections.includes(kind));
      if (matched('Spec')) {
        const removed = a.nodes.filter(id=>!b.nodes.includes(id)).length;
        const added = b.nodes.filter(id=>!a.nodes.includes(id)).length;
        if (removed || added) add(name,'Passives   +{added}  −{removed}',{added,removed});
      }
      // A group is an entire chain. Keep duplicate links when the same skill
      // is used twice and cancel out identical groups before listing changes.
      const groups = new Map();
      if (matched('SkillSet')) for (const [list,sign] of [[a.groups,-1],[b.groups,1]]) for (const group of list) {
        const link = group.join(' + ');
        groups.set(link,(groups.get(link) || 0) + sign);
      }
      for (const [link,count] of groups) {
        if (count) add(name,count < 0 ? '− {link}' : '+ {link}',{link:Math.abs(count)>1 ? Math.abs(count)+' × '+link : link});
      }
      if (!matched('ItemSet')) continue;
      const slots = [...new Set([...Object.keys(a.slots),...Object.keys(b.slots)])]
        .filter(key=>a.slots[key] !== b.slots[key]);
      if (slots.length) add(name,'Equipment changed · {slots}',{slots:slots.join(', ')});
    }
  }
  if (JSON.stringify(before.notes) !== JSON.stringify(after.notes)) add('','Guide notes changed');
  if (before.title !== after.title || before.variant !== after.variant) add('','Guide title changed');
  if (!old || !next || !lines.length) add('','Other guide details changed');
  return lines;
}

const GUIDE_CODE_LIMIT = 2 * 1024 * 1024;

async function guideDeviceRow(win, ctx) {
  const key = ctx.realm + 'builds_v1';
  const db = await openDeviceLibrary(win.indexedDB);
  let record;
  if (db) {
    try {
      record = await new Promise((resolve,reject)=>{
        const tx = db.transaction('libraries','readonly');
        const request = tx.objectStore('libraries').get(key);
        tx.oncomplete = ()=>resolve(request.result);
        tx.onabort = tx.onerror = ()=>reject(tx.error);
      });
    } finally { db.close(); }
  }
  const rows = record ? record.rows : JSON.parse(win.localStorage.getItem(key));
  if (!Array.isArray(rows)) return null;
  const matches = rows.filter(row=>row?.id === ctx.id);
  if (matches.length !== 1 || matches[0].name !== ctx.name) return null;
  return record ? deviceBuildCode(matches[0].codeBytes,GUIDE_CODE_LIMIT) : matches[0].code;
}

// Saving a change to Notes can regenerate the cloud title from the current
// skill and class while the tab keeps its old generated title. Manual names
// must still agree. The row ID, game, revision and code are checked separately.
function sameGuideName(ctx, row) {
  return ctx.name === row.name || (ctx.scope === 'cloud' && ctx.autoNamed === true &&
    row.autoNamed === true && typeof row.name === 'string' && !!row.name.trim());
}

// Cloud pointers normally hold just a code fingerprint and the server's
// revision. Use the same signed-in reader as My builds. The planner owns
// authentication and the build never crosses the native guide request.
async function guideCloudRow(win, ctx) {
  const {id,name,game,cloudUpdatedAt} = ctx;
  if (cloudUpdatedAt == null) return ctx.libraryCode ?? ctx.sourceValue;
  if (!cloudUpdatedAt || !id || !name) return null;
  try {
    const load = await characterProfiles.modules(win);
    const cloud = load?.(756629);
    if (typeof cloud?.Q !== 'function' || typeof cloud.k !== 'function' || typeof cloud.X !== 'function') return null;
    const row = await cloud.Q(id,game,win.AbortSignal.timeout(12000));
    if (!row || row.id !== id || !sameGuideName(ctx,row) || row.updatedAt !== cloudUpdatedAt) return null;
    // The planner also reads older PoE1 saves under their release IDs.
    if (row.gameId !== game && !(game === 'poe1' && ['poe329x','poe1-330'].includes(row.gameId))) return null;
    return row.code;
  } catch (_) { return null; }
}

function sameGuideSave(a,b) {
  return a.key === b.key && a.sourceValue === b.sourceValue && a.cloudUpdatedAt === b.cloudUpdatedAt;
}

// A tab's active pointer can outlive its library row. Check both and require
// the calculation's saved source to agree before backing up or restoring.
async function guideSavedCode(win, ctx, model) {
  const {codeSource,savedBaselineSource,sourceValue,libraryCode,scope} = ctx;
  if (!matchesGuideBuild(ctx,model,codeSource,savedBaselineSource)) return null;
  const code = scope === 'local' ? await guideDeviceRow(win,ctx) :
    scope === 'cloud' ? await guideCloudRow(win,ctx) : null;
  if (!validDeviceCode(code,GUIDE_CODE_LIMIT) || (libraryCode != null && libraryCode !== code)) return null;
  // A build: pointer only proves this tab's baseline, not the library row.
  return sourceValue === code || codeSource(code) === sourceValue ? code : null;
}

// One transaction serializes a read/modify/write across tabs. Never publish
// an in-memory backup until the transaction commits (including quota checks).
function createGuideHistory(win) {
  const failed = () => new Error('Could not back up this build. Check local storage and try again.');
  async function access(key, transform) {
    const db = await new Promise((resolve,reject)=>{
      const req = win.indexedDB.open('overexile-guide-history',1);
      let blocked = false;
      req.onupgradeneeded = ()=>req.result.createObjectStore('builds');
      req.onblocked = req.onerror = ()=>{ blocked=true; reject(failed()); };
      req.onsuccess = ()=>blocked ? req.result.close() : resolve(req.result);
    }).catch(()=>{ throw failed(); });
    try {
      return await new Promise((resolve,reject)=>{
        const tx = db.transaction('builds',transform ? 'readwrite' : 'readonly');
        const store = tx.objectStore('builds');
        let result, error;
        tx.oncomplete = ()=>resolve(result);
        tx.onabort = tx.onerror = ()=>reject(error || failed());
        const req = store.get(key);
        req.onsuccess = ()=>{
          result = req.result ?? null;
          if (!transform) return;
          try {
            result = transform(result);
            if (result === null) store.delete(key);
            else store.put(result,key);
          } catch (cause) { error=cause; tx.abort(); }
        };
      });
    } finally { db.close(); }
  }
  return {read:key=>access(key),change:access};
}

// A staged write can be interrupted between the planner Save and our two
// stores. Only a matching clean document may finish it on the next launch.
function guideRecovery(pending, source, stamp) {
  if (!source || !stamp) return 'wait';
  if (pending.after === source) return 'commit';
  if (pending.start === source) return 'cancel';
  if (!pending.after && pending.stamp === stamp) return 'commit';
  return 'ambiguous';
}

function finishGuideHistory(state, source) {
  const {pending,confirmed,...next} = state;
  if (pending.undo) {
    return {...next,revision:confirmed.previous.applied,baseline:confirmed.baseline};
  }
  const {code,previous,result} = pending;
  const baseline = previous.applied === state.revision ? state.baseline : null;
  return {...next,revision:result.revision,baseline:result.summary,
    confirmed:{code,previous,after:source,baseline,changes:guideChanges(baseline,result.summary)}};
}

function guideTargetKey(target) {
  return target?.kind === 'variant' ? JSON.stringify([target.kind,target.id || null,target.id ? null : target.name]) : target?.kind;
}

function sameGuideHistory(state, record) {
  return !!record && state?.id === record.id && state.url === record.url && state.game === record.game &&
    state.target === guideTargetKey(record.target);
}
