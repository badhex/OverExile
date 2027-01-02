// Extend the site's existing Import sheet. Let Solved Exile parse the
// guide or individual variant through its normal local PoB build importer.
function supportedGuideUrl(win, value, sources) {
  try {
    const url = new win.URL(value);
    return value.length <= 4096 && url.protocol === 'https:' && !url.username && !url.password &&
      !url.port && sources.some(source => source.hosts.includes(url.hostname));
  } catch (_) { return false; }
}

function deliverGuideFile(win, input, code, title) {
  if (!input || input.disabled) throw new Error('The planner’s file importer is unavailable.');
  const files = new win.DataTransfer();
  const name = title.replace(/[^\p{L}\p{N} ._-]/gu, '').slice(0, 150);
  const file = new win.File([code], (name || 'Build guide') + '.txt', {type:'text/plain'});
  files.items.add(file);
  input.files = files.files;
  input.dispatchEvent(new win.Event('change', {bubbles:true}));
  return file.name;
}

function guidePlannerErrors(doc, sheet) {
  const errors = new Map();
  const inline = sheet?.querySelector('[data-testid="import-error"], [data-testid="import-refusal"]');
  if (inline) errors.set(inline, (inline.querySelector('p') || inline).textContent.trim());
  for (const toast of doc.querySelectorAll('[data-testid="toast"][data-toast-type="error"]')) {
    const text = toast.textContent.trim();
    // Site toasts share one stream with cloud-save errors. An inline refusal
    // belongs to this sheet; a global message needs an import term or code.
    if (/poe[12]:[a-z_]+|import|build code|Path of Building|импорт|インポート|가져오|가져올|가져오기|นำเข้า|içe aktar|导入|匯入|導入/iu.test(text))
      errors.set(toast, text);
  }
  return errors;
}

function createMobalyticsImport(win, post, getGame, tracking, i18n, buildName) {
  const doc = win.document;
  const sources = typeof guideSources === 'undefined' ? [] : guideSources;
  const sourceTabs = '[data-testid="import-source-tabs"]';
  let current = null;
  let pending = null;
  let notice = null;

  function element(tag, text, parent, verbatim = false) {
    const node = doc.createElement(tag);
    if (verbatim) node.textContent = text;
    else if (text) i18n.bind(node,'textContent',text);
    parent.append(node);
    return node;
  }

  function connected(state) {
    return current === state && state.root.open && state.root.isConnected &&
      state.anchor.isConnected && state.anchor.getClientRects().length > 0 &&
      state.sheet.contains(state.root) && state.path === win.location.pathname && state.game === getGame();
  }

  function message(node, text, error = false) {
    node.setAttribute('role', error ? 'alert' : 'status');
    i18n.bind(node,'textContent',text);
  }

  function dismissNotice() {
    pending = null;
    notice?.root.remove();
    notice = null;
  }

  function placeNotice() {
    const inSheet = current?.root.isConnected && current.sheet.getClientRects().length;
    const host = inSheet ? (current.root.open ? current.root : current.root.parentElement) : doc.body;
    if (notice.root.parentElement !== host) host.append(notice.root);
  }

  function startNotice(state, title) {
    dismissNotice();
    const root = doc.createElement('div');
    root.dataset.overexileGuideNotice = '';
    const line = element('p', '', root);
    const close = element('button', 'Dismiss', root);
    close.type = 'button';
    close.hidden = true;
    close.addEventListener('click', dismissNotice);
    notice = {root, line, close, game:state.game, path:state.path};
    pending = {title, sheet:state.sheet, seen:null, applied:false, deadline:Date.now() + 30000};
    placeNotice();
    message(line, {key:'Opening “{title}”…',values:{title}});
    return pending;
  }

  function finishNotice(text, error) {
    pending = null;
    if (current) current.create.disabled = current.importFull.disabled = false;
    message(notice.line, text, error);
    notice.close.hidden = false;
  }

  function updateNotice() {
    if (!notice) return;
    if (notice.game !== getGame() || notice.path !== win.location.pathname) {
      dismissNotice();
      return;
    }
    placeNotice();
    if (!pending?.seen) return;
    const {title, sheet, seen} = pending;
    for (const [node, text] of guidePlannerErrors(doc, sheet)) {
      if (!text || seen.get(node) === text) continue;
      const treeCode = text.match(/\bpoe[12]:invalid_tree_version\b/i);
      finishNotice(treeCode ? {key:'Solved Exile couldn’t open “{title}” because it uses an unsupported passive tree version ({code}).',values:{title,code:treeCode[0]}} :
        {key:'{title} — {error}',values:{title,error:text}}, true);
      return;
    }
    if (doc.querySelector('[data-testid="unsaved-changes-gate"]')?.getClientRects().length) {
      if (!pending.waitingForChoice) {
        pending.waitingForChoice = true;
        message(notice.line, 'Choose whether to save your current build in Solved Exile to continue.');
      }
      return;
    }
    if (pending.waitingForChoice) {
      if (!pending.continued && !pending.applied) {
        finishNotice({key:'Canceled the import of “{title}”.',values:{title}}, false);
        return;
      }
      pending.waitingForChoice = false;
      pending.deadline = Date.now() + 30000;
      message(notice.line, {key:'Opening “{title}”…',values:{title}});
    }
    if (pending.applied && !sheet.getClientRects().length) {
      const name = buildName();
      if (name) {
        if (pending.receipt) tracking?.imported(pending.receipt);
        finishNotice({key:'Opened “{name}” from “{title}”. Save it to keep this build.',values:{name,title}}, false);
        return;
      }
    }
    if (Date.now() >= pending.deadline && notice.close.hidden) {
      // A slow import can still finish after this warning. Dismiss or retry
      // stops following it, otherwise the planner can replace the warning.
      message(notice.line, {key:'Solved Exile hasn’t confirmed the import of “{title}”. Check the open build before trying again.',values:{title}}, true);
      notice.close.hidden = false;
      if (current) current.create.disabled = current.importFull.disabled = false;
    }
  }

  // Solved Exile closes Import on both outcomes. It emits this event only
  // after applying the build, with the resulting name already in the toolbar.
  win.addEventListener('se-active-build-changed', () => {
    if (pending?.seen && !pending.sheet.getClientRects().length) pending.applied = true;
  });
  doc.addEventListener('click', event => {
    if (!pending?.seen) return;
    const choice = event.target.closest?.('[data-testid="unsaved-changes-gate"] button')?.dataset.testid;
    if (choice === 'unsaved-gate-save' || choice === 'unsaved-gate-discard') pending.continued = true;
    if (choice === 'unsaved-gate-cancel') finishNotice({key:'Canceled the import of “{title}”.',values:{title:pending.title}}, false);
  }, true);

  function reset(state) {
    win.clearTimeout(state.timeout);
    state.request = null;
    state.variants = [];
    state.fullGuide = null;
    state.result.hidden = true;
    state.load.disabled = false;
    state.url.removeAttribute('aria-invalid');
    message(state.status, '');
  }

  function load(state, event) {
    if (!event.isTrusted || !connected(state) || state.load.disabled) return;
    if (notice && !notice.close.hidden) dismissNotice();
    reset(state);
    const value = state.url.value.trim();
    if (!supportedGuideUrl(win, value, state.sources)) {
      message(state.status, 'Enter an HTTPS guide URL from a supported site.', true);
      state.url.setAttribute('aria-invalid', 'true');
      state.url.focus();
      return;
    }
    const request = win.crypto.randomUUID().replace(/-/g, '');
    state.request = request;
    state.load.disabled = true;
    message(state.status, 'Loading guide…');
    if (!post({type:'mobalytics-load', game:state.game, request, url:value})) {
      reset(state);
      message(state.status, 'Open this guide from the OverExile desktop app.', true);
      return;
    }
    state.timeout = win.setTimeout(() => {
      if (state.request !== request) return;
      reset(state);
      message(state.status, 'The guide timed out. Try loading it again.', true);
    }, 90000);
  }

  function importBuild(state, event, full) {
    if (!event.isTrusted || !connected(state) || state.result.hidden || state.create.disabled ||
        (pending && notice.close.hidden)) return;
    const build = full ? state.fullGuide : state.variants[state.variant.selectedIndex];
    if (!build) return;
    state.create.disabled = state.importFull.disabled = true;
    const title = full ? build.name || state.title :
      build.name === state.title ? state.title : state.title + ' - ' + build.name;
    const attempt = startNotice(state, title);
    attempt.receipt = tracking?.importReceipt(state.url.value.trim(), build, full, state.title);
    const find = id => state.sheet.querySelector('[data-testid="' + id + '"]');
    const tabbed = state.anchor.matches(sourceTabs);
    // The single-page importer can open a file immediately on an empty
    // planner, or mount a destination footer only after receiving the file.
    const landing = !!find('import-sources') && !tabbed;
    const staged = tabbed || landing;
    const file = () => state.sheet.querySelector('input[type=file][data-testid="build-import-file-input"]');
    const fileSelected = () => state.activeSource()?.dataset.testid === 'import-source-file';
    if (tabbed) {
      if (!fileSelected()) {
        // The hidden file input is still the planner's import handoff.
        // Keep the guide request alive while the native panel mounts.
        state.staging=true;
        try {find('import-source-file')?.click();} finally {state.staging=false;}
      }
    } else {
      const toggle = find('import-paste-toggle');
      if (toggle?.getAttribute('aria-expanded') === 'false' || !file()) toggle?.click();
    }
    const request = state.request;
    const deadline = Date.now() + (staged ? 5000 : 1500);
    let filename, requestedNew = false;
    function unavailable() {
      finishNotice('The planner could not open its build importer. Reopen Import and try again.', true);
    }
    function wait() {
      if (Date.now() < deadline) win.setTimeout(deliver, 30);
      else unavailable();
    }
    function deliver() {
      if (pending !== attempt) return;
      if (landing && filename && !state.sheet.getClientRects().length) return;
      if (!connected(state) || request !== state.request) {
        finishNotice({key:'Import closed or changed before the planner received “{title}”. Open Import to try again.',values:{title}}, true);
        return;
      }
      if (tabbed && !fileSelected()) return filename ? unavailable() : wait();
      // File mounts its destination controls after leaving Your characters.
      // Choose New once, then stop if the destination changes during staging.
      const destination = find('import-destination');
      const newBuild = find('import-dest-new');
      const isNew = newBuild?.getAttribute('aria-checked') === 'true';
      if ((!filename || landing) && !requestedNew && newBuild && !newBuild.disabled && !isNew) {
        requestedNew = true;
        newBuild.click();
        return wait();
      }
      const ready = destination ? destination.dataset.value === 'new' && (!staged || isNew) :
        !staged || (landing && !filename);
      if (!ready) return filename && destination ? unavailable() : wait();
      // The old disclosure imports on change. The tabbed flow clears the
      // input and stages a named file for a separate submit.
      const selected = find('import-file-selected');
      if (!filename) {
        const input = file();
        if (!input) return wait();
        if (staged && (selected || (landing && find('build-import-textarea')?.value))) return unavailable();
        attempt.seen = guidePlannerErrors(doc, state.sheet);
        try { filename = deliverGuideFile(win, input, build.code, title); }
        catch (_) { return unavailable(); }
        if (staged) wait();
        return;
      }
      if (selected && !selected.textContent.includes(filename)) return unavailable();
      const submit = find('build-import-analyze');
      if (!selected || !submit || submit.disabled || submit.getAttribute('aria-disabled') === 'true') return wait();
      submit.click();
    }
    deliver();
  }

  function mountSourceTab(state) {
    const {root,anchor,url}=state;
    root.dataset.tabbed='';
    root.id='overexile-guide-source';
    root.setAttribute('role','tabpanel');
    const tab=doc.createElement('button');
    tab.type='button';
    tab.id='overexile-import-guide';
    tab.dataset.overexileGuideTab='';
    tab.className=anchor.querySelector('button')?.className || '';
    tab.setAttribute('role','tab');
    tab.setAttribute('aria-controls',root.id);
    tab.setAttribute('aria-selected','false');
    root.setAttribute('aria-labelledby',tab.id);
    const icon=element('img','',tab);
    icon.alt='';
    icon.src='data:image/svg+xml;charset=utf-8,'+encodeURIComponent(overexileIcon);
    element('span','Import a guide',tab);
    let previous;
    const selected = () => anchor.querySelector('button[aria-selected="true"]:not([data-overexile-guide-tab])');
    // We hide the underlying tab's selection while Guide is open. If File
    // was already active, clicking it again won't make the site reselect it.
    state.activeSource = () => selected() || (previous?.isConnected ? previous : null);
    function selectGuide() {
      if (!root.open) {
        previous=selected();
        previous?.setAttribute('aria-selected','false');
        tab.setAttribute('aria-selected','true');
        root.open=true;
      }
      url.focus();
    }
    function leaveGuide(event) {
      if (!root.open || state.staging || tab.contains(event?.target) ||
          (event && !event.target.closest('button'))) return;
      root.open=false;
      tab.setAttribute('aria-selected','false');
      if (!selected()) previous?.setAttribute('aria-selected','true');
    }
    tab.addEventListener('click',selectGuide);
    anchor.addEventListener('click',leaveGuide,true);
    anchor.append(tab);
    state.unmount=()=>{
      leaveGuide();
      anchor.removeEventListener('click',leaveGuide,true);
      tab.remove();
    };
  }

  function mount(enabled) {
    updateNotice();
    const game = enabled && getGame();
    // Only the selected source panel stays mounted in the new Import sheet.
    const anchor = game && sources.length && (doc.querySelector('[data-testid="observatory"] ' + sourceTabs) ||
      doc.querySelector('[data-testid="observatory"] [data-testid="import-paste-section"]'));
    if (anchor && current?.anchor === anchor && current.game === game &&
        current.path === win.location.pathname && current.root.isConnected) return;
    if (current) {
      reset(current);
      current.unmount?.();
      current.root.remove();
      current = null;
    }
    if (!anchor) return;
    const root = doc.createElement('details');
    root.setAttribute('data-overexile-guide', '');
    const summary = element('summary', 'Import a guide', root);
    const content = element('div', '', root);
    const urlHeading = element('div', '', content);
    urlHeading.dataset.overexileGuideField = '';
    const urlLabel = element('label', 'Guide URL', urlHeading);
    const help = element('button', '?', urlHeading);
    help.type = 'button';
    help.dataset.overexileGuideHelp = '';
    i18n.bind(help,'aria-label','Supported guide sites');
    i18n.bind(help,'title','Supported guide sites');
    const helpRegion = element('section', '', content);
    helpRegion.id = 'overexile-guide-sources';
    helpRegion.tabIndex = 0;
    const helpHeading = element('strong', 'Supported guide sites', helpRegion);
    helpHeading.id = 'overexile-guide-sources-title';
    helpRegion.setAttribute('aria-labelledby', helpHeading.id);
    help.setAttribute('aria-controls', helpRegion.id);
    element('p', 'For a single PoB share or an exported file, you can also use Solved Exile’s Paste a build. Import a guide here to combine stages or track updates.', helpRegion);
    const sites = element('dl', '', helpRegion);
    const supported = game==='poe1'?sources.filter(source=>source.poe1):sources;
    for (const source of supported) {
      element('dt', source.name, sites, true);
      element('dd', game==='poe1'?source.poe1:source.help, sites);
    }
    function showHelp(open) {
      helpRegion.hidden = !open;
      help.setAttribute('aria-expanded', String(open));
    }
    showHelp(false);
    help.addEventListener('click', () => showHelp(helpRegion.hidden));
    root.addEventListener('keydown', event => {
      if (event.key !== 'Escape' || helpRegion.hidden) return;
      event.preventDefault();
      event.stopPropagation();
      showHelp(false);
      help.focus();
    });
    const urlRow = element('div', '', content);
    const url = element('input', '', urlRow);
    url.id = 'overexile-guide-url';
    urlLabel.htmlFor = url.id;
    url.type = 'url';
    url.maxLength = 4096;
    url.autocomplete = 'off';
    url.spellcheck = false;
    url.placeholder = 'https://…';
    const loadButton = element('button', 'Load guide', urlRow);
    loadButton.type = 'button';
    loadButton.dataset.overexileGuideLoad = '';
    const result = element('div', '', content);
    result.hidden = true;
    const heading = element('strong', '', result);
    const importFull = element('button', 'Import full guide as one build', result);
    importFull.type = 'button';
    importFull.dataset.overexileGuideFull = '';
    importFull.hidden = true;
    const label = element('label', 'Build variant', result);
    const choiceRow = element('div', '', result);
    const variant = element('select', '', choiceRow);
    variant.id = 'overexile-guide-variant';
    label.htmlFor = variant.id;
    const create = element('button', 'Import as new build', choiceRow);
    create.type = 'button';
    create.dataset.overexileGuideCreate = '';
    const status = element('p', '', content);
    status.id = 'overexile-guide-status';
    status.setAttribute('role','status');
    url.setAttribute('aria-describedby', status.id);
    const state = {root, anchor, game, sources:supported, sheet:anchor.closest('[data-testid="observatory"]'), path:win.location.pathname,
      url, load:loadButton, result, heading, variant, label, choiceRow, create, importFull, status,
      variants:[], fullGuide:null, request:null, timeout:0};
    current = state;
    url.addEventListener('input', () => reset(state));
    url.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) {event.preventDefault();load(state, event);}
    });
    loadButton.addEventListener('click', event => load(state, event));
    create.addEventListener('click', event => importBuild(state, event, false));
    importFull.addEventListener('click', event => importBuild(state, event, true));
    root.addEventListener('toggle', () => {
      if (!root.open) {reset(state);showHelp(false);}
      else if (doc.activeElement === summary) url.focus();
    });
    anchor.after(root);
    if (anchor.matches(sourceTabs)) mountSourceTab(state);
  }

  function receive(payload) {
    const state = current;
    if (!state || !connected(state) || !state.load.disabled || payload?.request !== state.request ||
        (payload.game ?? 'poe2') !== state.game) return;
    win.clearTimeout(state.timeout);
    state.load.disabled = false;
    state.fullGuide = typeof payload.fullGuide?.code === 'string' && payload.fullGuide.code ? payload.fullGuide : null;
    if (!Array.isArray(payload.variants) || (!payload.variants.length && !state.fullGuide)) {
      message(state.status, payload.error ? i18n.diagnostic('Import failed',payload.error) : 'This guide has no importable build variants.', true);
      return;
    }
    state.title = payload.title || i18n.t('Build guide');
    state.variants = payload.variants;
    state.heading.textContent = state.title;
    state.variant.replaceChildren();
    for (const item of state.variants) element('option', item.name, state.variant, true);
    state.variant.selectedIndex = Number.isInteger(payload.selected) && state.variants[payload.selected] ? payload.selected : 0;
    state.result.hidden = false;
    state.label.hidden = state.choiceRow.hidden = !state.variants.length;
    state.importFull.hidden = !state.fullGuide;
    i18n.bind(state.create,'textContent',state.fullGuide ? 'Import selected variant' : 'Import as new build');
    state.create.disabled = state.importFull.disabled = !!pending && notice.close.hidden;
    const warning = !state.fullGuide && typeof payload.fullGuideError === 'string' ? payload.fullGuideError : '';
    message(state.status, warning ? i18n.diagnostic('Import failed',warning) : '', !!warning);
  }
  return {mount, receive};
}
