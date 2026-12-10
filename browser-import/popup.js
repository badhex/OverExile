'use strict';

const api = globalThis.browser || globalThis.chrome;
const prepare = document.getElementById('prepare');
const status = document.getElementById('status');
const download = document.getElementById('download');
let fileUrl = null;

function showStatus(message, failed = false) {
  status.textContent = message;
  status.toggleAttribute('data-error', failed);
}

function clearFile() {
  if (fileUrl) URL.revokeObjectURL(fileUrl);
  fileUrl = null;
  download.removeAttribute('href');
  download.hidden = true;
}

function isPlanner(raw) {
  try {
    const url = new URL(raw);
    return url.origin === 'https://app.solvedexile.com' &&
      (url.pathname === '/' || /^\/poe[12](?:\/|$)/.test(url.pathname));
  } catch (_) { return false; }
}

prepare.addEventListener('click', async event => {
  if (!event.isTrusted || prepare.disabled) return;
  clearFile();
  prepare.disabled = true;
  showStatus('Reading local saved builds…');
  try {
    const [tab] = await api.tabs.query({active: true, currentWindow: true});
    if (!Number.isInteger(tab?.id) || !isPlanner(tab.url)) {
      showStatus('Open the Solved Exile planner for the game you want to export, then try again.', true);
      return;
    }
    const results = await api.scripting.executeScript({
      target: {tabId: tab.id, frameIds: [0]},
      files: ['device-library.js','collect.js']
    });
    const result = results.find(item => item.frameId === 0)?.result;
    if (!result?.bundle) {
      showStatus(result?.error || 'No saved build export could be prepared.', true);
      return;
    }
    const blob = new Blob([JSON.stringify(result.bundle)], {type: 'application/json'});
    if (blob.size > 8 * 1024 * 1024) {
      showStatus('The saved build export is too large.', true);
      return;
    }
    fileUrl = URL.createObjectURL(blob);
    download.href = fileUrl;
    download.hidden = false;
    const count = result.bundle.builds.length;
    const skipped = result.skipped ? ' ' + result.skipped + ' unsupported or unsaved records skipped.' : '';
    showStatus(count + (count === 1 ? ' saved build ready.' : ' saved builds ready.') + skipped);
  } catch (_) {
    showStatus('The browser did not grant access to this planner tab. Open it and try again.', true);
  } finally { prepare.disabled = false; }
});
