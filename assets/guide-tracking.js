// The first line of the saved build's Notes owns the link. Its check history is local.
const GUIDE_KEY_PREFIX = 'overexile:tracked-guide:v1:';
const GUIDE_INTERVAL = 'overexile:guide-check-minutes';
const guideKey = (realm, scope, id) => GUIDE_KEY_PREFIX + [realm, scope, id].join(':');
const isGuideRevision = value => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value);

function guideNoteUrl(win, sources, game, value) {
  if (typeof value !== 'string' || value.length > 4096 || !/^https:\/\//i.test(value) ||
      /[\s\\"<>\u0000-\u001f\u007f\ufffe\uffff]/u.test(value)) return false;
  let url;
  try { url = new win.URL(value); } catch (_) { return false; }
  if (url.username || url.password || url.port) return false;
  const source = sources.find(s => (game === 'poe2' || s.poe1) && s.hosts.includes(url.hostname));
  const path = url.pathname.replace(/\/$/, '');
  if (!source || !path) return false;
  const parts = path.slice(1).split('/');
  if (!parts.every(p => /^[a-zA-Z0-9_-]{1,180}$/.test(p))) return false;
  switch (source.id) {
    case 'mobalytics': return !/%|\/\.|@/.test(value.split(/[?#]/,1)[0]) && parts.every(p => p.length <= 160) &&
      /^\/poe-2\/(?:profile\/[^/]+\/)?builds\/[^/]+$/.test(path);
    case 'maxroll': return /^\/poe2\/(?:build-guides|planner|pob)\/[^/]+$/.test(path) &&
      (parts[1] === 'pob' || !['community','community-builds','maxroll-builds'].includes(parts[2]));
    case 'vault': return /^\/(?:poe2\/)?builds\/[^/]+$/.test(path);
    case 'poevault': return game === 'poe2' ? parts.length >= 3 && parts[0] === 'poe2' :
      parts.length === 2 && parts[0] === 'guides';
    case 'poebuilds': return parts.length === 3 && parts[0] === game && parts[1] === 'build';
    case 'raid': return /^\/(?:en\/|de\/)?path-of-exile-2\/builds\/[^/]+$/.test(path);
    case 'pobb': return parts.length === 1 || (parts.length === 2 && parts[1] === 'raw');
    case 'ninja': return game === 'poe2' ? /^\/poe2\/pob\/(?:raw\/)?[^/]+$/.test(path) :
      /^\/(?:poe1\/)?pob\/(?:raw\/)?[^/]+$/.test(path);
    default: return false;
  }
}

function readGuideNotes(notes, accepts) {
  const first = /^([^\r\n]+)(?:\r?\n(?:\r?\n)?|$)/.exec(notes);
  if (!first || !accepts(first[1])) return {url:null, body:notes};
  return {url:first[1], body:notes.slice(first[0].length)};
}

function writeGuideNotes(notes, url, accepts) {
  const {body} = readGuideNotes(notes, accepts);
  return url ? (body ? url + '\n\n' + body : url) : body;
}

function matchesGuideBuild(ctx, model, codeSource, savedBaselineSource) {
  const source = ctx.sourceValue;
  if (!source || typeof source !== 'string' || model?.game !== ctx.game) return false;
  if (model.savedSource === source) return true;
  if (!model.savedSource) return source.startsWith('build:') && savedBaselineSource(model) === source;
  const cloudBundle = ctx.scope === 'cloud' && ctx.libraryCode == null && source.length <= 2 * 1024 * 1024 &&
    source.length > 5 && /^SE[BJ]1:/.test(source);
  return (ctx.libraryCode === source || cloudBundle) && codeSource(source) === model.savedSource;
}

// Solved Exile can advance docEpoch a frame before persisting the imported
// calculation. Do not mistake that normal write for a later player edit.
function guideModelReady(live, stored, notes) {
  if (!live || !stored || live.pending || live.error || live.replyRev !== live.rev) return false;
  const current = live.notesMarkdown ?? live.notes;
  return (typeof live.token !== 'string' || live.token === stored.token) &&
    (typeof current !== 'string' || current === notes);
}

function guideSaveConfirmed(model) {
  if (model?.saved === true) return true;
  // PoE1 can keep a full clean save snapshot after an identical-content import.
  // The clean flag belongs to that snapshot and can outlast new, unsaved edits.
  const saved = model?.saved;
  if (model?.savedClean !== true || typeof saved?.token !== 'string' || !saved.token ||
      saved.token !== model.token || !saved.meta) return false;
  return ['inactive','item_view','jewels','meta'].every(key => saved[key] === model[key] ||
    JSON.stringify(saved[key]) === JSON.stringify(model[key]));
}

function createGuideChecks(win, post, notify, remember = () => {}) {
  const requests = new Map();
  let timer, started = false, polling = false, serial = Promise.resolve();

  function minutes() {
    try {
      const n = Number(win.localStorage.getItem(GUIDE_INTERVAL));
      if (Number.isSafeInteger(n) && n >= 1) return n;
    } catch (_) { /* Default for unavailable storage. */ }
    return 15;
  }

  function read(key) {
    if (!key?.startsWith(GUIDE_KEY_PREFIX)) return null;
    try {
      const record = JSON.parse(win.localStorage.getItem(key));
      return typeof record?.id === 'string' && typeof record.url === 'string' &&
        ['preferred','full','variant'].includes(record.target?.kind) && (isGuideRevision(record.latest) || record.latest === null) &&
        ['poe1','poe2'].includes(record.game) ? record : null;
    } catch (_) { return null; }
  }

  function write(key, record) {
    win.localStorage.setItem(key, JSON.stringify(record));
    notify();
    schedule();
  }

  function track(key, game, url, result, imported) {
    const now = win.Date.now();
    const record = {id:win.crypto.randomUUID(), game, url, target:result.target, title:result.title,
      applied:imported ? result.revision : null, latest:result.revision, checkedAt:now, foundAt:now};
    write(key, record);
    remember(key,record,imported ? result.summary : null);
  }

  // A build can arrive from a cloud save or PoB file on a new profile. The URL
  // travels with it, and the first successful check supplies this profile's baseline.
  function restore(key, game, url) {
    if (read(key)?.url === url) return;
    write(key, {id:win.crypto.randomUUID(), game, url, target:{kind:'preferred'}, title:'',
      applied:null, latest:null, checkedAt:0, foundAt:0});
  }

  function applied(key, id, result) {
    const record = read(key);
    if (!record || record.id !== id) return false;
    write(key, {...record, target:result.target, title:result.title, latest:result.revision,
      applied:result.revision, checkedAt:win.Date.now(), error:''});
    return true;
  }

  function rollback(key, id, revision, previous) {
    const record = read(key);
    if (!record || record.id !== id || record.applied !== revision) return false;
    write(key,{...record, applied:previous.applied, target:previous.target});
    return true;
  }

  function withdrawn(key, original, result) {
    if (result.revision !== original.applied) return false;
    // A stale update badge is not permission to reimport the current
    // revision over personal edits. Keep any more recent check from another tab.
    const record = read(key);
    if (record?.id === original.id && record.latest === original.latest &&
        record.applied === original.applied && record.checkedAt === original.checkedAt)
      applied(key,original.id,result);
    return true;
  }

  function remove(key) {
    win.localStorage.removeItem(key);
    remember(key,null);
    notify();
    schedule();
  }

  function receive(payload) {
    const job = requests.get(payload?.request);
    if (!job || payload.game !== job.game) return;
    requests.delete(payload.request);
    win.clearTimeout(job.timeout);
    if (isGuideRevision(payload.revision) && ['full','variant'].includes(payload.target?.kind) &&
        (!job.code || (typeof payload.code === 'string' && payload.code.length))) job.resolve(payload);
    else job.reject(new Error(payload.error || 'The guide site did not return a usable build.'));
  }

  function fetchGuide(game, url, target, includeCode = false) {
    const send = () => new Promise((resolve, reject) => {
      const request = win.crypto.randomUUID().replace(/-/g, '');
      const timeout = win.setTimeout(() => {
        requests.delete(request);
        reject(new Error('The guide request timed out. Try again.'));
      }, 90000);
      requests.set(request, {resolve, reject, timeout, game, code:includeCode});
      if (!post({type:'mobalytics-load', request, game, url, tracking:{target, includeCode}})) {
        receive({request, game, error:'Guide tracking requires the OverExile desktop app.'});
      }
    });
    // Serialize metadata requests. A one-click application has its own native worker.
    if (includeCode) return send();
    const next = serial.then(send);
    serial = next.catch(() => {});
    return next;
  }

  async function check(key) {
    const original = read(key);
    if (!original) return;
    let result, error = '';
    try { result = await fetchGuide(original.game, original.url, original.target); }
    catch (failure) { error = failure.message; }
    const record = read(key);
    if (record?.id !== original.id || record.checkedAt !== original.checkedAt ||
        record.applied !== original.applied) return;
    const now = win.Date.now();
    if (result) {
      if (record.latest === null) record.applied = result.revision;
      if (record.latest !== result.revision) record.foundAt = now;
      Object.assign(record, {latest:result.revision, target:result.target, title:result.title});
    }
    write(key, {...record, checkedAt:now, error});
    if (result && record.applied === result.revision && result.summary)
      remember(key,record,result.summary);
    return result;
  }

  function schedule() {
    win.clearTimeout(timer);
    if (!started || polling) return;
    const now = win.Date.now(), period = minutes() * 60000;
    let nextKey, nextAt = Infinity;
    try {
      for (let i = 0; i < win.localStorage.length; i++) {
        const key = win.localStorage.key(i);
        const record = read(key);
        if (!record) continue;
        const at = record.checkedAt ? Math.min(now, record.checkedAt) + period : now;
        if (at < nextAt) { nextAt = at; nextKey = key; }
      }
    } catch (_) { return; }
    if (!nextKey) return;
    // Browser timers use signed 32-bit milliseconds. Long intervals can span several timers.
    if (nextAt - now > 2147483647) {
      timer = win.setTimeout(schedule,2147483647);
      return;
    }
    timer = win.setTimeout(async () => {
      polling = true;
      let retry = false;
      try { await check(nextKey); }
      catch (_) { retry = true; } // A temporarily unwritable profile must not spin.
      finally {
        polling = false;
        if (retry) timer = win.setTimeout(schedule,Math.min(period,2147483647));
        else schedule();
      }
    }, Math.max(0, nextAt - now));
  }

  function setMinutes(value) {
    if (!Number.isSafeInteger(value) || value < 1)
      throw new Error('Enter a positive whole number of minutes.');
    win.localStorage.setItem(GUIDE_INTERVAL, String(value));
    schedule();
  }

  function start() {
    if (started) return;
    started = true;
    win.addEventListener('storage', event => {
      if (!event.key || event.key === GUIDE_INTERVAL || event.key.startsWith(GUIDE_KEY_PREFIX)) {
        notify();
        schedule();
      }
    });
    schedule();
  }
  return {start, minutes, setMinutes, track, restore, check, read, remove, fetchGuide, receive, applied, rollback, withdrawn};
}

if (typeof module === 'object' && module.exports)
  module.exports = {createGuideChecks, guideKey, guideNoteUrl, readGuideNotes, writeGuideNotes, matchesGuideBuild, guideSaveConfirmed};

function createGuideTracking(win, post, getGame, realmPrefix, openSettings, hash, codeSource, savedBaselineSource, i18n, parseModel) {
  const doc = win.document;
  const {t}=i18n;
  const test = (id, root = doc) => root.querySelector('[data-testid="' + id + '"]');
  const shown = element => !!element?.getClientRects().length;
  const visible = (selector, root = doc) => [...root.querySelectorAll(selector)].find(shown);
  const now = () => win.Date.now();
  const history = createGuideHistory(win);
  const checks = createGuideChecks(win, post, render, remember);
  const documentId = win.crypto.randomUUID();
  let settings, button, fieldKey, fieldUrl, contextKey, generation = 0, operation, feedback, notice;
  let lastActive, activeRecord, draft, draftRealm, lastDraftRead = 0;
  let observed, lastNotesRead = 0;
  let view, preview;
  const changedBuild = 'The active build or tracked guide changed.';
  const cannotUndo = 'This build has changed since the update. Undo is unavailable.';
  const noBackup = 'Could not verify the saved build. Save or reopen it and try again.';
  const interrupted = 'The last guide update was interrupted. Check your saved build before trying again.';
  const info = (key, text, error = false) => { feedback = {key, text, error, at:now()}; render(); };

  function context() {
    const game = getGame();
    if (!game) return {};
    const realm = realmPrefix(win.location.pathname, game);
    try {
      const tab = win.sessionStorage;
      const store = tab.getItem(realm + 'tab_build_v1') === '1' || tab.getItem(realm + 'active_build') !== null ?
        tab : win.localStorage;
      const raw = store.getItem(realm + 'active_build');
      if (raw !== lastActive) {
        lastActive = raw;
        activeRecord = null;
        if (raw) activeRecord = JSON.parse(raw);
      }
      const {scope, id, name, autoNamed, sourceValue, libraryCode, cloudUpdatedAt} = activeRecord || {};
      const key = ['local','cloud'].includes(scope) && typeof id === 'string' &&
        /^[a-zA-Z0-9_-]{1,120}$/.test(id) ? guideKey(realm, scope, id) : null;
      return {game, realm, store, key, id, name, autoNamed, scope, sourceValue, libraryCode, cloudUpdatedAt, codeSource, savedBaselineSource};
    } catch (_) { return {game, realm}; }
  }

  // The site assigns its permanent device/cloud ID on first Save. Its calculation
  // token survives that save; unrelated drafts must never share a tracking key.
  function liveModel(game) {
    const live = win.__seModel;
    return live?.loaded && live.game === game && Number.isSafeInteger(live.docEpoch) ? live : null;
  }

  function storedModel(ctx) {
    try { return parseModel(ctx.store?.getItem(ctx.realm + 'model_v1')); } catch (_) { return null; }
  }

  function model(ctx) {
    const value = storedModel(ctx);
    if (typeof value?.token !== 'string' || !value.token) return null;
    const token = hash(value.token);
    const baseline = typeof value.saved?.token === 'string' ? hash(value.saved.token) : null;
    return {token, baseline, notes:storedNotes(value),
      stamp:hash(JSON.stringify([value.token, value.item_view, value.inactive, value.meta]))};
  }

  function emptyHistory(record) {
    return {id:record.id,game:record.game,url:record.url,target:guideTargetKey(record.target)};
  }

  function remember(key,record,summary) {
    // Both a new link and unlink invalidate the restore point. A slow check
    // from another tab cannot replace the baseline for a newer applied revision.
    history.change(key,state=>{
      const current = checks.read(key);
      if (!record) return current ? state : null;
      if (current?.id !== record.id || current.applied !== record.applied) return state;
      const next = sameGuideHistory(state,record) ? state : emptyHistory(record);
      if (next.pending || !summary || next.revision === record.applied && next.baseline) return next;
      return {...next,revision:record.applied,baseline:summary};
    }).then(()=>{ if (contextKey === key) {view=null; render();} })
      .catch(()=>{}); // Updates independently require a successful durable write.
  }

  function lockHistory(key, run) {
    if (!win.navigator?.locks) return run();
    return win.navigator.locks.request(key,{ifAvailable:true},lock=>{
      if (!lock) throw new Error('A guide request is already queued. Try again.');
      return run();
    });
  }

  function changePending(key,record,token,change) {
    return history.change(key,state=>{
      if (!sameGuideHistory(state,record) || state.pending?.token !== token ||
          checks.read(key)?.id !== record.id) throw new Error(changedBuild);
      return change(state);
    });
  }

  async function commitHistory(key,record,pending,source) {
    // Keep a durable receipt across the boundary between the planner's save,
    // the small tracking record in localStorage, and the IndexedDB transaction.
    const state = await changePending(key,record,pending.token,s=>({...s,pending:{...s.pending,after:source}}));
    const current = checks.read(key);
    if (current?.id !== record.id) throw new Error(changedBuild);
    const applied = pending.undo ? state.confirmed.previous.applied : pending.result.revision;
    if (current.applied !== applied) {
      if (current.applied !== pending.previous.applied) throw new Error(changedBuild);
      const ok = pending.undo ? checks.rollback(key,record.id,current.applied,state.confirmed.previous) :
        checks.applied(key,record.id,pending.result);
      if (!ok) throw new Error(changedBuild);
    }
    await changePending(key,record,pending.token,s=>finishGuideHistory(s,source));
  }

  function cleanBuild(ctx) {
    const live = liveModel(ctx.game), stored = storedModel(ctx);
    return guideModelReady(live,stored,storedNotes(stored)) && !live.dirty && guideSaveConfirmed(stored);
  }

  async function reconcile(ctx,record,state,request) {
    const pending = state.pending;
    if (context().key !== ctx.key || request !== view) return;
    // A profile can become readable before its planner has hydrated. Retry
    // on a settled document instead of leaving an abandoned transaction.
    if (!cleanBuild(ctx)) { request.waiting=true; return; }
    const code = await guideSavedCode(win,ctx,storedModel(ctx));
    if (context().key !== ctx.key || request !== view) return;
    if (!sameGuideSave(context(),ctx) || !cleanBuild(ctx) || operation) {
      request.waiting=true;
      return;
    }
    const source = code && codeSource(code);
    const action = guideRecovery(pending,source,model(ctx)?.stamp);
    if (action === 'commit') {
      await commitHistory(ctx.key,record,pending,source);
    } else if (action === 'cancel') {
      await changePending(ctx.key,record,pending.token,({pending,...rest})=>rest);
    } else if (action === 'wait') throw new Error(noBackup);
    else throw new Error(interrupted);
    view=null;
    render();
  }

  function loadHistory(ctx,record) {
    if (operation || !ctx.key || !record) return;
    if (view?.key === ctx.key && view.id === record.id && view.applied === record.applied) {
      if (!view.waiting || now() < view.retryAt) return;
      view.retryAt=now()+1000;
      if (!cleanBuild(ctx)) return;
    }
    const request = view = {key:ctx.key,id:record.id,applied:record.applied};
    history.read(ctx.key).then(state=>{
      if (view !== request || !sameGuideHistory(state,record)) return;
      if (state.pending) {
        request.retryAt=now()+1000;
        return lockHistory(ctx.key,()=>reconcile(ctx,record,state,request));
      }
      if (state.revision === record.applied) request.state=state;
      render();
    }).catch(error=>{
      if (view !== request) return;
      if ([interrupted,noBackup].includes(error.message)) info(ctx.key,error.message,true);
      else if (request.retryAt) request.waiting=true;
    });
  }

  async function viewChanges() {
    const ctx = context(), record = checks.read(ctx.key);
    if (operation || !record) return;
    const job = {key:ctx.key, kind:'preview'};
    operation=job; feedback=null; preview=null; render();
    try {
      const result = await checks.check(ctx.key);
      const state = await history.read(ctx.key);
      const current = checks.read(ctx.key);
      if (operation !== job || !result || current?.id !== record.id || current.latest !== result.revision ||
          current.applied !== record.applied || context().key !== ctx.key) return;
      const baseline = sameGuideHistory(state,current) && state.revision === record.applied ? state.baseline : null;
      preview = {id:record.id,applied:record.applied,revision:result.revision,changes:guideChanges(baseline,result.summary)};
    } catch (error) {
      if (operation === job) info(ctx.key,i18n.diagnostic('Guide update failed',error.message),true);
    } finally { if (operation === job) operation=null; render(); }
  }

  const acceptsUrl = game => value => guideNoteUrl(win, guideSources, game, value);
  function storedNotes(value) {
    const meta = value?.meta?.meta;
    if (!meta) return null;
    if (typeof meta.display?.notes_markdown === 'string') return meta.display.notes_markdown;
    if (typeof meta.display?.notes === 'string') return meta.display.notes;
    const children = meta._poe2?.notes?.children;
    return Array.isArray(children) ? children.filter(row => row?.kind === 'Text').at(-1)?.value ?? '' : '';
  }

  function liveNotes(game) {
    const live = liveModel(game);
    return live?.notesMarkdown ?? live?.notes;
  }

  function recoverFromNotes(ctx) {
    const live = liveModel(ctx.game);
    if (!ctx.key || !ctx.sourceValue || !live || live.dirty || live.pending || live.error ||
        live.rev !== live.replyRev || operation) return;
    if (observed?.key === ctx.key && observed.source === ctx.sourceValue &&
        observed.epoch === live.docEpoch && observed.rev === live.rev) return;
    if (now() - lastNotesRead < 250) return;
    lastNotesRead = now();
    const value = storedModel(ctx);
    if (!matchesGuideBuild(ctx,value,codeSource,savedBaselineSource)) return;
    const notes = storedNotes(value), current = liveNotes(ctx.game);
    if (notes === null || (typeof current === 'string' && current !== notes)) return;
    const {url} = readGuideNotes(notes, acceptsUrl(ctx.game));
    try {
      if (url) checks.restore(ctx.key,ctx.game,url);
      else if (checks.read(ctx.key)) checks.remove(ctx.key);
      observed = {key:ctx.key, source:ctx.sourceValue, epoch:live.docEpoch, rev:live.rev};
    } catch (_) { /* The saved Notes remain available when profile storage recovers. */ }
  }

  const draftKey = realm => 'overexile:guide-import-draft:' + realm;
  function setDraft(value, realm) {
    draft = value;
    try {
      if (value) win.sessionStorage.setItem(draftKey(realm),JSON.stringify(value));
      else if (realm) win.sessionStorage.removeItem(draftKey(realm));
    } catch (_) { /* Keep following this draft in memory. */ }
  }
  function importReceipt(url, build, full, title) {
    const ctx = context();
    if (!ctx.game || !isGuideRevision(build.revision)) return null;
    return {game:ctx.game, realm:ctx.realm, beforeKey:ctx.key, beforeStamp:model(ctx)?.stamp, beforeEpoch:liveModel(ctx.game)?.docEpoch,
      url, result:{revision:build.revision, summary:build.summary, title, target:full ? {kind:'full'} :
        {kind:'variant', name:build.name, id:build.id || null}}};
  }
  function followDraft(ctx) {
    if (ctx.realm !== draftRealm) {
      draftRealm = ctx.realm;
      try { draft = ctx.realm && JSON.parse(win.sessionStorage.getItem(draftKey(ctx.realm))); }
      catch (_) { draft = null; }
    }
    if (!draft || !ctx.game || draft.realm !== ctx.realm) return;
    const live = liveModel(ctx.game);
    const sameDocument = documentId === draft.documentId && live && draft.epoch != null;
    if (sameDocument && live.docEpoch !== draft.epoch) {
      setDraft(null,ctx.realm);
      return;
    }
    if (draft.beforeKey && draft.beforeKey === ctx.key) return;
    if (!ctx.key && (draft.token || now() - lastDraftRead < 250)) return;
    lastDraftRead = now();
    const state = model(ctx);
    if (!state) return;
    const confirmedEpoch = sameDocument && live.docEpoch === draft.epoch;
    if (!draft.token && !ctx.key && (confirmedEpoch || state.stamp !== draft.beforeStamp)) {
      setDraft({...draft, token:state.token},ctx.realm);
    } else if (ctx.key && (confirmedEpoch || draft.token === state.token || draft.token === state.baseline)) {
      const receipt = draft;
      const notes = liveNotes(ctx.game) ?? state.notes;
      if (typeof notes !== 'string') return;
      setDraft(null,ctx.realm);
      if (readGuideNotes(notes,acceptsUrl(ctx.game)).url !== receipt.url) return;
      try { checks.track(ctx.key,ctx.game,receipt.url,receipt.result,true); }
      catch (_) { info(ctx.key,'The guide opened, but this profile could not save its tracking link.',true); }
    }
  }
  function imported(receipt) {
    const ctx = context();
    if (ctx.realm !== receipt.realm) return;
    draftRealm = ctx.realm;
    const epoch = liveModel(ctx.game)?.docEpoch;
    setDraft({...receipt, documentId, epoch:epoch !== receipt.beforeEpoch ? epoch : null}, ctx.realm);
    lastDraftRead = 0;
    followDraft(ctx);
  }

  win.addEventListener('pagehide',() => {
    const ctx = context();
    if (!ctx.key && draft && draft.realm === ctx.realm && draft.documentId === documentId &&
        draft.epoch === liveModel(ctx.game)?.docEpoch) {
      const state = model(ctx);
      if (state) setDraft({...draft, token:state.token},ctx.realm);
    }
  });

  function create(tag, text, parent) {
    const el = doc.createElement(tag);
    if (text) el.append(i18n.node(text));
    parent?.append(el);
    return el;
  }
  function setText(node, key) { const value=t(key); if (node.textContent !== value) node.textContent = value; }
  function action(text, parent, callback) {
    const el = create('button',text,parent);
    el.type = 'button';
    el.addEventListener('click', event => { if (event.isTrusted) callback(); });
    return el;
  }

  function buildSettings() {
    const section = create('div','');
    section.dataset.overexileGuideSettings = '';
    create('h4','Build guide updates',section);
    const intervalLabel = create('label','Check every (minutes)',section);
    const interval = create('input','',intervalLabel);
    interval.type = 'number'; interval.min = '1'; interval.step = '1';
    interval.dataset.overexileGuideInterval = '';
    const urlLabel = create('label','Guide URL for this build',section);
    const url = create('input','',urlLabel);
    url.type = 'url'; url.autocomplete = 'off'; url.spellcheck = false; url.maxLength = 4096;
    url.dataset.overexileTrackUrl = ''; url.placeholder = 'https://…';
    const actions = create('div','',section);
    const link = action('Track guide',actions,() => linkGuide());
    const check = action('Check now',actions,async () => {
      const {key} = context();
      if (!key || operation) return;
      const job = {key, kind:'check'};
      operation = job;
      feedback = null;
      render();
      try { await checks.check(key); }
      catch (_) { info(key,'This profile could not store the check result.',true); }
      finally { if (operation === job) operation = null; render(); }
    });
    const unlink = action('Stop tracking',actions,() => linkGuide(true));
    const peek = action('View changes',actions,viewChanges);
    peek.dataset.overexileGuidePreview = '';
    const undo = action('Undo last update',actions,()=>undoGuide(view?.state?.confirmed?.after));
    undo.dataset.overexileGuideUndo = '';
    const status = create('p','',section);
    status.dataset.overexileGuideTrackingStatus = '';
    status.setAttribute('role','status');
    interval.addEventListener('change',() => {
      try { checks.setMinutes(interval.valueAsNumber); i18n.bind(interval,'validationMessage',''); feedback = null; }
      catch (e) { i18n.bind(interval,'validationMessage',e.message); interval.reportValidity(); }
      render();
    });
    url.addEventListener('input',() => i18n.bind(url,'validationMessage',''));
    url.addEventListener('keydown',e => {
      if (e.isTrusted && e.key === 'Enter' && !e.isComposing) { e.preventDefault(); linkGuide(); }
    });
    const changes = create('section','',section);
    changes.dataset.overexileGuideChanges = '';
    changes.setAttribute('aria-live','polite');
    settings = {section, interval, url, link, check, unlink, status, peek, undo, changes};
    return section;
  }

  function renderChanges(record,changed,busy) {
    const {peek,undo,changes} = settings;
    const last = record && view?.id === record.id && view.applied === record.applied && view.state?.confirmed;
    const pending = changed && preview?.id === record.id && preview.applied === record.applied &&
      preview.revision === record.latest && preview;
    peek.hidden = !changed || !record?.applied;
    undo.hidden = !last;
    peek.disabled = undo.disabled = !!busy;
    if (settings.pending === pending && settings.last === last) return;
    settings.pending=pending; settings.last=last;
    changes.replaceChildren();
    changes.hidden = !last && !pending;
    for (const [title,data] of [['Available update',pending],['Last update',last]]) {
      if (!data) continue;
      create('strong',title,changes);
      if (!data.changes) {
        create('p','No earlier guide details are available for comparison.',changes);
        continue;
      }
      const list = create('ul','',changes);
      for (const line of data.changes) {
        const item = create('li','',list);
        if (line.stage) item.append(line.stage+' · ');
        item.append(i18n.node(line));
      }
    }
  }

  async function waitFor(guard, probe, message, timeout = 6500) {
    const deadline = now() + timeout;
    while (now() < deadline) {
      guard();
      const value = probe();
      if (value) return value;
      await new Promise(resolve => win.setTimeout(resolve,60));
    }
    throw new Error(message);
  }

  async function editSourceLine(ctx, url, guard) {
    guard();
    const accepts = acceptsUrl(ctx.game);
    const current = liveNotes(ctx.game);
    if (typeof current === 'string' && readGuideNotes(current,accepts).url === url) return;
    const wait = (probe, message) => waitFor(guard,probe,message);
    const textarea = '[data-testid="build-notes-textarea"]';
    const edit = '[data-testid="notes-tab-edit"],[data-testid="notes-drawer-edit"],[data-testid="notes-drawer-empty-edit"]';
    const tabs = '[data-testid="desk-rp-tab-notes"],[data-testid="notes-drawer-tab"]';
    let oldTab;
    const oldModal = visible('[data-testid="notes-fullscreen-modal"]');
    const oldTextarea = visible(textarea);
    let openedTab, expanded, editor, oldMode, readView;
    try {
      if (!oldTextarea && !visible(edit)) {
        openedTab = visible(tabs) || visible('[data-testid="pob-mode-notes"],[data-testid="ws-tab-notes"]');
        if (!openedTab) {
          const toggle = visible('[data-testid="desk-toggle-inspector"],[data-testid="desk-pane-handle-insp"]');
          if (toggle && toggle.getAttribute('aria-expanded') !== 'true') { expanded = toggle; toggle.click(); }
          openedTab = await wait(() => visible(tabs),'Solved Exile’s Notes tab is unavailable.');
        }
        const group = openedTab.closest('[data-ws-group],.ws-group,[data-testid="pob-sidebar"]');
        oldTab = group ? group.querySelector('[role="tab"][aria-selected="true"],button[data-testid^="pob-mode-"][aria-pressed="true"]') :
          visible('[data-testid^="desk-rp-tab-"][aria-selected="true"],[role="tablist"] [role="tab"][aria-selected="true"][data-testid$="-drawer-tab"]');
        openedTab.click();
      }
      for (let i = 0; i < 2 && !visible(textarea); i++) {
        const control = await wait(() => visible(textarea) || visible(edit),'Solved Exile’s Notes editor is unavailable.');
        if (control.matches(textarea)) break;
        if (control.dataset.testid === 'notes-tab-edit')
          readView = test('notes-tab-read',control.closest('[data-testid="build-notes-editor"]'));
        control.click();
      }
      editor = await wait(() => visible(textarea),'Solved Exile did not open the build’s Notes for editing.');
      const panel = editor.closest('[data-testid="build-notes-editor"]');
      // Work in the format that owns these Notes, including PoE1's Markdown.
      if (panel) {
        const owner = typeof liveModel(ctx.game)?.notesMarkdown === 'string' ? 'markdown' : 'pob';
        const mode = test('notes-mode-' + owner,panel);
        if (mode && mode.getAttribute('aria-pressed') !== 'true') {
          oldMode = panel.querySelector('[data-testid^="notes-mode-"][aria-pressed="true"]');
          mode.click();
          await wait(() => mode.getAttribute('aria-pressed') === 'true','The Notes format did not finish switching.');
          editor = await wait(() => visible(textarea),'Solved Exile closed the Notes editor.');
        }
      }
      const next = writeGuideNotes(editor.value,url,accepts);
      if (editor.value !== next) {
        editor.focus({preventScroll:true});
        Object.getOwnPropertyDescriptor(win.HTMLTextAreaElement.prototype,'value').set.call(editor,next);
        editor.dispatchEvent(new win.Event('input',{bubbles:true}));
        editor.blur();
      }
      await wait(() => (liveNotes(ctx.game) ?? storedNotes(storedModel(ctx))) === next,
        'Solved Exile did not confirm the guide URL in this build’s Notes.');
    } finally {
      // If the person changed builds mid-edit, leave their new view alone.
      if (context().key === ctx.key) {
        if (oldMode?.isConnected) oldMode.click();
        if (readView?.isConnected && !oldTextarea) readView.click();
        const close = !oldModal && visible('[data-testid="notes-fullscreen-close"]');
        if (close) close.click();
        if (openedTab && oldTab?.isConnected && oldTab !== openedTab) oldTab.click();
        if (expanded?.isConnected) expanded.click();
      }
    }
  }

  async function saveCurrent(ctx, guard, url) {
    guard();
    const epoch = liveModel(ctx.game)?.docEpoch;
    const selector = '[data-testid="desk-save"],[data-testid="header-save-button"],[data-testid="build-file-save"]';
    let sent = false;
    await waitFor(guard,() => {
      const live = liveModel(ctx.game), control = visible(selector);
      if (epoch != null && live?.docEpoch !== epoch) throw new Error('The planner changed builds before saving.');
      const tone = control?.dataset.tone;
      if (tone === 'fail') throw new Error('Solved Exile could not save this build. Check its sync status.');
      if (!sent && control && tone !== 'busy' && !control.disabled && control.getAttribute('aria-disabled') !== 'true') {
        sent = true;
        control.click();
        return false;
      }
      if (control?.querySelector('.desk-tb-save-dot') || ['busy','live','ready'].includes(tone)) return false;
      if (live && (live.dirty || live.pending || live.error)) return false;
      const state = storedModel(ctx);
      const notes = storedNotes(state);
      return guideSaveConfirmed(state) && typeof notes === 'string' && readGuideNotes(notes,acceptsUrl(ctx.game)).url === url;
    }, 'Solved Exile has not confirmed the save. Check the build’s Save or sync status.',20000);
  }

  async function linkGuide(unlink = false) {
    const ctx = context();
    if (!ctx.key || operation) return;
    const url = unlink ? null : settings.url.value.trim();
    if (url !== null && !acceptsUrl(ctx.game)(url)) {
      i18n.bind(settings.url,'validationMessage','Enter an HTTPS link to an individual guide from a supported site.');
      settings.url.reportValidity(); return;
    }
    const job = {key:ctx.key, kind:unlink ? 'unlink' : 'link', generation};
    const epoch = liveModel(ctx.game)?.docEpoch;
    const guard = () => {
      if (operation !== job || generation !== job.generation || context().key !== ctx.key ||
          (epoch != null && liveModel(ctx.game)?.docEpoch !== epoch)) throw new Error('The open build changed.');
    };
    operation = job;
    feedback = null;
    render();
    let returnToSettings = false;
    try {
      const result = unlink ? null : await checks.fetchGuide(ctx.game, url, {kind:'preferred'});
      guard();
      // Solved Exile blocks the Notes and Save controls behind Settings.
      // Close only our own page and return to the same field after the save.
      const sheet = settings.section.closest('[data-testid="settings-sheet"]');
      const close = sheet && shown(settings.section) && test('settings-sheet-close',sheet);
      if (close) {
        close.click();
        await waitFor(guard, () => !shown(sheet), 'Solved Exile’s Notes editor is unavailable.');
        returnToSettings = true;
      }
      await editSourceLine(ctx,url,guard);
      await saveCurrent(ctx,guard,url);
      guard();
      if (unlink) {
        checks.remove(ctx.key);
        settings.url.value = '';
        info(ctx.key,'Guide tracking stopped for this build.');
      } else {
        checks.track(ctx.key,ctx.game,url,result,false);
        info(ctx.key,'Guide linked in Notes. Select Apply guide next to New to load this version.');
      }
    } catch (error) { if (operation === job) info(ctx.key,i18n.diagnostic('Guide update failed',error.message),true); }
    finally {
      const restore = returnToSettings && operation === job && context().key === ctx.key;
      if (operation === job) operation = null;
      render();
      if (restore) openSettings(settings.url);
    }
  }

  function render(ctx = context()) {
    const record = checks.read(ctx.key);
    const busy = operation && operation.key === ctx.key ? operation.kind : null;
    const changed = record?.latest && record.latest !== record.applied;
    const label = busy === 'undo' ? 'Restoring build…' : busy === 'apply' ? 'Updating guide…' : changed ?
      (record.applied ? 'Update guide' : 'Apply guide') : record?.error ? 'Guide check failed' : record ? 'Guide' : 'Track guide';
    if (button) {
      setText(button.querySelector('span'),label);
      if (button.getAttribute('aria-label') !== t(label)) button.setAttribute('aria-label',t(label));
      const title = changed ? 'Load this guide version into the open build' : 'Open build guide settings';
      if (button.title !== t(title)) button.title = t(title);
      if (button.disabled !== !!busy) button.disabled = !!busy;
      button.toggleAttribute('data-guide-update',!!changed);
    }
    if (!settings) return;
    renderChanges(record,changed,busy);
    const {url, interval, link, unlink, check, status} = settings;
    const trackedUrl = record?.url || '';
    if (fieldKey !== ctx.key || (fieldUrl !== trackedUrl && url.value === fieldUrl)) {
      fieldKey = ctx.key;
      url.value = trackedUrl;
      i18n.bind(url,'validationMessage','');
    }
    fieldUrl = trackedUrl;
    if (doc.activeElement !== interval) interval.value = String(checks.minutes());
    url.disabled = !ctx.key || !!busy;
    link.disabled = url.disabled;
    setText(link,record ? 'Replace guide' : 'Track guide');
    check.hidden = unlink.hidden = !record;
    check.disabled = !!busy;
    unlink.disabled = !!busy;
    let text = 'Save this build in Solved Exile to link a guide.';
    if (ctx.key) text = 'Link one source guide to this build.';
    if (record) {
      const title = record.title || t('Guide');
      const selection = record.target.kind === 'variant' && record.target.name ? ' · ' + record.target.name : '';
      const state=record.error ? i18n.diagnostic('Guide update failed',record.error) : (!record.latest ? 'Waiting for the first source check.' :
        !record.applied ? 'Ready to apply.' : changed ? {key:'Update found {date}.',values:{date:new Date(record.foundAt).toLocaleString(i18n.locale)}} :
        'Up to date.');
      text = title + selection + ' · ' + t(state);
      if (record.checkedAt) text += ' ' + t('Last checked {date}.',{date:new Date(record.checkedAt).toLocaleString(i18n.locale)});
    }
    const currentFeedback = feedback && feedback.key === ctx.key &&
      (!record || feedback.at >= record.checkedAt) ? feedback : null;
    if (currentFeedback) text = currentFeedback.text;
    if (busy) text = busy === 'undo' ? 'Restoring build…' : busy === 'apply' ? 'Updating the open build…' :
      busy === 'unlink' ? 'Removing the guide URL from Notes…' : 'Checking the source guide…';
    setText(status,text);
    const role = !busy && (currentFeedback ? currentFeedback.error : record?.error) ? 'alert' : 'status';
    if (status.getAttribute('role') !== role) status.setAttribute('role',role);
  }

  function mount() {
    const ctx = context();
    if (ctx.key !== contextKey) {
      contextKey = ctx.key;
      generation++;
      operation = null; feedback = null;
      view = null; preview = null;
      notice?.remove(); notice = null;
    }
    if (ctx.game) { checks.start(); followDraft(ctx); recoverFromNotes(ctx); loadHistory(ctx,checks.read(ctx.key)); }
    const anchor = ctx.game && (doc.querySelector('[data-overexile-toolbar] > [data-overexile-report-bug]') ||
      visible('button[data-testid="desk-build-menu-button"],button[data-testid="desk-new-build-button"],button[data-testid="ptr-new-build-button"],button[data-testid="pob-back"]'));
    if (anchor) {
      if (!button) {
        button = action('',null,() => {
          const current = context(), record = checks.read(current.key);
          if (record?.latest && record.latest !== record.applied) applyGuide(current,record);
          else openSettings(settings?.url);
        });
        button.dataset.overexileTrackGuide = '';
        create('span','',button);
      }
      if (anchor.nextElementSibling !== button) anchor.after(button);
    } else if (button?.isConnected) button.remove();
    render(ctx);
  }

  // Dropping a source onto the next build would be worse than asking to link it manually.
  // Save, then load writes the player's edits *before* the importer returns.
  // Recheck the row at the user's click, after any time spent in the prompt.
  win.addEventListener('click',async event=>{
    const job=operation, save=event.target.closest?.('[data-testid="unsaved-gate-save"]');
    if (!save || !job?.verifySave || job.approvedSave === save) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (!event.isTrusted || job.checkingSave) return;
    job.checkingSave=true;
    try {
      await job.verifySave();
      if (operation !== job || job.canceled || !shown(save)) return;
      job.approvedSave=save;
      save.click();
    } catch (error) {
      if (operation !== job || job.canceled) return;
      job.saveError=error;
      if (shown(save)) test('unsaved-gate-cancel')?.click();
    } finally {
      job.approvedSave=null;
      job.checkingSave=false;
    }
  },true);

  doc.addEventListener('click', event => {
    const target = event.target.closest?.('button,[data-testid="builds-row"]')?.dataset.testid;
    if (['desk-new-build-button','ptr-new-build-button','builds-load','builds-row-open','builds-detail-open','builds-open-copy'].includes(target)) {
      generation++;
      operation = null;
      if (draft && draft.epoch == null) setDraft(null,draft.realm);
    }
    if (operation?.kind === 'apply') {
      if (target === 'unsaved-gate-cancel') operation.canceled = true;
      if (target === 'unsaved-gate-discard' || target === 'unsaved-gate-save') {
        operation.continued = true;
        operation.saveEdits = target === 'unsaved-gate-save';
      }
    }
  },true);

  // The prompt can appear and be dismissed with Escape between status checks.
  win.addEventListener('keydown', event => {
    if (event.key === 'Escape' && operation?.kind === 'apply' && shown(test('unsaved-changes-gate')))
      operation.waitingForChoice = true;
  },true);

  function showOutcome(key, text, error, after) {
    info(key,text,error);
    notice?.remove();
    notice = create('div','',doc.body);
    notice.dataset.overexileGuideNotice = '';
    notice.dataset.overexileTrackingNotice = '';
    create('p',text,notice).setAttribute('role',error ? 'alert' : 'status');
    if (after) action('Undo last update',notice,()=>undoGuide(after)).dataset.overexileGuideUndo = '';
    action('Dismiss',notice,() => { notice?.remove(); notice = null; });
  }

  function undoGuide(after) {
    const ctx=context(), record=checks.read(ctx.key);
    if (record && after && !operation) applyGuide(ctx,record,after);
  }

  // The tabbed importer stages a file until the user submits it. The older
  // paste disclosure imports immediately on change. Both must target the
  // existing library entry and replace the whole guide, including Notes.
  async function prepareGuideImport(sheet, wait, stageFile) {
    const panel = () => test('import-source-file',sheet) || test('import-paste-section',sheet);
    const start = await wait(() => panel() || visible('[data-testid="builds-import"]',sheet),
      'The planner’s Import tab is unavailable.');
    if (start.dataset.testid === 'builds-import') start.click();
    const source = await wait(panel,'The planner’s build importer is unavailable.');
    const tabbed = source.dataset.testid === 'import-source-file';
    const landing = !tabbed && !!test('import-sources',sheet);
    const staged = tabbed || landing;
    if (tabbed) {
      if (source.getAttribute('aria-selected') !== 'true') source.click();
    } else {
      const disclosure = test('import-paste-toggle',source);
      if (disclosure?.getAttribute('aria-expanded') === 'false' || !test('build-import-file-input',source))
        disclosure?.click();
    }
    const file = () => test('build-import-file-input',sheet);
    const input = await wait(file,'The planner’s file importer is unavailable.');
    if (staged && (test('import-file-selected',sheet) || (landing && test('build-import-textarea',sheet)?.value)))
      throw new Error('The planner’s file importer is unavailable.');
    // In the single-page importer the file must be present before Update
    // build and its scope controls exist. Only stage an existing saved build.
    const filename = landing ? stageFile(input) : null;
    const current = await wait(() => visible('[data-testid="import-dest-current"]',sheet),
      'Solved Exile did not offer to replace the open build.');
    if (current.getAttribute('aria-checked') !== 'true') current.click();
    const replacing = () => test('import-dest-current',sheet)?.getAttribute('aria-checked') === 'true' &&
      test('import-destination',sheet)?.dataset.value === 'current' &&
      (!tabbed || test('import-source-file',sheet)?.getAttribute('aria-selected') === 'true');
    await wait(replacing,'Solved Exile did not select the open build as the import destination.');
    const scopeError = 'Solved Exile did not enable every part of the guide for import.';
    if (staged) await wait(() => test('import-scope-options',sheet),scopeError);
    const scopes = '[data-testid="import-scope-options"] [data-testid^="import-scope-"]';
    const options = [...sheet.querySelectorAll(scopes)].map(el => [el.dataset.testid,true]);
    for (const key of ['import-keep-notes','import-keep-config']) {
      if (test(key,sheet)) options.push([key,false]);
    }
    const matches = (key,value) => {
      const el = test(key,sheet);
      return el?.getAttribute('aria-checked') === String(value) || el?.checked === value;
    };
    for (const [key,value] of options) {
      if (!matches(key,value)) {
        test(key,sheet)?.click();
        await wait(() => matches(key,value),scopeError);
      }
    }
    function verify() {
      if (!shown(sheet) || !replacing()) throw new Error('Solved Exile did not select the open build as the import destination.');
      if (!options.every(([key,value]) => matches(key,value))) throw new Error(scopeError);
    }
    return {staged, file, verify, filename};
  }

  async function applyGuide(ctx, record, undoSource = null) {
    if (operation || !ctx.key) return;
    const job = {key:ctx.key, kind:undoSource ? 'undo' : 'apply', generation, token:win.crypto.randomUUID()};
    operation = job; feedback = null; preview=null; render();
    try {
      await lockHistory(ctx.key,()=>replaceGuide(ctx,record,job,undoSource));
    } catch (error) {
      if (operation === job) showOutcome(ctx.key,i18n.diagnostic('Guide update failed',error.message),!job.canceled);
    } finally {
      if (operation === job) {operation = null; view=null;}
      render();
    }
  }

  async function replaceGuide(ctx,record,job,undoSource) {
    const undo = !!undoSource;
    const guard = () => {
      if (job.saveError) throw job.saveError;
      if (job.canceled) throw new Error('Guide update canceled.');
      const current = context(), linked = checks.read(ctx.key);
      if (operation !== job || generation !== job.generation || current.key !== ctx.key || !sameGuideName(ctx,current) ||
          linked?.id !== record.id || linked.url !== record.url || linked.applied !== record.applied ||
          guideTargetKey(linked.target) !== guideTargetKey(record.target)) throw new Error(changedBuild);
    };
    const wait = (probe, message, timeout) => waitFor(guard,probe,message,timeout);
    let openedSheet, progress, pending, saving = false;
    try {
      guard();
      const originalEpoch = liveModel(ctx.game)?.docEpoch;
      const state = await history.read(ctx.key);
      const previous = sameGuideHistory(state,record) && state.revision === record.applied && state.confirmed;
      if (sameGuideHistory(state,record) && state.pending) throw new Error(interrupted);
      if (undo && (!previous || previous.after !== undoSource || !cleanBuild(ctx) ||
          !validDeviceCode(previous.code,GUIDE_CODE_LIMIT))) throw new Error(cannotUndo);
      const result = undo ? {code:previous.code,title:ctx.name} :
        await checks.fetchGuide(ctx.game,record.url,record.target,true);
      guard();
      if (!sameGuideSave(context(),ctx) || originalEpoch == null || liveModel(ctx.game)?.docEpoch !== originalEpoch)
        throw new Error('The open build changed while the source was loading.');
      if (!undo && guideTargetKey(result.target) !== guideTargetKey(record.target)) throw new Error(changedBuild);
      if (!undo && checks.withdrawn(ctx.key,record,result)) {
        if (checks.read(ctx.key)?.latest === record.applied) showOutcome(ctx.key,'Up to date.',false);
        return;
      }
      const original = await guideSavedCode(win,ctx,storedModel(ctx));
      guard();
      if (!sameGuideSave(context(),ctx)) throw new Error(changedBuild);
      if (!original) throw new Error(noBackup);
      if (undo && codeSource(original) !== undoSource) throw new Error(cannotUndo);
      const oldSource = codeSource(original);
      const staged = {token:job.token,undo,start:oldSource,previous:{applied:record.applied,target:record.target}};
      if (!undo) {
        staged.code = original;
        staged.result = {revision:result.revision,title:result.title,target:result.target,summary:result.summary};
      }
      await history.change(ctx.key,saved=>{
        guard();
        const current = sameGuideHistory(saved,record) ? saved : emptyHistory(record);
        if (current.pending || (undo && current.confirmed?.after !== undoSource)) throw new Error(changedBuild);
        return {...current,pending:staged};
      });
      pending = staged;
      guard();
      const panel = settings?.section?.closest('[data-testid="settings-sheet"]');
      if (undo && shown(panel)) {
        test('settings-sheet-close',panel)?.click();
        await wait(()=>!shown(panel),'The planner’s Builds button is unavailable.');
      }
      let sheet = visible('[data-testid="observatory"]');
      if (!sheet) {
        const menu = visible('[data-testid="desk-build-menu-button"],[data-testid="header-more-button"]');
        if (menu && menu.getAttribute('aria-expanded') !== 'true') {
          menu.click();
          await wait(() => visible('[data-testid="desk-import-button"],[data-testid="header-more-import"]'),'The planner’s Builds button is unavailable.');
        }
        const open = visible('[data-testid="desk-import-button"],[data-testid="desk-builds-button"],[data-testid="header-more-import"],[data-testid="header-import-button"],[data-testid="header-import-cta"],[data-testid="pob-mode-import"]');
        if (!open || open.disabled) throw new Error('The planner’s Builds button is unavailable.');
        notice?.remove();
        progress = create('div',undo ? 'Restoring build…' : 'Updating the open build…',doc.body);
        progress.dataset.overexileGuideNotice = '';
        progress.dataset.overexileGuideProgress = '';
        progress.setAttribute('role','status');
        open.click();
        sheet = await wait(() => visible('[data-testid="observatory"]'),'Solved Exile did not open Builds.');
        openedSheet = sheet;
      }
      const before = model(ctx);
      if (!before) throw new Error('The open build has not finished loading.');
      const seen = guidePlannerErrors(doc,sheet);
      const beforeEpoch = liveModel(ctx.game)?.docEpoch;
      guard();
      if (beforeEpoch !== originalEpoch || !sameGuideSave(context(),ctx)) throw new Error('The open build changed.');
      if (undo && !cleanBuild(ctx)) throw new Error(cannotUndo);
      if (!undo) job.verifySave = async ()=>{
        guard();
        const active = context();
        const code = await guideSavedCode(win,active,storedModel(active));
        guard();
        if (code !== original || !sameGuideSave(context(),ctx) ||
            liveModel(ctx.game)?.docEpoch !== beforeEpoch) throw new Error(changedBuild);
      };
      const stageFile = input => {
        guard();
        if (liveModel(ctx.game)?.docEpoch !== beforeEpoch || !sameGuideSave(context(),ctx)) throw new Error(changedBuild);
        return deliverGuideFile(win,input,result.code,result.title || 'Build guide');
      };
      const importer = await prepareGuideImport(sheet,wait,stageFile);
      importer.verify();
      const filename = importer.filename || stageFile(importer.file());
      if (importer.staged) {
        const submit = await wait(() => {
          const button = test('build-import-analyze',sheet);
          return test('import-file-selected',sheet)?.textContent.includes(filename) && button && !button.disabled &&
            button.getAttribute('aria-disabled') !== 'true' && button;
        },'The planner’s file importer is unavailable.');
        guard();
        if (beforeEpoch != null && liveModel(ctx.game)?.docEpoch !== beforeEpoch)
          throw new Error('The open build changed.');
        if (undo && !cleanBuild(ctx)) throw new Error(cannotUndo);
        importer.verify();
        submit.click();
      }
      let deadline = now() + 30000;
      while (true) {
        await new Promise(resolve => win.setTimeout(resolve,100));
        guard();
        for (const [node,text] of guidePlannerErrors(doc,sheet)) {
          if (text && seen.get(node) !== text) throw new Error(text);
        }
        if (shown(test('unsaved-changes-gate'))) {
          if (undo) throw new Error(cannotUndo);
          job.waitingForChoice = true;
          deadline = now() + 30000;
          continue;
        }
        if (job.waitingForChoice && !job.continued && shown(sheet)) {
          job.canceled = true;
          throw new Error('Guide update canceled.');
        }
        const live = liveModel(ctx.game);
        if (live?.error && !shown(sheet)) throw new Error(live.error.message || 'Solved Exile rejected this guide.');
        if (!shown(sheet)) {
          if (beforeEpoch != null && live) {
            if (live.docEpoch !== beforeEpoch && !live.pending && live.replyRev === live.rev) break;
          } else {
            const state = model(ctx);
            if (state && state.stamp !== before.stamp) break;
          }
        }
        if (now() >= deadline) throw new Error('Solved Exile did not confirm the replacement. The guide update is still available.');
      }
      guard();
      job.verifySave=null;
      progress?.remove();
      const importedEpoch = liveModel(ctx.game)?.docEpoch;
      const sameImport = ()=>{
        guard();
        if (liveModel(ctx.game)?.docEpoch !== importedEpoch) throw new Error(changedBuild);
      };
      if (!undo) await editSourceLine(ctx,record.url,sameImport);
      const revision = liveModel(ctx.game)?.rev;
      await waitFor(sameImport,()=>{
        const live=liveModel(ctx.game), stored=storedModel(ctx);
        if (live?.rev !== revision) throw new Error(changedBuild);
        return guideModelReady(live,stored,storedNotes(stored));
      },'The open build has not finished loading.');
      const current = context(), loaded = model(ctx);
      if (!loaded || typeof loaded.notes !== 'string' ||
          readGuideNotes(loaded.notes,acceptsUrl(ctx.game)).url !== record.url) throw new Error(changedBuild);
      // Save, then load updates the original library entry while the newly
      // imported guide is still a draft. Keep that save, including local edits.
      let latest = original;
      if (job.saveEdits) {
        latest = await guideSavedCode(win,current,storedModel(current));
        if (!latest) throw new Error(noBackup);
      } else if (!sameGuideSave(current,ctx)) throw new Error(changedBuild);
      if (current.scope === 'local' && await guideDeviceRow(win,current) !== latest) throw new Error(changedBuild);
      if (current.scope === 'cloud' && !job.saveEdits && await guideCloudRow(win,current) !== latest)
        throw new Error(changedBuild);
      sameImport();
      pending = {...pending,start:codeSource(latest),stamp:loaded.stamp};
      if (!undo) pending.code=latest;
      await changePending(ctx.key,record,job.token,s=>({...s,pending}));
      sameImport();
      if (!sameGuideSave(context(),current) || model(ctx)?.stamp !== loaded.stamp ||
          liveModel(ctx.game)?.rev !== revision)
        throw new Error(changedBuild);
      saving = true;
      await saveCurrent(ctx,sameImport,record.url);
      sameImport();
      const saved = context();
      const code = await guideSavedCode(win,saved,storedModel(saved));
      sameImport();
      if (!code || !sameGuideSave(saved,context()) || !cleanBuild(saved)) throw new Error(interrupted);
      const after = codeSource(code);
      await commitHistory(ctx.key,record,pending,after);
      if (operation === job && context().key === ctx.key)
        showOutcome(ctx.key,undo ? 'Restored the previous build.' :
          {key:'Updated this build from {title}.',values:{title:result.title}},false,undo ? null : after);
    } catch (error) {
      if (pending && !saving)
        await changePending(ctx.key,record,job.token,({pending,...rest})=>rest).catch(()=>{});
      if (operation === job) {
        if (shown(openedSheet)) test('observatory-close',openedSheet)?.click();
      }
      throw error;
    } finally {
      progress?.remove();
    }
  }
  return {settings:buildSettings, mount, receive:checks.receive, importReceipt, imported};
}
