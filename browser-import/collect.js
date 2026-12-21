'use strict';

// The companion runs this in the selected tab when the player requests an
// export. Keep the portable format in src/build/browser_bundle.rs in sync.
async function collectLocalBuilds() {
  const origin = 'https://app.solvedexile.com';
  const maxLibrary = 2 * 1024 * 1024;
  const bytes = value => new TextEncoder().encode(value).length;
  const text = (value, max) => typeof value === 'string' && bytes(value) <= max;
  const object = value => !!value && typeof value === 'object' && !Array.isArray(value);
  const validId = value => typeof value === 'string' && /^b_[A-Za-z0-9_-]{1,118}$/.test(value);
  const code = (value, prefix) => text(value, maxLibrary) && value.startsWith(prefix) &&
    value.length > prefix.length && /^[\x21-\x7e]+$/.test(value);
  const integer = value => Number.isSafeInteger(value) && value >= 0;
  const error = message => ({error: message});
  const openPlanner = 'Open a Solved Exile planner for the game you want to export.';
  if (window.top !== window || window.location.origin !== origin) return error(openPlanner);
  const path = window.location.pathname;
  const current = path==='/' && window.document.querySelector(
    '[data-testid^="header-game-poe"][aria-current="page"], [data-testid^="pob-game-poe"][aria-current="page"]');
  const game = path==='/' ? current?.dataset.testid.split('-').pop() : /^\/(poe[12])(?:\/|$)/.exec(path)?.[1];
  if (!['poe1','poe2'].includes(game) || /^\/poe1\/ptr(?:\/|$)/.test(path)) return error(openPlanner);
  if (/^\/poe2\/ptr(?:\/|$)/.test(path)) return error('Open the PoE2 Live planner to export your saved Live builds.');
  const prefix = game==='poe1'?'solved_exile_':'solved_exile_poe2_';

  try {
    const key=prefix+'builds_v1';
    let rows, device=false;
    const db=await openDeviceLibrary(window.indexedDB);
    if (db) {
      try {
        const record=await new Promise((resolve,reject)=>{
          const read=db.transaction('libraries').objectStore('libraries').get(key);
          read.onsuccess=()=>resolve(read.result);
          read.onerror=()=>reject(read.error);
        });
        if (record!==undefined) {device=true;rows=record?.rows;}
      } finally {db.close();}
    }
    if (!device) {
      const raw = window.localStorage.getItem(key);
      if (!raw) return error('No locally saved '+(game==='poe1'?'PoE1':'PoE2')+' builds in this profile.');
      if (!text(raw, maxLibrary)) return error('The local build library exceeds the export size limit.');
      try { rows = JSON.parse(raw); } catch (_) { return error('The local build library is unreadable.'); }
    }
    if (!Array.isArray(rows) || !rows.length || rows.length > 1024)
      return error('No supported local build library in this profile.');

    const builds = [], seen = new Set();
    let skipped = 0, totalCode = 0;
    for (const row of rows) {
      const savedCode=device?deviceBuildCode(row?.codeBytes,maxLibrary):row?.code;
      if (!object(row) || (row.scope !== undefined && row.scope !== 'local') ||
          !validId(row.id) || !validDeviceCode(savedCode,maxLibrary)) {
        skipped++;
        continue;
      }
      if (seen.has(row.id)) return error('The local build library contains duplicate IDs.');
      seen.add(row.id);
      totalCode+=savedCode.length;
      if (totalCode>maxLibrary) return error('The saved build export exceeds the overlay size limit.');
      const build = {
        id: row.id,
        name: text(row.name, 1024) && row.name.trim() ? row.name : 'Imported build',
        code: savedCode
      };
      for (const key of ['createdAt', 'savedAt'])
        if (integer(row[key])) build[key] = row[key];
      if (object(row.summary)) {
        const summary = {};
        for (const key of ['className', 'ascendancy', 'mainSkill'])
          if (text(row.summary[key], 1024)) summary[key] = row.summary[key];
        if (integer(row.summary.level) && row.summary.level <= 255) summary.level = row.summary.level;
        if (Object.keys(summary).length) build.summary = summary;
      }
      for (const key of ['autoNamed', 'pinned'])
        if (typeof row[key] === 'boolean') build[key] = row[key];
      if (text(row.notes, 64 * 1024)) build.notes = row.notes;
      if (Array.isArray(row.tags) && row.tags.length <= 128 &&
          row.tags.every(tag => text(tag, 128))) build.tags = row.tags;
      builds.push(build);
    }
    if (!builds.length) return error('No code-backed local saved builds in this profile.');
    if (bytes(JSON.stringify(builds)) > maxLibrary)
      return error('The saved build export exceeds the overlay size limit.');

    let active = null;
    // A stale or account-only active record is not a local saved build.
    // The complete library can still be transferred without it.
    try {
      // Match the bridge's calculation store. A tab in transition must
      // never inherit a different tab's active pointer from localStorage.
      const tab = window.sessionStorage;
      const tabModel = tab?.getItem(prefix+'model_v1') != null;
      const tabDisplay = tab?.getItem(prefix+'display_v1') != null;
      const selection = tabModel || tabDisplay ? tab : window.localStorage;
      const rawActive = tabModel === tabDisplay ? selection.getItem(prefix+'active_build') : null;
      const current = text(rawActive, maxLibrary) ? JSON.parse(rawActive) : null;
      if (object(current) && current.scope === 'local' && validId(current.id) &&
          (code(current.sourceValue, 'code:') || current.sourceValue===current.libraryCode) &&
          builds.some(row => row.id === current.id && row.code === current.libraryCode)) {
        const row = builds.find(row => row.id === current.id);
        active = {
          id: current.id,
          name: text(current.name, 1024) && current.name.trim() ? current.name : row.name,
          scope: 'local',
          libraryCode: row.code,
          sourceValue: current.sourceValue
        };
        if (typeof current.autoNamed === 'boolean') active.autoNamed = current.autoNamed;
      }
    } catch (_) { /* Export the saved library without a stale active record. */ }
    return {bundle: {format: 'overexile-local-builds-v1', origin, game, builds, active}, skipped};
  } catch (_) {
    return error('Could not read this profile’s local saved builds.');
  }
}

if (typeof module !== 'undefined' && module.exports) module.exports = {collectLocalBuilds};
else collectLocalBuilds();
