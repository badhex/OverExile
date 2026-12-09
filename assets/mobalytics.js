// Extend the site's existing Import sheet. Let Solved Exile parse the
// selected export through the same file input it uses for a local PoB build.
function createMobalyticsImport(win, post) {
  const doc = win.document;
  const pasteSection = '[data-testid="import-paste-section"]';
  let current = null;

  function element(tag, text, parent) {
    const node = doc.createElement(tag);
    if (text) node.textContent = text;
    parent.append(node);
    return node;
  }

  function connected(state) {
    return current === state && state.root.open && state.root.isConnected &&
      state.anchor.isConnected && state.anchor.getClientRects().length > 0 &&
      state.sheet.contains(state.root) && state.path === win.location.pathname;
  }

  function reset(state) {
    win.clearTimeout(state.timeout);
    state.request = null;
    state.variants = [];
    state.result.hidden = true;
    state.load.disabled = false;
    state.status.textContent = '';
  }

  function load(state, event) {
    if (!event.isTrusted || !connected(state) || state.load.disabled) return;
    reset(state);
    const value = state.url.value.trim();
    let parsed;
    try { parsed = new win.URL(value); } catch (_) { /* Show the URL guidance below. */ }
    if (!parsed || parsed.protocol !== 'https:' ||
        !['mobalytics.gg','www.mobalytics.gg'].includes(parsed.hostname) ||
        parsed.username || parsed.password || parsed.port || !parsed.pathname.includes('/poe-2/')) {
      state.status.textContent = 'Enter a Mobalytics PoE 2 build guide URL.';
      state.url.focus();
      return;
    }
    const request = win.crypto.randomUUID().replace(/-/g, '');
    state.request = request;
    state.load.disabled = true;
    state.status.textContent = 'Loading guide…';
    if (!post({type:'mobalytics-load', request, url:value})) {
      reset(state);
      state.status.textContent = 'Open this guide from the OverExile desktop app.';
      return;
    }
    state.timeout = win.setTimeout(() => {
      if (state.request !== request) return;
      reset(state);
      state.status.textContent = 'The guide timed out. Try loading it again.';
    }, 90000);
  }

  function importVariant(state, event) {
    if (!event.isTrusted || !connected(state) || state.create.disabled) return;
    const variant = state.variants[state.variant.selectedIndex];
    if (!variant) return;
    state.create.disabled = true;
    const request = state.request;
    const fileSelector = 'input[type=file][data-testid="build-import-file-input"]';
    if (!state.sheet.querySelector(fileSelector))
      state.anchor.querySelector('button[data-testid="import-paste-toggle"]')?.click();
    const deadline = Date.now() + 1500;
    function deliver() {
      if (!connected(state) || request !== state.request) return;
      const input = state.sheet.querySelector(fileSelector);
      if (!input && Date.now() < deadline) {
        win.setTimeout(deliver, 30);
        return;
      }
      try {
        if (!input || input.disabled) throw new Error();
        const files = new win.DataTransfer();
        const name = (state.title + ' - ' + variant.name).replace(/[^\p{L}\p{N} ._-]/gu, '').slice(0, 150);
        files.items.add(new win.File([variant.code], (name || 'Mobalytics guide') + '.txt', {type:'text/plain'}));
        input.files = files.files;
        input.dispatchEvent(new win.Event('change', {bubbles:true}));
        state.status.textContent = 'Sent to Solved Exile. Save the new build to keep it.';
      } catch (_) {
        state.status.textContent = 'The planner could not open its build importer. Reopen Import and try again.';
      }
      state.create.disabled = false;
    }
    deliver();
  }

  function mount(enabled) {
    const anchor = enabled && doc.querySelector('[data-testid="observatory"] ' + pasteSection);
    if (anchor && current?.anchor === anchor && current.root.isConnected) return;
    if (current) {
      reset(current);
      current.root.remove();
      current = null;
    }
    if (!anchor) return;
    const root = doc.createElement('details');
    root.setAttribute('data-overexile-guide', '');
    const summary = element('summary', 'Import a Mobalytics guide', root);
    const content = element('div', '', root);
    const urlLabel = element('label', 'Guide URL', content);
    const urlRow = element('div', '', content);
    const url = element('input', '', urlRow);
    url.id = 'overexile-guide-url';
    urlLabel.htmlFor = url.id;
    url.type = 'url';
    url.maxLength = 4096;
    url.autocomplete = 'off';
    url.spellcheck = false;
    url.placeholder = 'https://mobalytics.gg/poe-2/…';
    const loadButton = element('button', 'Load guide', urlRow);
    loadButton.type = 'button';
    loadButton.dataset.overexileGuideLoad = '';
    const result = element('div', '', content);
    result.hidden = true;
    const heading = element('strong', '', result);
    const label = element('label', 'Build variant', result);
    const choiceRow = element('div', '', result);
    const variant = element('select', '', choiceRow);
    variant.id = 'overexile-guide-variant';
    label.htmlFor = variant.id;
    const create = element('button', 'Import as new build', choiceRow);
    create.type = 'button';
    create.dataset.overexileGuideCreate = '';
    const status = element('p', '', content);
    status.setAttribute('role','status');
    const state = {root, anchor, sheet:anchor.closest('[data-testid="observatory"]'), path:win.location.pathname,
      url, load:loadButton, result, heading, variant, create, status, variants:[], request:null, timeout:0};
    current = state;
    url.addEventListener('input', () => reset(state));
    url.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) {event.preventDefault();load(state, event);}
    });
    loadButton.addEventListener('click', event => load(state, event));
    create.addEventListener('click', event => importVariant(state, event));
    root.addEventListener('toggle', () => {
      if (!root.open) reset(state);
      else if (doc.activeElement === summary) url.focus();
    });
    anchor.after(root);
  }

  function receive(payload) {
    const state = current;
    if (!state || !connected(state) || !state.load.disabled || payload?.request !== state.request) return;
    win.clearTimeout(state.timeout);
    state.load.disabled = false;
    if (!Array.isArray(payload.variants) || !payload.variants.length) {
      state.status.textContent = payload.error || 'This guide has no importable build variants.';
      return;
    }
    state.title = payload.title || 'Mobalytics guide';
    state.variants = payload.variants;
    state.heading.textContent = state.title;
    state.variant.replaceChildren();
    for (const item of state.variants) element('option', item.name, state.variant);
    state.variant.selectedIndex = Number.isInteger(payload.selected) && state.variants[payload.selected] ? payload.selected : 0;
    state.result.hidden = false;
    state.create.disabled = false;
    state.status.textContent = '';
  }
  return {mount, receive};
}
