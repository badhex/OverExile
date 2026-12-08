'use strict';

// This self-contained function runs once in the selected tab, only after
// the user requests an export. It reads two exact build keys and no other
// local storage, cookies, or model state. Only code-backed fields leave
// the page. Keep the contract in src/build/browser_bundle.rs in sync.
function collectLocalBuilds() {
  const origin = 'https://app.solvedexile.com';
  const libraryKey = 'solved_exile_poe2_builds_v1';
  const activeKey = 'solved_exile_poe2_active_build';
  const maxLibrary = 2 * 1024 * 1024;
  const bytes = value => new TextEncoder().encode(value).length;
  const text = (value, max) => typeof value === 'string' && bytes(value) <= max;
  const object = value => !!value && typeof value === 'object' && !Array.isArray(value);
  const validId = value => typeof value === 'string' && /^b_[A-Za-z0-9_-]{1,118}$/.test(value);
  const code = (value, prefix) => text(value, maxLibrary) && value.startsWith(prefix) &&
    value.length > prefix.length && /^[\x21-\x7e]+$/.test(value);
  const integer = value => Number.isSafeInteger(value) && value >= 0;
  const error = message => ({error: message});
  if (window.top !== window || window.location.origin !== origin ||
      !(window.location.pathname === '/poe2' || window.location.pathname.startsWith('/poe2/'))) {
    return error('Open the PoE2 planner on app.solvedexile.com in this browser profile.');
  }

  try {
    const raw = window.localStorage.getItem(libraryKey);
    if (!raw) return error('No locally saved PoE2 builds in this profile.');
    if (!text(raw, maxLibrary)) return error('The local build library exceeds the export size limit.');
    let rows;
    try { rows = JSON.parse(raw); } catch (_) { return error('The local build library is unreadable.'); }
    if (!Array.isArray(rows) || !rows.length || rows.length > 1024)
      return error('No supported local build library in this profile.');

    const builds = [], seen = new Set();
    let skipped = 0;
    for (const row of rows) {
      if (!object(row) || (row.scope !== undefined && row.scope !== 'local') ||
          !validId(row.id) || !code(row.code, 'SEB1:')) {
        skipped++;
        continue;
      }
      if (seen.has(row.id)) return error('The local build library contains duplicate IDs.');
      seen.add(row.id);
      const build = {
        id: row.id,
        name: text(row.name, 1024) && row.name.trim() ? row.name : 'Imported build',
        code: row.code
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
      const rawActive = window.localStorage.getItem(activeKey);
      const current = text(rawActive, maxLibrary) ? JSON.parse(rawActive) : null;
      if (object(current) && current.scope === 'local' && validId(current.id) &&
          code(current.sourceValue, 'code:') &&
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
    return {bundle: {format: 'overexile-local-builds-v1', origin, builds, active}, skipped};
  } catch (_) {
    return error('Could not read this profile’s local saved builds.');
  }
}

if (typeof module !== 'undefined' && module.exports) module.exports = {collectLocalBuilds};
