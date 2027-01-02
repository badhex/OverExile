/* The website owns its UI and calculations. OverExile only measures it,
 * makes the passive canvas transparent, and projects verified native marks. */
(() => {
  'use strict';

  const ORIGIN = 'https://app.solvedexile.com';
  const POE1_PREFIX = 'solved_exile_';
  const POE2_PREFIX = 'solved_exile_poe2_';
  const PTR_PREFIX = 'solved_exile_poe2_ptr_';
  const MAX_STORAGE = 2 * 1024 * 1024;
  // Larger than any playable passive allocation; also bounds combined
  // node, highlight, weapon-set and layout JSON below the IPC budget.
  const MAX_NODES = 4096;
  const MAX_SEARCH_IDS = 6000;
  const MAX_SEARCH_QUERY_BYTES = 256;
  const MAX_REGIONS = 96;
  const MAX_MESSAGE = 256 * 1024;
  const supportAliases = typeof poe2SupportAliases !== 'undefined' ? poe2SupportAliases :
    (typeof module === 'object' && module.exports && typeof require === 'function' ? require('./poe2-support-aliases.json') : []);
  const supportAliasesById = new Map(supportAliases.map(gem => [gem.gemId, gem]));
  const gemTracker = typeof missingGems !== 'undefined' ? missingGems :
    (typeof module === 'object' && module.exports && typeof require === 'function' ? require('./missing-gems.js') : null);
  const MAX_MARKERS = 4096;
  const MAX_CAPTURE_PIXELS = 16 * 1024 * 1024;
  const PLAN_TARGET_TTL = 1800;
  const CAPTURE_ACTION_TTL = 15000;
  const CAMERA_SYNC_TTL = 5000;

  // Solved Exile publishes its interface locale separately from game-data names.
  // Bind only our own labels. User-entered names and upstream diagnostic details
  // are interpolated as plain text and are never looked up in the dictionary.
  function createOverlayText(win, catalog, onChange) {
    const doc=win.document;
    function language(value) {
      const parts=String(value || '').toLowerCase().replace(/_/g,'-').split('-');
      if (parts[0]==='zh') return parts.some(p=>['tw','hk','mo','hant'].includes(p))?'zh-TW':'zh-CN';
      if (parts[0]==='pt') return 'pt-BR';
      return Object.hasOwn(catalog,parts[0])?parts[0]:'en';
    }
    let saved;
    try { saved=win.localStorage.getItem('se:locale'); } catch (_) {}
    // The server renders lang=en before the planner hydrates its saved choice.
    const html=doc.documentElement?.lang;
    let locale=language(html && html!=='en'?html:saved || html);
    const bound=new WeakMap(), refs=new Set();
    const collected=new FinalizationRegistry(ref=>refs.delete(ref));
    function t(key, values) {
      if (typeof key==='function') return key();
      if (key && typeof key==='object') return t(key.key,key.values);
      const dict=catalog[locale];
      const text=dict && Object.hasOwn(dict,key)?dict[key]:key;
      if (!values || !text) return text || '';
      return text.replace(/\{(\w+)\}/g,(token,name)=>Object.hasOwn(values,name)?String(values[name]):token);
    }
    function paint(node, property, message) {
      const value=t(message);
      if (property==='textContent') {
        if (node.textContent!==value) node.textContent=value;
      } else if (property==='validationMessage') {
        node.setCustomValidity(value);
      } else if (node.getAttribute(property)!==value) node.setAttribute(property,value);
    }
    function diagnostic(label, detail) {
      function translatedDetail(message) {
        const dictionary=catalog[locale] || {};
        if (Object.hasOwn(dictionary,message)) return t(message);
        const game=message.match(/\bPoE[12]\b/)?.[0];
        if (game) {
          const template=message.replace(game,'{game}');
          if (Object.hasOwn(dictionary,template)) return t(template,{game});
        }
        const linked=message.match(/^Could not import the linked build (.+)\.$/u);
        if (linked) return t('Could not import the linked build {label}.',{label:linked[1]});
        return null;
      }
      return () => {
        if (locale==='en') return detail;
        const nested='The links on this page could not be imported. ';
        if (detail.startsWith(nested)) {
          const reason=detail.slice(nested.length);
          return t(nested+'{detail}',{detail:translatedDetail(reason) || reason});
        }
        return translatedDetail(detail) || t(label)+' · '+detail;
      };
    }
    function bind(node, property, key, values) {
      let fields=bound.get(node);
      if (!fields) {
        fields=new Map(); bound.set(node,fields);
        const ref=new WeakRef(node); refs.add(ref); collected.register(node,ref);
      }
      const message=values?{key,values}:key;
      fields.set(property,message);
      paint(node,property,message);
    }
    function change(value) {
      const next=language(value);
      if (locale===next) return;
      locale=next;
      for (const ref of refs) {
        const node=ref.deref();
        if (node) for (const [property,message] of bound.get(node)) paint(node,property,message);
        else refs.delete(ref);
      }
      onChange();
    }
    win.addEventListener('se:localechange',event=>change(event.detail || doc.documentElement?.lang));
    function observe() {
      const root=doc.documentElement;
      if (!root) return;
      new win.MutationObserver(()=>change(root.lang)).observe(root,{attributes:true,attributeFilter:['lang']});
      if (root.lang && (root.lang!=='en' || !saved)) change(root.lang);
    }
    if (doc.documentElement) observe();
    else doc.addEventListener('DOMContentLoaded',observe,{once:true});
    return {t,bind,diagnostic,get locale(){return locale;},node(key){
      const text=doc.createTextNode(''); bind(text,'textContent',key); return text;
    }};
  }
  const pendingImportKey = game => game==='poe1'?'overexile:poe1:initial-build-pending':'overexile:initial-build-pending';
  const SHOW_ALLOCATED_PREF = 'overexile:show-allocated';
  const ASCENDANCY_CARD_PREF = 'overexile:show-ascendancy-card';
  const HIGHLIGHT_PREF = 'overexile:highlight-colors';
  const OPACITY_PREF = 'overexile:panel-opacity';
  const PANEL_LABELS = {left:'Left panel',right:'Right panel',version:'Version bar',
    build:'Build toolbar',tabs:'Section tabs',tree:'Tree controls',home:'Home',
    atlas:'Atlas tree',items:'Items',skills:'Skills',config:'Config',calcs:'Calcs',trade:'Trade',
    compare:'Compare',gear:'Workstation gear',stash:'Workstation stash',lab:'Lab',credits:'Credits',
    party:'Party',import:'Import',history:'History panel',notes:'Notes panel',workspace:'Other workspace areas',footer:'Footer and community cards',
    dialogs:'Dialogs and settings',menus:'Dropdowns and menus',tips:'Tooltips',notices:'Notifications',
    buttons:'Guide buttons',projection:'Game tree highlights and Node Power',itemGuide:'Items guide',skillGuide:'Skills guide'};
  const clampOpacity=value=>Math.max(0,Math.min(100,Math.round(value)));
  function panelOpacity(raw) {
    let saved;
    try { if (raw && raw.length<=2048) saved=JSON.parse(raw); } catch (_) {}
    return Object.fromEntries(['global',...Object.keys(PANEL_LABELS)].map(key=>[key,Number.isFinite(saved?.[key])
      ? clampOpacity(saved[key]) : 100]));
  }
  function adjustPanelOpacity(current,key,value) {
    if (!Number.isFinite(value) || !Object.hasOwn(current,key)) return current;
    const next=clampOpacity(value);
    if (key!=='global') return {...current,[key]:next};
    const delta=next-current.global;
    return Object.fromEntries(Object.entries(current).map(([area,percent])=>[area,clampOpacity(percent+delta)]));
  }
  const nodeTooltipsKey = game => 'overexile:'+game+':node-tooltips';
  const NODE_TOOLTIP_OPTIONS = [
    ['allocated_planned','Allocated in build',true],
    ['unallocated_unplanned','Unallocated outside build',false],
    ['unallocated_planned','Unallocated in build',true],
    ['allocated_unplanned','Allocated outside build',true]
  ];
  const DEFAULT_HIGHLIGHT_COLORS = Object.freeze({
    missing:'#00e5ff', incorrect:'#ff3545', completed:'#68b8c4', search:'#ff6767'
  });
  const DESK_HEADER = 'header:is([data-testid="desk-toolbar"],.desk-toolbar)';
  const DESK_MAIN = 'main:is([data-desk-tab],.desk-work)';
  const POB_HEADER = '[data-testid="pob-top-band"]';
  const POB_SIDE = '[data-testid="pob-sidebar"]';
  const POB_BAR = '[data-testid="pob-tree-bar"]';
  const BUILD_TITLE = '[data-testid="desk-build-name"], .desk-tb-name, [data-testid="build-name-button"], ' +
    '[data-testid="build-file-name"] :is([data-part="name"],.se-hdr-name), [data-testid="phone-header"] [data-testid="build-file-name"]';
  const INSPECTOR = 'aside:is([data-testid="desk-right-pane"],.desk-insp)';
  const PANEL_SURFACES = {
    version:'[data-testid="ptr-promo-banner"],[data-testid="ptr-active-banner"],[data-overexile-version-controls]:has([data-overexile-version="collapsed-strip"])',
    tabs:'[data-oe-bar="tabs"]', build:'[data-oe-bar="build"]',
    left:'aside#desk-side-pane, '+POB_SIDE, right:INSPECTOR+':not(:has([data-overexile-guide-detail]))'
  };
  const ENABLED_CONTROL = ':is(button,input,select,textarea):not(:disabled),a[href]';
  const CORE = PANEL_SURFACES.left+', '+INSPECTOR+', [data-testid="ws-status"], ' +
    '[data-testid="ptr-promo-banner"], [data-testid="ptr-active-banner"], ' +
    '[data-testid="ad-slot-bottom-banner"], [data-testid="alpha-panel-open"], [data-testid="discord-community-card"], ' +
    '[data-testid^="desk-pane-handle-"], [data-testid^="desk-resize-"]';
  const SEARCH_BUTTON = DESK_HEADER+' button[data-testid="desk-search"]';
  const SETTINGS_SHEET = '[data-testid="settings-sheet"]';
  const SETTINGS_BUTTON = 'button[data-testid="account-menu-button"], button[data-testid="pob-options"], button[data-testid="mobile-more-settings"]';
  const SEARCH_PALETTE = '[data-testid="desk-palette"]';
  const SEARCH_INPUT = SEARCH_PALETTE + ' input[data-testid="desk-palette-input"]';
  const IMPORT_PANEL = '[data-testid="observatory"]';
  const IMPORT_TOGGLE = 'button[data-testid="import-paste-toggle"]';
  const IMPORT_INPUT = 'textarea[data-testid="build-import-textarea"]';
  const COMPACT_TREE_TAB = 'button[role="tab"][data-testid="mobile-tab-tree"][aria-controls="tabpanel-tree"]';
  const GAME_PICKERS = ['header-game','pob-game','first-run-game','builds-game','library-build-game','import-account-game'];
  const gameControls = game => GAME_PICKERS.map(id=>'[data-testid="'+id+'-'+game+'"]').join(',');
  const SWITCH_GAME_LINK = ',a[data-testid="header-more-switch-game"]';
  const GAME_SWITCH = {poe1:gameControls('poe1'),poe2:gameControls('poe2')};
  const TREE_TOOLS = '[data-tree-hud-band] > :is([data-tree-hud-tools-col],:has(> [data-testid="tree-hud-tools"]))';
  const COMPARE_BAR = '[data-testid="compare-bar"],[data-testid="ws-compare-indicator"]';
  const EXIT_COMPARE = '[data-testid="compare-bar-exit"],[data-testid="ws-compare-stop"],[data-testid="compare-exit"]';
  const TREE_NODE_TIP = '[data-testid="tree-node-tooltip"][data-node]';
  const SITE_HINT = '#se-hint[data-testid="se-hint"][role="tooltip"][data-shown]';
  const SITE_NOTICES = '[data-testid="toast"],[data-consent-toast]';
  // An ARIA live region may span the screen. Its actions can accept clicks
  // even when the region itself has no visible or interactive surface.
  const NOTICE_ACTIONS = ':is([role="alert"],[role="status"]) :is('+ENABLED_CONTROL+',[role="button"]:not([aria-disabled="true"]))';
  const SITE_DIALOG = 'dialog[open], [role="dialog"], [role="alertdialog"], [aria-modal="true"]';
  const GUIDE_MENUS = '.se-floating-menu, .se-setmenu-panel, [data-menu][role="menu"], [data-overexile-select-menu], body > [role="listbox"]';
  const MODIFIER_POPOVER = '[data-testid="mod-inspect-popover"]:not([aria-modal="true"])';
  const ROLLUP_CARD = '[data-rollup-card]';
  const FLOATING_POPUPS = GUIDE_MENUS + ', [data-ss-popover], [data-testid="gem-picker-popover"], [popover]:popover-open, ' + MODIFIER_POPOVER;
  // The live PoE2 travel-node chooser is a site-owned body portal with
  // these test IDs and a dialog role. Recognize the concrete surface even
  // if its ARIA role is briefly absent during a site transition.
  const TREE_MODAL = '[data-testid="poe2-attribute-picker"], [data-testid="poe2-attribute-backdrop"], .tree-pop.se-modal-surface';
  const DIALOG = SITE_DIALOG + ', [data-modal-action-host], ' +
    TREE_MODAL + ', ' + SEARCH_PALETTE;
  const POPUP = '[role="menu"], [role="listbox"], [data-state="open"], [data-popover], ' +
    '[aria-expanded="true"][aria-controls], [data-overexile-guide-notice], ' + ROLLUP_CARD + ', ' + FLOATING_POPUPS + ', ' + SITE_NOTICES + ', ' + NOTICE_ACTIONS;
  // The real tabs keep tall scrolling columns, empty grid cells and inactive
  // panels mounted. Only these content rows, labels and controls get a crop.
  const GUIDE_CONTENT = 'button, [role="button"], a[href], input, select, textarea, summary, header > h1, section > h2, ' +
    'details[open] > :not(summary), [data-testid="skills-empty-cta"] > span, [data-testid="items-stash-empty"], ' +
    '[data-testid^="items-text-slot-"], [data-testid^="items-text-stash-slot-"], [data-testid^="items-doll-slot-"], [data-testid^="gear-slot-"], ' +
    'section[data-testid^="skills-group-"]';
  const GUIDE_PORTALS = FLOATING_POPUPS + ', ' + SITE_NOTICES +
    ', [data-modal-action-host] [role="dialog"], [role="alertdialog"], ' +
    '[data-testid="item-hover-tooltip"], .tt-host[role="tooltip"], ' + SITE_HINT;
  const ITEMS_SCROLL = '[data-testid="items-orrery"] :has(> [data-items-col="gear"])';
  const STASH_TOGGLE = 'button[data-testid="items-section-stash"][aria-expanded]';

  function itemTradeLines(frame,game) {
    const lines=[];
    const explicit='[data-testid="tt-explicit-lines"],.tt-explicit-lines,[data-testid="tt-unique-group"]';
    const implicit='[data-testid="tt-implicit-group"],.tt-implicit-group';
    for (const row of frame.querySelectorAll('.tt-body p.tt-line.text-rarity-magic,'+
        ':is('+explicit+','+implicit+') .tt-line')) {
      if (row.closest('.tt-alt-only,[data-disabled-mod="true"],[data-flask-display="active-buff"]') ||
          row.matches('[data-testid="tt-affix-tier"],[data-testid="tt-mirrored"],[data-testid="tt-corrupted"],[data-testid="tt-sanctified"]') ||
          row.querySelector('[data-disabled-mod="true"],[data-testid="mod-line-toggle"][aria-checked="false"]')) continue;
      // The whole row also contains the Δ inspect button, Alt roll ranges, and
      // calculation notices. Only the item's displayed roll belongs in Trade.
      const label=(row.querySelector('.se-mod-inspectable-text,[data-testid="mod-line-toggle"]')||row).cloneNode(true);
      label.querySelectorAll('button,.tt-mod-range,.tt-alt-only,[aria-hidden="true"],[data-testid="unsupported-calculation-indicator"],[data-testid="allocation-limit-rule"],[data-testid="ptr-line-note"]').forEach(el=>el.remove());
      const text=label.textContent.trim();
      if (!text || text.length>300) continue;
      const ink=row.style.color;
      let kind='explicit';
      if (game==='poe2' && /^Grants Skill: Level \d+ /i.test(text)) kind='skill';
      else if (row.closest('[data-mod-state="desecrated"],[data-desecrated="true"]')) kind='desecrated';
      else if (ink.includes('--mod-fractured')) kind='fractured';
      else if (row.closest(implicit)) kind='implicit';
      else if (game==='poe2' && !row.closest(explicit) && ink.includes('--mod-crafted')) kind=/^Allocates /i.test(text)?'enchant':'rune';
      else if (ink.includes('--mod-crafted')) kind='crafted';
      else if (game==='poe1' && row.parentElement?.classList.contains('tt-body')) kind='implicit';
      lines.push([kind,text]);
      if (lines.length===96) break;
    }
    return lines;
  }

  // The compact planner catalogue omits some searchable modifiers, including
  // bonded augments and granted skills. Keep their typed signatures for lookup.
  function tradeStats(mods,lines,unmatched=[],itemClass='') {
    const key=text=>text.toLowerCase().replace(/\\n/g,' ').replace(/[+]?\d+(?:\.\d+)?/g,'#').replace(/\+#/g,'#').replace(/\s+/g,' ').trim();
    const classes=itemClass==='Jewel'?['AnyJewel','BaseJewel','Jewel']:[itemClass];
    const index=new Map(), byClass=new Map();
    const add=(map,label,id)=>{
      if (!map.has(label)) map.set(label,id);
      else if (map.get(label)!==id) map.set(label,null);
    };
    for (const mod of mods || []) {
      const text=mod?.t??mod?.text;
      if (typeof text!=='string' || mod.option || !/^(explicit|implicit|rune|skill|enchant|crafted|fractured|desecrated)\.[a-z0-9_]+(?:\|[0-9]{1,10})?$/.test(mod.id)) continue;
      const label=mod.id.split('.')[0]+' '+key(text);
      add(index,label,mod.id);
      if (classes.some(kind=>Object.hasOwn(mod.c||{},kind))) add(byClass,label,mod.id);
    }
    const stats=new Map();
    for (const [kind,line] of lines) {
      let template=key(line), reduced=false;
      if (itemClass==='Flask' && template==='#% increased charges') template='#% increased maximum charges';
      if (itemClass==='Flask' && template==='#% reduced charges per use') {
        template='#% increased charges per use';reduced=true;
      }
      if (itemClass==='Charm') template=template.replace('gain a charges when','gain a charge when');
      if (template==='has # charm slots') template='has # charm slot';
      const label=kind+' '+template, id=byClass.has(label)?byClass.get(label):index.get(label);
      const numbers=line.match(/[+-]?\d+(?:\.\d+)?/g)||[];
      const min=numbers.length===1?Number(numbers[0]):0;
      const roll=min>0 && min<=100000 ? {value:reduced?{max:-min}:{min}} : {};
      if (!id) { unmatched.push({kind,template,...roll});continue; }
      if (stats.has(id)) continue;
      stats.set(id,{id,...roll});
      if (stats.size===12) break;
    }
    return [...stats.values()];
  }

  function tradeLeague(store,game,choice) {
    const usable=value=>typeof value==='string'&&value.trim().length>0&&value.length<=100?value.trim():null;
    if (usable(choice)) return usable(choice);
    try {
      const pref=JSON.parse(store?.getItem('se:lab:trade')||'null');
      return usable(pref?.leagues?.[game]) || (game==='poe1'?usable(pref?.league):null);
    } catch (_) { return null; }
  }

  function readHighlightColors(raw) {
    const colors = {...DEFAULT_HIGHLIGHT_COLORS};
    if (typeof raw !== 'string' || raw.length > 512) return colors;
    try {
      const saved = JSON.parse(raw);
      for (const key of Object.keys(colors)) {
        const value = saved?.[key];
        if (typeof value === 'string' && /^#[0-9a-f]{6}$/i.test(value)) colors[key] = value.toLowerCase();
      }
    } catch (_) { /* Older or incomplete preferences use the defaults. */ }
    return colors;
  }

  function parseStoredJson(raw) {
    try {
      if (typeof raw !== 'string' || !raw || raw.length > MAX_STORAGE) return null;
      return JSON.parse(raw);
    } catch (_) {
      return null;
    }
  }

  function routeGame(pathname, rootGame) {
    // Public build links can finish at / with the active game in the toolbar.
    if (pathname==='/') return ['poe1','poe2'].includes(rootGame)?rootGame:null;
    if (/^\/poe1(?:\/|$)/.test(pathname) && !/^\/poe1\/ptr(?:\/|$)/.test(pathname)) return 'poe1';
    if (/^\/poe2(?:\/|$)/.test(pathname)) return 'poe2';
    return null;
  }

  function realmPrefix(pathname, game) {
    if (game==='poe1') return POE1_PREFIX;
    return /^\/poe2\/ptr(?:\/|$)/.test(pathname)?PTR_PREFIX:POE2_PREFIX;
  }

  // Solved Exile can store a calculation as z1: + base64url(zlib(UTF-8 JSON)).
  // Bound the expanded text while reading, before parsing it or passing it on.
  async function decodeCalculation(raw) {
    try {
      const binary = atob(raw.slice(3).replace(/-/g, '+').replace(/_/g, '/'));
      const bytes = Uint8Array.from(binary, c => c.charCodeAt(0));
      const reader = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('deflate')).getReader();
      const decoder = new TextDecoder('utf-8', {fatal:true});
      let text = '';
      for (;;) {
        const {value, done} = await reader.read();
        if (done) return parseStoredJson(text + decoder.decode());
        text += decoder.decode(value, {stream:true});
        if (text.length > MAX_STORAGE) {
          await reader.cancel();
          return null;
        }
      }
    } catch (_) {
      return null;
    }
  }

  // Same-tab edits do not fire a storage event. Drop the previous value
  // immediately and let only the current record trigger a fresh UI check.
  function cachedStoredJson(calculation = false) {
    let previous = null, parsed = null;
    return raw => {
      const text = typeof raw === 'string' && raw.length <= MAX_STORAGE ? raw : null;
      if (text !== previous) {
        previous = text;
        if (calculation && text?.startsWith('z1:')) {
          parsed = null;
          decodeCalculation(text).then(value => {
            if (previous !== text || !value) return;
            parsed = value;
            calculationReady?.();
          });
        } else {
          parsed = parseStoredJson(text);
        }
      }
      return parsed;
    };
  }
  let calculationReady;
  const parseModel = cachedStoredJson(true), parseDisplay = cachedStoredJson(true);
  const parseActive = cachedStoredJson(), parseLibrary = cachedStoredJson();

  function boundedText(value, limit) {
    return typeof value === 'string' ? value.trim().slice(0, limit) : '';
  }

  function boundedUtf8(value, limit) {
    if (typeof value!=='string') return '';
    let query='',bytes=0;
    for (const character of value.trim()) {
      const code=character.codePointAt(0);
      const size=code<0x80?1:code<0x800?2:code<0x10000?3:4;
      if (bytes+size>limit) break;
      // Preserve whole Unicode code points and avoid an unpaired UTF-16
      // surrogate which cannot be decoded as a Rust JSON string.
      query+=code>=0xd800&&code<=0xdfff?'\ufffd':character;
      bytes+=size;
    }
    return query.trim();
  }

  function validId(value) {
    return typeof value === 'string' && /^[a-zA-Z0-9_-]{1,120}$/.test(value);
  }

  function validNode(id) {
    return Number.isSafeInteger(id) && id > 0 && id <= 0xffffffff;
  }

  function ids(values, strict = false, limit = MAX_NODES) {
    if (!Array.isArray(values) || values.length > limit) return strict ? null : [];
    if (strict && values.some(value => !validNode(value))) return null;
    return [...new Set(values.filter(validNode))].sort((a, b) => a - b);
  }

  function readLocalLibrary(storage, prefix) {
    try {
      const raw = storage.getItem(prefix + 'builds_v1');
      // An absent key can result from an account migration. A present but
      // corrupt, oversized, or inaccessible library is not that evidence.
      const library = parseLibrary(raw);
      if (raw === null) return [];
      return Array.isArray(library) ? library : null;
    } catch (_) {
      return null;
    }
  }

  function validLibraryCode(code) {
    // Saved device rows can contain either Solved Exile's bundle or a
    // legacy compressed PoB export. The site owns decoding these codes.
    return typeof code==='string' && code.length<=MAX_STORAGE &&
      ((/^SE[BJ]1:/.test(code) && code.length>5) ||
       (code.length>=16 && /^e[AFJN][A-Za-z0-9+/_-]+={0,2}$/.test(code)));
  }

  function sourceHash(text, seed=0x811c9dc5) {
    // The site's opaque source IDs use 32-bit FNV-1a over JS code units.
    // Compare these identities only in this page, never over native IPC.
    let hash=seed;
    for(let i=0;i<text.length;i++) hash=Math.imul(hash^text.charCodeAt(i),0x1000193)>>>0;
    return hash.toString(16).padStart(8,'0');
  }

  let previousCode, previousFingerprint;
  function codeSource(code) {
    // A device save can retain the entire PoB as its sourceValue. The same
    // code is checked on each layout update while that build is selected.
    if (code!==previousCode) {
      previousCode=code;
      previousFingerprint='code:'+sourceHash(code)+sourceHash(code,0x050c5d1f);
    }
    return previousFingerprint;
  }

  const isBaselineSource=value=>typeof value==='string' && /^build:[a-f0-9]{24}$/.test(value);

  function savedBaselineSource(model) {
    // During a first save, later unsaved edits can leave the active
    // pointer linked to the source-less saved baseline (build:), not a
    // newly exported code. Reconstruct only that exact stored identity.
    const baseline=model.saved===true?model:model.saved;
    if (!baseline || typeof baseline!=='object' || Array.isArray(baseline) ||
        typeof baseline.token!=='string' || !baseline.token ||
        (baseline.inactive!==undefined && typeof baseline.inactive!=='string') ||
        typeof baseline.meta?.prefix!=='string' || !baseline.meta.meta ||
        typeof baseline.meta.meta!=='object' || Array.isArray(baseline.meta.meta)) return '';
    return 'build:'+sourceHash(baseline.token)+sourceHash(baseline.inactive??'')+
      sourceHash(JSON.stringify(baseline.meta.meta));
  }

  function readActive(storage, libraryStorage, prefix, rawActive) {
    let active;
    try { active = parseActive(rawActive === undefined ? storage.getItem(prefix + 'active_build') : rawActive); }
    catch (_) { return null; }
    if (!active || !['local','cloud'].includes(active.scope) || !validId(active.id) ||
        typeof active.sourceValue !== 'string' || !active.sourceValue) return null;
    // Cloud saves and a new local save pointer may omit libraryCode.
    // Reject explicit malformed codes; missing local codes require extra
    // current-calculation evidence in readSelection below.
    const hasCode=active.libraryCode!==undefined;
    if (hasCode && !validLibraryCode(active.libraryCode)) return null;
    // Account sign-in can migrate the local library while retaining a
    // valid active calculation. A missing row is not a code mismatch.
    // Check local records when present; cloud records are a separate
    // namespace. readSelection still verifies the current calculation.
    let row = null;
    if (active.scope === 'local') {
      const library = readLocalLibrary(libraryStorage,prefix);
      if (!library) return null;
      for (const entry of library) {
        if (!entry || entry.id !== active.id) continue;
        if (row || !validLibraryCode(entry.code)) return null;
        // A build: pointer names the earlier saved baseline, not the
        // new export. The save flow gives its row and pointer the same
        // name. Exact baseline identity is verified in readSelection.
        if (hasCode ? entry.code!==active.libraryCode :
            isBaselineSource(active.sourceValue) ?
              typeof active.name!=='string' || !active.name.trim() || entry.name!==active.name :
              codeSource(entry.code)!==active.sourceValue) return null;
        row = entry;
      }
    }
    return {active, row};
  }

  function supportNameKey(name) {
    return name.trim().toLowerCase().replace(/’/g, "'").replace(/\s+/g, ' ')
      .replace(/ support$/, '').replace(/ ([123])$/, (_, tier) => ' ' + 'i'.repeat(Number(tier)));
  }

  // Calculation gem IDs index Solved Exile's display catalogue. Its gameId
  // indexes the native BaseItemTypes selector, even for renamed support gems.
  function nativeGemCatalogue(data) {
    const entries = new Map();
    const selectors = data?.native?.spaces?.['import/selector'];
    if (data?.game !== 'poe2' || !Array.isArray(data.gems) || data.gems.length > 16384 ||
        !Array.isArray(selectors) || selectors.length > 131072) return entries;
    for (const gem of data.gems) {
      if (!validNode(gem?.id) || !Number.isSafeInteger(gem.gameId) || typeof gem.support !== 'boolean' ||
          gem.legacy) continue;
      const id = selectors[gem.gameId];
      if (typeof id !== 'string' || id.length > 160 ||
          !/^Metadata\/Items\/Gems?\/(?:SkillGem|Support)[A-Za-z0-9_]+$/.test(id) ||
          id.includes('/SkillGemPlayerDefault')) continue;
      const entry={id, support:gem.support, skillId:boundedText(gem.skillId,160),label:boundedText(gem.label,100)};
      if (gem.tags?.meta) entry.meta=true;
      entries.set(gem.id,entry);
      const alias=gem.support && supportAliasesById.get(id);
      if (alias && alias.skillId===entry.skillId && boundedText(gem.label,100)) {
        for (const former of alias.formerNames) {
          entries.set(supportNameKey(former),{...entry,label:gem.label,color:alias.color,former});
        }
      }
    }
    return entries;
  }

  // In older saved builds the engine marks an unresolved socket with gem ID
  // zero. The PoB metadata retains its nameSpec and the original group label.
  // Label IDs survive equipment-granted groups disappearing or moving.
  function renamedSupportSockets(model,view,catalogue) {
    const sockets=new Map();
    if (!catalogue || !Array.isArray(view.gems) || view.gems.length>2048 ||
        !view.gems.some(row=>row?.[0]===0) || !Array.isArray(view.groups) || view.groups.length>256) return sockets;
    const meta=model.meta?.meta, rows=meta?._poe2?.skills;
    const stage=Array.isArray(meta?.skill_sets) ? meta.skill_sets.findIndex(row=>row?.[0]===view.active_skill_set) : -1;
    if (stage<0 || !Array.isArray(rows) || rows.length>32768) return sockets;
    const labels=new Map(), activeGroups=new Map(), sourceLabels=new Set();
    for (const [index,group] of view.groups.entries()) {
      const label=Array.isArray(group) && group[7];
      if (validNode(label)) activeGroups.set(label,activeGroups.has(label) ? null : index);
    }
    const saved=rows.filter(row=>Array.isArray(row) && Array.isArray(row[0]) && row[0][0]===stage);
    for (const [location,field,value] of saved) {
      if (location.length!==2 || field!=='label' || !validNode(value?.label)) continue;
      if (sourceLabels.has(value.label)) activeGroups.delete(value.label);
      sourceLabels.add(value.label);
      labels.set(location[1],value.label);
    }
    for (const [location,field,value] of saved) {
      if (field!=='nameSpec' || location.length!==3 || typeof value?.text!=='string' || value.text.length>160) continue;
      const support=catalogue.get(supportNameKey(value.text)), group=activeGroups.get(labels.get(location[1])), slot=location[2];
      if (!support?.former || !Number.isInteger(group) || !Number.isInteger(slot) || slot<1) continue;
      const [,start,count]=view.groups[group];
      if (!Number.isInteger(start) || start<0 || !Number.isInteger(count) || count>32 || slot>=count) continue;
      const row=view.gems[start+slot];
      // An unresolved imported name has a selector in column 11. An empty
      // socket has none, even when older source metadata still mentions it.
      if (row?.[0]===0 && validNode(row[11])) sockets.set(start+slot,{...support,group,slot});
    }
    return sockets;
  }

  let supportCache;
  function currentRenamedSupports(model,view,catalogue) {
    if (!catalogue) return null;
    if (supportCache?.model!==model || supportCache.view!==view || supportCache.catalogue!==catalogue)
      supportCache={model,view,catalogue,sockets:renamedSupportSockets(model,view,catalogue)};
    return supportCache.sockets;
  }

  function nativeGroupGems(view, group, catalogue, renamed) {
    if (!catalogue || !Array.isArray(group) || !Array.isArray(view.gems) || view.gems.length > 2048) return [];
    const [, start, count] = group;
    if (!Number.isSafeInteger(start) || !Number.isSafeInteger(count) ||
        start < 0 || count < 1 || count > 32 || start + count > view.gems.length) return [];
    return view.gems.slice(start, start + count).map((row,i) => catalogue.get(row?.[0]) || renamed?.get(start+i))
      .filter(gem=>gem && !gem.meta);
  }

  function nativeGuideSkills(view, catalogue, renamed) {
    if (!catalogue || !Array.isArray(view.groups) || view.groups.length > 256 ||
        !Array.isArray(view.gems) || view.gems.length > 2048) return [];
    const skills = new Map();
    for (const group of view.groups) {
      const gems = nativeGroupGems(view, group, catalogue, renamed);
      const supports = gems.filter(gem => gem.support);
      for (const gem of gems) {
        if (gem.support) continue;
        if (!skills.has(gem.id)) {
          if (skills.size >= 64) continue;
          skills.set(gem.id, new Set());
        }
        const linked = skills.get(gem.id);
        for (const support of supports) {
          if (linked.size >= 12) break;
          linked.add(support.id);
        }
      }
    }
    return Array.from(skills, ([id, linked]) => linked.size ? {id, support_skills:[...linked]} : {id});
  }

  function isTelosToken(game, token) {
    return game === 'poe2' && token.startsWith('telos:') && token.length > 6;
  }

  function validCalculationVersion(game, version) {
    if (typeof version?.token !== 'string' || !version.token) return false;
    return (typeof version.item_view === 'string' && !!version.item_view) ||
      (version.item_view === undefined && isTelosToken(game, version.token));
  }

  function matchesCalculation(game, model, display) {
    if (model?.v !== 1 || model.game !== game || display?.v !== 1 ||
        !validCalculationVersion(game, model) || model.token !== display.token ||
        model.item_view !== display.item_view) return false;
    const shown = display.shown, view = shown?.view;
    if (!view || typeof view !== 'object' || Array.isArray(view)) return false;
    if (!isTelosToken(game, model.token)) return view.reply === 'view';

    // Telos stores its view and outputs together under one calculation token.
    // Optional item and inactive state must belong to that same revision.
    const enginePrefix = 'poe2|poe2|';
    return (view.reply === undefined || view.reply === 'view') &&
      !!shown.outputs && typeof shown.outputs === 'object' && !Array.isArray(shown.outputs) &&
      model.inactive === display.inactive &&
      (model.inactive === undefined || typeof model.inactive === 'string') &&
      typeof display.engine === 'string' && display.engine.startsWith(enginePrefix) &&
      display.engine.length > enginePrefix.length &&
      (model.pair === undefined || model.pair?.buildId === display.engine.slice(enginePrefix.length));
  }

  // Full guide imports disambiguate a PoB stage with the same name as a
  // published one by adding "Author — ". Match versions by ID, since the
  // saved labels and the calculated trees may be in different orders.
  function olderAuthorLoadouts(specs,view) {
    const ids=view.spec_ids,versions=view.spec_tree_versions;
    if (!Array.isArray(specs) || specs.length<2 || specs.length>MAX_NODES ||
        !Array.isArray(ids) || ids.length!==view.specs || !Array.isArray(versions) ||
        versions.length!==ids.length || ids.length>MAX_NODES) return;
    const byId=new Map(ids.map((id,i)=>[id,versions[i]]));
    if (byId.size!==ids.length) return;
    const titles=new Map(),older=new Map();
    for (const spec of specs) {
      const title=spec?.[1],version=byId.get(spec?.[0]);
      if (typeof title!=='string' || !title || !Number.isSafeInteger(version) || version<1) continue;
      const key=title.toLowerCase();
      titles.set(key,titles.has(key)?null:{title,version});
    }
    const prefix='Author — ';
    for (const stage of titles.values()) {
      if (!stage?.title.startsWith(prefix)) continue;
      const current=titles.get(stage.title.slice(prefix.length).toLowerCase());
      if (current && current.version>stage.version) older.set(stage.title,current.title);
    }
    return older.size?older:undefined;
  }

  function readSelection(storage, ui = {}, tabStorage = null, pathname = '/poe2', gemCatalogue = null, guideView = null) {
    const game=routeGame(pathname,ui.game);
    if (ui.loading || !game || (ui.game && ui.game!==game)) return null;
    const prefix=realmPrefix(pathname,game);
    // A tab can have a newer calculation than persisted localStorage.
    // Take the model/display/active record from the same store; a partial
    // tab transition must not fall back to a stale global calculation.
    // Read/parse each bounded calculation record only once.
    let current=storage, model, display, rawActive;
    try {
      if (tabStorage && tabStorage!==storage) {
        const m=tabStorage.getItem(prefix+'model_v1');
        const d=tabStorage.getItem(prefix+'display_v1');
        if (m!==null || d!==null) {
          current=tabStorage;
          model=parseModel(m);
          display=parseDisplay(d);
        }
      }
      if (current===storage) {
        model=parseModel(storage.getItem(prefix+'model_v1'));
        display=parseDisplay(storage.getItem(prefix+'display_v1'));
      }
      rawActive=current.getItem(prefix+'active_build');
    } catch (_) { return null; }
    // The saved library remains global; its row must still match a
    // tab-local saved selection. An explicit draft has no active record.
    const hasActive=rawActive!==null && rawActive!=='null';
    const linked=hasActive?readActive(current,storage,prefix,rawActive):null;
    if (hasActive&&!linked) return null;
    const active=linked?.active,row=linked?.row;
    const view = display?.shown?.view;

    // The active ID can be present while the engine is still displaying
    // a different build (including the default draft on a fresh profile).
    // Compare opaque calculation state only within this page. Never send
    // its values, URLs, build codes, or unrelated storage through IPC.
    if (!matchesCalculation(game, model, display) ||
        (game==='poe2' ? view.game!==2 : view.game!==undefined && view.game!==1) ||
        !Number.isSafeInteger(view.tree_version) || view.tree_version < 1 ||
        view.tree_version > (game==='poe2'?255:65535)) return null;
    // An old tree opened in Manage loadouts can lack a projectable build.
    // Its verified list of versions still describes the pickers.
    if (guideView && game==='poe2') guideView.olderLoadouts=olderAuthorLoadouts(model.meta?.meta?.specs,view);

    // A coherent stored pair may still describe the previous build.
    // Check independent, real visible calculation counters when present.
    let pointsUsed = ui.pointsUsed;
    if (game === 'poe2' && ui.parkedTree && Number.isSafeInteger(view.active_spec) && Number.isSafeInteger(view.specs)) {
      if (ui.parkedTree.index !== view.active_spec || ui.parkedTree.count !== view.specs) return null;
      pointsUsed = ui.parkedTree.points;
    }
    const evidence=[
      [pointsUsed,view.points_used],
      [ui.level,view.level],
      [ui.skillGroup,view.main_group]
    ];
    if (evidence.some(([live,stored])=>Number.isSafeInteger(live)&&
        Number.isSafeInteger(stored)&&live!==stored)) return null;
    const currentEvidence=evidence.every(([live,stored])=>
      Number.isSafeInteger(live)&&Number.isSafeInteger(stored)&&live===stored);
    const sourceLinked=!!active&&(model.savedSource===active.sourceValue ||
      (active.scope==='local' && active.sourceValue===active.libraryCode &&
       model.savedSource===codeSource(active.libraryCode)) ||
      // Classic can normalize a legacy XML import when opening the library
      // row. The calculation fingerprints the converted active source.
      (game==='poe1' && active.scope==='local' && active.libraryCode!==undefined &&
       validLibraryCode(active.sourceValue) && model.savedSource===codeSource(active.sourceValue)) ||
      (model.savedSource===undefined && currentEvidence &&
       isBaselineSource(active.sourceValue) &&
       savedBaselineSource(model)===active.sourceValue));
    // A cold start on Skills or Items may never mount Tree. For an exactly
    // source-linked build, compare the sidebar's native skill to the active
    // group's catalogue ID and check the open skill set against its model.
    let linkedEvidence = currentEvidence;
    if (sourceLinked && game === 'poe2' && pointsUsed === undefined && ui.offTreeMainSkill &&
        Number.isSafeInteger(ui.level) && ui.level === view.level &&
        Number.isSafeInteger(ui.skillGroup) && ui.skillGroup === view.main_group) {
      const gemGroup = view.groups?.[view.main_group - 1];
      const sets = model.meta?.meta?.skill_sets;
      const stage = Array.isArray(sets) && sets.find(row => Array.isArray(row) && row[0] === view.active_skill_set);
      if (ui.skillSetTitle && stage?.[1] && boundedText(stage[1],240) !== ui.skillSetTitle) return null;
      linkedEvidence = nativeGroupGems(view, gemGroup, gemCatalogue)
        .some(gem => !gem.support && gem.skillId === ui.offTreeMainSkill);
    }
    const incompleteLocal=active?.scope==='local' && active.libraryCode===undefined;
    if (incompleteLocal && (!sourceLinked || !linkedEvidence)) return null;
    const savedName = boundedText(active?.name, 240) || boundedText(row?.name, 240);
    const liveName = boundedText(ui.name, 240);
    if (sourceLinked) {
      // Without a library row, also require evidence of the live build
      // title. Do not link a retained active record to a loading draft.
      if ((!row || incompleteLocal) && (!savedName || !liveName)) return null;
      // A genuinely edited linked model can change its generated title.
      // A retained but clean baseline object alone is not a dirty edit.
      const baseline = model.saved;
      const linkedDirty = validCalculationVersion(game, baseline) &&
        (model.savedClean===false || baseline.token!==model.token || baseline.item_view!==model.item_view);
      // The current site marks an auto-named saved build's generated
      // title as unnamed, just like a draft. It can differ from the
      // stored title (for example, after localization). Require the
      // site's Saved indicator and every visible counter in addition
      // to the exact source linkage.
      const generatedTitle=active.autoNamed===true && ui.draft===true &&
        ui.savedIndicator===true && linkedEvidence;
      if (savedName && liveName && savedName!==liveName && !generatedTitle) {
        if (!linkedDirty) return null;
        const groupKnown = Number.isSafeInteger(ui.skillGroup) && Number.isSafeInteger(view.main_group);
        if ((groupKnown && ui.skillGroup!==view.main_group) || (!row && !groupKnown)) return null;
      }
    } else {
      // Imported/edited plans can retain an external savedSource without
      // having an active saved-library selection. Any unlinked plan needs
      // independent proof from all three current visible counters. If an
      // active ID is present, a different savedSource is still a pending
      // or stale selection, never a draft; a source-less draft instead
      // requires the site's explicit unnamed title indicator.
      const source=model.savedSource;
      const hasSource=source!==undefined&&source!==null&&source!=='';
      if ((hasSource&&(hasActive||typeof source!=='string')) ||
          !liveName || !currentEvidence || (hasActive && ui.draft!==true)) return null;
    }
    const name = liveName || savedName;
    const nodes = ids(view.nodes, true);
    if (ui.compactNodes) {
      const live=ids(ui.compactNodes,true);
      if (!live || live.length!==nodes?.length || live.some((id,i)=>id!==nodes[i])) return null;
    }
    const renamed = game === 'poe2' ? currentRenamedSupports(model,view,gemCatalogue) : null;
    const skills = game === 'poe2' ? nativeGuideSkills(view, gemCatalogue, renamed) : [];
    // PoE1 reports ordinary passive IDs and has no weapon-set allocations.
    const nodeModes=game==='poe1'?[]:view.node_modes;
    if (!nodes || (!sourceLinked && !nodes.length && !skills.length) ||
        !Array.isArray(nodeModes) || nodeModes.length > MAX_NODES) return null;

    const planned = new Set(nodes);
    const weapons = new Map();
    // Rows are [node, weapon-set, attribute-choice]. Mode 3 is combined
    // on older trees, but exclusive on a three-set Master at Arms build.
    const thirdSet=view.tree_version===100 && view.weapon_set_count===3;
    for (const mode of nodeModes) {
      if (!Array.isArray(mode) || mode.length < 2 || !validNode(mode[0]) ||
          ![0, 1, 2, 3].includes(mode[1])) return null;
      const [id, set] = mode;
      if (!planned.has(id) || set === 0) continue;
      if (weapons.has(id) && weapons.get(id) !== set) return null;
      weapons.set(id, set);
    }
    const build = {
      game, id: sourceLinked?active.id:'overexile-current-draft',
      name: name || 'Saved build',
      tree_version: view.tree_version, nodes,
      weapon_sets: [...weapons].filter(([,set])=>set!==3 || thirdSet)
        .sort(([a], [b]) => a - b).map(([id, set]) => ({id, set})),
      // Keep the legacy linked-build fields and their original bound;
      // the snapshot also carries the independently bounded live search.
      search_ids: ids(Array.isArray(ui.searchIds)?ui.searchIds.slice(0,MAX_NODES):ui.searchIds),
      selected_ids: ids(ui.selectedIds)
    };
    if (skills.length) build.skills = skills;
    if (guideView) {
      guideView.renamed = renamed;
      if (game==='poe2' && guideView.guidance) {
        guideView.stage={tree:Number.isInteger(view.active_spec)?view.active_spec+1:undefined,
          skills:view.active_skill_set,items:view.active_item_set};
      }
      if (game==='poe2' && guideView.track!==false) {
        const sets=model.meta?.meta?.skill_sets;
        const stage=Array.isArray(sets) && sets.find(row=>row?.[0]===view.active_skill_set);
        if (!ui.skillSetTitle || !stage?.[1] || boundedText(stage[1],240)===ui.skillSetTitle)
          guideView.gems=gemTracker?.guide(view,gemCatalogue,renamed);
      }
    }
    const query = boundedUtf8(ui.searchQuery,MAX_SEARCH_QUERY_BYTES);
    if (query) build.search_query = query;
    // The engine's class and ascendancy numbers are internal indexes.
    // Pass the actual current display name; Rust resolves it against the
    // official graph or infers it from allocated ascendancy nodes.
    if (view.ascend > 0) {
      const ascendancy = boundedText(ui.ascendancy, 100) ||
        (model.savedClean ? boundedText(row?.summary?.ascendancy, 100) : '');
      if (ascendancy) build.ascendancy = ascendancy;
    }
    return build;
  }

  function clipRect(rect, viewport) {
    const [width, height] = viewport;
    if (!rect || ![rect.x, rect.y, rect.width, rect.height, width, height].every(Number.isFinite) ||
        rect.width <= 0 || rect.height <= 0 || width <= 0 || height <= 0) return null;
    const x = Math.max(0, Math.min(width, Math.floor(rect.x)));
    const y = Math.max(0, Math.min(height, Math.floor(rect.y)));
    const right = Math.max(0, Math.min(width, Math.ceil(rect.x + rect.width)));
    const bottom = Math.max(0, Math.min(height, Math.ceil(rect.y + rect.height)));
    if (right <= x || bottom <= y) return null;
    return {x, y, width: right - x, height: bottom - y};
  }

  function normalizeMarkers(markers, viewport) {
    if (!Array.isArray(markers)) return [];
    return markers.slice(0, MAX_MARKERS).flatMap(marker => {
      if (!marker || ![marker.x, marker.y, marker.r].every(Number.isFinite) ||
          marker.r <= 0 || marker.r > 160 ||
          marker.x < 0 || marker.x > viewport[0] ||
          marker.y < 0 || marker.y > viewport[1] ||
          typeof marker.color !== 'string' || !/^#[0-9a-f]{6}([0-9a-f]{2})?$/i.test(marker.color)) return [];
      const result = {x: marker.x, y: marker.y, r: marker.r, color: marker.color};
      if (marker.kind==='search') result.kind='search';
      const label = boundedText(marker.label, 100);
      if (label) result.label = label;
      return [result];
    });
  }

  function containsPoint(rect, x, y) {
    return !!rect && Number.isFinite(x) && Number.isFinite(y) &&
      x >= rect.x && y >= rect.y && x < rect.x + rect.width && y < rect.y + rect.height;
  }

  function normalizePlanTargets(targets, area) {
    if (!Array.isArray(targets) || !area) return [];
    const unique = new Map();
    for (const target of targets.slice(0,MAX_MARKERS)) {
      if (!target || !validNode(target.id) ||
          !containsPoint(area, target.x, target.y) ||
          !Number.isFinite(target.r) || target.r <= 0 || target.r > 100) continue;
      unique.set(target.id,unique.has(target.id)?null:
        {id:target.id,x:target.x,y:target.y,r:target.r});
    }
    return [...unique.values()].filter(Boolean);
  }

  function nearestPlanTarget(targets, x, y) {
    if (![x,y].every(Number.isFinite)) return null;
    let nearest = null, best = Infinity, second = Infinity;
    for (const target of targets) {
      const distance = Math.hypot(x - target.x, y - target.y);
      if (distance > target.r) continue;
      if (distance < best) { second = best; best = distance; nearest = target; }
      else if (distance < second) second = distance;
    }
    return second - best <= 1 ? null : nearest;
  }

  function subtractRects(area, blockers, limit=256) {
    if (!area) return [];
    let pieces=[area];
    for (const b of blockers) {
      const next=[];
      for (const a of pieces) {
        const left=Math.max(a.x,b.x),top=Math.max(a.y,b.y);
        const right=Math.min(a.x+a.width,b.x+b.width),bottom=Math.min(a.y+a.height,b.y+b.height);
        if (right<=left||bottom<=top) {next.push(a);continue;}
        for (const r of [
          {x:a.x,y:a.y,width:a.width,height:top-a.y},
          {x:a.x,y:bottom,width:a.width,height:a.y+a.height-bottom},
          {x:a.x,y:top,width:left-a.x,height:bottom-top},
          {x:right,y:top,width:a.x+a.width-right,height:bottom-top}
        ]) if (r.width>0&&r.height>0) next.push(r);
      }
      if (next.length>limit) return null;
      pieces=next;
    }
    return pieces;
  }

  // Read only the site's already-rendered power effect. In the observed
  // live renderer the ordinary tree (including portraits and links) is
  // grayscale, while power dots and percentage labels retain chroma.
  // White label-associated node rings are also part of the same pixels.
  function extractNodePowerPixels(pixels,width,height,cssScaleX=1,cssScaleY=1) {
    const count=width*height;
    if (!Number.isSafeInteger(width)||!Number.isSafeInteger(height)||width<=0||height<=0||
        count>MAX_CAPTURE_PIXELS||!ArrayBuffer.isView(pixels)||pixels.length!==count*4) return null;
    const selected=new Uint8Array(count),labels=new Uint8Array(count),white=[];
    let visibleCount=0,chromaCount=0;
    const sx=Math.max(.5,Math.min(4,Number.isFinite(cssScaleX)?cssScaleX:1));
    const sy=Math.max(.5,Math.min(4,Number.isFinite(cssScaleY)?cssScaleY:1));
    for(let p=0;p<count;p++) {
      const i=p*4,r=pixels[i],g=pixels[i+1],b=pixels[i+2],a=pixels[i+3];
      if(!a)continue;
      const lo=Math.min(r,g,b),hi=Math.max(r,g,b),chroma=hi-lo;
      if(a>16&&hi>=20){visibleCount++;if(chroma>=12)chromaCount++;}
      if(hi>=28&&chroma>=8)selected[p]=1;
      // Green/cyan/blue percentage glyphs, not red/orange node dots.
      if((g>=90&&g-r>=20&&g-b>=12)||(b>=110&&b-r>=20&&b-g>=8))labels[p]=1;
      if(lo>=155&&chroma<=35&&hi>=185&&a>=24)white.push(p);
    }
    // Never accidentally expose the ordinary colorful planner if the
    // power renderer has not yet switched its base tree to grayscale.
    if(visibleCount<64||!chromaCount||chromaCount/visibleCount>.5)return null;
    const labelX=Math.max(1,Math.round(2*sx)),labelY=Math.max(1,Math.round(2*sy));
    for(let p=0;p<count;p++)if(labels[p]) {
      const x=p%width,y=Math.floor(p/width);
      for(let yy=Math.max(0,y-labelY);yy<=Math.min(height-1,y+labelY);yy++)
        for(let xx=Math.max(0,x-labelX);xx<=Math.min(width-1,x+labelX);xx++) {
          const q=yy*width+xx,i=q*4;
          // Preserve the actual dark outline behind the percentage text.
          if(pixels[i+3]>60&&Math.max(pixels[i],pixels[i+1],pixels[i+2])<=45)selected[q]=1;
        }
    }
    const nearX=Math.max(1,Math.round(18*sx)),aboveMin=Math.max(1,Math.round(3*sy)),aboveMax=Math.max(4,Math.round(32*sy));
    const edgeX=Math.max(1,Math.round(sx)),edgeY=Math.max(1,Math.round(sy));
    for(const p of white) {
      const x=p%width,y=Math.floor(p/width);
      let matched=0;
      for(let yy=Math.max(0,y-aboveMax);yy<=y-aboveMin&&matched<3;yy++)
        for(let xx=Math.max(0,x-nearX);xx<=Math.min(width-1,x+nearX)&&matched<3;xx++)matched+=labels[yy*width+xx];
      if(matched<3)continue;
      selected[p]=1;
      // Keep the site's anti-aliased bright ring edge, not arbitrary
      // disconnected white/gray tree artwork.
      for(let yy=Math.max(0,y-edgeY);yy<=Math.min(height-1,y+edgeY);yy++)
        for(let xx=Math.max(0,x-edgeX);xx<=Math.min(width-1,x+edgeX);xx++) {
          const q=yy*width+xx,i=q*4,hi=Math.max(pixels[i],pixels[i+1],pixels[i+2]),lo=Math.min(pixels[i],pixels[i+1],pixels[i+2]);
          if(pixels[i+3]&&hi>=70&&hi-lo<=40)selected[q]=1;
        }
    }
    const output=new Uint8ClampedArray(pixels.length);
    for(let p=0;p<count;p++)if(selected[p]) {
      const i=p*4;output[i]=pixels[i];output[i+1]=pixels[i+1];output[i+2]=pixels[i+2];output[i+3]=pixels[i+3];
    }
    return output;
  }

  // A separate, guide-only ascendancy diagram. It is not a projection
  // onto the current game wheel, and never establishes actual allocation.
  function normalizeAscendancyGuide(data) {
    if (!data||typeof data!=='object'||Array.isArray(data)) return null;
    const name=boundedText(data.name,160);
    if (!name||!Array.isArray(data.nodes)||data.nodes.length<1||data.nodes.length>64||
        !Array.isArray(data.paths)||data.paths.length>128) return null;
    const coordinate=value=>typeof value==='number'&&Number.isFinite(value)&&value>=0&&value<=1;
    const nodes=[];
    for (const node of data.nodes) {
      if (!node||!coordinate(node.x)||!coordinate(node.y)||
          typeof node.selected!=='boolean'||typeof node.start!=='boolean'||typeof node.notable!=='boolean'||
          typeof node.name!=='string'||(node.observed!==undefined&&typeof node.observed!=='boolean')) return null;
      nodes.push({x:node.x,y:node.y,name:boundedText(node.name,160),selected:node.selected,start:node.start,notable:node.notable,
        ...(node.observed===undefined?{}:{observed:node.observed})});
    }
    const paths=[];
    for (const path of data.paths) {
      if (!path||typeof path.selected!=='boolean'||!Array.isArray(path.points)||
          path.points.length<2||path.points.length>64||
          path.points.some(p=>!Array.isArray(p)||p.length!==2||!p.every(coordinate))) return null;
      paths.push({points:path.points.map(p=>[p[0],p[1]]),selected:path.selected});
    }
    return {name,nodes,paths};
  }

  function listenForReleases(win, notify) {
    const keys=new Set(), buttons=new Set();
    const on=(type,cb)=>win.addEventListener(type,event=>{
      if (event.isTrusted) cb(event);
    },{capture:true,passive:true});
    const key=e=>e.code||e.key;
    on('keydown',e=>{if (!e.repeat && key(e)) keys.add(key(e));});
    on('keyup',e=>{if (!e.repeat && keys.delete(key(e))) notify(false);});
    // A focus change, compatibility mouse event or canceled pointer can
    // deliver a release by itself. Only consume a press observed here, once.
    const mouse=e=>e.pointerType===undefined||e.pointerType==='mouse';
    for (const type of ['pointerdown','mousedown'])
      on(type,e=>{if (mouse(e) && e.button>=0) buttons.add(e.button);});
    for (const type of ['pointerup','mouseup'])
      on(type,e=>{if (mouse(e) && buttons.delete(e.button)) notify(false);});
    on('pointercancel',e=>{if (mouse(e)) buttons.clear();});
    const reset=()=>{keys.clear();buttons.clear();};
    on('blur',e=>{if (e.target===win) reset();});
    on('pagehide',reset);
    on('wheel',e=>{if (Number.isFinite(e.deltaY) && e.deltaY && !e.momentum) notify(true);});
  }

  function listenForTreeDrags(win, notify) {
    let pointer = null;
    const options = {capture:true, passive:true};
    const finish = () => {
      const dragged = pointer?.dragged;
      pointer = null;
      if (dragged) notify(false);
    };
    win.addEventListener('pointerdown', event => {
      if (!event.isTrusted || event.pointerType !== 'mouse' || !event.buttons) return;
      finish();
      if (event.target?.closest?.('[data-overexile-plan-hit], #tabpanel-tree [data-testid="tree-input-surface"]')) {
        pointer = {id:event.pointerId, x:event.clientX, y:event.clientY, dragged:false};
      }
    }, options);
    win.addEventListener('pointermove', event => {
      if (!pointer || !event.isTrusted || event.pointerId !== pointer.id) return;
      if (!event.buttons) { finish(); return; }
      if (!pointer.dragged && (event.clientX !== pointer.x || event.clientY !== pointer.y || event.movementX || event.movementY)) {
        pointer.dragged = true;
        notify(true);
      }
    }, options);
    for (const type of ['pointerup','pointercancel']) {
      win.addEventListener(type, event => {
        if (pointer && event.isTrusted && event.pointerId === pointer.id &&
            (type === 'pointercancel' || !event.buttons)) finish();
      }, options);
    }
    win.addEventListener('mouseup', event => {
      if (pointer && event.isTrusted && !event.buttons) finish();
    }, options);
    const leave = event => { if (event.isTrusted) finish(); };
    win.addEventListener('blur', leave);
    win.addEventListener('pagehide', leave);
  }

  function listenForPanEdges(win, treeOpen, notify) {
    let inside=false;
    const set=next=>{
      if (next && !inside) notify();
      inside=next;
    };
    const move=e=>{
      if (!e.isTrusted || e.pointerType!=='mouse') return;
      // Use the same fraction as the native game window at any display scale.
      const w=win.innerWidth,h=win.innerHeight,margin=Math.min(w,h)*0.01;
      const x=e.clientX,y=e.clientY;
      set(!!treeOpen() && x>=0 && y>=0 && x<w && y<h &&
        (x<margin || x>=w-margin || y<margin || y>=h-margin));
    };
    const options={capture:true,passive:true};
    for (const type of ['pointerover','pointermove']) win.addEventListener(type,move,options);
    win.addEventListener('pointerout',e=>{
      if (e.isTrusted && e.pointerType==='mouse' && !e.relatedTarget) set(false);
    },options);
    for (const type of ['blur','pagehide']) win.addEventListener(type,e=>{
      if (e.isTrusted && e.target===win) set(false);
    },options);
  }

  // The Nostalgia toolbar exposes the loaded release. Desk can identify the
  // loaded Next.js build even when a newer release has already been published.
  async function bugReportVersions(win) {
    const doc=win.document;
    const token=value=>typeof value==='string' && /^(?:dev|(?:[0-9a-f]{7,40}|v?\d+\.\d+\.\d+)(?:[-+][A-Za-z0-9.-]{1,24})?)$/i.test(value) ? value : undefined;
    const versionLabel=doc.querySelector('[data-testid="pob-version"]')?.textContent || '';
    const solved_version=token(doc.querySelector('meta[name="se-version"]')?.content) ||
      token(versionLabel.trim().split(/[\s:：]+/).pop());
    const result={};
    if (solved_version) { result.solved_version=solved_version; return result; }
    // Only extract the root document's build ID. No route, model or account
    // fields from the hydration data belong in a public report.
    for (const script of doc.querySelectorAll('script:not([src])')) {
      const text=script.textContent;
      if (!text?.startsWith('self.__next_f.push([1,') || !text.includes('0:{')) continue;
      try {
        const frame=JSON.parse(text.slice(text.indexOf('(')+1,text.lastIndexOf(')')))[1];
        const root=frame.split('\n').find(row=>row.startsWith('0:{'));
        const id=root && JSON.parse(root.slice(2)).b;
        if (typeof id==='string' && /^[a-zA-Z0-9_-]{1,64}$/.test(id)) result.web_build=id;
      } catch {}
      if (result.web_build) break;
    }
    const controller=new AbortController();
    const timeout=win.setTimeout(()=>controller.abort(),1500);
    try {
      const response=await win.fetch('/version.json',{signal:controller.signal,credentials:'omit',referrerPolicy:'no-referrer',cache:'no-store'});
      if (response.ok) {
        const published=token((await response.json()).version);
        if (published) result.published_version=published;
      }
    } catch {} finally { win.clearTimeout(timeout); }
    return result;
  }

  if (typeof module === 'object' && module.exports) {
    module.exports = {bugReportVersions,createOverlayText,readSelection,nativeGemCatalogue,loadNativeGemCatalogue,readHighlightColors,panelOpacity,adjustPanelOpacity,tradeStats,tradeLeague,clipRect,normalizeMarkers,normalizePlanTargets,nearestPlanTarget,subtractRects,extractNodePowerPixels,normalizeAscendancyGuide,listenForReleases,listenForTreeDrags,listenForPanEdges};
  }

  // This script is installed at document-start, including before app
  // hydration. Refuse other origins and subframes before accessing them.
  if (typeof window === 'undefined' || window.location.origin !== ORIGIN ||
      window.top !== window || window.__overexile) return;

  const win = window;
  const doc = win.document;
  const releaseCapture = win.__overexileReleaseCapture === true;
  const heartbeatMs = 1000;
  let selectedGame = ['poe1','poe2'].includes(win.__overexileGame)?win.__overexileGame:routeGame(win.location.pathname)||'poe2';
  let poe2Home = win.__overexilePlannerUrl===ORIGIN+'/poe2/ptr'?'/poe2/ptr':'/poe2';
  let redirectingFrom=null;
  if (correctPlannerRoute()) return;
  const appVersion = typeof win.__overexileVersion==='string' && win.__overexileVersion.length<=100 &&
    /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/.test(win.__overexileVersion) ? win.__overexileVersion : '';
  // The Qt layer-shell host cannot keep Chromium's native HTML select
  // popup mapped and its inline native picker also drops option clicks.
  // Other browser hosts retain their unmodified browser controls.
  const nativeListboxes = win.__overexileNativeListboxes===true;
  const i18n=createOverlayText(win,typeof overlayLocales==='undefined'?{}:overlayLocales,()=>{
    refreshReloadButton(); refreshStatus(); schedule();
  });
  const {t,bind}=i18n;
  calculationReady = schedule;
  const guideGame = () => liveRoute() ? selectedGame : null;
  const guideTracking = typeof createGuideTracking === 'function' ?
    createGuideTracking(win, post, guideGame, realmPrefix, openSettings,
      value => sourceHash(value) + sourceHash(value,0x050c5d1f), codeSource, savedBaselineSource, i18n, parseModel) : null;
  const guideImport = typeof createMobalyticsImport === 'function' ? createMobalyticsImport(win, post, guideGame, guideTracking, i18n,
    () => doc.querySelector(BUILD_TITLE)?.textContent.trim()) : null;
  const currentCharacter = typeof createCharacterComparison === 'function' ?
    createCharacterComparison(win,guideGame,i18n,switchTrack,codeSource,{openDeviceLibrary,deviceBuildCode}) : null;
  const showMissingGems = currentCharacter && gemTracker?.panel(doc,i18n,schedule);
  const guidance = currentCharacter && typeof createGuidancePanel==='function' ?
    createGuidancePanel(win,i18n,currentCharacter,schedule,
      value=>sourceHash(value)+sourceHash(value,0x050c5d1f)) : null;
  let guidanceSteps=null;
  const CSS = `
/* Inherit the active planner palette, including live theme and light/dark
   switches. Keep the older tokens as fallbacks for cached site versions. */
html {
  --oe-panel: var(--wb-s1,var(--se-surface-solid));
  --oe-raised: var(--wb-s2,var(--se-surface-raised));
  --oe-hover: var(--wb-control-hi,var(--se-surface-hover));
  --oe-heading: var(--wb-ink-0,var(--se-ink-1));
  --oe-text: var(--wb-ink-1,var(--se-ink-2));
  --oe-muted: var(--wb-ink-2,var(--ink-muted));
  --oe-border: var(--wb-line-hi,var(--border-card));
  --oe-highlight: var(--wb-accent-ink,var(--se-accent-ink));
  --oe-selected: var(--wb-sel-bed,var(--accent-wash));
  --oe-selected-text: var(--wb-ink-0,var(--se-selected-ink));
  --oe-gain: var(--wb-gain,var(--se-positive));
  --oe-loss: var(--wb-loss,var(--se-negative));
}
[data-overexile-character-settings] { display:grid; gap:6px; margin-block:10px; }
[data-overexile-character-settings] label { display:flex; align-items:center; gap:8px; }
[data-overexile-character-settings] input { width:5em; background:var(--oe-panel,#202630); color:inherit; border:1px solid var(--oe-border,#595662); padding:2px 4px; }
[data-overexile-character-choice] { width:100%; min-width:0; padding:5px 8px; background:var(--oe-panel,#202630); color:inherit; border:1px solid var(--oe-border,#595662); border-radius:4px; font:inherit; }
[data-overexile-character-settings] a { text-decoration:underline; cursor:pointer; }
[data-overexile-character-settings][hidden], [data-overexile-character-settings] [hidden] { display:none !important; }
/* Grow the open pane by one column. Native stat rows retain their original
   width, alignment and hit areas as the character and guide values change. */
.desk-panes, [data-testid="stats-sidebar"], [data-testid="pob-sidebar"], aside.sidebar-chrome { --oe-current-column:6.5rem; }
.desk-panes:has(> .desk-side-pane[data-open] [data-overexile-current-heading]) {
  grid-template-columns:calc(var(--desk-sw) + min(var(--desk-sw),var(--oe-current-column))) var(--desk-sg) minmax(0,1fr) var(--desk-ig) var(--desk-iw);
}
.desk-side-pane[data-open]:has([data-overexile-current-heading]) > .desk-side-in { inline-size:100%; }
[data-testid="pob-sidebar"]:has([data-overexile-current-heading]) { min-inline-size:calc(308 * var(--pob-u) + var(--oe-current-column)); }
[data-testid="pob-sidebar"]:has([data-overexile-current-heading]) > :first-child > :not([data-testid="pob-stat-box"]) {
  margin-inline-end:var(--oe-current-column);
}
aside.sidebar-chrome:not([inert]):has([data-overexile-current-heading]),
aside.sidebar-chrome:not([inert]) > [data-testid="stats-sidebar-content"]:has([data-overexile-current-heading]) {
  width:min(100vw,calc(280px + var(--oe-current-column)));
}
[data-testid="stats-sidebar"]:has([data-overexile-current-heading]) :is([data-overexile-current-heading],[data-sidebar-stat-row]) {
  position:relative; margin-inline-end:var(--oe-current-column); max-inline-size:calc(100% - var(--oe-current-column));
}
[data-testid="stats-sidebar"]:has([data-overexile-current-heading]) { position:relative; isolation:isolate; }
[data-testid="stats-sidebar"]:has([data-overexile-current-heading])::after {
  content:""; position:absolute; inset-block:0; inset-inline-end:0; inline-size:var(--oe-current-column);
  z-index:1; pointer-events:none; background-color:rgb(0 0 0 / 12%);
  border-inline-start:1px solid color-mix(in srgb,var(--oe-muted,currentColor) 18%,transparent);
}
[data-overexile-current-cell] {
  position:absolute; inset-inline-start:100%; inset-block-start:50%; transform:translateY(-50%);
  box-sizing:border-box; inline-size:var(--oe-current-column); padding-inline-start:.5rem;
  display:grid; justify-items:end; pointer-events:none; white-space:nowrap;
  z-index:2; text-align:end; font:inherit; color:inherit; font-variant-numeric:tabular-nums;
}
[data-overexile-current-anchor] { position:relative; }
[data-overexile-current-cell="headline"] { inset-block-start:0; transform:none; }
[data-overexile-current-cell][tabindex] { pointer-events:auto; cursor:help; min-block-size:1lh; }
[data-overexile-current-cell][tabindex]:focus-visible { outline:1px solid var(--oe-highlight,Highlight); outline-offset:-1px; }
[data-overexile-current-tip] {
  position:fixed; z-index:2147483646; box-sizing:border-box; overflow:auto;
  max-width:calc(100vw - 16px); max-height:calc(100vh - 16px); pointer-events:auto;
  background:var(--wb-s1,var(--oe-raised,#1a202b)); color:var(--wb-ink-1,inherit);
}
[data-overexile-current-tip] [data-testid="stat-rollup-total"] { position:sticky; top:0; }
[data-overexile-current-tip] [hidden] { display:none; }
[data-overexile-current-tip-open] [data-rollup-card]:not([data-overexile-current-tip]) { display:none; }
/* The PoB skill selector sits outside the stat list's border and px-2.5 inset. */
[data-testid="pob-main-skill"] > [data-overexile-current-cell="headline"] {
  inset-inline-start:calc(100% - 2.5 * var(--spacing,.25rem) - 1px);
}
[data-overexile-current-anchor]:not([data-overexile-current-heading]) > [data-overexile-current-cell="headline"] { display:none; }
/* Solved Exile places its DPS calculation indicator at flex order 1. */
[data-overexile-current-toggle] { pointer-events:auto; margin-inline-start:auto; order:2; }
[data-overexile-current-anchor] > [data-overexile-current-toggle] { position:absolute; inset-block-start:0; inset-inline-end:0; z-index:2; }
[data-overexile-current-anchor]:has(> [data-overexile-current-toggle]) { padding-inline-end:28px; }
/* Use the site's button class when available. These defaults also work in
   layouts without the desktop toolbar. */
:where([data-overexile-current-toggle]) {
  display:inline-grid; place-items:center; flex:none; width:28px; height:28px; padding:0;
  border:1px solid transparent; border-radius:var(--wb-r,var(--radius-sm,2px)); background:transparent;
  color:var(--wb-ink-2,var(--oe-muted,currentColor)); cursor:pointer;
}
:where([data-overexile-current-toggle][aria-pressed="true"]) { color:var(--wb-ink-1,inherit); }
:where([data-overexile-current-toggle]:hover) { background:var(--wb-s2,var(--oe-raised,transparent)); }
:where([data-overexile-current-toggle]:focus-visible) { outline:2px solid var(--wb-accent,var(--oe-highlight,Highlight)); outline-offset:-1px; }
[data-overexile-current-cell] small { font:inherit; color:var(--oe-muted,inherit); }
[data-overexile-current-cell] > span { max-inline-size:100%; overflow:hidden; text-overflow:ellipsis; }
[data-overexile-current-cell][data-sign="positive"] > span { color:var(--color-positive,var(--oe-gain,#67ce86)); }
[data-overexile-current-cell][data-sign="negative"] > span { color:var(--color-negative,var(--oe-loss,#fb707a)); }
[data-overexile-track-guide]:not([data-oe-kit]) {
  flex: none; align-self: center; white-space: nowrap; padding: 3px 7px; border-radius: 4px;
  border: 1px solid var(--oe-border,#595662); background: transparent; color: inherit;
  font: inherit; font-size: 12px; cursor: pointer;
}
[data-overexile-track-guide][data-guide-update] { color: var(--oe-highlight,#e8c477); border-color: currentColor; }
[data-overexile-guide-settings] { display: grid; gap: 6px; margin-block: 10px; }
[data-overexile-guide-settings] label { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
[data-overexile-guide-settings] input { background: var(--oe-panel,#24252a); color: inherit;
  border: 1px solid var(--oe-border,#595662); padding: 3px 6px; font: inherit; }
[data-overexile-guide-settings] input[type=number] { width: 6em; }
[data-overexile-guide-settings] input[type=url] { flex: 1 1 16em; min-width: 0; }
[data-overexile-guide-settings] div { display: flex; gap: 6px; flex-wrap: wrap; }
[data-overexile-guide-settings] [hidden] { display: none !important; }
[data-overexile-guide-settings] [role=alert] { color: var(--oe-loss,#e58c83); }
[data-overexile-guide-changes] {
  max-height: 16em; overflow: auto; padding: 8px 10px; overflow-wrap: anywhere;
  border-inline-start: 2px solid var(--wb-accent,#ba965c); background: var(--oe-panel,#24252a);
}
[data-overexile-guide-changes] :is(ul,p) { margin: 4px 0 8px; }
[data-overexile-guide-changes] ul { padding-inline-start: 1.2em; }
[data-overexile-guide-changes] li + li { margin-top: 3px; }
[data-overexile-guide] {
  margin: 6px 0; padding: 10px 14px; border: 1px solid var(--oe-border,#494653);
  border-radius: 6px; color: var(--oe-text,inherit); font: inherit;
}
[data-overexile-guide] summary { cursor: pointer; font-weight: 600; }
[data-testid="import-source-tabs"]:has(> [data-overexile-guide-tab]) {
  display:grid !important; grid-template-columns:repeat(4,minmax(0,1fr)) !important;
}
[data-testid="import-source-tabs"]:has(> [data-overexile-guide-tab]) > button {
  min-width:0; height:auto; min-height:36px; white-space:normal; padding-inline:5px;
}
[data-overexile-guide-tab] img {flex:none;width:20px;height:20px;}
[data-overexile-guide][data-tabbed]:not([open]),
[data-overexile-guide][data-tabbed] summary,
[data-overexile-guide][data-tabbed][open] + div:not([data-overexile-guide-notice]) {display:none !important;}
@media (max-width:740px) {
  [data-testid="import-source-tabs"]:has(> [data-overexile-guide-tab]) {
    grid-template-columns:repeat(2,minmax(0,1fr)) !important;
  }
}
[data-overexile-guide] label, [data-overexile-guide] strong { display: block; margin: 8px 0 4px; }
[data-overexile-guide] div:has(> input), [data-overexile-guide] div:has(> select) {
  display: flex; flex-wrap: wrap; align-items: center; gap: 8px;
}
[data-overexile-guide] :is(input,select,button) {
  min-width: 0; padding: 5px 9px; border: 1px solid var(--oe-border,#595662); border-radius: 4px;
  background: var(--oe-panel,#24252a); color: inherit; font: inherit;
}
[data-overexile-guide] :is(input,select) { flex: 1 1 14em; }
[data-overexile-guide] button { cursor: pointer; }
[data-overexile-guide] button:disabled { opacity: .55; }
[data-overexile-guide-field] { display: flex; align-items: center; gap: 7px; margin: 8px 0 4px; }
[data-overexile-guide-field] label { margin: 0; }
[data-overexile-guide] [data-overexile-guide-help] {
  width: 24px; height: 24px; padding: 0; line-height: 1; font-weight: 600;
}
#overexile-guide-sources {
  max-height: 12em; margin: 0 0 8px; padding: 6px 10px; overflow: auto;
  border-inline-start: 2px solid var(--oe-border,#595662);
}
#overexile-guide-sources strong { margin: 0 0 6px; }
#overexile-guide-sources dl {
  display: grid; grid-template-columns: auto minmax(0,1fr); gap: 4px 10px; margin: 0;
}
#overexile-guide-sources dt { font-weight: 600; }
#overexile-guide-sources dd { margin: 0; }
[data-overexile-guide] :focus-visible { outline: 2px solid currentColor; outline-offset: 1px; }
[data-overexile-guide] [hidden], #overexile-guide-status:empty { display: none; }
#overexile-guide-status { margin: 7px 0 0; }
#overexile-guide-status[role=alert] { color: var(--oe-loss,#f5a59b); }
[data-overexile-guide-notice] {
  display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-block: 8px;
  padding: 9px 12px; background: var(--oe-panel,#24252a); color: var(--oe-text,#f3eee8);
  border: 1px solid var(--oe-border,#595662); border-inline-start: 3px solid var(--wb-accent,#ba965c);
}
[data-overexile-guide-notice]:has([role=alert]) { border-inline-start-color: var(--oe-loss,#da8378); }
[data-overexile-guide-notice] p { margin: 0; overflow-wrap: anywhere; }
[data-overexile-guide-notice] button {
  padding: 3px 8px; border: 1px solid var(--oe-border,#595662); border-radius: 3px;
  background: transparent; color: inherit; font: inherit; cursor: pointer;
}
body > [data-overexile-guide-notice] {
  position: fixed; z-index: 325; inset-block-start: var(--oe-notice-top,12px); inset-inline-end: 12px; margin: 0;
  max-width: min(28rem, calc(100vw - 24px)); box-sizing: border-box;
}
/* Guide updates drive the import controls while the status is visible.
   Keep their layout measurable and leave the unsaved-changes dialog usable. */
body:has(> [data-overexile-guide-progress]) [data-testid="observatory"],
body:has(> [data-overexile-guide-progress]) [data-testid="observatory"] :not([data-testid="unsaved-changes-gate"], [data-testid="unsaved-changes-gate"] *) {
  visibility: hidden !important; pointer-events: none !important;
}
/* The planner now nests its confirmation inside the hidden import window. */
body:has(> [data-overexile-guide-progress]) [data-testid="observatory"] [data-testid="unsaved-changes-gate"] {
  visibility: visible !important; pointer-events: auto !important;
}
/* My builds uses layer 210. Solved Exile gives focus and input to the
   highest modal, so its nested Live/PTR choice must sit one layer higher. */
body:has([data-testid="observatory"]) > [data-modal-action-host]:has(button[data-testid="ptr-choice-open-live"]) {
  z-index: 211 !important;
}
[data-overexile-build-error] {
  padding: 8px 12px; margin: 0 0 6px; border-inline-start: 2px solid var(--oe-loss,#da8378);
  background: var(--oe-panel,#24252a); color: var(--oe-text,inherit);
}
[data-overexile-build-error] p, [data-overexile-build-wait] p { margin: 0 0 5px; }
[data-overexile-build-wait] { text-align: center; }
[data-overexile-build-error] button, [data-overexile-build-wait] button {
  padding: 3px 8px; margin-inline-end: 6px; border: 1px solid var(--oe-border,#595662);
  border-radius: 3px; color: inherit; font: inherit; cursor: pointer;
}
/* Suppress only the embedded page shell's entrance, not site dialogs,
   tooltips, or other functional animations. */
body > .animate-shell-in, [data-build-root].animate-shell-in {
  animation: none !important; transform: none !important;
}
[data-overexile-game-lock][aria-disabled="true"] {
  opacity: .45 !important; cursor: not-allowed !important;
}
/* Keep holiday effects in Planner. The site mounts snowfall outside its
   shell, where it would otherwise paint over the game and guide cutouts. */
html[data-overexile-mode]:not([data-overexile-mode="planner"]) [data-testid="holiday-snowfall"] {
  display: none !important;
}
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]),
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) body,
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) [data-build-root],
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) [data-overexile-tree-backdrop] {
  background: transparent !important;
}
/* The Workstation tab strip normally shares its background with the
   group. Keep its labels readable after clearing the tree underneath. */
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"])
  [data-overexile-tree-backdrop] > [data-ws-strip] {
  background: var(--oe-panel);
}
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"])
  body > [role="presentation"][data-modal-inert-exempt]:has(+ [data-ss-popover][data-modal-inert-exempt] [role="listbox"]) {
  background: transparent !important; backdrop-filter: none !important;
}
/* Fit the Classic footer to its own house card when the game is visible.
   A provider slot or additional footer content keeps its site's geometry. */
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) .desk-foot >
  [data-testid="ad-slot-bottom-banner"][data-ad-phase="sponsorship"][data-ad-provider="none"]:has(
    > [data-testid="ad-sponsorship-card-banner"][data-house-card]:only-child) {
  width: fit-content !important; max-width: 100% !important;
  height: auto !important; min-height: 0 !important; padding: 0 !important;
  margin: auto auto 0 !important;
}
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) #tabpanel-tree {
  visibility: hidden !important; pointer-events: none !important;
}
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) #tabpanel-tree canvas[data-tree-stage="passive"] {
  visibility: hidden !important; pointer-events: none !important;
}
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) #tabpanel-tree :is([data-tree-hud-band],${POB_BAR}) {
  visibility: visible !important;
}
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) #tabpanel-tree ${POB_BAR} { pointer-events: auto !important; }
/* In PoE2 the collapsed inspector exposes the game's upper-right controls.
   Keep the site's Search and Node power tools clear of those controls.
   Relative positioning preserves their normal flex size and hit testing. */
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) .desk-shell:not([data-insp="true"])
  #tabpanel-tree [data-overexile-tools-inset] {
  position: relative !important; left: calc(0px - var(--oe-tools-inset)) !important;
}
/* Inactive desk tabs stay mounted to retain their editing state. Never
   expose a parked tab's transition/backing texture through native crops. */
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) main.desk-work > [id^="tabpanel-"]:not(#tabpanel-tree),
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) main.desk-work > [data-se-tab-region] > [id^="tabpanel-"]:not(#tabpanel-tree),
html:is([data-overexile-mode="game"],[data-overexile-mode="planning"]) main.desk-work .se-tab-parked {
  visibility: hidden !important; opacity: 0 !important; pointer-events: none !important;
}
[data-overexile-markers] {
  opacity: var(--oe-projection-opacity,1) !important;
  position: fixed !important; inset: 0 !important; width: 100vw !important; height: 100vh !important;
  margin: 0 !important; padding: 0 !important; border: 0 !important;
  background: transparent !important; pointer-events: none !important; z-index: -4 !important;
}
html:not(:is([data-overexile-mode="game"],[data-overexile-mode="planning"])) [data-overexile-markers] { display: none !important; }
/* The planner renders its own card, including guide notes and calculated stats.
   Its opaque backing covers the native tooltip and never takes mouse input. */
html[data-overexile-mode="game"] ${TREE_NODE_TIP} { visibility: hidden !important; }
html[data-overexile-mode="game"] ${TREE_NODE_TIP}[data-overexile-node-tip]:not([data-left]) {
  visibility: visible !important; pointer-events: none !important; position: fixed !important;
  box-sizing: border-box !important; background-color: var(--oe-panel, var(--panel-solid, #16171c)) !important;
  border-radius: 0 !important; opacity: 1 !important; transform: none !important;
  left: var(--oe-tip-x) !important; top: var(--oe-tip-y) !important;
  min-width: var(--oe-tip-width) !important; min-height: var(--oe-tip-height) !important;
  max-height: 100vh !important;
}
[data-overexile-plan-hit] {
  display: none !important; position: fixed !important; z-index: 5 !important;
  background: transparent !important; pointer-events: none !important;
  touch-action: none !important; user-select: none !important; cursor: crosshair !important;
}
[data-overexile-plan-piece] {
  position: absolute !important; background: transparent !important;
  pointer-events: auto !important; cursor: crosshair !important; touch-action: none !important;
}
html[data-overexile-mode="planning"] [data-overexile-plan-hit] { display: block !important; }
/* A user-selected Planning handoff briefly keeps the game's tree visible.
   Intercept its centre until the real planner is ready, without painting
   over it or claiming the shield as a visual panel. */
html[data-overexile-camera-hold] [data-overexile-plan-hit] { display: block !important; }
html[data-overexile-camera-hold] [data-overexile-plan-piece] { cursor: wait !important; }
[data-overexile-camera-progress] {
  display: none !important; position: fixed !important; z-index: 56 !important;
  bottom: 16px !important; left: 50% !important; transform: translateX(-50%) !important;
  max-width: calc(100vw - 24px) !important; box-sizing: border-box !important;
  padding: 6px 10px !important; border-radius: 4px !important;
  background: var(--oe-panel, var(--panel-solid, Canvas)) !important;
  color: var(--oe-text, var(--color-ink-secondary, CanvasText)) !important;
  border: 1px solid var(--oe-border, var(--border-subtle, ButtonText)) !important;
  font-family: inherit !important; font-size: .8rem !important; line-height: 1.35 !important; pointer-events: auto !important;
}
html[data-overexile-camera-hold] [data-overexile-camera-progress] { display: block !important; }
:is([data-overexile-mode-switch],[data-overexile-version],[data-overexile-reload],[data-overexile-report-bug]):not([data-oe-kit]), [data-overexile-restore], [data-overexile-control] button {
  box-sizing: border-box !important; margin: 0 !important; white-space: nowrap !important;
  color: var(--oe-text, var(--color-ink-secondary, ButtonText)) !important;
  background: var(--oe-panel, var(--panel-solid, ButtonFace)) !important;
  border: 1px solid var(--oe-border, var(--border-subtle, ButtonText)) !important;
  border-radius: var(--radius-sm, 4px) !important; cursor: pointer !important;
  font-family: var(--oe-font, system-ui, sans-serif) !important;
  font-size: var(--oe-font-size, 13px) !important; font-weight: 600 !important;
  line-height: var(--oe-line-height, 1.3) !important;
}
[data-overexile-mode-switch]:not([data-oe-kit]) {
  display: inline-flex !important; align-items: center !important; justify-content: center !important;
  position: fixed !important; z-index: 54 !important; flex: none !important;
  min-height: var(--oe-trigger-height, 28px) !important; height: auto !important;
  min-width: 0 !important; width: max-content !important; padding: 0 9px !important;
}
[data-overexile-mode-switch][data-overexile-anchor="toolbar"] {
  position: relative !important; inset: auto !important; z-index: 2 !important;
  flex: 0 0 auto !important; align-self: center !important;
}
[data-overexile-version-controls] {
  display: inline-flex; flex: none; align-items: center; gap: 3px;
}
[data-overexile-toolbar] {
  gap: var(--wb-sp-1,4px); padding-inline-start: var(--wb-sp-2,8px);
  border-inline-start: 1px solid var(--wb-line-hi,currentColor);
}
[data-overexile-toolbar] [data-overexile-version] { padding-inline: var(--wb-sp-2,8px); }
[data-overexile-toolbar] [data-overexile-track-guide][data-icon] > span,
[data-overexile-track-guide]:not([data-oe-kit]) > svg { display: none; }
[data-overexile-toolbar] [data-overexile-mode-switch] { padding-inline: var(--wb-sp-2,8px); justify-self: end; }
[data-overexile-toolbar="nostalgia"] { gap: 4px; }
[data-oe-kit="pob"] { height: calc(20 * var(--pob-u,1px)); display:inline-flex; align-items:center; justify-content:center; gap:4px; }
[data-oe-kit="pob"][data-icon] { width: calc(23 * var(--pob-u,1px)); }
[data-oe-kit="pob"] > svg { width: 14px; height: 14px; }
[data-testid="pob-top-band"]:has([data-overexile-toolbar]) {
  flex-wrap: wrap; row-gap: calc(4 * var(--pob-u));
}
[data-testid="pob-top-band"] [data-testid="build-file-title"]:has([data-testid="build-file-save"]) {
  /* Leave room for both the build library and the disk icon. */
  min-width: calc(204 * var(--pob-u)) !important;
}
[data-testid="pob-top-band"] [data-testid="build-file-save"] {
  display: inline-flex !important;
}
[data-oe-kit][data-overexile-update-ready] { color: var(--wb-accent-ink,Highlight); }
[data-oe-kit] > svg { flex: none; }
/* The new Classic header measures the two outside groups to decide which
   tabs fit. Stack the extra controls before it has to fold Tree into More. */
@media (max-width: 1699px) {
  [data-testid="desk-identity"], [data-testid="desk-identity"] > :has(> [data-testid="desk-build-menu-button"]) {
    min-width: 0 !important;
  }
  [data-testid="desk-identity"] > span:empty { display: none; }
  [data-testid="desk-build-menu-button"] { max-width: clamp(220px, 22vw, 310px); }
  [data-testid="desk-build-menu-button"] > :has(> [data-testid="desk-build-name"]) { min-width: 0; }
  [data-testid="desk-toolbar"]:has([data-testid="desk-build-menu-button"]) > :has(> [data-testid="desk-menu-button"]) {
    gap: 3px;
  }
}
@media (max-width: 1549px) {
  :is([data-overexile-toolbar="classic"],[data-overexile-toolbar="phone"]) {
    display:grid; grid-template-columns:auto 1fr auto auto; gap: 2px;
  }
  :is([data-overexile-toolbar="classic"],[data-overexile-toolbar="phone"]) [data-overexile-version] { grid-column: 1 / 3; }
  :is([data-overexile-toolbar="classic"],[data-overexile-toolbar="phone"]) [data-overexile-mode-switch] { grid-column: 2 / -1; }
  [data-overexile-toolbar="phone"] { border:0; padding:0; gap:1px; }
  [data-overexile-toolbar="phone"] [data-oe-kit] { height: 24px; }
}
@media (max-width: 1239px) {
  [data-testid="desk-identity"] [data-art] { --name-inset: 12px; }
  [data-testid="desk-identity"] [data-art] > [aria-hidden="true"] { display: none; }
  [data-testid="desk-build-menu-button"] { max-width: 176px; }
}
[data-overexile-reload]:not([data-oe-kit]), [data-overexile-version-controls] > [data-overexile-report-bug]:not([data-oe-kit]) {
  display: inline-grid; place-items: center; flex: none; width: 24px; height: 22px;
  padding: 0; font: 16px/1 system-ui, sans-serif !important;
}
[data-overexile-reload][data-overexile-update-ready]:not([data-oe-kit]) {
  display: inline-flex; align-items: center; justify-content: center; gap: 2px;
  width: auto; min-width: 24px; padding: 0 2px; font-size: 14px !important;
  border-color: var(--accent, var(--oe-highlight, Highlight)) !important;
}
[data-overexile-reload] > span { display: none; }
[data-overexile-reload][data-overexile-update-ready] > span { display: inline; }
[data-overexile-reload][data-overexile-update-ready]:not([data-oe-kit]) > span {
  font: 600 10px/1.2 var(--oe-font, system-ui, sans-serif);
}
[data-overexile-reload][data-overexile-update-compact] { position: relative; width: 24px; }
[data-overexile-reload][data-overexile-update-compact] > span { display: none; }
[data-overexile-reload][data-overexile-update-compact]::after {
  content: ''; position: absolute; right: 2px; top: 2px; width: 5px; height: 5px;
  border-radius: 50%; background: var(--accent, var(--oe-highlight, Highlight));
}
[data-overexile-version]:not([data-oe-kit]) {
  display: inline-flex; align-items: center; justify-content: center; flex: none;
  max-width: 42vw; overflow: hidden; text-overflow: ellipsis;
  min-height: 20px; padding: 1px 7px; font-size: 11px !important; line-height: 1.2 !important;
}
[data-overexile-version-space] {
  box-sizing: border-box !important; min-width: 0 !important;
  width: calc(100% - var(--oe-version-room)) !important;
}
[data-overexile-version-controls]:has(> [data-overexile-version="collapsed-strip"]) { position: fixed; z-index: 3; }
/* Extend the site's own two-row desk toolbar layout only when adding
   our button leaves insufficient space for its real side controls. */
.desk-shell:has(> ${DESK_HEADER}[data-overexile-toolbar-wrap="true"]) {
  --desk-tb-h: 86px !important;
}
${DESK_HEADER}[data-overexile-toolbar-wrap="true"] {
  flex-wrap: wrap !important; height: auto !important; transition: none !important;
  padding: 9px 8px 8px !important; gap: 6px 12px !important;
}
${DESK_HEADER}[data-overexile-toolbar-wrap="true"] > nav.desk-seg {
  order: 1 !important; flex: 1 0 100% !important; justify-content: center !important;
  background: transparent !important; border-color: transparent !important;
}
:is([data-overexile-version],[data-overexile-reload],[data-overexile-report-bug]):not([data-oe-kit]):hover, [data-overexile-control] button:hover {
  background: var(--bg-hover, var(--oe-raised, ButtonFace)) !important;
}
[data-overexile-control] button[aria-pressed="true"] {
  background: var(--oe-selected, var(--bg-hover, ButtonFace)) !important;
  border-color: var(--accent, var(--oe-highlight, Highlight)) !important;
  color: var(--oe-selected-text, var(--color-ink, ButtonText)) !important;
}
:is([data-overexile-version],[data-overexile-reload],[data-overexile-report-bug]):focus-visible, [data-overexile-control] button:focus-visible,
[data-overexile-restore]:focus-visible {
  outline: 2px solid var(--accent, Highlight) !important; outline-offset: 2px !important;
}
/* Game tree is a mode switch. Keep its sliding thumb distinct from the
   planner's square option checkboxes, including in reduced-motion mode. */
[data-overexile-mode-switch]:not([data-oe-kit]) {
  gap: 8px !important; padding: 0 4px !important; background: transparent !important;
  border: 0 !important; box-shadow: none !important;
}
:is([data-overexile-control] button[role="switch"],[data-passive-scope]) .se-switch-glyph {
  flex: none; display: inline-flex; box-sizing: border-box; align-items: center; justify-content: center;
  width: 18px; height: 18px; border-radius: var(--wb-r-inner, 2px);
  background: var(--wb-well, #08090c); color: var(--wb-on-accent, #061221);
  box-shadow: var(--wb-sink, 0 0 transparent), inset 0 0 0 1px var(--wb-outline, #384054);
}
:is([data-overexile-control] button[role="switch"],[data-passive-scope]) .se-switch-glyph > svg {
  width: 100%; height: 100%; display: block; fill: none; stroke: currentColor; stroke-width: 1.75;
  stroke-linecap: square; opacity: 0;
}
:is([data-overexile-control] button[role="switch"],[data-passive-scope])[aria-checked="true"] .se-switch-glyph {
  background: var(--wb-accent, #7cb8f6); box-shadow: var(--wb-lift, none);
}
:is([data-overexile-control] button[role="switch"],[data-passive-scope])[aria-checked="true"] .se-switch-glyph > svg {
  opacity: 1;
}
[data-overexile-mode-switch]:focus-visible { outline: none !important; }
[data-overexile-mode-track] {
  box-sizing: border-box; display: inline-flex; align-items: center; flex: none;
  width: 32px; height: 18px; padding: 3px; border-radius: 99px;
  background: var(--wb-well,#242a34); box-shadow: inset 0 0 0 1px var(--wb-outline,#747985);
}
[data-overexile-mode-track] > span {
  display: block; width: 12px; height: 12px; border-radius: 50%;
  background: var(--wb-ink-1,#eef0f5);
}
[data-overexile-mode-switch][aria-checked="true"] [data-overexile-mode-track] {
  background: var(--wb-accent,#7cb8f6); box-shadow: var(--wb-lift,none);
}
[data-overexile-mode-switch][aria-checked="true"] [data-overexile-mode-track] > span {
  background: var(--wb-on-accent,#061221); transform: translateX(14px);
}
[data-overexile-mode-switch]:focus-visible [data-overexile-mode-track] {
  outline: 2px solid var(--wb-accent, Highlight); outline-offset: 2px;
}
@media (prefers-reduced-motion: no-preference) {
  html:not(.se-low-perf) [data-overexile-mode-track] > span { transition: transform 140ms ease; }
  html:not(.se-low-perf) :is([data-overexile-control] button[role="switch"],[data-passive-scope]) .se-switch-glyph {
    transition: background-color var(--se-dur-hover, 140ms), box-shadow var(--se-dur-hover, 140ms);
  }
}
[data-overexile-mode-switch]:disabled { opacity: .45; cursor: default !important; }
[data-overexile-settings-active] > [data-testid^="settings-section-"],
[data-overexile-control][hidden] { display: none !important; }
[data-overexile-control] {
  display: flex; flex-direction: column; box-sizing: border-box; gap: 12px;
  width: 100%; min-width: 0; overflow-wrap: anywhere;
  color: var(--color-ink, var(--oe-text, CanvasText));
  font: 13px/1.4 var(--oe-font, system-ui, sans-serif);
}
[data-overexile-control] :is(h3,h4) {
  margin: 0; padding: 8px 12px; font: inherit; font-size: 12px;
  font-weight: 600; letter-spacing: .05em; text-transform: uppercase;
  color: var(--ink, var(--oe-heading, inherit));
  background: var(--oe-raised, var(--bg-hover, transparent));
  border-block: 1px solid var(--oe-border, var(--border-subtle, CanvasText));
}
[data-overexile-status]:empty { display: none !important; }
[data-overexile-actions] { display: flex; gap: 6px; flex-wrap: wrap; }
[data-overexile-node-tooltips] { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(190px,100%),1fr)); gap: 6px 12px; }
[data-overexile-control] button[role="switch"]:not([hidden]) { display: flex; align-items: center; gap: 8px; text-align: start; white-space: normal !important; }
/* Keep Copy and Trade together. PoE1 also fits Price check in this row. */
[data-testid="inspector-item"] :has(> [data-overexile-item-trade]) > button {
  padding-inline: 3px; gap: 2px;
}
[data-testid="inspector-item"] :has(> [data-overexile-item-trade]):has(> [data-testid="inspector-item-price"]) {
  column-gap: 2px;
}
button[data-overexile-item-trade] { width: auto !important; min-width: 3em; padding-inline: 4px !important; }
[data-overexile-trade-error]:not([hidden]) { flex-basis: 100%; color: var(--oe-text,currentColor); }
[data-overexile-control] details:has(> [data-overexile-opacity]) > summary { cursor: pointer; font-weight: 600; }
[data-overexile-opacity] { margin-block: 8px; display: grid; grid-template-columns: repeat(auto-fit,minmax(min(240px,100%),1fr)); gap: 8px 20px; }
[data-overexile-opacity] label { display: grid; grid-template-columns: minmax(6em,1fr) minmax(55px,1fr) 4ch; gap: 6px; align-items: center; }
[data-overexile-opacity] input { width: 100%; min-width: 0; }
[data-overexile-opacity] output { text-align: end; font-variant-numeric: tabular-nums; }
/* At zero, hidden controls also drop out of game-mode hit regions. Partial
   opacity belongs to the final page or native surface, including its backing. */
${Object.entries(PANEL_SURFACES).filter(([key])=>key!=='left' && key!=='right').map(([key,selector])=>'html[data-oe-zero-'+key+'] :is('+selector+')').join(',\n')} { opacity: 0 !important; }
html[data-oe-panel-mask], html[data-oe-panel-mask] body { background: transparent !important; }
html[data-oe-panel-mask] body { mask: var(--oe-panel-mask) !important; }
[data-overexile-colors] { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(200px,100%),1fr)); gap: 10px 18px; }
[data-overexile-color-row] { display: grid; grid-template-columns: minmax(0,1fr) auto 78px; align-items: center; gap: 5px; }
[data-overexile-color-row] input[type=text] {
  box-sizing: border-box; width: 100%; min-width: 0; font: 12px/1.5 monospace; padding: 3px 5px;
  border: 1px solid var(--oe-border,GrayText); border-radius: 3px;
  background: var(--oe-raised,Field); color: var(--oe-text,FieldText);
}
[data-overexile-color-row] input[aria-invalid="true"] { outline: 2px solid var(--oe-loss,#c95151); }
[data-overexile-control] button[data-overexile-swatch] {
  box-sizing: border-box; width: 26px; height: 24px; padding: 3px !important;
}
[data-overexile-swatch] span { display: block; width: 100%; height: 100%; border-radius: 2px; }
[data-overexile-rgb] { grid-column: 1 / -1; padding: 6px 0; }
[data-overexile-rgb] label { display: flex; align-items: center; gap: 6px; font-size: 12px; }
[data-overexile-rgb] label span { width: 42px; }
[data-overexile-rgb] input { flex: 1; min-width: 0; }
[data-overexile-control] button:disabled { opacity: .55; cursor: default !important; }
[data-overexile-wheel] {
  position:fixed !important; z-index:10000; display:grid; grid-auto-columns:minmax(0,1fr);
  gap:6px 10px; padding:8px; box-sizing:border-box; pointer-events:none !important;
  background:var(--oe-raised,#171a21); border:1px solid var(--oe-border,#434954);
  color:var(--oe-text,#d7dbe3); font-family:inherit; font-size:.8rem; line-height:1.3;
  opacity:var(--oe-projection-opacity,1);
}
[data-overexile-wheel] section {grid-row:1;min-width:0;overflow-wrap:anywhere;}
[data-overexile-wheel] strong {display:block;font-size:11px;}
[data-overexile-wheel] svg {display:block;width:100%;height:78px;}
[role="tablist"]:has(> [data-overexile-guidance-tab]) {
  display:grid !important;grid-template-columns:repeat(4,minmax(0,1fr)) !important;
}
[role="tablist"]:has(> [data-overexile-guidance-tab]) > button {
  min-width:0; padding-inline:3px !important;overflow:hidden;text-overflow:ellipsis;
}
aside:has([data-overexile-guidance-tab][aria-selected="true"]) > .desk-rp-body {display:none !important;}
[data-overexile-guidance] {
  flex:1 1 0%;min-height:0;min-width:0;box-sizing:border-box;display:flex;flex-direction:column;
  gap:9px;overflow:auto;overscroll-behavior:contain;padding:12px;
  color:var(--oe-heading,#eef2f8);background:var(--oe-raised,#151b26);
  font:13px/1.4 var(--oe-font,system-ui);overflow-wrap:anywhere;
}
[data-overexile-guidance-fullscreen] {
  box-sizing:border-box;width:min(1160px,96vw);height:min(90vh,920px);padding:0;
  background:var(--oe-raised,#151b26);border:1px solid var(--oe-border,#404958);
  margin:auto;border-radius:6px;box-shadow:0 12px 32px #0006;
}
[data-overexile-guidance-fullscreen]::backdrop {background:#03060bb3;}
[data-overexile-guidance-fullscreen] [data-overexile-guidance] {height:100%;padding:18px;gap:12px;font-size:14px;}
[data-guidance-fullscreen] svg {display:block;width:15px;height:15px;}
[data-overexile-guidance-fullscreen] [data-guidance-fullscreen] {display:none !important;}
[data-overexile-guidance-fullscreen] .oe-upgrade-actions {display:flex;align-items:center;}
[data-overexile-guidance-fullscreen] .oe-upgrade-actions button {font-size:14px;padding:6px 12px;}
[data-overexile-guidance] :is(p,small) {font-size:12px;color:var(--oe-text,#acb8cb);margin:0;}
[data-overexile-guidance] button {
  cursor:pointer;font:inherit;line-height:1.35;padding:4px 8px;background:transparent;color:inherit;
  border:1px solid var(--oe-border,#39455a);border-radius:3px;
}
[data-overexile-guidance] button:hover {background:#80aff329;}
[data-overexile-guidance] button:disabled {opacity:.55;cursor:default;}
[data-overexile-guidance] button[aria-pressed="true"] {color:var(--wb-on-accent,#091629);background:var(--wb-accent,#80baf6);border-color:var(--wb-accent,#80baf6);}
.oe-guidance-heading,.oe-guidance-modes,.oe-upgrade,.oe-upgrade-stats {display:flex;gap:6px;align-items:center;}
.oe-guidance-heading > :first-child,.oe-guidance-modes button,.oe-upgrade > :first-child {flex:1;min-width:0;}
#oe-guidance-title {font-size:16px;}
.oe-guidance-context {display:grid;gap:2px;}
.oe-guidance-modes button {font-weight:600;}
.oe-guidance-list {min-height:70px;overflow-y:auto;overscroll-behavior:contain;}
.oe-guidance-list summary {padding:9px 3px;cursor:pointer;}
.oe-upgrade {border-top:1px solid var(--oe-border,#343b47);padding:9px;}
.oe-upgrade strong {display:block;margin:2px 0;font-size:14px;}
.oe-upgrade-stats {flex-wrap:wrap;gap:3px 12px;font-variant-numeric:tabular-nums;}
.oe-upgrade-actions {display:grid;gap:3px;text-align:center;}
.oe-upgrade-actions button {font-size:12px;}
.oe-next {border-left:3px solid var(--wb-accent,#75baff);background:var(--oe-selected,#75baff15);}
.oe-gain {color:var(--oe-gain,#49cfaa);}
.oe-loss {color:var(--oe-loss,#ff8282);}
[data-overexile-passives] {
  position:fixed !important; z-index:9998; pointer-events:none !important;
  display:grid; grid-template-columns:minmax(0,1fr) auto; width:max-content;
  box-sizing:border-box; padding:3px; border:1px solid var(--oe-border,#434954);
  border-radius:4px; background:var(--oe-raised,#171a21);
  color:var(--oe-text,#d7dbe3); font:inherit; font-size:13px; line-height:1.4;
}
[data-overexile-passives] button {
  pointer-events:auto; padding:4px 8px; border:0; border-radius:3px; background:none;
  text-align:left; color:inherit; cursor:pointer; font:inherit; overflow-wrap:anywhere;
}
[data-overexile-passives] button:hover,[data-overexile-passives] button:focus-visible,
[data-overexile-passives] button[aria-pressed=true] {background:var(--oe-hover,#303746);}
[data-overexile-passives] [role=group] {display:flex;flex-wrap:wrap;gap:2px;}
[data-overexile-passives] [data-passive-priority] {font-weight:600;font-size:12px;text-align:center;flex:auto;}
[data-overexile-passives] [aria-pressed=true] {color:var(--oe-highlight,#8bc3ff);box-shadow:inset 0 -2px currentColor;}
[data-overexile-passives] [data-passive-clear] {align-self:start;}
[data-overexile-passives] [data-passive-scope] {
  grid-column:1/-1; display:flex; align-items:center; justify-content:center;
  gap:8px; padding:4px; font-size:12px; text-align:center;
}
[data-passive-scope] > span:not(.se-switch-glyph) {flex:1;min-width:0;}
[data-passive-scope][aria-checked=false] > span:first-child,
[data-passive-scope][aria-checked=true] > span:last-child {color:var(--oe-highlight,#8bc3ff);font-weight:600;}
[data-overexile-passives] output {
  grid-column:1/-1; margin-top:3px; padding:5px 8px; overflow-wrap:anywhere;
  border-top:1px solid var(--oe-border,#434954);
}
[data-overexile-passives] output strong {display:block;font-weight:600;}
[data-overexile-passives] output strong::before {content:'◇';color:var(--oe-highlight,#ffd36c);margin-right:6px;}
[data-overexile-passives] output span {float:right;margin-left:8px;color:var(--oe-highlight,#ffd36c);font-size:12px;}
[data-overexile-passives] output small {display:block;font-size:12px;}
[data-overexile-older-loadout] {display:none !important;}
[data-overexile-select-menu] {
  position: fixed !important; z-index: 2147483000 !important;
  display: flex !important; flex-direction: column !important;
  box-sizing: border-box !important; width: max-content !important;
  max-width: calc(100vw - 8px) !important; overflow: auto !important;
  padding: 3px !important; margin: 0 !important;
  background: var(--oe-panel, var(--panel-solid, Canvas)) !important;
  color: var(--color-ink, var(--oe-text, CanvasText)) !important;
  border: 1px solid var(--oe-border, var(--border-subtle, ButtonText)) !important;
  border-radius: var(--radius-sm, 4px) !important;
  pointer-events: auto !important; visibility: visible !important;
}
[data-overexile-select-menu] > button {
  display: block !important; flex: none !important; width: 100% !important;
  box-sizing: border-box !important; min-height: 24px !important;
  margin: 0 !important; padding: 4px 8px !important; border: 0 !important;
  border-radius: 2px !important; color: inherit !important; font: inherit !important;
  background: transparent !important; text-align: left !important;
  overflow: hidden !important; text-overflow: ellipsis !important; white-space: nowrap !important;
  cursor: pointer !important;
}
[data-overexile-select-menu] > button[aria-selected="true"] {
  background: var(--oe-selected, var(--bg-hover, Highlight)) !important;
  color: var(--oe-selected-text, var(--color-ink, HighlightText)) !important;
}
[data-overexile-select-menu] > button:focus, [data-overexile-select-menu] > button:hover:not(:disabled) {
  outline: 1px solid var(--accent, Highlight) !important; outline-offset: -1px !important;
  background: var(--bg-hover, var(--oe-raised, ButtonFace)) !important;
}
[data-overexile-select-menu] > button:disabled { opacity: .45 !important; cursor: not-allowed !important; }
[data-overexile-select-group] { padding: 4px 8px !important; font-weight: 600 !important; }
[data-overexile-control] strong { display: block !important; flex-basis: 100% !important; font-size: 13px !important; font-weight: 600 !important; }
[data-overexile-control] button {
  padding: 4px 7px !important; font-size: 12px !important; line-height: 1.35 !important;
}
[data-overexile-status] { display: block !important; flex-basis: 100% !important; max-width: 100% !important;
  font-size: 11px !important; color: var(--oe-muted, var(--se-ink-3, CanvasText)) !important;
  overflow-wrap: anywhere !important; border-top: 1px solid var(--border-subtle, transparent) !important;
  padding-top: 6px !important;
}
/* Collapse is a visual/pointer change, not navigation. Keep the real
   site's DOM and layout mounted (including dialogs and unsaved edits). */
html[data-overexile-mode="collapsed"],
html[data-overexile-mode="collapsed"] body { background: transparent !important; }
html[data-overexile-mode="collapsed"] body > :not([data-overexile-restore]) {
  opacity: 0 !important; visibility: hidden !important; pointer-events: none !important;
}
html[data-overexile-mode="collapsed"] body > :not([data-overexile-restore]) * {
  visibility: hidden !important; pointer-events: none !important;
}
html[data-overexile-mode="collapsed"] dialog::backdrop,
html[data-overexile-mode="collapsed"] [popover]::backdrop {
  background: transparent !important; visibility: hidden !important; pointer-events: none !important;
}
[data-overexile-restore] {
  display: none !important; position: fixed !important; left: 8px !important; top: 8px !important;
  z-index: 10000 !important; padding: 6px 10px !important;
  visibility: visible !important; pointer-events: auto !important; cursor: pointer !important;
}
html[data-overexile-mode="collapsed"] [data-overexile-restore] { display: block !important; }
html[data-overexile-mode="guide"], html[data-overexile-mode="guide"] body {
  background: transparent !important;
}
html[data-overexile-mode="guide"] {
  clip-path: var(--oe-game-clip, none) !important;
}
html[data-overexile-mode="guide"] body { background: var(--oe-guide-background, none) transparent !important; }
html[data-overexile-mode="guide"] :is(:modal, :popover-open) {
  clip-path: var(--oe-portal-clip, none) !important;
}
html[data-overexile-mode="guide"] body :not([data-overexile-guide-part], [data-overexile-guide-part] *,
    [data-overexile-guide-toggle], [data-overexile-guide-toggle] *, [data-overexile-guide-frame]) {
  visibility: hidden !important; pointer-events: none !important;
}
[data-overexile-guide-frame] { display: none !important; }
html[data-overexile-mode="guide"] [data-overexile-guide-frame]:not([hidden]) {
  display: block !important; position: fixed; z-index: -1; box-sizing: border-box;
  pointer-events: none !important; border: 1px solid var(--oe-border, #b0a07b); border-radius: 0;
  background: var(--oe-panel, var(--panel-solid, #12161e)) padding-box; opacity: .55;
}
html[data-overexile-mode="guide"] :is(dialog, [popover])::backdrop {
  background: transparent !important; pointer-events: none !important;
}
html[data-overexile-mode="guide"] [data-overexile-guide-pane] {
  position: fixed !important; inset: var(--oe-guide-top) auto auto var(--oe-guide-left) !important;
  width: var(--oe-guide-width) !important; height: var(--oe-guide-height) !important;
  min-width: 0 !important; min-height: 0 !important; margin: 0 !important; overflow: auto !important;
}
/* These toolbars use a fixed height on the desktop site. Let the controls
   wrap onto a second line when the guide is narrower than a planner tab. */
[data-overexile-guide-pane] header:has([data-testid="items-view-list"], [data-testid="skills-add-group"]) {
  height: auto !important; flex-wrap: wrap; row-gap: 4px; padding-block: 3px;
}
[data-overexile-guide-pane] header div:has(> [data-testid="library-paste-item"]) {
  flex-wrap: wrap; max-width: 100%;
}
/* Keep the Items toolbar in place. Equipment and Stash share one vertical
   scrollbar even when the desktop site would give them separate columns. */
html[data-overexile-mode="guide"] body [data-overexile-guide-pane] ${ITEMS_SCROLL} {
  display: flex !important; flex-direction: column !important; justify-content: flex-start !important;
  flex: 1 1 0 !important; min-height: 0 !important; gap: 0 !important;
  overflow: hidden auto !important; overscroll-behavior: contain; scrollbar-gutter: stable;
  scrollbar-width: auto !important; visibility: visible !important; pointer-events: auto !important;
  background: transparent !important;
}
[data-overexile-guide-pane] ${ITEMS_SCROLL} > [data-items-col] {
  flex: none !important; height: auto !important; max-height: none !important; overflow: visible !important;
}
[data-overexile-guide-pane] ${ITEMS_SCROLL}::-webkit-scrollbar { width: 11px !important; }
[data-overexile-guide-pane] ${ITEMS_SCROLL}::-webkit-scrollbar-track { background: var(--oe-panel,#25272b); }
[data-overexile-guide-pane] ${ITEMS_SCROLL}::-webkit-scrollbar-thumb {
  background: var(--oe-text,#84765b); border: 2px solid var(--oe-panel,#25272b);
}
[data-overexile-guide-pane]:has([data-testid="skills-orrery"]) { container: skills-guide / inline-size; }
[data-overexile-missing-gems] {
  margin: 0 0 8px; font-size: 13px; line-height: 1.4; color: var(--oe-heading, #e7e3db);
  overflow-wrap: anywhere; white-space: normal;
}
[data-overexile-missing-gems] > summary {
  cursor: pointer; list-style: none; display: flex; align-items: center; gap: 8px;
  padding: 7px 10px; border: 1px solid var(--oe-border,#746e62); border-radius: 5px;
}
[data-overexile-missing-gems] > summary::before {
  content: ''; width: 6px; height: 6px; flex: none; border: solid currentColor; border-width: 0 1.5px 1.5px 0;
  transform: rotate(-45deg);
}
[data-overexile-missing-gems][open] > summary::before { transform: rotate(45deg); }
[data-overexile-missing-gems] > summary:hover { border-color: var(--oe-highlight,#c2aa7a); }
[data-overexile-missing-gems] > summary > span {
  margin-inline-start: auto; font-size: 12px; text-align: end; color: var(--oe-text,#ccc6bc);
}
[data-overexile-missing-gems] > div { padding: 6px 10px 8px; }
[data-overexile-missing-gems] p { margin: 2px 0; color: var(--oe-text,#ccc6bc); font-size: 12px; }
[data-overexile-missing-gems] > div > div {
  border-top: 1px solid var(--oe-border,#746e62); margin-top: 6px; padding-top: 5px;
}
[data-overexile-missing-gems] > div > div > div {
  display: flex; flex-wrap: wrap; align-items: baseline; gap: 1px 8px; padding-block: 1px;
}
[data-overexile-missing-gems] > div > div > div > span:last-child {
  margin-inline-start: auto; color: var(--oe-highlight,#e3bf82); font-size: 12px;
}
/* The planner assigns each card an inline grid column and row span. A flex
   column keeps every group in source order as the popup crosses that breakpoint. */
[data-overexile-guide-pane] :is([data-skills-cols],[data-skills-section] > :has(> [data-group-row])) {
  display: flex !important; flex-direction: column; align-items: stretch; row-gap: 12px;
}
[data-overexile-guide-pane] [data-group-row] { flex: none; }
[data-overexile-renamed-support="blue"] { --oe-support-color: var(--gem-blue, #6d86ff); }
[data-overexile-renamed-support="green"] { --oe-support-color: var(--gem-green, #45b96f); }
[data-overexile-renamed-support="red"] { --oe-support-color: var(--gem-red, #ff1f0e); }
[data-overexile-support-name] { color: var(--oe-support-color); }
[data-overexile-renamed-support] [data-gem-mark] .rotate-45 {
  transform: none; rotate: none; border-radius: 50%; background: var(--oe-support-color) !important;
}
[data-overexile-guide-pane] [data-group-row] :is([data-head-skill], [data-gem-name], [data-gem-name] > span, [data-testid^="skills-text-gem-name-"], [data-testid^="skills-group-label-"]) {
  min-width: 0 !important; max-width: 100%; white-space: normal !important; overflow-wrap: anywhere;
  text-overflow: clip !important;
}
[data-overexile-guide-pane] [data-group-row] > :has(> [data-testid^="skills-group-open-"]),
[data-overexile-guide-pane] [data-group-row] > [data-testid^="skills-text-gem-"],
[data-overexile-guide-pane] [data-group-row] button[data-row-select] {
  height: auto !important; min-height: 30px;
}
@container skills-guide (max-width: 480px) {
  [data-group-row] > :has(> [data-testid^="skills-group-open-"]) { flex-wrap: wrap; }
  [data-group-row] button[data-testid^="skills-group-open-"] { flex: 1 1 100% !important; flex-wrap: wrap; }
  [data-group-row] > [data-testid^="skills-text-gem-"] > button[data-row-select] { grid-column: 1 / -1; }
}
html[data-overexile-mode="guide"] body [data-overexile-guide-pane] :has(> [data-skills-list]) {
  overflow: hidden auto !important; scrollbar-gutter: stable; overscroll-behavior: contain;
  visibility: visible !important; pointer-events: auto !important; background: transparent !important;
}
html[data-overexile-mode="guide"] [data-testid="ws-dock"] :has([data-overexile-guide-pane]) {
  contain: none !important;
}
/* WebEngine retains the Inspector's composited controls after a detail
   closes. Remove the entire inactive paint subtree, keeping its React
   state available for the next item or gem. */
html[data-overexile-mode="guide"] ${INSPECTOR}:not(:has([data-overexile-guide-detail])) {
  display: none !important;
}
html[data-overexile-mode="guide"] [data-overexile-guide-detail] {
  position: fixed !important; inset: var(--oe-detail-top) auto auto var(--oe-detail-left) !important;
  width: var(--oe-detail-width) !important; height: auto !important; max-height: var(--oe-detail-height) !important;
  overflow: auto !important; margin: 0 !important;
}
html[data-overexile-mode="guide"] [data-overexile-guide-back] {
  position: fixed !important; top: var(--oe-detail-top) !important; left: var(--oe-detail-left) !important;
  transform: translateY(calc(-100% - 4px)) !important; z-index: 200 !important;
  border: 1px solid var(--oe-border,#746e62); padding: 4px 8px; cursor: pointer;
  background: var(--oe-panel,ButtonFace); color: var(--oe-text,ButtonText);
}
[data-overexile-guide-back]:not([data-overexile-guide-part]) { display: none !important; }
html[data-overexile-mode="guide"] [data-overexile-guide-part] {
  visibility: visible !important; pointer-events: auto !important;
}
html[data-overexile-mode="guide"] :is([data-overexile-guide-part="content"], [data-overexile-guide-part="detail"]) {
  background-color: var(--oe-panel, var(--panel-solid, #171b24));
}
html[data-overexile-mode="guide"] :is(h1, h2, [data-testid="items-stash-empty"])[data-overexile-guide-part] {
  width: fit-content !important; max-width: 100% !important; padding: 2px 6px !important;
}
html[data-overexile-mode="guide"] :is([data-overexile-guide-part="portal"], [data-overexile-guide-part="tip"]) {
  max-width: var(--oe-guide-safe-width) !important; translate: var(--oe-guide-shift, 0px) 0 !important;
}
/* The game receives clicks outside the measured menu. Paint the dropdown
   at its final coordinates as soon as its native hit area is published. */
html[data-overexile-mode="guide"] [data-overexile-guide-part="portal"]:is(${GUIDE_MENUS}) {
  animation: none !important;
}
html[data-overexile-mode="guide"] [data-overexile-guide-part="tip"],
html[data-overexile-mode="guide"] [data-overexile-guide-part="tip"] * { pointer-events: none !important; }
[data-overexile-guide-toggle] {
  display: none !important; position: fixed !important; z-index: 2147483646 !important;
  box-sizing: border-box !important; margin: 0 !important; overflow: hidden; text-overflow: ellipsis;
  border: 1px solid var(--oe-border,#a99a74) !important; border-radius: var(--wb-r,0) !important; padding: 5px 10px !important;
  color: var(--oe-text,#eee4cf) !important; background: var(--oe-panel,#1d1b1a) !important; white-space: nowrap !important;
  font-family: inherit !important; font-size: .8125rem !important; font-weight: 600 !important; line-height: 1.25 !important; cursor: pointer !important;
}
[data-overexile-guide-toggle]::before { content: '+'; margin-right: .45em; }
[data-overexile-guide-toggle][aria-expanded="true"]::before { content: '−'; }
@media (max-height: 1023px) {
  [data-overexile-inventory-guide] { padding-inline: 3px !important; font-size: clamp(10px, 1.7vh, 12px) !important; }
  [data-overexile-guide-toggle][data-overexile-inventory-guide]::before { content: none; }
  /* If the font is wide, wrap "guide" below the visible line and keep
     the entire Items or Skills label inside the native controls. */
  [data-overexile-inventory-guide]:enabled > span {
    display: block; white-space: normal; max-height: 1.25em; overflow: hidden;
  }
  [data-overexile-inventory-guide][aria-expanded="true"] { background: var(--wb-sel-bed,#403525) !important; border-color: var(--wb-accent,#f7dc9f) !important; }
}
[data-overexile-guide-toggle]:focus-visible { outline: 2px solid var(--accent,#f7dc9f) !important; outline-offset: -3px !important; }
html:is([data-overexile-mode="guide"],[data-overexile-mode="game"],[data-overexile-mode="planning"],[data-overexile-mode="planner"]) [data-overexile-guide-toggle]:not([hidden]) {
  display: block !important; visibility: visible !important; pointer-events: auto !important;
}
`;

  // Keep the internal direct-hit planning protocol for compatibility.
  // The user-facing Planning preference uses the real site ('planner').
  const transparentMode = mode => mode === 'game' || mode === 'planning';
  let preferredMode = ['planner','planning','collapsed'].includes(win.__overexileStartMode) ? win.__overexileStartMode : 'game';
  let effectiveMode = 'planner';
  let controls, modeSwitch, settingsTab, statusNode, markerCanvas, markerContext, planHitLayer, showControl, cameraProgress, style;
  let readyUpdate = null;
  let versionControls, versionButton, reloadButton, compactVersionStrip;
  let settingsRequest=null, nativeSettingsTab=null;
  let passiveTabUntil = 0;
  let nativeTreeOpening=null, handledTreeOpening=0, clickedTreeButton=null;
  let highlightColors = {...DEFAULT_HIGHLIGHT_COLORS};
  const powerContrastKey='se:tree:powerHighContrast';
  let powerHighContrast=readOptIn(powerContrastKey,'1');
  try { highlightColors = readHighlightColors(win.localStorage.getItem(HIGHLIGHT_PREF)); } catch (_) {}
  let opacity=readPanelOpacity();
  const opacityEditors=new Map();
  let toolbarFit = {header:null, width:0, overlapSince:0};
  let inspectorLayout = null;
  let allocatedToggle;
  const poe2PlannedPath = {
    key:'overexile:poe2:highlight-planned-path', attribute:'data-overexile-highlight-planned-path',
    label:'Highlight planned passives in PoE2',
    help:'Draw unallocated nodes and their paths in the Needs allocation color alongside the in-game guide.'
  };
  const omitAllocated = {
    key:'overexile:poe2:omit-allocated-passives', attribute:'data-overexile-omit-allocated',
    label:'Hide allocated passives in the PoE2 in-game guide',
    help:'Omit passives confirmed on the open game tree from OverExile.build. SolvedExile keeps the full plan.'
  };
  const poe2GuideOptions = [poe2PlannedPath, omitAllocated];
  for (const option of poe2GuideOptions) option.enabled=readOptIn(option.key);
  const nodeTooltipSwitches = new Map();
  let nodeTooltips = readNodeTooltips(selectedGame);
  let wheelCard, observedWheel=null, wheelPaint='';
  let passiveCard, passivePlanKey='', passiveTargets=[], passiveTarget=null, passiveRoute, passivePaint='';
  const passivePref='overexile:passive-priority';
  const passiveScopePref='overexile:passive-off-build';
  const passiveScopes=[false,true].map(off=>({off,options:null,
    scores:typeof passiveScoring!=='undefined'?passiveScoring.create(win,characterProfiles,schedule):null}));
  let passiveScope=passiveScopes[Number(readOptIn(passiveScopePref))],currentPassiveNodes;
  let passivePriority='both',passivePaused=false,passiveCandidates=null,passiveChoice=null;
  try {
    const pref=storage()?.getItem(passivePref);
    if (['dps','defence'].includes(pref)) passivePriority=pref;
  } catch {}
  let cardToggle, showAscendancyCard=!readOptIn(ASCENDANCY_CARD_PREF,'false');
  let ascendancyGuide=null, ascendancyGuidePlanKey='', currentAscendancyPlanKey='';
  let showAllocated = readOptIn(SHOW_ALLOCATED_PREF);
  let nativeStatus = 'Waiting for linked build…';
  let layoutNotice = '';
  let treeBackdrops=[];
  let markerData = [];
  let projectionData = null;
  let projectionGeneration = -1;
  let projectionCanvas, maskCanvas;
  let planTargets = [], planGeneration = -1, planTargetsAt = 0;
  let planPointerDown = null;
  let gameTooltip = null;
  let siteSnapshots = [];
  let siteFrameCounter = Date.now() * 1024 + Math.floor(Math.random()*1024);
  let markerBuildKey = '';
  let markerSearchActive = false;
  let lastMessage = '';
  let lastSentAt = 0;
  let lastStateKey = '';
  // Seed per document (rather than restarting at 1) so a late native
  // paint from a previous navigation cannot match by accident.
  let revision = Date.now() * 1024 + Math.floor(Math.random() * 1024);
  let scheduled = false;
  let timerStarted = false;
  let restore = null;
  let awaitingImport=!!win.__overexileImportReady;
  let savedOpen = null;
  let searchFocusRequest = null;
  let importFocusRequest = null;
  let cameraSync = null;
  let cameraSyncCounter = Date.now() * 1024 + Math.floor(Math.random()*1024);
  let cameraPointerGuard = null;
  let mainRect = null;
  let inputPanelRects = [];
  let planPiecesKey = '';
  let selectMenu = null, pendingSelect = null;
  const tradeCatalogues=new Map();
  let tradeRequest=0,tradeButton=null,tradeTimeout;
  let guideLaunchers=[], selectedGuide=null, guideContext=0, guideTree=false;
  let guideSession=null, guidePane, guideDetail, guideBack, guideFrame;
  let guidePalette;
  const guideToggles=new Map();
  let guideParts = new Set();

  function post(message) {
    try {
      if (win.location.origin !== ORIGIN || win.top !== win ||
          typeof win.ipc?.postMessage !== 'function') return false;
      const channel = win.__overexileChannel;
      // The native host verifies its private per-launch channel. Test-only
      // standalone fixtures can run with no host token.
      const serialized = JSON.stringify(typeof channel === 'string' && /^[a-f0-9]{64}$/.test(channel)
        ? {...message, channel} : message);
      if (serialized.length > MAX_MESSAGE) return false;
      win.ipc.postMessage(serialized);
      return true;
    } catch (_) {
      return false;
    }
  }

  function storage() {
    try { return win.localStorage; } catch (_) { return null; }
  }

  function readOptIn(key, value='true') {
    try { return storage()?.getItem(key)===value; } catch (_) { return false; }
  }

  function readNodeTooltips(game) {
    let saved;
    try {
      const raw=storage()?.getItem(nodeTooltipsKey(game));
      if (raw && raw.length<=256) saved=JSON.parse(raw);
    } catch (_) { /* Unavailable or invalid preferences use the defaults. */ }
    return Object.fromEntries(NODE_TOOLTIP_OPTIONS.map(([key,,defaultValue])=>
      [key,typeof saved?.[key]==='boolean'?saved[key]:defaultValue]));
  }

  async function loadNativeGemCatalogue(browser, signal) {
    const read = async (url, cache) => {
      const response = await browser.fetch(url, {cache, signal, credentials:'omit', redirect:'error'});
      const limit = 8 * 1024 * 1024;
      if (!response.ok || Number(response.headers.get('Content-Length')) > limit)
        throw new Error('Gem catalogue unavailable');
      const body = await response.text();
      if (body.length > limit) throw new Error('Gem catalogue is too large');
      return JSON.parse(body);
    };
    // Use the immutable display file already loaded by this planner when
    // possible. The public descriptor also works on a cold start.
    const resources = browser.performance?.getEntriesByType('resource') || [];
    const asset = /^\/e4\/([A-Za-z0-9_-]{1,80})\/poe2-display\.[a-f0-9]{64}\.json$/;
    let pin, url;
    for (let i = resources.length - 1; i >= 0; i--) {
      const name = resources[i].name;
      if (!name.startsWith(ORIGIN + '/e4/')) continue;
      const match = asset.exec(name.slice(ORIGIN.length));
      if (match) { pin = match[1]; url = name; break; }
    }
    if (!url) {
      const manifest = await read(ORIGIN + '/data/poe2/e4-display.json', 'no-cache');
      const path = '/e4/' + manifest.pin + '/' + manifest.filename;
      if (manifest.game !== 'poe2' || !asset.test(path) ||
          manifest.filename !== 'poe2-display.' + manifest.sha256 + '.json')
        throw new Error('Invalid PoE2 gem catalogue descriptor');
      pin = manifest.pin;
      url = ORIGIN + path;
    }
    const data = await read(url, 'force-cache');
    const catalogue = nativeGemCatalogue(data);
    if (data.pin !== pin || !catalogue.size) throw new Error('Unrecognized PoE2 gem catalogue');
    return catalogue;
  }

  const nativeGemCatalogues = new Map();
  function requestNativeGems(realm) {
    if (typeof win.fetch !== 'function') return;
    const state = nativeGemCatalogues.get(realm) || {};
    if (state.loading || state.gems || state.retryAfter > Date.now()) return;
    nativeGemCatalogues.set(realm, state);
    state.loading = true;
    const controller = new AbortController();
    const timeout = win.setTimeout(() => controller.abort(), 15000);
    loadNativeGemCatalogue(win, controller.signal).then(gems => {
      state.gems = gems;
      schedule();
    }).catch(() => { state.retryAfter = Date.now() + 60000; })
      .finally(() => { state.loading = false; win.clearTimeout(timeout); });
  }

  const supportLabels=new Map();
  function showRenamedSupports(renamed) {
    if (!renamed?.size && !supportLabels.size) return;
    const keep=new Set();
    for (const gem of renamed?.values() || []) {
      const button=doc.querySelector('button[data-picker-anchor="'+gem.group+':'+gem.slot+'"]');
      const name=button?.querySelector('[data-gem-name=""]');
      if (!name) continue;
      let label=supportLabels.get(button);
      if (!label || label.parentElement!==name) {
        label?.remove();
        label=doc.createElement('span');
        label.setAttribute('data-overexile-support-name','');
        name.appendChild(label);
        supportLabels.set(button,label);
      }
      keep.add(button);
      if (label.textContent!==gem.label) label.textContent=gem.label;
      setAttr(label,'title',t('{old} is now {name}',{old:gem.former,name:gem.label}));
      setAttr(button,'data-overexile-renamed-support',gem.color);
    }
    for (const [button,label] of supportLabels) {
      if (keep.has(button)) continue;
      label.remove();
      button.removeAttribute('data-overexile-renamed-support');
      supportLabels.delete(button);
    }
  }

  function readCurrentSelection(ui,guideView=null) {
    let tab = null;
    try { tab=win.sessionStorage; } catch (_) { /* Storage may be unavailable. */ }
    const path = win.location.pathname, realm = realmPrefix(path, selectedGame);
    const gems = nativeGemCatalogues.get(realm)?.gems;
    const build = readSelection(storage(), ui, tab, path, gems,guideView);
    if (!gems && selectedGame === 'poe2' && !ui.loading && ui.name) requestNativeGems(realm);
    return build;
  }

  function toolbarGame() {
    const current=doc.querySelector('[data-testid^="header-game-poe"][aria-current="page"], [data-testid^="pob-game-poe"][aria-current="page"]');
    return current?.dataset.testid.split('-').pop();
  }

  function pageGame() {
    return routeGame(win.location.pathname,win.location.pathname==='/'?toolbarGame():null);
  }

  function liveRoute() {
    return pageGame()===selectedGame;
  }

  function correctPlannerRoute() {
    const game=pageGame();
    if (!game || game===selectedGame) {
      redirectingFrom=null;
      if (game==='poe2' && win.location.pathname!=='/')
        poe2Home=realmPrefix(win.location.pathname,game)===PTR_PREFIX?'/poe2/ptr':'/poe2';
      return false;
    }
    // An external build or a client-side route change can reach the other
    // planner without pressing one of its game switches. Let sign-in and
    // public-build resolver pages finish until they expose a planner game.
    if (redirectingFrom!==win.location.href) {
      redirectingFrom=win.location.href;
      win.location.replace(selectedGame==='poe1'?'/poe1':poe2Home);
    }
    return true;
  }

  function setGame(game) {
    if (!['poe1','poe2'].includes(game)) return false;
    if (selectedGame!==game) {
      selectedGame=game;
      currentCharacter?.mount();
      nodeTooltips=readNodeTooltips(game);
      suspendPassiveRoute();
      nativeTreeOpening=null;handledTreeOpening=0;clickedTreeButton=null;
      win.__overexileGame=game;
      redirectingFrom=null;
      restore=null;
      savedOpen=null;
      guideImport?.mount(false);
      guideSession=null;
      guideLaunchers=[];selectedGuide=null;guideContext=0;guideTree=false;
      clearCameraSync();
    }
    schedule();
    return true;
  }

  function rawRect(element) {
    if (!element) return null;
    const rect = element.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0 ? rect : null;
  }

  function box(element, viewport) {
    const rect = rawRect(element);
    return rect && clipRect(rect, viewport);
  }

  function visibleRect(element, viewport, pointer = false, throughGuideMask = false) {
    const rect = box(element, viewport);
    if (!rect) return null;
    const computed = win.getComputedStyle(element);
    if (computed.display === 'none' || (!throughGuideMask && computed.visibility === 'hidden') ||
        computed.visibility === 'collapse' || Number(computed.opacity) === 0 ||
        (pointer && computed.pointerEvents === 'none')) return null;
    const desk = element.closest(DESK_MAIN);
    const active = desk?.getAttribute('data-desk-tab');
    // The native host deliberately hides the document element until it
    // receives a first layout. Still report that prospective layout.
    for (let parent = element; parent && parent !== doc.documentElement; parent = parent.parentElement) {
      // Descendant opacity is not effective opacity. Solved Exile keeps
      // inactive panes mounted with opacity zero (and retains open cards
      // inside them). During a tab transition they can also briefly fade.
      if (desk && desk.contains(parent) &&
          (parent.classList.contains('se-tab-parked') ||
           (active && parent.id.startsWith('tabpanel-') &&
            (parent.parentElement === desk ||
             (parent.parentElement?.hasAttribute('data-se-tab-region') &&
              parent.parentElement.parentElement === desk)) &&
            parent.id !== 'tabpanel-' + active))) return null;
      if (parent === element) continue;
      const style = win.getComputedStyle(parent);
      if (style.display === 'none' || Number(style.opacity) === 0) return null;
      // Do not reject inherited visibility/pointer-events here: the real
      // Tree HUD can explicitly override our hidden passive-tree pane.
    }
    return rect;
  }

  function visible(element, viewport, pointer = false, throughGuideMask = false) {
    return Boolean(visibleRect(element, viewport, pointer, throughGuideMask));
  }

  function readUi(viewport,layout=buildNavigation()) {
    const text = selector => boundedText(doc.querySelector(selector)?.textContent, 240);
    // Only accept node IDs if the real site explicitly exposes a semantic
    // selection or search-result attribute. Do not inspect framework internals.
    const collect = (selector,limit=MAX_NODES) => [...doc.querySelectorAll(selector)].slice(0, limit)
      .map(element => {
        const id = element.getAttribute('data-node-id') || element.getAttribute('data-passive-id');
        return /^\d+$/.test(id || '') ? Number(id) : 0;
      });
    const searchInput=doc.querySelector('#tabpanel-tree :is([data-tree-search-row],[data-tree-hud-tools-col],'+POB_BAR+') input:is([type="search"],[type="text"],:not([type]))');
    const searchQuery=boundedUtf8(searchInput?.value,MAX_SEARCH_QUERY_BYTES);
    // An empty query wins over retained/stale semantic match attributes.
    const searchIds=searchQuery?ids(collect(
      '#tabpanel-tree [data-node-id][data-search-match="true"], #tabpanel-tree [data-passive-id][data-search-match="true"]',
      MAX_SEARCH_IDS),false,MAX_SEARCH_IDS):[];
    const {main,nav,header,nostalgia}=layout;
    const sidebar=nostalgia?doc.querySelector(POB_SIDE):doc;
    const skillValue=sidebar?.querySelector('[data-testid="sidebar-selected-skill-select"]')?.getAttribute('data-value');
    const skillGroup=/^(\d{1,4}):/.exec(skillValue||'');
    // Compact mode unmounts the skill selector with the stats drawer. Use
    // the settled live calculation only if its full tree also matches.
    const compact=layout.compact && !skillGroup && win.__seModel;
    const liveSkill=compact?.loaded && compact.game===selectedGame && !compact.pending && !compact.error &&
      Number.isSafeInteger(compact.rev) && compact.replyRev===compact.rev && Array.isArray(compact.allocatedNodes) &&
      compact.skillGroups?.[compact.mainSocketGroup-1] ? compact.mainSocketGroup : undefined;
    const title=header?.querySelector(BUILD_TITLE) || doc.querySelector(BUILD_TITLE);
    const save=doc.querySelector(DESK_HEADER+' [data-testid="desk-save"]');
    const tab=layout.tab || currentSection(main,nav);
    const tree=main?.querySelector('#tabpanel-tree');
    const points=tree?.querySelector('[data-testid="tree-points-allocated"],[data-testid="tree-hud-points"] [data-tone]');
    const bandPoints=header?.querySelector('[data-testid="pob-points"]');
    const bandMatch=/^\s*(\d{1,4})\s*\/\s*\d{1,4}\s*$/.exec(bandPoints?.textContent||'');
    const pointsText=bandMatch?.[1] ?? boundedText(points?.textContent,8);
    const pointCount=/^\d{1,4}$/.test(pointsText)?Number(pointsText):undefined;
    const guideMask=doc.documentElement.getAttribute('data-overexile-mode')==='guide';
    const liveTree=bandMatch ? visible(bandPoints,viewport,false,guideMask) :
      tab==='tree' && visible(points,viewport);
    const offTree=tab && tab!=='tree';
    let parkedTree;
    // The site keeps its Tree HUD mounted behind other tabs. Only use its
    // point count together with the selected spec and the number of specs,
    // which readSelection checks against the current engine calculation.
    if (selectedGame==='poe2' && tree && !liveTree && pointCount!==undefined && (guideMask || offTree)) {
      const select=tree.querySelector('select[data-testid="tree-spec-select"]');
      const specs=select?Array.from(select.options).filter(option=>/^\d+$/.test(option.value)):[];
      const index=select?specs.indexOf(select.selectedOptions[0]):0;
      if (index>=0) parkedTree={points:pointCount,index,count:select?specs.length:1};
    }
    // Classic combines translated level and class text. Use the level field
    // when the compact header only shows the game's abbreviated readout.
    const readout=text('[data-testid="character-readout-name"]');
    const level=/^(\d{1,3})$/.exec(header?.querySelector('input[data-testid="pob-level"]')?.value||'') ||
      /(?:^|\D)(\d{1,3})(?!\d)/.exec(readout) ||
      /^(\d{1,3})$/.exec(text('#tabpanel-tree [data-testid="tree-level-value"]')) ||
      /(\d{1,3})/.exec(text('#tabpanel-tree [data-testid="tree-phone-level"]'));
    const sync=header?.querySelector('[data-testid="build-sync-state"]');
    return {
      game: toolbarGame(),
      name: boundedText(title?.textContent,240),
      draft: title?.hasAttribute('data-unnamed')===true ||
        title?.matches('[data-testid="desk-build-name"]:not([data-i18n-user])')===true,
      savedIndicator: (visible(save,viewport,false,guideMask) && save.getAttribute('data-tone')==='quiet' &&
        save.getAttribute('aria-disabled')==='true') || (!save && visible(sync,viewport,false,guideMask) &&
        ['saved','local'].includes(sync.dataset.state)),
      pointsUsed: liveTree?pointCount:undefined, parkedTree,
      level: level?Number(level[1]):undefined,
      ascendancy: text('[data-testid="character-readout-ascendancy"]') ||
        boundedText(header?.querySelector('[data-testid="pob-ascendancy"]')?.value,240) ||
        boundedText(readout.split(',')[1],100),
      loading: awaitingImport || visible(doc.querySelector('[data-testid="header-loading-bar"]'), viewport,false,guideMask),
      skillGroup: skillGroup ? Number(skillGroup[1])+1 : liveSkill,
      compactNodes: liveSkill ? compact.allocatedNodes : undefined,
      offTreeMainSkill: offTree ? /^\d{1,4}:\d{1,4}:([A-Za-z0-9_]{1,160})$/.exec(skillValue||'')?.[1] : undefined,
      skillSetTitle: tab==='skills' ? text('#tabpanel-skills [data-testid="skill-set-door"]') : '',
      searchQuery, searchIds,
      selectedIds: collect('[data-node-id][aria-selected="true"], [data-passive-id][aria-selected="true"]')
    };
  }

  function powerMode() {
    return ['dps','defence','both'].find(m=>
      doc.querySelector('[data-testid="node-power-mode-'+m+'"]')?.getAttribute('aria-pressed')==='true')||'';
  }

  function readNodePower(viewport) {
    const test=id=>doc.querySelector('[data-testid="'+id+'"]');
    // A weapon or build change can leave the last score visible until
    // the player runs it again. Never project those old scores.
    const enabled=liveRoute()&&test('node-power-toggle')?.getAttribute('aria-pressed')==='true'&&
      !visible(test('node-power-door-stale'),viewport)&&!visible(test('node-power-stale'),viewport);
    if (!enabled) return {node_power:false,node_power_loading:false,node_power_key:''};
    const loading=visible(test('node-power-door-computing'),viewport)||
      visible(test('node-power-running'),viewport)||
      (test('tree-node-power-sweeping')?.getAttribute('aria-busy')==='true'&&
        visible(test('tree-node-power-sweeping'),viewport));
    const mode=powerMode();
    const value=id=>{
      const button=test(id);
      const label=boundedText(button?.getAttribute('data-value'),80)||boundedText(button?.textContent,80);
      return boundedUtf8(label.replace(/[\u0000-\u001f]/g,' '),80);
    };
    const weaponSet=[1,2].find(set=>test('tree-alloc-mode-set-'+set)?.getAttribute('aria-pressed')==='true')||0;
    const key=JSON.stringify([mode,value('node-power-metric'),value('node-power-main-skill'),powerHighContrast,weaponSet]);
    return {node_power:true,node_power_loading:loading,node_power_key:key};
  }

  function siteDialogOpen(pane,viewport) {
    const insideHiddenTree=transparentMode(doc.documentElement.getAttribute('data-overexile-mode'));
    return [...doc.querySelectorAll(DIALOG)].some(element=>{
      if (element.matches(MODIFIER_POPOVER)) return false;
      if (element.closest('[hidden],[inert]') ||
          (element.closest('[aria-hidden="true"]') && !element.matches('[data-testid="poe2-attribute-backdrop"]'))) return false;
      if (visible(element,viewport)) return true;
      // Our transparent mode deliberately hides the entire passive pane.
      // A site modal mounted within that pane can inherit this visibility
      // while still having its real positive layout bounds. Do not let
      // our own CSS conceal an open interactive dialog or its backdrop.
      if (!insideHiddenTree||!pane?.contains(element)||!box(element,viewport)||
          !element.matches(TREE_MODAL+', '+SITE_DIALOG)) return false;
      for (let parent=element;parent&&parent!==pane;parent=parent.parentElement) {
        const style=win.getComputedStyle(parent);
        if (parent.hidden||parent.getAttribute('data-state')==='closed'||
            parent.style.visibility==='hidden'||style.display==='none'||Number(style.opacity)===0) return false;
      }
      return true;
    });
  }

  // The desktop toolbar can have one or two rows. The compact site puts its
  // visible build tabs in a separate navigation bar. Use the site's panel
  // identities in both layouts, including while guide mode hides its toolbar.
  function buildNavigation() {
    const legacy=doc.querySelector('[data-testid="pob-shell"]');
    if (legacy) return {header:legacy.querySelector(POB_HEADER),main:legacy.querySelector('[data-testid="pob-viewport"]'),
      nav:legacy.querySelector('button[data-testid="pob-mode-tree"]')?.parentElement,nostalgia:true};
    const header=doc.querySelector(DESK_HEADER);
    if (header) return {header,main:doc.querySelector(DESK_MAIN),
      nav:header.querySelector('nav[role="tablist"]:has(button[aria-controls="tabpanel-tree"],button[data-desk-view="tree"])')};
    const nav=doc.querySelector(COMPACT_TREE_TAB)?.closest('nav');
    const compactHeader=nav && doc.querySelector('[data-testid="phone-header"],[data-testid="header-builds-button"]')?.closest('header');
    return {header:compactHeader,nav,compact:!!compactHeader,
      main:compactHeader && doc.querySelector('main [data-se-tab-region]')?.closest('main')};
  }

  function sectionTab(nav,name) {
    if (!nav || !name) return null;
    const key=win.CSS.escape(name);
    return nav.querySelector('button[role="tab"][aria-controls="tabpanel-'+key+'"],button[role="tab"][data-desk-view="'+key+'"]');
  }

  function currentSection(main,nav) {
    const dock=main?.querySelector('[data-testid="ws-dock"]');
    if (dock) {
      const host=dock.querySelector('#tabpanel-tree')?.closest('[data-ws-host][data-on]');
      return host && !host.hidden ? 'tree' : 'workspace';
    }
    const legacy=main?.matches('[data-testid="pob-viewport"]') &&
      nav?.closest('[data-testid="pob-shell"]')?.querySelector('button[data-testid^="pob-mode-"][aria-pressed="true"]');
    if (legacy) return legacy.dataset.testid.slice('pob-mode-'.length);
    return main?.dataset.deskTab || nav?.querySelector('button[role="tab"][aria-selected="true"]')
      ?.getAttribute('aria-controls')?.replace(/^tabpanel-/,'');
  }

  function websiteLayout(viewport) {
    const {header,main,nav,compact,nostalgia}=buildNavigation();
    const pane = main?.querySelector('#tabpanel-tree');
    const canvas = pane?.querySelector('canvas[data-tree-stage="passive"]');
    const shell = doc.querySelector('[data-testid="desk-shell"],.desk-shell');
    const left = doc.querySelector('aside#desk-side-pane');
    const right = doc.querySelector(INSPECTOR);
    const tab = currentSection(main,nav);
    const workstation = shell?.getAttribute('data-ws') === 'true';
    const dock = workstation ? main?.querySelector('[data-testid="ws-dock"]') : null;
    const stage=canvas?.closest('[data-testid="tree-input-surface"]');
    const treeArea=stage || main;
    const atlasSelected = pane?.querySelector('[data-testid="tree-mode-atlas"]')
      ?.getAttribute('aria-pressed') === 'true';
    // Check geometry rather than visibility of the tree: our CSS hides
    // the canvas without removing it from the underlying site's layout.
    const tree = liveRoute() && !!(
      visible(header, viewport) && visible(main, viewport) && rawRect(pane) && rawRect(canvas) &&
      tab === 'tree' && !atlasSelected &&
      (!workstation || (dock?.contains(stage) && visible(stage,viewport,false,true))) &&
      (!shell || shell.getAttribute('data-side') !== 'true' || left) &&
      (!shell || shell.getAttribute('data-insp') !== 'true' || right)
    );
    const dialog = siteDialogOpen(pane,viewport);
    // A legitimate sign-in/settings sheet or another interactive site
    // dialog may exist without a passive canvas during navigation. Report
    // it as usable only when real enabled controls are actually visible;
    // a loading skeleton alone still cannot reveal the native surface.
    const interactiveDialog = [...doc.querySelectorAll(DIALOG+', '+SETTINGS_SHEET)].some(element=>
      visible(element,viewport) && [...element.querySelectorAll(ENABLED_CONTROL)]
        .some(control=>visible(control,viewport,true)));
    const activePane=main&&tab&&tab!=='tree'?main.querySelector('[id="tabpanel-'+tab.replace(/[^a-zA-Z0-9_-]/g,'')+'"]'):null;
    // Home can finish loading as a read-only summary. Check its rendered
    // title and a usable way back to Tree before enabling the full planner.
    const homeTitle=tab==='home' && activePane?.querySelector('[data-testid="desk-home"] [data-testid="summary-title"]');
    const backToTree=homeTitle && sectionTab(nav,'tree');
    const homeReady=homeTitle?.textContent?.trim() && visible(homeTitle,viewport) &&
      backToTree?.matches(':enabled') && visible(backToTree,viewport,true);
    const interactivePane=liveRoute()&&visible(header,viewport)&&visible(main,viewport)&&visible(activePane,viewport)&&
      (homeReady || [...activePane.querySelectorAll(ENABLED_CONTROL)]
        .some(control=>visible(control,viewport,true)));
    // Atlas is a separate website-owned tree. It can be the initial view
    // after a reload, with no passive canvas present. Require the real
    // active mode and strategy control, not just an empty tree tab.
    const interactiveAtlas=liveRoute()&&tab==='tree'&&atlasSelected&&
      visible(header,viewport)&&visible(main,viewport)&&
      visible(pane?.querySelector('button[data-testid="tree-mode-atlas"]:not(:disabled)'),viewport,true)&&
      visible(pane?.querySelector('button[data-testid="atlas-strategy-picker"]:not(:disabled)'),viewport,true);
    // Each alternate layout also has a usable full planner while its passive
    // stage is absent (a different tab, an empty dock, or initial hydration).
    const interactiveNostalgia=liveRoute()&&
      visible(doc.querySelector('main[data-testid="pob-viewport"]'),viewport)&&
      visible(doc.querySelector('button[data-testid="pob-options"]:not(:disabled)'),viewport,true)&&
      visible(doc.querySelector('button[data-testid="pob-mode-tree"]:not(:disabled)'),viewport,true);
    const interactiveWorkstation=liveRoute()&&workstation&&visible(header,viewport)&&
      visible(main,viewport)&&visible(dock,viewport)&&
      [...dock.querySelectorAll('button[role="tab"]:not(:disabled),button[data-testid^="ws-add-"]:not(:disabled)')]
        .some(control=>visible(control,viewport,true));
    // Compare colors the website canvas with differences between two builds.
    // Its public comparison bar stays mounted on the Tree tab until Stop comparing.
    const comparing=tree && [...doc.querySelectorAll(COMPARE_BAR)].some(bar=>visible(bar,viewport));
    return {tree, dialog, comparing, interactive:tree||interactiveDialog||interactivePane||
      interactiveAtlas||interactiveNostalgia||interactiveWorkstation, header, main, nav, tab, compact, pane, canvas, shell, right,
      workstation,dock,treeArea,nostalgia:nostalgia||interactiveNostalgia,atlasSelected};
  }

  function addRect(rects, element, viewport) {
    addBounds(rects, visibleRect(element, viewport, true));
  }

  function addBounds(rects, rect) {
    if (!rect) return;
    // Keeping one enclosing interactive parent avoids sending its many
    // descendants as redundant native input rectangles.
    if (rects.some(r => rect.x >= r.x && rect.y >= r.y &&
        rect.x + rect.width <= r.x + r.width && rect.y + rect.height <= r.y + r.height)) return;
    rects.push(rect);
  }

  function markTreeBackdrops(pane) {
    // Only clear the surfaces behind this tree. Other Workstation tiles can
    // share its dock, splitter or tab group and retain their own backgrounds.
    const ancestors=[];
    for (let el=pane?.parentElement;el && el!==doc.body;el=el.parentElement) {
      ancestors.push(el);
      if (!el.hasAttribute('data-overexile-tree-backdrop')) el.setAttribute('data-overexile-tree-backdrop','');
    }
    for (const el of treeBackdrops) if (!ancestors.includes(el)) el.removeAttribute('data-overexile-tree-backdrop');
    treeBackdrops=ancestors;
  }

  // Solved Exile mounts cards inside pointer-transparent portal hosts, sometimes
  // with display:contents wrappers. Only the descendants accepting clicks own
  // native input. The space between stacked notifications still belongs to PoE.
  function addPopupRects(rects, host, viewport) {
    if (!host || host.closest('[hidden],[inert],[aria-hidden="true"]')) return;
    function visit(element) {
      if (rects.length > MAX_REGIONS || element.matches('[hidden],[inert],[aria-hidden="true"],[data-build-root]')) return;
      const style = win.getComputedStyle(element);
      if (style.display === 'none' || Number(style.opacity) === 0) return;
      if (style.display !== 'contents' && style.pointerEvents !== 'none') {
        const rect = visibleRect(element, viewport);
        if (rect) {
          addBounds(rects, rect);
          return;
        }
        if (style.visibility === 'visible' && rawRect(element)) return;
      }
      for (const child of element.children) visit(child);
    }
    visit(host);
  }

  function hudRects(layout, viewport) {
    const result = [];
    function visit(element, depth) {
      if (depth > 7) return;
      const rect = visibleRect(element, viewport);
      if (!rect) return;
      if (win.getComputedStyle(element).pointerEvents !== 'none') {
        addBounds(result, rect);
      } else {
        for (const child of element.children) visit(child, depth + 1);
      }
    }
    for (const band of layout.pane?.querySelectorAll('[data-tree-hud-band]') || []) {
      for (const child of band.children) visit(child, 0);
    }
    addRect(result,layout.pane?.querySelector(POB_BAR),viewport);
    return result;
  }

  function positionTreeTools(layout,viewport,mode) {
    const {shell,right,main,pane,header}=layout;
    const stage=rawRect(main),inset=rawRect(right),shellRect=rawRect(shell);
    const expanded=shell?.getAttribute('data-insp')==='true';
    if (expanded&&stage&&inset&&shellRect&&inset.left>=stage.right-1) {
      inspectorLayout={shell,width:inset.width,gap:Math.max(0,inset.left-stage.right),
        edge:Math.max(0,shellRect.right-inset.right)};
    }
    const collapsed=!!shell&&!expanded&&(header?.querySelector('[data-testid="desk-toggle-inspector"]')?.getAttribute('aria-pressed')==='false' ||
      shell.querySelector('[data-testid="desk-pane-handle-insp"]')?.getAttribute('aria-expanded')==='false');
    const tools=pane?.querySelectorAll(TREE_TOOLS)||[];
    const clear=element=>{
      if (element.hasAttribute('data-overexile-tools-inset')) {
        element.removeAttribute('data-overexile-tools-inset');
        element.style.removeProperty('--oe-tools-inset');
      }
    };
    if (selectedGame!=='poe2'||layout.workstation||!transparentMode(mode)||!layout.tree||!collapsed||!stage||!shellRect) {
      for (const element of tools) clear(element);
      return;
    }
    // The real site retains its inspector offscreen at its responsive
    // width even while collapsed. Its own width/gap tokens also survive
    // a collapsed startup; remember measured expanded geometry for
    // layouts that temporarily unmount that pane.
    const previous=inspectorLayout?.shell===shell?inspectorLayout:null;
    const style=win.getComputedStyle(shell);
    const pixels=name=>{
      const value=style.getPropertyValue(name).trim();
      return /^\d+(?:\.\d+)?px$/.test(value)?parseFloat(value):null;
    };
    const width=inset?.width||Math.min(pixels('--desk-insp-w')??previous?.width??380,viewport[0]*.38);
    const gap=previous?.gap??pixels('--desk-gap')??0;
    const desired=Math.max(0,previous?
      stage.right-(shellRect.right-previous.edge-width-gap):width+gap);
    for (const element of tools) {
      const rect=rawRect(element),band=element.parentElement,bounds=rawRect(band);
      const computed=win.getComputedStyle(element);
      const applied=element.hasAttribute('data-overexile-tools-inset');
      const left=parseFloat(computed.left)||0;
      if (!rect||!bounds||!['static','relative'].includes(computed.position)||(!applied&&left!==0)) {
        clear(element);continue;
      }
      // Relative positioning doesn't change the site's flex allocation.
      // Undo our current offset when measuring so repeated updates or a
      // responsive reflow cannot compound it.
      const naturalLeft=rect.left-(applied?left:0);
      const spacing=Math.max(0,parseFloat(win.getComputedStyle(band).columnGap)||0);
      let boundary=Math.max(bounds.left,stage.left);
      for (const other of band.children) if (other!==element&&visible(other,viewport))
        boundary=Math.max(boundary,rawRect(other).right+spacing);
      const shift=Math.floor(Math.max(0,Math.min(desired,naturalLeft-boundary)));
      if (!shift) {clear(element);continue;}
      setCss(element,'--oe-tools-inset',shift+'px');
      setAttr(element,'data-overexile-tools-inset','');
    }
  }

  function regions(layout, viewport, hud) {
    const result = [];
    addRect(result,layout.header,viewport);
    if (layout.compact) addRect(result,layout.nav,viewport);
    for (const element of doc.querySelectorAll(CORE)) {
      if (element.matches(PANEL_SURFACES.left) && opacity.left===0) continue;
      if (element.matches(INSPECTOR) && opacity[rightPanelKey(element)]===0) continue;
      addRect(result,element,viewport);
    }
    if (layout.dock) {
      const stage=box(layout.treeArea,viewport);
      if (stage) for (const r of subtractRects(box(layout.dock,viewport),[stage])) addBounds(result,r);
    }
    for (const rect of hud) result.push(rect);
    addRect(result, modeSwitch, viewport);
    addRect(result, versionControls, viewport);
    addRect(result, cameraProgress, viewport);
    const fixed=result.slice();
    addRect(result, selectMenu?.menu, viewport);
    for (const element of doc.querySelectorAll(POPUP)) {
      if (element.hasAttribute('aria-controls') && element.getAttribute('aria-expanded') === 'true') {
        const target = doc.getElementById(element.getAttribute('aria-controls'));
        addPopupRects(result, target, viewport);
      } else {
        addPopupRects(result, element, viewport);
      }
    }
    // Site portal popups can be siblings of the app root rather than
    // standard ARIA widgets. Capture visible, interactive floating hosts.
    for (const element of doc.body?.children || []) {
      if (element === controls || element === modeSwitch || element === markerCanvas || element === planHitLayer || element === showControl || element === cameraProgress || element === passiveCard ||
          element.hasAttribute('data-build-root')) continue;
      // Solved Exile's combobox puts a viewport-sized outside-click target
      // directly before its bounded menu. Only the menu gets a native crop.
      if (element.matches('[role="presentation"][data-modal-inert-exempt]') &&
          element.nextElementSibling?.matches('[data-ss-popover][data-modal-inert-exempt]:has([role="listbox"])')) continue;
      const computed = win.getComputedStyle(element);
      if (computed.position === 'fixed' || computed.position === 'absolute' || computed.display === 'contents')
        addPopupRects(result, element, viewport);
    }
    return {fixed,input:result};
  }

  function visualRegions(input,viewport) {
    const result=input.slice();
    // The real site's data-hint portal is painted beyond its toolbar but
    // deliberately ignores pointer events. Expose only its bounded shown
    // pixels, not a larger game input region or an invisible retained tip.
    const hint=doc.querySelector(SITE_HINT);
    const raw=rawRect(hint);
    if (!raw||result.length>=MAX_REGIONS) return result;
    const style=win.getComputedStyle(hint);
    if (style.display==='none'||style.visibility!=='visible'||style.position!=='fixed'||style.pointerEvents!=='none') return result;
    // data-shown is the site's own enter/leave evidence. Reserve the box
    // from its first opacity-animation frame, including the small CSS
    // translation to its settled position, rather than clipping the tip
    // until the next geometry poll. Hidden retained tips lack data-shown.
    const left=parseFloat(style.left),top=parseFloat(style.top);
    const x=Math.abs(left-raw.x)<=8?left:raw.x,y=Math.abs(top-raw.y)<=8?top:raw.y;
    const rect=clipRect({x:Math.min(x,raw.x)-1,y:Math.min(y,raw.y)-1,
      width:raw.width+Math.abs(x-raw.x)+2,height:raw.height+Math.abs(y-raw.y)+2},viewport);
    if (!rect||rect.width>800||rect.height>400||
        (rect.width>=viewport[0]*.8&&rect.height>=viewport[1]*.8)) return result;
    addBounds(result, rect);
    return result;
  }

  function setAttr(element,name,value) {
    if (element.getAttribute(name)!==value) element.setAttribute(name,value);
  }

  function setCss(element,name,value) {
    if (element.style.getPropertyValue(name)!==value) element.style.setProperty(name,value);
  }

  function setPosition(element,x,y) {
    setCss(element,'left',Math.round(x)+'px');
    setCss(element,'top',Math.round(y)+'px');
  }

  function guideNavigation(target) {
    const dock=doc.querySelector('[data-testid="ws-dock"]');
    if (dock) {
      // Workstation may combine Gear and Stash in one tab. Never add,
      // rearrange or close a pane in the player's saved dock layout.
      const name=target==='items'?'gear':target;
      const button=[...dock.querySelectorAll('button[role="tab"][data-testid^="ws-tab-"]')].find(e=>{
        const keys=e.dataset.testid.slice(7).replace(/^combo:/,'').split('+');
        return keys.includes(name);
      });
      const main=button?.closest('[data-ws-group],.ws-group');
      return main && {main,button,paneId:'tabpanel-'+name,
        current:()=>main.querySelector('button[role="tab"][aria-selected="true"]')};
    }
    const nostalgia=doc.querySelector('[data-testid="pob-shell"]');
    if (nostalgia) return {main:nostalgia,paneId:'tabpanel-'+target,
      button:nostalgia.querySelector('button[data-testid="pob-mode-'+target+'"]'),
      current:()=>nostalgia.querySelector('button[data-testid^="pob-mode-"][aria-pressed="true"]')};
    const {main,nav}=buildNavigation();
    return main && nav && {main,paneId:'tabpanel-'+target,button:sectionTab(nav,target),
      current:()=>sectionTab(nav,currentSection(main,nav))};
  }

  function priorGuideDialog() {
    return [...doc.querySelectorAll('dialog[open], [aria-modal="true"], [data-modal-action-host], '+SETTINGS_SHEET)]
      .some(e=>!e.closest('[hidden], [aria-hidden="true"], .se-tab-parked, [data-state="closed"]') &&
        box(e,[win.innerWidth,win.innerHeight]) && win.getComputedStyle(e).opacity!=='0');
  }

  function sameGuideTab(a,b) {
    if (!a || !b) return false;
    if (a===b) return true;
    return a.id ? a.id===b.id : !!a.dataset.testid && a.dataset.testid===b.dataset.testid;
  }

  function closeGameGuide() {
    const session=guideSession;
    if (!session || session.closing) return;
    session.closing=true;
    if (session.stashWasOpen!==undefined) {
      const stash=doc.getElementById(session.nav.paneId)?.querySelector(STASH_TOGGLE);
      if (stash && (stash.getAttribute('aria-expanded')==='true')!==session.stashWasOpen) stash.click();
    }
    closeSelectMenu();
    const current=session.nav.current();
    // A normal tab click preserves the site's editing state and its own
    // tab persistence. Don't undo navigation initiated elsewhere.
    if (session.nav.main.isConnected && !sameGuideTab(session.previous,session.nav.button) &&
        (sameGuideTab(current,session.nav.button) || sameGuideTab(current,session.previous))) {
      const previous=session.previous.isConnected?session.previous:session.previous.id?
        doc.getElementById(session.previous.id):doc.querySelector('button[data-testid="'+win.CSS.escape(session.previous.dataset.testid)+'"]');
      previous?.click();
    }
  }

  function openGameGuide(kind) {
    if (!guideLaunchers.some(p=>p.kind===kind) || !liveRoute()) return;
    const nav=guideNavigation(kind==='inventory'?'items':'skills'), previous=nav?.current();
    if (!previous || !nav?.button || nav.button.disabled || restore || priorGuideDialog()) return;
    selectedGuide=kind;
    guideSession={nav,previous,kind,closing:false,existingPortals:new Set(doc.querySelectorAll(GUIDE_PORTALS))};
    if (!sameGuideTab(nav.button,previous)) nav.button.click();
  }

  function toggleGameGuide(kind) {
    if (guideSession) {
      // Restore the original tab (and any affected dock group) before the
      // next guide records its own previous tab. Site navigation may be async.
      guideSession.next=guideSession.closing || guideSession.kind!==kind ? kind : null;
      closeGameGuide();
    } else openGameGuide(kind);
    update();
  }

  function setGamePanel(value, context=0, opening=null) {
    const validAnchor=a=>Array.isArray(a) && a.length===2 && a.every(n=>Number.isFinite(n) && n>=0 && n<=1);
    if (!Number.isSafeInteger(context) || context<0 ||
        (opening!==null && (!Number.isSafeInteger(opening) || opening<1))) return false;
    if (value!==null && (!value || !['inventory','skills'].includes(value.kind) ||
        !validAnchor(value.anchor) || (value.opposite_anchor!=null && !validAnchor(value.opposite_anchor)))) return false;
    const space=value?.gemcutting_space;
    if (space!=null && (selectedGame!=='poe2' || !validAnchor(space) ||
        space[0]>=space[1] || !space.includes(value.edge))) return false;
    const fraction=n=>Number.isFinite(n)&&n>=0&&n<=1?n:null;
    guideLaunchers=[];
    if (value) {
      const edge=fraction(value.edge),oppositeEdge=fraction(value.opposite_edge);
      const primary={kind:value.kind,side:space && value.kind==='skills'?(edge===space[1]?'skills':'inventory'):value.kind,anchor:[...value.anchor],edge,oppositeEdge,space};
      if (selectedGame==='poe1' && value.inventory_skills===true && value.kind==='inventory') {
        guideLaunchers.push({...primary,stack:0},{...primary,kind:'skills',stack:1});
      } else {
        guideLaunchers.push(primary);
        if (value.opposite_anchor) {
          const side=value.kind==='inventory'?'skills':'inventory';
          guideLaunchers.push({kind:side,side,anchor:[...value.opposite_anchor],edge:oppositeEdge,oppositeEdge:edge,space});
        }
      }
      clearCameraSync();
    }
    guideContext=context;
    if (nativeTreeOpening!==opening) {
      clickedTreeButton=null;
      if (nativeTreeOpening!==null) suspendPassiveRoute({keepPending:true});
      // The host can replace a camera in the same turn. If the tree really
      // closed, stop queued and active workers before the next timer runs.
      if (opening===null) win.queueMicrotask(()=>{
        if (nativeTreeOpening===null) passiveScope.scores?.suspend();
      });
    }
    nativeTreeOpening=opening;
    guideTree=guideLaunchers.length===2 && value.tree===true;
    if (!guideLaunchers.some(p=>p.kind===selectedGuide)) {
      closeGameGuide();
      selectedGuide=guideLaunchers[0]?.kind || null;
    }
    update();
    return true;
  }

  // The Wry window shares one browser surface. Clip its root background,
  // controls and any separate HTML top-layer entries in their own coordinates.
  let gameCutouts=[];
  function updateGuideClip(viewport) {
    function clip(element, property, bounds) {
      if (!gameCutouts.some(c=>intersectGuideRect(c,bounds))) {
        if (element.style.getPropertyValue(property)) element.style.removeProperty(property);
        return;
      }
      const pieces=subtractRects(bounds,gameCutouts) || [];
      const path=pieces.map(r=>`M${r.x-bounds.x} ${r.y-bounds.y}h${r.width}v${r.height}h${-r.width}Z`).join(' ');
      setCss(element,property,path?`path("${path}")`:'inset(50%)');
    }
    clip(doc.documentElement,'--oe-game-clip',{x:0,y:0,width:viewport[0],height:viewport[1]});
    const portals=gameCutouts.length?':is(:modal, :popover-open)':'dialog[style], [popover][style]';
    for (const element of doc.querySelectorAll(portals)) {
      const r=element.getBoundingClientRect();
      clip(element,'--oe-portal-clip',{x:r.x,y:r.y,width:r.width,height:r.height});
    }
  }
  function setGuideCutouts(value) {
    if (!Array.isArray(value) || value.length>8) return false;
    const viewport=[win.innerWidth,win.innerHeight];
    gameCutouts=value.map(r=>clipRect(r,viewport)).filter(Boolean);
    updateGuideClip(viewport);
    if (guideLaunchers.length) update();
    return true;
  }

  function editableField(target) {
    const field=target?.closest?.('input, textarea, select, [contenteditable]') || target?.closest?.('label')?.control;
    if (!field || field.matches(':disabled, [readonly]')) return null;
    return field.isContentEditable || field.matches('textarea, select') ||
      (field.tagName==='INPUT' && ['text','number','search','email','url','tel','password','date','time'].includes(field.type))
      ? field : null;
  }

  function guideEditorAt(target) {
    const field=editableField(target);
    return field?.closest('[data-overexile-guide-part]') ? field : null;
  }

  function guideBounds(viewport,gamePanel) {
    const [width,height]=viewport, inventory=gamePanel.side==='inventory';
    if (gamePanel.space) {
      const left=Math.ceil(gamePanel.space[0]*width),right=Math.floor(gamePanel.space[1]*width);
      return {x:left,y:0,width:Math.max(0,right-left),height};
    }
    const edge=gamePanel.edge!==null?gamePanel.edge*width:
      gamePanel.anchor[0]*width + (inventory?-.015:.015)*height;
    const opposite=(gamePanel.oppositeEdge ?? (inventory?0:1))*width;
    const left=Math.ceil(Math.max(0,Math.min(width,inventory?opposite:edge)));
    const right=Math.floor(Math.max(0,Math.min(width,inventory?edge:opposite)));
    return {x:left,y:0,width:Math.max(0,right-left),height};
  }

  function intersectGuideRect(a,b,clipX=true,clipY=true) {
    if (!a || !b) return null;
    const x=clipX?Math.max(a.x,b.x):a.x, y=clipY?Math.max(a.y,b.y):a.y;
    const right=clipX?Math.min(a.x+a.width,b.x+b.width):a.x+a.width;
    const bottom=clipY?Math.min(a.y+a.height,b.y+b.height):a.y+a.height;
    return right>x && bottom>y?{x,y,width:right-x,height:bottom-y}:null;
  }

  function addGuideRect(rects,rect) {
    // Combine only touching rows or columns spanning the same interval.
    // A bounding box around different intervals would steal the gaps.
    for (let i=rects.length-1;i>=0;i--) {
      const r=rects[i];
      if (r.x<=rect.x && r.y<=rect.y && r.x+r.width>=rect.x+rect.width && r.y+r.height>=rect.y+rect.height) return;
      if (r.x===rect.x && r.width===rect.width && r.y<=rect.y+rect.height && rect.y<=r.y+r.height) {
        const y=Math.min(r.y,rect.y);
        rect={...rect,y,height:Math.max(r.y+r.height,rect.y+rect.height)-y};
      } else if (r.y===rect.y && r.height===rect.height && r.x<=rect.x+rect.width && rect.x<=r.x+r.width) {
        const x=Math.min(r.x,rect.x);
        rect={...rect,x,width:Math.max(r.x+r.width,rect.x+rect.width)-x};
      } else continue;
      rects.splice(i,1);
    }
    rects.push(rect);
  }

  function setGuideParts(parts) {
    for (const element of guideParts) if (!parts.has(element)) {
      element.removeAttribute('data-overexile-guide-part');
      element.style.removeProperty('--oe-guide-shift');
    }
    guideParts=new Set(parts.keys());
    for (const [element,kind] of parts) setAttr(element,'data-overexile-guide-part',kind);
  }

  function guideMenuChanged(record) {
    if (record.type==='attributes') {
      const menu=record.target;
      if (!['class','style','hidden','aria-hidden'].includes(record.attributeName) ||
          !menu.matches(GUIDE_MENUS) || guideSession.existingPortals.has(menu)) return false;
      // SolvedExile also closes a set menu by hiding its still-mounted portal.
      const shown=!menu.closest('[hidden], [aria-hidden="true"]') && !!rawRect(menu);
      return shown!==guideParts.has(menu);
    }
    if (record.type!=='childList' || record.target.closest?.(DESK_MAIN)) return false;
    return [record.addedNodes,record.removedNodes].some(nodes=>Array.from(nodes).some(node=>
      node.matches?.(GUIDE_MENUS) || node.querySelector?.(GUIDE_MENUS)));
  }

  function measureGuide(viewport,safe,parts,scroll) {
    const input=[], visual=[];
    for (const button of guideToggles.values()) {
      const toggle=box(button,viewport);
      if (toggle) {input.push(toggle);visual.push(toggle);}
    }
    // A native mask normally exposes only the controls. Include the actual
    // scrollbar track while there is overflow so it also accepts the wheel
    // and thumb drags. The gaps between item rows still belong to PoE2.
    if (scroll && scroll.scrollHeight>scroll.clientHeight) {
      const r=scroll.getBoundingClientRect(), style=win.getComputedStyle(scroll);
      const borderLeft=parseFloat(style.borderLeftWidth)||0, borderRight=parseFloat(style.borderRightWidth)||0;
      const width=scroll.offsetWidth-scroll.clientWidth-borderLeft-borderRight;
      const x=style.direction==='rtl'?r.left+borderLeft:r.left+scroll.clientLeft+scroll.clientWidth;
      const track=clipRect(intersectGuideRect({x,y:r.top+scroll.clientTop,width,height:scroll.clientHeight},safe),viewport);
      if (track) {input.push(track);visual.push(track);}
    }
    // Clip each row against every scrollport, including offscreen rows.
    const clips=new Map();
    function ancestorClip(element) {
      if (!element) return safe;
      if (element===guidePane || element===guideDetail) return intersectGuideRect(safe,box(element,viewport));
      if (clips.has(element)) return clips.get(element);
      let clip=ancestorClip(element.parentElement);
      const style=win.getComputedStyle(element);
      const clipX=style.overflowX!=='visible',clipY=style.overflowY!=='visible';
      if (clip && (clipX || clipY) && element.getClientRects().length) {
        const r=element.getBoundingClientRect();
        clip=intersectGuideRect(clip,{x:r.x+element.clientLeft,y:r.y+element.clientTop,
          width:element.clientWidth,height:element.clientHeight},clipX,clipY);
      }
      clips.set(element,clip);
      return clip;
    }
    for (const [element,kind] of parts) {
      if (!visible(element,viewport)) continue;
      if (kind==='portal' || kind==='tip') {
        const r=element.getBoundingClientRect(), prior=parseFloat(element.style.getPropertyValue('--oe-guide-shift'))||0;
        const x=r.x-prior;
        const clamped=Math.max(safe.x,Math.min(x,safe.x+safe.width-r.width));
        setCss(element,'--oe-guide-shift',Math.round(clamped-x)+'px');
      }
      const clip=kind==='content' || (kind==='detail' && element!==guideBack)?ancestorClip(element.parentElement):safe;
      const rect=clipRect(intersectGuideRect(rawRect(element),clip),viewport);
      if (!rect) continue;
      if (input.length>=MAX_REGIONS || visual.length>=MAX_REGIONS) {
        element.removeAttribute('data-overexile-guide-part');
        continue;
      }
      addGuideRect(visual,rect);
      if (kind!=='tip') addGuideRect(input,rect);
    }
    return {input,visual};
  }

  function updateGuideToggles(viewport) {
    for (const [kind,button] of guideToggles) if (!guideLaunchers.some(p=>p.kind===kind)) {
      button.remove();
      guideToggles.delete(kind);
    }
    for (const panel of guideLaunchers) {
      const {kind,anchor}=panel;
      const alignEnd=panel.side==='skills';
      let button=guideToggles.get(kind);
      if (!button) {
        button=doc.createElement('button');
        button.type='button';
        button.setAttribute('data-overexile-guide-toggle',kind);
        button.append(doc.createElement('span'));
        button.addEventListener('click',event=>{event.stopPropagation();toggleGameGuide(kind);});
        button.addEventListener('keydown',event=>{
          if (event.key==='Enter' || event.key===' ') event.stopPropagation();
        });
        guideToggles.set(kind,button);
      }
      if (!button.isConnected) doc.body.appendChild(button);
      const stacked=panel.stack!==undefined;
      button.toggleAttribute('data-overexile-inventory-guide',stacked);
      button.hidden=!liveRoute();
      if (button.hidden) continue;
      const target=kind==='skills'?'skills':'items', nav=guideNavigation(target);
      const open=guideSession?.kind===kind && !guideSession.closing;
      const unavailable=!open && (restore?'Opening imported build…':priorGuideDialog()?'Open Passives to finish the planner dialog':
        !nav?.button && doc.querySelector('[data-testid="ws-dock"]')?t('Open Passives · Workstation → Add panel → {panel}',{panel:t(kind==='skills'?'Skills':'Gear')}):
        !nav?.button || !nav.current()?'Waiting for planner':null);
      button.disabled=!!unavailable;
      setAttr(button,'aria-controls',nav?.paneId || 'tabpanel-'+target);
      setAttr(button,'aria-expanded',String(open));
      const accessible=kind==='skills'?(open?'Hide Skills guide':'Show Skills guide'):(open?'Hide Items guide':'Show Items guide');
      setAttr(button,'aria-label',t(unavailable || accessible));
      const label=t(unavailable || (kind==='skills'?'Skills guide':'Items guide'));
      const caption=button.firstElementChild;
      if (caption.textContent!==label) caption.textContent=label;
      const [w,h]=viewport, x=anchor[0]*w;
      // The native shop and hotbar start just to the right of this strip.
      const available=alignEnd?x:w-x;
      setCss(button,'max-width',(stacked?Math.min(w-x,.11*h):available)+'px');
      const r=button.getBoundingClientRect();
      const spacing=stacked?r.height+4:0;
      const top=Math.max(0,Math.min(h-r.height-spacing,anchor[1]*h));
      setPosition(button,Math.max(0,Math.min(w-r.width,alignEnd?x-r.width:x)),
        top+(panel.stack===1?spacing:0));
    }
  }

  function guideFrameColors() {
    const style=win.getComputedStyle(guideFrame);
    const colors=[style.backgroundColor,style.borderTopColor];
    const key=colors.join('|');
    if (guidePalette?.key!==key) {
      // Convert CSS colors, including wide-gamut palettes, to the native host's sRGB bytes.
      const swatch=doc.createElement('canvas');
      swatch.width=swatch.height=1;
      const ctx=swatch.getContext('2d',{willReadFrequently:true});
      if (!ctx) return undefined;
      const rgb=colors.map(color=>{
        ctx.fillStyle=color;
        ctx.fillRect(0,0,1,1);
        return Array.from(ctx.getImageData(0,0,1,1).data.subarray(0,3));
      });
      guidePalette={key,rgb};
    }
    return guidePalette.rgb;
  }

  function updateGameGuide(viewport) {
    if (guideSession) {
      const current=guideSession.nav.current();
      if (!guideSession.nav.main.isConnected || (guideSession.closing && current &&
          (!sameGuideTab(current,guideSession.nav.button) || sameGuideTab(current,guideSession.previous)))) {
        const next=guideSession.next;
        guideSession=null;
        if (next) openGameGuide(next);
      }
    }
    const gamePanel=guideLaunchers.find(p=>p.kind===selectedGuide);
    const kind=gamePanel?.kind || guideSession?.kind;
    const foldedOverPassives=guideTree && !guideSession && preferredMode!=='collapsed';
    const root=doc.documentElement;
    if (kind && !foldedOverPassives) setAttr(root,'data-overexile-mode','guide');
    if (foldedOverPassives && root.dataset.overexileMode==='guide') setAttr(root,'data-overexile-mode','planner');
    updateGuideToggles(viewport);
    const previousPane=guidePane;
    guidePane=gamePanel && guideSession && !guideSession.closing && sameGuideTab(guideSession.nav.current(),guideSession.nav.button) ?
      doc.getElementById(guideSession.nav.paneId) : null;
    if (previousPane!==guidePane) {
      previousPane?.removeAttribute('data-overexile-guide-pane');
      guidePane?.setAttribute('data-overexile-guide-pane','');
    }
    const detail=guidePane && guideSession.detail ? doc.querySelector(INSPECTOR+(kind==='inventory'?
      ' [data-testid="inspector-item"]':' [data-testid="inspector-gem"]')) : null;
    if (guideDetail!==detail) {
      guideDetail?.removeAttribute('data-overexile-guide-detail');
      guideDetail=detail;
      guideDetail?.setAttribute('data-overexile-guide-detail','');
    }
    if (!kind) {
      if (guideParts.size) setGuideParts(new Map());
      guideFrame.hidden=true;
      return null;
    }
    const parts=new Map();
    const safe=gamePanel?guideBounds(viewport,gamePanel):{x:0,y:0,width:0,height:0};
    let frame=null, guideScroll=null, trackerList=null;
    if (guidePane && safe.width>48) {
      const padding=8, gutter=12;
      const center=gamePanel.space || gamePanel.oppositeEdge!==null?safe.x+safe.width/2:viewport[0]/2;
      // With one measured edge, leave matching space for an opposite pane
      // when a readable guide can still fit at the center of the screen.
      const centeredWidth=2*(Math.min(center-safe.x,safe.x+safe.width-center)-gutter);
      const desiredWidth=Math.max(320,Math.min(Math.floor(viewport[0]/3),centeredWidth));
      const frameWidth=Math.min(816,desiredWidth,safe.width-2*gutter);
      const width=frameWidth-2*padding;
      const maxHeight=Math.min(safe.height-2*gutter,kind==='inventory'?viewport[1]:Math.min(860,Math.floor(viewport[1]*.82)))-2*padding;
      const x=Math.round(Math.max(safe.x+gutter,Math.min(center-frameWidth/2,safe.x+safe.width-frameWidth-gutter)));
      const left=x+padding;
      // Clicking a real item or gem updates the site's Inspector. Keep its
      // details on the game-free side and scroll its own content. On narrow
      // layouts the Back button returns to the list in the same space.
      const sideBySide=!!guideDetail && width>=790;
      const detailWidth=sideBySide?362:width;
      setCss(root,'--oe-guide-left',Math.round(left)+'px');
      setCss(root,'--oe-guide-width',(sideBySide?width-detailWidth-16:width)+'px');
      setCss(root,'--oe-guide-safe-width',safe.width+'px');
      const skillList=guidePane.querySelector('[data-testid="skills-orrery"] [data-skills-list]');
      let height=maxHeight;
      if (kind==='inventory') {
        const stash=guidePane.querySelector(STASH_TOGGLE);
        if (stash && guideSession.stashWasOpen===undefined) {
          guideSession.stashWasOpen=stash.getAttribute('aria-expanded')==='true';
          if (guideSession.stashWasOpen) stash.click();
        }
        guideScroll=(!guideDetail || sideBySide)?guidePane.querySelector(ITEMS_SCROLL):null;
      } else if (!guideDetail || sideBySide) {
        guideScroll=skillList?.parentElement;
        if (selectedGame==='poe2') trackerList=skillList;
      }
      if (kind==='inventory' && guideScroll?.lastElementChild && !guideDetail) {
        // Measure the natural end of the last column, independent of the
        // previous frame height and of the player's current scroll position.
        const end=guideScroll.lastElementChild.getBoundingClientRect().bottom+guideScroll.scrollTop;
        const bottomPadding=parseFloat(win.getComputedStyle(guideScroll).paddingBottom)||0;
        height=Math.min(maxHeight,Math.max(80,Math.ceil(end-guidePane.getBoundingClientRect().top+bottomPadding)));
      } else if (skillList && !guideDetail) {
        const aboveList=skillList.getBoundingClientRect().top+guideScroll.scrollTop-guidePane.getBoundingClientRect().top;
        height=Math.min(maxHeight,Math.max(80,Math.ceil(aboveList+skillList.scrollHeight)));
      }
      // Keep the skill-set selector in place while the list grows, shrinks or
      // opens a gem. Only the bottom edge of its backdrop follows the content.
      const top=Math.round(safe.y+(safe.height-(kind==='skills'?maxHeight:height))/2);
      setCss(root,'--oe-guide-height',height+'px');
      setCss(root,'--oe-guide-top',top+'px');
      frame={x,y:top-padding,width:frameWidth,height:height+2*padding};
      setPosition(guideFrame,frame.x,frame.y);
      setCss(guideFrame,'width',frame.width+'px');
      setCss(guideFrame,'height',frame.height+'px');
      for (const element of !guideDetail || sideBySide ? guidePane.querySelectorAll(GUIDE_CONTENT) : []) {
        if (element.parentElement?.closest(GUIDE_CONTENT) || element.closest('[hidden], [inert]')) continue;
        const details=element.closest('details:not([open])');
        if (details && !details.querySelector('summary')?.contains(element)) continue;
        parts.set(element,'content');
      }
      if (guideDetail) {
        setCss(root,'--oe-detail-top',(top+34)+'px');
        setCss(root,'--oe-detail-left',Math.round(left+width-detailWidth)+'px');
        setCss(root,'--oe-detail-width',detailWidth+'px');
        setCss(root,'--oe-detail-height',(maxHeight-34)+'px');
        const back=t(kind==='inventory'?'Back to Items':'Back to Skills');
        if (guideBack.textContent!==back) guideBack.textContent=back;
        parts.set(guideBack,'detail');
        for (const child of guideDetail.children) parts.set(child,'detail');
      }
      for (const element of doc.querySelectorAll(GUIDE_PORTALS)) {
        if (guideSession.existingPortals.has(element) || element.closest('[hidden], [inert], [aria-hidden="true"]') ||
            element.closest('main.desk-work') || !rawRect(element)) continue;
        parts.set(element,element.matches('[role="tooltip"]')?'tip':'portal');
      }
    }
    guideFrame.hidden=!frame;
    if (gameCutouts.length) updateGuideClip(viewport);
    setGuideParts(parts);
    const measured=measureGuide(viewport,safe,parts,guideScroll);
    // The selected site's item row is a translucent blue tint, normally
    // painted over a solid card. Replace that backing only under measured
    // content, so WebEngine never blends a row over old Inspector texels.
    const surface='var(--oe-panel, var(--panel-solid, #10141d))';
    // The root background propagates to the WebKit canvas outside its clip.
    const backing=gameCutouts.length?measured.visual.flatMap(r=>subtractRects(r,gameCutouts) || []):measured.visual;
    const backgrounds=backing.map(r=>'linear-gradient('+surface+','+surface+') '+
      r.x+'px '+r.y+'px / '+r.width+'px '+r.height+'px no-repeat fixed');
    setCss(root,'--oe-guide-background',backgrounds.join(',') || 'none');
    // Qt paints the frame beneath the measured browser crops. Expanding the
    // WebEngine texture itself would expose stale opaque pixels in the gaps.
    if (guideSession?.editor && (!frame || !guideEditorAt(guideSession.editor) || !visible(guideSession.editor,viewport,true)))
      guideSession.editor=null;
    return {kind,frame,trackerList,editing:!!guideSession?.editor,foldedOverPassives,...measured};
  }

  // Hide only in quick pickers, leaving the full manager, saved document
  // and option indices intact. A set without a replacement remains usable.
  const hiddenLoadoutRows=new Set(),skippedTrees=new WeakSet();
  let olderLoadouts;
  function showCurrentLoadouts(older) {
    olderLoadouts=older;
    if (!older && !hiddenLoadoutRows.size) return;
    const hide=new Set();
    if (older) {
      for (const select of doc.querySelectorAll('select[data-testid="tree-spec-select"]')) {
        const options=[...select.options].filter(o=>/^\d+$/.test(o.value));
        const matches=(o,title)=>o.label===title || o.label.startsWith(title+' — ');
        for (const [title,current] of older) {
          const row=options.find(o=>matches(o,title));
          if (row && options.some(o=>o!==row && matches(o,current))) hide.add(row);
        }
      }
      for (const menu of doc.querySelectorAll('[data-testid="build-loadout-menu"],[data-testid="item-set-menu"],'+
          '[data-testid="skill-set-menu"],[data-testid="config-set-menu"]')) {
        const rows=new Map();
        for (const button of menu.querySelectorAll('button[data-set-menu-row]')) {
          const title=button.textContent.trim();
          rows.set(title,rows.has(title)?null:button.closest('.se-setmenu-row')||button);
        }
        for (const [title,current] of older)
          if (rows.get(title) && rows.get(current)) hide.add(rows.get(title));
      }
    }
    for (const row of hiddenLoadoutRows) if (!hide.has(row)) {
      row.removeAttribute('data-overexile-older-loadout');
      if (skippedTrees.delete(row)) row.removeAttribute('data-wheel-skip');
      hiddenLoadoutRows.delete(row);
    }
    for (const row of hide) {
      setAttr(row,'data-overexile-older-loadout','');
      if (row.tagName==='OPTION' && !row.hasAttribute('data-wheel-skip')) {
        row.setAttribute('data-wheel-skip','');
        skippedTrees.add(row);
      }
      hiddenLoadoutRows.add(row);
    }
  }

  // The header steps through the underlying loadouts even with its menu
  // closed. Stop at the old PoB entries prepended by the full-guide importer.
  function guardLoadoutStep(event) {
    if (!olderLoadouts || !event.isTrusted || event.defaultPrevented || event.ctrlKey ||
        event.altKey || event.metaKey || event.shiftKey || !liveRoute()) return;
    const wheel=event.type==='wheel';
    if (wheel ? !event.target.closest?.('[data-testid="build-loadout-bar"]') ||
        Math.abs(event.deltaY)<=Math.abs(event.deltaX) :
        !['[',']'].includes(event.key) || editableField(event.target) || event.isComposing) return;
    const bar=doc.querySelector('[data-testid="build-loadout-name"]');
    const names=win.__seModel?.loadouts;
    if (!bar?.getClientRects().length || !Array.isArray(names) ||
        (!wheel && !bar.dataset.hint?.includes('[ / ]'))) return;
    const index=names.indexOf(bar.textContent.trim());
    const direction=wheel?Math.sign(event.deltaY):event.key==='['?-1:1;
    if (index<0 || !olderLoadouts.has(names[index+direction])) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  }

  function dropdownSelect(target,viewport=[win.innerWidth,win.innerHeight]) {
    const select=target instanceof win.Element?target.closest('select'):null;
    return select&&select.size<=1&&!select.multiple&&!select.matches(':disabled')&&
      select.options.length>0&&liveRoute()&&preferredMode!=='collapsed'&&
      visible(select,viewport,true)?select:null;
  }

  function dropdownOptionDisabled(option) {
    return option.disabled||option.parentElement?.matches('optgroup:disabled')===true;
  }

  function dropdownOptionHidden(option) {
    return option.hidden||option.parentElement?.hidden||win.getComputedStyle(option).display==='none';
  }

  function closeSelectMenu(focus=false) {
    const state=selectMenu;
    selectMenu=null;pendingSelect=null;
    if (!state) return;
    state.menu.remove();
    if (focus&&state.select.isConnected&&doc.hasFocus()) {
      try {state.select.focus({preventScroll:true});} catch (_) {}
    }
    schedule();
  }

  function positionSelectMenu(viewport,mode) {
    const state=selectMenu;
    if (!state) return;
    const {select,menu,options}=state;
    if (mode!==state.mode||win.location.pathname!==state.pathname||!dropdownSelect(select,viewport)||
        select.options.length!==options.length||options.some((option,index)=>select.options[index]!==option)||
        state.rows.some(({option,button})=>dropdownOptionHidden(option)||button.disabled!==dropdownOptionDisabled(option)||
          button.textContent!==option.label||button.getAttribute('aria-selected')!==String(option.selected))) {
      closeSelectMenu();return;
    }
    const anchor=rawRect(select),margin=4,gap=2;
    const above=anchor.top-margin-gap,below=viewport[1]-margin-gap-anchor.bottom;
    setCss(menu,'min-width',Math.max(1,Math.min(anchor.width,viewport[0]-margin*2))+'px');
    setCss(menu,'max-height',Math.max(1,Math.min(380,Math.max(above,below)))+'px');
    const bounds=rawRect(menu);
    if (!bounds) {closeSelectMenu();return;}
    const y=below>=bounds.height||below>=above?anchor.bottom+gap:anchor.top-gap-bounds.height;
    setPosition(menu,Math.max(margin,Math.min(anchor.left,viewport[0]-margin-bounds.width)),
      Math.max(margin,Math.min(y,viewport[1]-margin-bounds.height)));
  }

  function chooseSelectOption(state,option,event) {
    if (!event.isTrusted||selectMenu!==state) return;
    const select=state.select,index=option.index;
    const stillValid=()=>dropdownSelect(select)&&select.options[index]===option&&
      !dropdownOptionDisabled(option)&&!dropdownOptionHidden(option);
    if (!stillValid()) {
      closeSelectMenu();return;
    }
    closeSelectMenu(true);
    // Restoring focus can synchronously remount a controlled site field.
    // Never apply an earlier option to a detached or replaced select.
    if (!stillValid()) {update();return;}
    if (select.selectedIndex!==index) {
      // Only the explicitly chosen, still-present option is applied to
      // the original HTML control. Use normal form events so the site's
      // own selection/change handler remains authoritative; never edit
      // its build storage or simulate pointer/keyboard input.
      select.selectedIndex=index;
      select.dispatchEvent(new win.Event('input',{bubbles:true}));
      select.dispatchEvent(new win.Event('change',{bubbles:true}));
    }
    update();
  }

  function openSelectMenu(select) {
    if (!dropdownSelect(select)) return;
    closeSelectMenu();
    const menu=doc.createElement('div'),options=[...select.options],buttons=[];
    menu.setAttribute('data-overexile-select-menu','');
    menu.setAttribute('role','listbox');menu.setAttribute('tabindex','-1');
    menu.setAttribute('aria-label',select.getAttribute('aria-label')||select.labels?.[0]?.textContent?.trim()||t('Options'));
    const style=win.getComputedStyle(select);
    menu.style.fontFamily=style.fontFamily;menu.style.fontSize=style.fontSize;menu.style.lineHeight=style.lineHeight;
    const state={select,menu,options,rows:[],mode:effectiveMode,pathname:win.location.pathname};
    let group=null;
    for (const option of options) {
      if (dropdownOptionHidden(option)) continue;
      const parent=option.parentElement;
      if (parent?.tagName==='OPTGROUP'&&parent!==group) {
        group=parent;
        const label=doc.createElement('div');label.setAttribute('data-overexile-select-group','');
        label.textContent=parent.label;menu.append(label);
      }
      const button=doc.createElement('button');button.type='button';button.tabIndex=-1;
      button.setAttribute('role','option');button.setAttribute('aria-selected',String(option.selected));
      button.setAttribute('data-overexile-option-index',String(option.index));
      button.disabled=dropdownOptionDisabled(option);button.textContent=option.label;
      button.addEventListener('click',event=>chooseSelectOption(state,option,event));
      buttons.push(button);state.rows.push({option,button});menu.append(button);
    }
    const enabled=()=>buttons.filter(button=>!button.disabled);
    const focusButton=button=>{button?.focus({preventScroll:true});button?.scrollIntoView({block:'nearest'});};
    menu.addEventListener('keydown',event=>{
      if (!event.isTrusted||selectMenu!==state) return;
      const available=enabled(),index=available.indexOf(doc.activeElement);
      if (['ArrowUp','ArrowDown','Home','End'].includes(event.key)) {
        event.preventDefault();event.stopPropagation();
        const next=event.key==='Home'?0:event.key==='End'?available.length-1:
          Math.max(0,Math.min(available.length-1,index+(event.key==='ArrowUp'?-1:1)));
        focusButton(available[next]);
      } else if (event.key==='Escape'||event.key==='Tab') {
        if (event.key==='Escape') {event.preventDefault();event.stopPropagation();}
        closeSelectMenu(true);
      }
    });
    // A genuine HTML modal's top layer makes ordinary body children
    // inert. Mount inside it when applicable, without moving the select.
    (select.closest('dialog[open]')||doc.body).append(menu);
    selectMenu=state;
    positionSelectMenu([win.innerWidth,win.innerHeight],state.mode);
    if (selectMenu!==state) return;
    const initial=enabled().find(button=>button.getAttribute('aria-selected')==='true')||enabled()[0];
    if (initial) focusButton(initial);else menu.focus({preventScroll:true});
    update();
  }

  function installNativeListboxes() {
    if (!nativeListboxes) return;
    // Suppress only native mouse activation. The real site still sees
    // its original select and keeps ordinary closed arrow-key behavior.
    doc.addEventListener('mousedown',event=>{
      if (!event.isTrusted||event.button!==0) return;
      if (selectMenu&&!selectMenu.menu.contains(event.target)) closeSelectMenu();
      const select=dropdownSelect(event.target);
      pendingSelect=select;
      if (select) {event.preventDefault();select.focus({preventScroll:true});}
    },{capture:true,passive:false});
    doc.addEventListener('pointerdown',event=>{
      if (event.isTrusted&&selectMenu&&!selectMenu.menu.contains(event.target)&&
          !selectMenu.select.contains(event.target)) closeSelectMenu();
    },{capture:true,passive:true});
    doc.addEventListener('click',event=>{
      if (!event.isTrusted||event.button!==0||!pendingSelect) return;
      const select=pendingSelect;pendingSelect=null;
      if (select===dropdownSelect(event.target)) {event.preventDefault();openSelectMenu(select);}
    },{capture:true,passive:false});
    doc.addEventListener('keydown',event=>{
      if (!event.isTrusted||selectMenu) return;
      if (![' ','Enter','F4'].includes(event.key)&&!(event.altKey&&event.key==='ArrowDown')) return;
      const select=dropdownSelect(event.target);
      if (!select) return;
      event.preventDefault();event.stopPropagation();openSelectMenu(select);
    },{capture:true,passive:false});
    win.addEventListener('blur',()=>closeSelectMenu());
    doc.addEventListener('visibilitychange',()=>{if(doc.hidden)closeSelectMenu();});
  }

  function clickVisibleControl(button,viewport) {
    if (!button || button.disabled || button.getAttribute('aria-disabled')==='true' || !visible(button,viewport,true)) return false;
    const r=box(button,viewport);
    if (!button.contains(doc.elementFromPoint(r.x+r.width/2,r.y+r.height/2))) return false;
    button.click();
    return true;
  }

  function clickSiteControl(selector, viewport) {
    return [...doc.querySelectorAll(selector)].some(button=>clickVisibleControl(button,viewport));
  }

  function openSettings(target=controls) {
    const viewport=[win.innerWidth,win.innerHeight];
    if (!liveRoute() || preferredMode==='collapsed' || websiteLayout(viewport).dialog) return;
    const more=!clickSiteControl(SETTINGS_BUTTON,viewport);
    if (more && !clickSiteControl('button[data-testid="mobile-tab-more"],button[data-testid="desk-menu-button"]',viewport)) return;
    // The site loads its drawer asynchronously. Focus the requested field
    // once it exists, unless the user has already moved on.
    settingsRequest={target,more,until:Date.now()+3000};
    update();
  }

  function leaveSettingsTab() {
    settingsRequest=null;
    if (controls.hidden) return;
    controls.hidden=true;
    controls.parentElement?.removeAttribute('data-overexile-settings-active');
    settingsTab.removeAttribute('aria-current');
    if (nativeSettingsTab?.isConnected && !settingsTab.parentElement?.querySelector('[aria-current="page"]'))
      nativeSettingsTab.setAttribute('aria-current','page');
    nativeSettingsTab=null;
  }

  function selectSettingsTab(target=controls) {
    const pane=controls.parentElement;
    if (!pane) return;
    // Keep the site's current page mounted, including any unsaved edits.
    const current=settingsTab.parentElement.querySelector('button[aria-current="page"]');
    if (current && current!==settingsTab) {
      nativeSettingsTab=current;
      current.removeAttribute('aria-current');
    }
    setAttr(settingsTab,'aria-current','page');
    pane.setAttribute('data-overexile-settings-active','');
    controls.hidden=false;
    pane.scrollTop=0;
    if (pane.matches('nav')) settingsTab.scrollIntoView({block:'start'});
    target.focus({preventScroll:true});
    if (target!==controls) target.scrollIntoView({block:'center'});
  }

  // The site strips labels, roles and ID references from its outgoing
  // drawer. Reuse our form (and any pending edits) but put those attributes
  // back on the next mount, unless a newer translation already replaced them.
  const removedSettingsAttributes=[];
  function watchSettingsAttributes() {
    const observer=new MutationObserver(records=>{
      for (const {target,attributeName,oldValue} of records) {
        if (oldValue!==null && !target.hasAttribute(attributeName))
          removedSettingsAttributes.push([target,attributeName,oldValue]);
      }
    });
    const options={subtree:true,attributeOldValue:true,
      attributeFilter:['id','for','role','aria-labelledby','title','aria-label']};
    observer.observe(settingsTab,options);
    observer.observe(controls,options);
  }

  function mountSettings(viewport) {
    if (settingsRequest && Date.now()>settingsRequest.until) settingsRequest=null;
    if (settingsRequest?.more && clickSiteControl(SETTINGS_BUTTON,viewport))
      settingsRequest.more=false;
    const sheet=doc.querySelector(SETTINGS_SHEET);
    const reference=sheet?.querySelector('nav button[data-testid^="settings-nav-"]');
    const nav=reference?.parentElement;
    // The narrow sheet starts on a list of links without a second pane.
    // Keep our settings beside that list so the site still owns navigation.
    const pane=sheet?.querySelector('[data-testid^="settings-section-"]')?.parentElement ||
      (reference?.hasAttribute('data-settings-row') ? reference.closest('nav') : null);
    // Search replaces the navigation with results. Give the original
    // page back to Solved Exile on search, dismissal, or a new drawer.
    if (!controls.hidden && (controls.parentElement!==pane || settingsTab.parentElement!==nav ||
        !visible(sheet,viewport))) leaveSettingsTab();
    if (!nav || !pane) {
      settingsTab.remove();
      controls.remove();
      return;
    }
    if (removedSettingsAttributes.length && visible(sheet,viewport)) {
      for (const [node,name,value] of removedSettingsAttributes)
        if (!node.hasAttribute(name)) node.setAttribute(name,value);
      removedSettingsAttributes.length=0;
    }
    if (settingsTab.parentElement!==nav) {
      settingsTab.className=reference.className;
      nav.append(settingsTab);
    }
    if (controls.parentElement!==pane) pane.append(controls);
    if (settingsRequest && visible(sheet,viewport)) {
      const {target}=settingsRequest;
      settingsRequest=null;
      selectSettingsTab(target);
    }
  }

  const pickerAttempts=new WeakMap();
  const lockAttribute='data-overexile-game-lock';
  const savedHint='data-overexile-game-hint';
  const lockReason=game=>t('OverExile is following Path of Exile {game}',{game:game.slice(-1)});
  const lockFields=element=>['aria-disabled','title','tabindex',...(element.tagName==='A'?['href','role']:['disabled'])];
  function matchGameControls() {
    const other=selectedGame==='poe1'?'poe2':'poe1';
    const reason=lockReason(selectedGame);
    for (const element of doc.querySelectorAll(GAME_SWITCH[other]+SWITCH_GAME_LINK)) {
      // Retain the site's actual href, role and tab order if it clones a
      // toolbar section while this game switch is locked.
      if (!element.hasAttribute(lockAttribute))
        element.setAttribute(lockAttribute,JSON.stringify(lockFields(element).map(name=>element.getAttribute(name))));
      setAttr(element,'aria-disabled','true');
      // The Classic header displays its own tooltip. React can refresh the
      // native hint while the link is locked or just as it is unlocked.
      const hint=element.getAttribute('data-hint');
      if (hint!==null) {
        if (hint!==reason) {
          if (hint!==element.getAttribute('data-overexile-lock-hint')) setAttr(element,savedHint,hint);
          setAttr(element,'data-overexile-lock-hint',reason);
          setAttr(element,'data-hint',reason);
        }
        if (element.hasAttribute('title')) element.removeAttribute('title');
      } else setAttr(element,'title',reason);
      setAttr(element,'tabindex','-1');
      if (element.tagName==='A') {
        if (element.hasAttribute('href')) element.removeAttribute('href');
        setAttr(element,'role','link');
      } else if (element.tagName==='BUTTON'&&!element.disabled) element.disabled=true;
    }
    for (const element of doc.querySelectorAll(GAME_SWITCH[selectedGame])) {
      if (element.hasAttribute(lockAttribute)) {
        const previous=parseStoredJson(element.getAttribute(lockAttribute));
        if (element.hasAttribute(savedHint) && element.getAttribute('data-hint')===element.getAttribute('data-overexile-lock-hint'))
          setAttr(element,'data-hint',element.getAttribute(savedHint));
        element.removeAttribute(savedHint);
        element.removeAttribute('data-overexile-lock-hint');
        lockFields(element).forEach((name,index)=>{
          const value=previous?.[index];
          if (typeof value==='string') setAttr(element,name,value);
          else element.removeAttribute(name);
        });
        element.removeAttribute(lockAttribute);
      }
      if (!element.matches('button[aria-checked="false"], button[aria-pressed="false"]') || element.disabled) {
        pickerAttempts.delete(element);
        continue;
      }
      // Use the site's own selection action. Hydration may attach it to the
      // same button after the first attempt without replacing any markup.
      const now=Date.now();
      if (now-(pickerAttempts.get(element) || 0)>=350) {
        pickerAttempts.set(element,now);
        element.click();
      }
    }
  }

  function blockOtherGame(event) {
    const target=event.target;
    if (!(target instanceof win.Element)) return;
    const other=selectedGame==='poe1'?'poe2':'poe1';
    // Planner radiogroups navigate their own item arrays on arrow keys,
    // including disabled DOM radios.
    const radioKey=event.type.startsWith('key') &&
      ['ArrowLeft','ArrowRight','ArrowUp','ArrowDown','Home','End'].includes(event.key) &&
      target.closest(GAME_SWITCH[selectedGame])?.matches('[role="radio"]');
    if (!radioKey && (!target.closest(GAME_SWITCH[other]+SWITCH_GAME_LINK) ||
        (event.type.startsWith('key') && !['Enter',' ','Spacebar'].includes(event.key)))) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  }

  function fitToolbar(header,tablist,font) {
    // Match only the real desk toolbar and its two side groups.
    if (!header?.matches(DESK_HEADER)) return;
    const left=header.querySelector(':scope > .desk-tb-l');
    const right=header.querySelector(':scope > .desk-tb-r');
    if (!left||!right||!tablist) {
      header.removeAttribute('data-overexile-toolbar-wrap');
      toolbarFit={header:null,width:0,overlapSince:0};
      return;
    }
    const width=Math.round(rawRect(header)?.width||0);
    // Font and zoom changes can free or consume a row without resizing the window.
    if (toolbarFit.header!==header||toolbarFit.width!==width||toolbarFit.font!==font) {
      toolbarFit={header,width,font,overlapSince:0};
      header.removeAttribute('data-overexile-toolbar-wrap');
    }
    if (header.getAttribute('data-overexile-toolbar-wrap')==='true'||
        win.getComputedStyle(header).flexWrap==='wrap') return;
    const row=rawRect(tablist),bounds=rawRect(header);
    if (!row||!bounds) return;
    const overlap=[...left.querySelectorAll('button,a,input,select'),...right.querySelectorAll('button,a,input,select')]
      .some(element=>{
        const r=element.getBoundingClientRect(),s=win.getComputedStyle(element);
        if (!r.height||s.display==='none'||s.visibility!=='visible'||Number(s.opacity)===0) return false;
        return r.width<2||r.left<bounds.left-1||r.right>bounds.right+1||
          (r.left<row.right-1&&r.right>row.left+1&&r.top<row.bottom&&r.bottom>row.top);
      });
    if (!overlap) {toolbarFit.overlapSince=0;return;}
    if (readyUpdate && reloadButton && header.contains(reloadButton) && !reloadButton.hasAttribute('data-overexile-update-compact')) {
      reloadButton.setAttribute('data-overexile-update-compact','');
      toolbarFit.overlapSince=0;
      return;
    }
    // Wait for the site's own compact-label/resize pass. Only a genuine
    // continuing overlap justifies its familiar two-row arrangement.
    if (!toolbarFit.overlapSince) {
      toolbarFit.overlapSince=Date.now();
      win.setTimeout(schedule,200);
    } else if (Date.now()-toolbarFit.overlapSince>=200) {
      setAttr(header,'data-overexile-toolbar-wrap','true');
      reloadButton?.removeAttribute('data-overexile-update-compact');
    }
  }

  function reportBugButton() {
    const button=doc.createElement('button');
    button.type='button';
    button.setAttribute('data-overexile-report-bug','');
    bind(button,'title','Open the OverExile bug-report form in your browser');
    button.addEventListener('click',event=>{
      event.stopPropagation();
      if (!event.isTrusted || button.disabled || !visible(button,[win.innerWidth,win.innerHeight],true)) return;
      button.disabled=true;
      bugReportVersions(win).catch(()=>({})).then(versions=>post({type:'report-bug',...versions}))
        .finally(()=>{button.disabled=false;});
    });
    return button;
  }

  function refreshReloadButton() {
    if (!reloadButton) return;
    if (reloadButton.hasAttribute('data-overexile-update-ready')!==!!readyUpdate) {
      reloadButton.removeAttribute('data-overexile-update-compact');
      toolbarFit.header?.removeAttribute('data-overexile-toolbar-wrap');
      toolbarFit.overlapSince=0;
    }
    const label=readyUpdate?t('Update to OverExile v{version} and relaunch',{version:readyUpdate.version}):t('Reload OverExile');
    reloadButton.toggleAttribute('data-overexile-update-ready',!!readyUpdate);
    setAttr(reloadButton,'aria-label',label);
    setAttr(reloadButton,'title',label);
  }

  function setUpdateReady(version,token) {
    if (version===null&&token===null) {
      readyUpdate=null;
    } else {
      // Match the stable numeric release format accepted by the updater.
      // The opaque per-ready capability never enters the DOM or storage.
      if (typeof version!=='string'||version.length>62||typeof token!=='string'||
          token.length!==64||/[^a-f0-9]/.test(token)) return false;
      const parts=version.split('.');
      if (parts.length!==3||parts.some(part=>!part||part.length>20||
          /[^0-9]/.test(part)||(part.length>1&&part[0]==='0')||
          (part.length===20&&part>'18446744073709551615'))) return false;
      readyUpdate={version,token};
    }
    refreshReloadButton();
    update();
    return true;
  }

  function toolbarActions(header) {
    return header?.querySelector('.desk-tb-r') || header?.querySelector(
      '[data-testid="desk-toggle-inspector"],[data-testid="desk-menu-button"],[data-testid="header-more-button"]')?.parentElement;
  }

  function toolbarIcon(path) {
    const icon=svg('svg',{viewBox:'0 0 24 24',width:18,height:18,fill:'none',stroke:'currentColor',
      'stroke-width':2.2,'stroke-linecap':'round','stroke-linejoin':'round','aria-hidden':true,focusable:false});
    icon.append(svg('path',{d:path}));
    return icon;
  }

  // Take the button class from this header, never a generated CSS module
  // name from a previous release. Keep our own handlers, labels and focus.
  function styleToolbar(reference,look,width) {
    const dense=look==='phone' || (look==='classic' && width<1550);
    const pob=look==='nostalgia';
    const iconGuide=(look==='workstation' && width<1780) || (look==='classic' && width<1850) || pob || look==='phone';
    for (const button of versionControls.children) {
      if (button.tagName!=='BUTTON') continue;
      if (button.hasAttribute('data-overexile-track-guide') && !button.querySelector('svg'))
        button.prepend(toolbarIcon('M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1Zm0 0v14'));
      const icon=button.hasAttribute('data-overexile-report-bug') ||
        (button===reloadButton && (!readyUpdate || button.hasAttribute('data-overexile-update-compact'))) ||
        (button.hasAttribute('data-overexile-track-guide') && iconGuide && !button.hasAttribute('data-guide-update'));
      setAttr(button,'class',reference.classList[0]);
      setAttr(button,'data-oe-kit',pob?'pob':'wb');
      button.toggleAttribute('data-icon',icon);
      if (pob) {
        for (const attr of ['data-wb-kit','data-variant','data-size']) button.removeAttribute(attr);
      } else {
        setAttr(button,'data-wb-kit','button');
        setAttr(button,'data-variant',button.hasAttribute('data-guide-update')?'secondary':'quiet');
        setAttr(button,'data-size',dense?'dense':'standard');
      }
    }
  }

  function positionVersion(layout,viewport) {
    if (!versionControls) return;
    // Classic and Workstation use different containers for Save. Nostalgia
    // nests it in a clipped title field, so add our controls after the field.
    const save=layout.header?.querySelector('[data-testid="desk-save"][data-wb-kit="button"]');
    const title=layout.nostalgia && layout.header?.querySelector('[data-testid="build-file-title"]');
    const phone=layout.compact && layout.header?.querySelector('[data-testid="header-share-button"][data-wb-kit="button"]');
    const reference=save || phone || (title && layout.header.querySelector('[data-testid="pob-options"]'));
    // A strip faded to zero still owns its buttons and reserves their space.
    const banner=liveRoute() && [...doc.querySelectorAll('[data-testid="ptr-promo-banner"],[data-testid="ptr-active-banner"]')]
      .find(element=>visible(element,viewport) || (opacity.version===0 && box(element,viewport) &&
        win.getComputedStyle(element).visibility==='visible' && visible(element.parentElement,viewport)));
    const compact=!reference && banner?.tagName==='BUTTON' ? banner : null;
    if (compactVersionStrip && compactVersionStrip!==compact) {
      compactVersionStrip.removeAttribute('data-overexile-version-space');
      compactVersionStrip.style.removeProperty('--oe-version-room');
    }
    compactVersionStrip=compact;
    if (reference && reference.classList.length) {
      const after=save || phone?.parentElement || title.parentElement;
      if (after.nextElementSibling!==versionControls) after.after(versionControls);
      const look=title?'nostalgia':phone?'phone':layout.workstation?'workstation':'classic';
      setAttr(versionControls,'data-overexile-toolbar',look);
      setAttr(versionButton,'data-overexile-version','toolbar');
      if (modeSwitch.parentElement!==versionControls) versionControls.append(modeSwitch);
      styleToolbar(reference,look,viewport[0]);
      return;
    }
    if (versionControls.hasAttribute('data-overexile-toolbar')) {
      versionControls.removeAttribute('data-overexile-toolbar');
      for (const button of versionControls.children)
        for (const attr of ['data-oe-kit','data-icon','class','data-wb-kit','data-variant','data-size']) button.removeAttribute(attr);
    }
    if (compact) {
      // The entire collapsed revision strip is a site button. Reserve
      // space for our controls alongside the site's button.
      if (compact.nextElementSibling!==versionControls) {
        reloadButton.removeAttribute('data-overexile-update-compact');
        compact.after(versionControls);
      }
      setAttr(versionButton,'data-overexile-version','collapsed-strip');
      const width=versionControls.offsetWidth,height=versionControls.offsetHeight;
      setCss(compact,'--oe-version-room',(width+6)+'px');
      setAttr(compact,'data-overexile-version-space','');
      const bounds=compact.getBoundingClientRect();
      setPosition(versionControls,bounds.right+3,bounds.top+(bounds.height-height)/2);
      return;
    }
    const toggle=banner?.querySelector?.('[data-testid="ptr-banner-toggle"]');
    const siteRelease=banner?.querySelector?.('[data-testid="ptr-changelog-button"],[data-testid="ptr-open-current-build"]');
    const desk=toolbarActions(layout.header);
    // The phone header can expose Build actions without a Builds button or desktop tab strip.
    const toolbar=layout.nostalgia ? doc.querySelector('[data-testid="pob-top-band"] [data-testid="pob-character-controls"]') :
      visible(desk,viewport) ? desk : [...doc.querySelectorAll('header [data-testid="header-more-button"]')]
        .find(button=>visible(button,viewport,true))?.parentElement;
    const row=toggle?.parentElement || siteRelease?.parentElement || (liveRoute() && visible(toolbar,viewport) && toolbar);
    if (!row) {versionControls.remove();return;}
    if (versionControls.parentElement!==row) reloadButton.removeAttribute('data-overexile-update-compact');
    setAttr(versionButton,'data-overexile-version',banner?'revision-strip':'toolbar');
    versionControls.style.removeProperty('left');
    versionControls.style.removeProperty('top');
    if (toggle && toggle.previousElementSibling!==versionControls) toggle.before(versionControls);
    else if (!toggle && versionControls.parentElement!==row) row.append(versionControls);
  }

  function positionControls(layout, viewport) {
    positionVersion(layout,viewport);
    for (const notice of doc.querySelectorAll('body > [data-overexile-guide-notice]')) {
      setCss(notice,'--oe-notice-top',Math.max(12,(rawRect(layout.header)?.bottom || 0) + 6) + 'px');
    }
    if (readyUpdate && reloadButton?.isConnected) {
      const r=rawRect(versionControls);
      if (r && (r.left<0 || r.right>viewport[0]))
        setAttr(reloadButton,'data-overexile-update-compact','');
    }
    const header=layout.header;
    const compare=sectionTab(layout.nav,'compare');
    const compareRect=visible(compare,viewport)?rawRect(compare):null;
    const legacy=layout.nostalgia ? doc.querySelector('[data-testid="pob-mode-history"]') : null;
    const reference=compareRect?compare:legacy || header?.querySelector('button');
    let font;
    if (reference) {
      const computed=win.getComputedStyle(reference);
      font=computed.fontSize+' '+computed.fontFamily;
      setCss(doc.documentElement,'--oe-font',computed.fontFamily);
      setCss(doc.documentElement,'--oe-font-size',computed.fontSize);
      setCss(doc.documentElement,'--oe-line-height',computed.lineHeight);
    }
    if (compareRect)
      setCss(modeSwitch,'--oe-trigger-height',Math.max(24,Math.min(44,Math.round(compareRect.height)))+'px');
    const tablist=compare?.closest('nav[role="tablist"]');
    // Classic now measures its own More overflow inside the tablist. Keep
    // our switch in the actions group even when Compare is off the edge.
    const classic=header?.querySelector('[data-testid="desk-build-menu-button"]');
    const grouped=versionControls?.hasAttribute('data-overexile-toolbar');
    const anchor=grouped ? null : !classic&&compareRect&&tablist&&compare.parentElement===tablist ? compare :
      visible(legacy,viewport) ? legacy : null;
    const tools=layout.compact || grouped ? (versionControls?.isConnected?versionControls:header) :
      layout.workstation || classic ? toolbarActions(header) : null;
    if (anchor || tools) {
      if (anchor && anchor.nextElementSibling!==modeSwitch) anchor.after(modeSwitch);
      if (!anchor && modeSwitch.parentElement!==tools) {
        if (layout.compact || grouped) tools.append(modeSwitch);
        else tools.prepend(modeSwitch);
      }
      setAttr(modeSwitch,'data-overexile-anchor','toolbar');
      modeSwitch.style.removeProperty('left');
      modeSwitch.style.removeProperty('top');
      fitToolbar(header,tablist,font);
    } else {
      // Compact or unfamiliar layouts can omit the tab strip entirely.
      if (header) fitToolbar(header,null);
      if (modeSwitch.parentElement!==doc.body) doc.body.append(modeSwitch);
      setAttr(modeSwitch,'data-overexile-anchor','fallback');
      const bounds=rawRect(modeSwitch);
      if (bounds) {
        const visibleHeader=rawRect(header)||rawRect([...doc.querySelectorAll('header')].find(e=>visible(e,viewport)));
        const left=Math.max(4,viewport[0]-bounds.width-6);
        const top=Math.max(4,Math.min(viewport[1]-bounds.height-4,(visibleHeader?.bottom||0)+6));
        setPosition(modeSwitch,left,top);
      }
    }
  }

  function positionPlanHit(centre,panels) {
    const pieces=subtractRects(centre,panels);
    if (!pieces||!pieces.length) return false;
    Object.assign(planHitLayer.style,{left:centre.x+'px',top:centre.y+'px',width:centre.width+'px',height:centre.height+'px'});
    const key=JSON.stringify([centre,pieces]);
    if (key!==planPiecesKey) {
      const children=pieces.map(r=>{
        const piece=doc.createElement('div');
        piece.setAttribute('data-overexile-plan-piece','');
        Object.assign(piece.style,{left:(r.x-centre.x)+'px',top:(r.y-centre.y)+'px',width:r.width+'px',height:r.height+'px'});
        return piece;
      });
      planHitLayer.replaceChildren(...children);
      planPiecesKey=key;
    }
    return true;
  }

  function ascendancyPlanKey(build) {
    return build ? JSON.stringify([realmPrefix(win.location.pathname,selectedGame),build.id,build.name,
      build.tree_version,build.ascendancy||'',build.nodes,build.weapon_sets]) : '';
  }

  function svg(tag,attributes={}) {
    const element=doc.createElementNS('http://www.w3.org/2000/svg',tag);
    for (const [key,value] of Object.entries(attributes)) element.setAttribute(key,String(value));
    return element;
  }

  function ascendancyMap(guide,highlight,label) {
    const map=svg('svg',{viewBox:'0 0 100 100',role:'img','aria-label':label});
    for (const path of guide.paths) {
      map.append(svg('polyline',{
        points:path.points.map(p=>p.map(v=>(v*100).toFixed(3)).join(',')).join(' '),
        fill:'none',stroke:path.selected?highlight:'currentColor',
        'stroke-width':path.selected?1.4:.65,opacity:path.selected?1:.35,
        'stroke-linecap':'round','stroke-linejoin':'round'
      }));
    }
    for (const node of guide.nodes) {
      const radius=node.start?2.7:node.notable?2.8:1.65;
      const marker=svg('circle',{
        cx:node.x*100,cy:node.y*100,r:radius,
        fill:node.selected?highlight:'var(--oe-panel, Canvas)',
        stroke:node.selected?highlight:'currentColor',
        'stroke-width':node.selected?1.1:.55,opacity:node.observed===false ? .35 : (node.selected||node.start?1:.62),
        ...(node.observed===false?{'stroke-dasharray':'1 .8'}:{}),
        'data-overexile-ascendancy-node':'','data-selected':node.selected,
      });
      const title=svg('title');
      const name=node.name||t('Passive');
      title.textContent=node.selected?t('{name} — planned',{name}):name;
      marker.append(title);map.append(marker);
    }
    return map;
  }

  function setObservedAscendancy(data,sourceRevision) {
    if (data==null) {
      if (observedWheel) { observedWheel=null; wheelCard?.remove(); wheelPaint=''; schedule(); }
      return true;
    }
    update();
    if (sourceRevision!==revision || effectiveMode!=='game' || !Number.isFinite(data.x) ||
        data.x<0 || data.x>1 || typeof data.session!=='string' || data.session.length>96 ||
        !Array.isArray(data.names) || !data.names.length || data.names.length>12 ||
        data.names.some(s=>typeof s!=='string'||!s.length||s.length>160)) return false;
    const diagram=normalizeAscendancyGuide(data.diagram);
    if (!diagram) return false;
    observedWheel={diagram,names:data.names,session:data.session,x:data.x,revision:sourceRevision,
      tooltip:Array.isArray(data.tooltip)&&data.tooltip.length===4&&data.tooltip.every(Number.isFinite)?data.tooltip:null};
    schedule();
    return true;
  }

  // Identical wheel layouts alone cannot distinguish replacement skills.
  // Only use a recent last-played profile that agrees with the observed wheel.
  function sharedWheelChoice() {
    if (!observedWheel || observedWheel.names.length<2) return null;
    const name=currentCharacter?.lastPlayedAscendancy?.();
    return observedWheel.names.includes(name) ? {name,session:observedWheel.session} : null;
  }

  function positionAscendancyCard(mode,centre,viewport,nodeTip) {
    const wheel=observedWheel;
    const player=sharedWheelChoice();
    if (!showAscendancyCard || !wheel || !ascendancyGuide ||
        (player ? player.name===ascendancyGuide.name : wheel.names.includes(ascendancyGuide.name)) ||
        mode!=='game' || cameraSync || !centre || centre.width<155 ||
        wheel.revision!==revision || opacity.projection===0) {
      if (wheelCard?.isConnected) wheelCard.remove();
      return null;
    }
    if (!wheelCard) {
      wheelCard=doc.createElement('aside');
      wheelCard.setAttribute('data-overexile-wheel','');
    }
    const paint=JSON.stringify([ascendancyGuide,highlightColors.missing,i18n.locale]);
    if (paint!==wheelPaint) {
      wheelPaint=paint;
      const section=doc.createElement('section'), heading=doc.createElement('strong'), name=doc.createElement('div');
      heading.textContent=t('Guide ascendancy');
      name.textContent=ascendancyGuide.name;
      section.append(heading,name,ascendancyMap(ascendancyGuide,highlightColors.missing,heading.textContent));
      wheelCard.replaceChildren(section);
    }
    if (!wheelCard.isConnected) doc.body.append(wheelCard);
    const width=Math.min(160,centre.width-12);
    const left=wheel.x*viewport[0] < centre.x+centre.width/2 ? centre.x+centre.width-width-6 : centre.x+6;
    const style=(key,value)=>{if(wheelCard.style[key]!==value) wheelCard.style[key]=value;};
    style('width',Math.round(width)+'px');
    style('left',Math.round(left)+'px');
    style('top',Math.round(centre.y+Math.min(centre.height*0.3,Math.max(0,centre.height-wheelCard.offsetHeight-5)))+'px');
    const rect=box(wheelCard,viewport);
    const overlap=r=>rect&&r&&rect.x<r.x+r.width&&rect.x+rect.width>r.x&&rect.y<r.y+r.height&&rect.y+rect.height>r.y;
    const tip=wheel.tooltip;
    const covered=overlap(nodeTip)|| (tip&&overlap({x:tip[0]*viewport[0],y:tip[1]*viewport[1],
      width:(tip[2]-tip[0])*viewport[0],height:(tip[3]-tip[1])*viewport[1]}));
    style('visibility',covered?'hidden':'visible');
    return covered?null:rect;
  }

  function suspendPassiveRoute(options) {
    passiveScope.scores?.suspend(options);
    passiveCandidates=null;passiveChoice=null;passiveTarget=null;passiveRoute=undefined;
  }

  function resetPassiveGuide() {
    suspendPassiveRoute({keepPending:!currentAscendancyPlanKey || passivePlanKey===currentAscendancyPlanKey});
    guidanceSteps=null;
    passivePlanKey='';passiveTargets=[];passivePaused=false;
    passiveCard?.remove();
  }

  function setPassiveCandidates(options,sourceRevision,off=false) {
    // A late host reply can still have the last visible revision.
    if (nativeTreeOpening===null) return false;
    update();
    if (sourceRevision!==revision||!passivePlanKey||effectiveMode!=='game'||off!==passiveScope.off||
        !Array.isArray(options?.unspent)||options.unspent.length>MAX_NODES||!options.unspent.every(validNode)||
        !Array.isArray(options.routes)||options.routes.length>MAX_MARKERS) return false;
    const ids=new Set(options.unspent),targets=new Set(passiveTargets.map(t=>t.id));
    const guide=new Set(currentPassiveNodes);
    if (ids.size!==options.unspent.length||!options.unspent.every(id=>guide.has(id))) return false;
    if (off) {
      if (!Array.isArray(options.allocated)||options.allocated.length>MAX_NODES||
          !options.allocated.every(id=>validNode(id)&&!guide.has(id))) return false;
      const spent=new Set(options.allocated),seen=new Set();
      if (spent.size!==options.allocated.length) return false;
      for (const route of options.routes) {
        if (!validNode(route?.id)||targets.has(route.id)||seen.has(route.id)||
            typeof route.name!=='string'||!route.name.trim()||route.name.length>512||
            !Array.isArray(route.path)||!route.path.length||route.path.length>MAX_NODES||
            guide.has(route.path.at(-1))||new Set(route.path).size!==route.path.length||
            !route.path.every(id=>validNode(id)&&!spent.has(id)&&(!guide.has(id)||ids.has(id)))) return false;
        seen.add(route.id);
      }
    } else if (options.allocated!==undefined||!options.routes.every(route=>targets.delete(route?.id)&&
        Array.isArray(route.path)&&route.path.length>0&&route.path.length<=ids.size&&route.path.every(id=>ids.has(id)))) return false;
    // Preserve object identity for the scorer only after the host confirms
    // the same allocations and paths in this opening and scope.
    if (JSON.stringify(options)!==JSON.stringify(passiveScope.options)) passiveScope.options=options;
    if (passiveCandidates!==passiveScope.options) {
      passiveCandidates=passiveScope.options;
      schedule();
    }
    return true;
  }

  function treeVisible() {
    // On KDE the mounted browser itself stays visible between game panels.
    return !doc.hidden && (!releaseCapture || nativeTreeOpening!==null);
  }

  function passiveTreeOpen() {
    return nativeTreeOpening!==null && !doc.hidden && effectiveMode==='game' && !passivePaused;
  }

  function followPassiveGuide(mode,build,model,player) {
    if (nativeTreeOpening===null || doc.hidden || passivePaused || !passiveCandidates ||
        !passiveScope.scores || mode!=='game' || cameraSync) return;
    passiveChoice=passiveScope.scores.read(model,build,passiveCandidates,passivePriority,passivePlanKey,player?.session,passiveTreeOpen);
    const target=passiveChoice?.id??null;
    if (target!==passiveTarget) {passiveTarget=target;passiveRoute=undefined;}
  }

  function setPassiveGuide(targets,sourceRevision,steps) {
    update();
    if (sourceRevision!==revision) return false;
    if (targets==null) {resetPassiveGuide();schedule();return true;}
    if (!currentAscendancyPlanKey||!Array.isArray(targets)||targets.length>MAX_MARKERS||
        !targets.every(n=>Number.isSafeInteger(n?.id)&&n.id>=0&&typeof n.name==='string'&&
          n.name.length>0&&n.name.length<=512&&[0,1,2].includes(n.set))) return false;
    passivePlanKey=currentAscendancyPlanKey;
    passiveTargets=targets;
    guidanceSteps=guidance?.open && Array.isArray(steps) && steps.length<=MAX_NODES &&
      steps.every(n=>Array.isArray(n) && validNode(n[0]) && typeof n[1]==='string' && n[1].length<=512 &&
        Array.isArray(n[2]) && n[2].length<=MAX_NODES && n[2].every(id=>id===0 || validNode(id))) ? steps : null;
    if (!passiveScope.off && !targets.some(n=>n.id===passiveTarget)) {passiveTarget=null;passiveRoute=undefined;}
    schedule();
    return true;
  }

  function setPassiveRoute(target,route,sourceRevision) {
    update();
    if (sourceRevision!==revision||!passivePlanKey||target!==passiveTarget||effectiveMode!=='game') return false;
    if (route!==null && (!Number.isSafeInteger(route?.remaining)||route.remaining<0||
        typeof route.estimated!=='boolean'||(route.remaining>0&&typeof route.next!=='string'))) return false;
    passiveRoute=route;
    schedule();
    return true;
  }

  function paintPassiveCard() {
    const modes=[['dps','DPS'],['defence',t('Defenses')],['both',t('Best of both')]];
    // Keep the controls mounted across calculations so keyboard focus and
    // pointer clicks survive a new recommendation.
    if (!passiveCard.firstChild) {
      const group=doc.createElement('div');
      group.setAttribute('role','group');
      for (const [mode] of modes) {
        const button=doc.createElement('button');
        button.type='button';
        button.setAttribute('data-passive-priority',mode);
        button.addEventListener('click',event=>{
          event.stopPropagation();
          passivePriority=mode;passivePaused=false;
          try {storage()?.setItem(passivePref,mode);} catch {}
          update();
        });
        group.append(button);
      }
      const pause=doc.createElement('button');
      pause.type='button';pause.textContent='×';
      pause.setAttribute('data-passive-clear','');
      pause.addEventListener('click',event=>{
        event.stopPropagation();
        // Cancel unfinished work. Completed scores are still valid on
        // resume if the guide, calculation and spent points are unchanged.
        passiveScope.scores?.suspend();
        passivePaused=true;passiveChoice=null;passiveTarget=null;passiveRoute=undefined;
        update();
      });
      const scope=doc.createElement('button');
      scope.type='button';
      scope.setAttribute('role','switch');
      scope.setAttribute('data-passive-scope','');
      scope.append(doc.createElement('span'),switchTrack(),doc.createElement('span'));
      scope.addEventListener('click',event=>{
        event.stopPropagation();
        suspendPassiveRoute();
        passiveScope=passiveScopes[Number(!passiveScope.off)];
        try {storage()?.setItem(passiveScopePref,String(passiveScope.off));} catch {}
        update();
      });
      passiveCard.append(group,pause,scope,doc.createElement('output'));
    }
    const [group,pause,scope,output]=passiveCard.children;
    group.setAttribute('aria-label',t('Choose a route by gain per point'));
    for (const [index,[mode,title]] of modes.entries()) {
      const button=group.children[index];
      button.textContent=title;
      button.setAttribute('aria-pressed',String(!passivePaused && passivePriority===mode));
    }
    pause.hidden=passivePaused;
    pause.setAttribute('aria-label',pause.title=t('Pause guidance'));
    scope.firstElementChild.textContent=t('On build');
    scope.lastElementChild.textContent=t('Off build');
    scope.setAttribute('aria-checked',String(passiveScope.off));
    scope.setAttribute('aria-label',t('Off build'));

    const target=(passiveScope.off?passiveCandidates?.routes:passiveTargets)?.find(n=>n.id===passiveTarget);
    output.replaceChildren();
    if (passivePaused) output.textContent=t('Guidance paused');
    else if (!passiveCandidates && passiveScope.options) output.textContent=t('Aligning visible tree…');
    else if (!passiveCandidates||passiveChoice?.pending) {
      output.textContent=t('Comparing routes…');
      if (passiveChoice?.done) output.append(' '+passiveChoice.done+' / '+passiveCandidates.routes.length);
    }
    else if (passiveChoice?.unavailable) output.textContent=t('Could not compare this loadout.');
    else if (passiveChoice?.noGain) output.textContent=t('No measured upgrade for this priority.');
    else if (!target) {
      if (!passiveCandidates.routes.length && (passiveScope.off||!passiveTargets.length))
        output.textContent=t('No reachable notables');
      else if (passiveCandidates.routes.length===0)
        output.textContent=passiveCandidates.unspent.length?t('Pan to a connected, allocated passive in the guide.'):t('Allocated');
      else output.textContent=t('Next passive');
    } else {
      if (passiveRoute?.remaining) {
        const {remaining:count,estimated}=passiveRoute;
        const cost=doc.createElement('span');
        cost.textContent=estimated ? (count===1?t('Up to 1 point'):t('Up to {count} points',{count})) :
          (count===1?t('1 point left'):t('{count} points left',{count}));
        output.append(cost);
      }
      const name=doc.createElement('strong');
      name.textContent=target.name+(target.set===1?' · I':target.set===2?' · II':'');
      output.append(name);
      if (passiveChoice?.id===target.id && passiveRoute?.remaining!==0) {
        const score=doc.createElement('small');
        if (passiveChoice.nearest) score.textContent=t('Nearest reachable notable');
        else score.textContent=Object.entries(passiveChoice.gains).map(([key,value])=>{
          const gain=value.toLocaleString(i18n.locale,{maximumSignificantDigits:3,signDisplay:'exceptZero'});
          const metric=key==='dps'?'DPS':key==='life'?t('Life'):'EHP';
          return t('{gain}% {metric}',{gain,metric});
        }).join(' · ');
        output.append(score);
      }
      if (passiveRoute===undefined) output.append(t('Aligning visible tree…'));
      else if (!passiveRoute) output.append(t('Pan to a connected, allocated passive in the guide.'));
      else if (!passiveRoute.remaining) output.append(t('Allocated'));
      else output.append('① '+passiveRoute.next);
    }
  }

  function positionPassiveCard(mode,centre,viewport,hud,panels,rects) {
    if (nativeTreeOpening===null||mode!=='game'||cameraSync||!passivePlanKey||!centre||centre.width<220||
        !opacity.tree||!opacity.projection||panels.length>=MAX_REGIONS||rects.length+5>MAX_REGIONS) {
      passiveCard?.remove();return;
    }
    if (!passiveCard) {
      passiveCard=doc.createElement('aside');
      passiveCard.setAttribute('data-overexile-passives','');
    }
    const paint=JSON.stringify([passiveTargets,passiveTarget,passiveRoute,passivePaused,passivePriority,passiveChoice,passiveScope.off,
      passiveCandidates?.routes.length,passiveCandidates?.unspent.length,i18n.locale]);
    if (paint!==passivePaint) {passivePaint=paint;paintPassiveCard();}
    if (!passiveCard.isConnected) doc.body.append(passiveCard);
    const left=centre.x+12, width=Math.min(290,centre.width-24);
    let top=centre.y+8;
    for (const h of hud) if (h.x<left+width && h.x+h.width>left && h.y<centre.y+centre.height/3)
      top=Math.max(top,h.y+h.height+8);
    setPosition(passiveCard,left,top);
    setCss(passiveCard,'max-width',width+'px');
    const r=box(passiveCard,viewport);
    // Yield to site menus, tooltips and the expanded ascendancy wheel.
    const covered=!r||r.y+r.height>centre.y+centre.height||panels.some(p=>
      r.x<p.x+p.width && r.x+r.width>p.x && r.y<p.y+p.height && r.y+r.height>p.y);
    setCss(passiveCard,'visibility',covered?'hidden':'visible');
    if (covered) return;
    panels.push(r);
    for (const button of passiveCard.querySelectorAll('button:not([hidden])')) addRect(rects,button,viewport);
  }

  function clearAscendancyGuide() {
    if (!ascendancyGuide) return;
    ascendancyGuide=null;
    ascendancyGuidePlanKey='';
  }

  function setAscendancyGuide(data,sourceRevision) {
    // The diagram belongs to the current verified planner selection,
    // never a delayed result from another build, realm or document.
    update();
    if (sourceRevision!==revision||(!currentAscendancyPlanKey&&data!=null)) return false;
    const normalized=normalizeAscendancyGuide(data);
    if (!normalized) {
      clearAscendancyGuide();
      schedule();
      return data==null;
    }
    if (ascendancyGuidePlanKey===currentAscendancyPlanKey&&
        JSON.stringify(ascendancyGuide)===JSON.stringify(normalized)) return true;
    ascendancyGuide=normalized;
    ascendancyGuidePlanKey=currentAscendancyPlanKey;
    schedule();
    return true;
  }

  function setStatus(text) {
    nativeStatus = boundedText(text, 180);
    refreshStatus();
  }

  function refreshStatus() {
    if (!controls) return;
    const text = t(boundedText(win.__overexileImportError,180) ||
      (restore ? 'Opening imported build…' : cameraSync ? 'Aligning planner camera to the game…' :
        layoutNotice || nativeStatus));
    if (statusNode.textContent !== text) statusNode.textContent = text;
    if (statusNode.title !== text) statusNode.title = text;
  }

  function toggleAllocated() {
    showAllocated = !showAllocated;
    try { storage()?.setItem(SHOW_ALLOCATED_PREF,String(showAllocated)); } catch (_) {}
    update();
  }

  function siteTreeGeometry(layout,viewport) {
    const canvas = layout.canvas;
    const stage = canvas?.parentElement;
    if (!layout.tree || layout.dialog || !canvas ||
        stage?.getAttribute('data-testid') !== 'tree-input-surface') return null;
    const rect = rawRect(canvas);
    const stageRect = box(stage, viewport);
    if (!rect || !stageRect || !canvas.width || !canvas.height ||
        canvas.width * canvas.height > MAX_CAPTURE_PIXELS) return null;
    // The WebGL renderer keeps the tree in a sibling of the transparent
    // text canvas. During a resize the two buffers can be a frame apart.
    const split = canvas.dataset.treeGlOverlay === '1';
    const base = split ? stage.querySelector(':scope > canvas[data-tree-gl="passive"]') : canvas;
    if (split && (!base || base.width !== canvas.width || base.height !== canvas.height ||
        !sameRect(rawRect(base),rect))) return null;
    return {
      canvas, base, stage, viewport,
      rect: {x:rect.x,y:rect.y,width:rect.width,height:rect.height},
      stage_rect: stageRect
    };
  }

  function siteTreeContext() {
    const viewport = [win.innerWidth, win.innerHeight];
    const layout = websiteLayout(viewport);
    const geometry = siteTreeGeometry(layout,viewport);
    return geometry && {
      ...geometry,
      blocked_rects: regions(layout, viewport, hudRects(layout, viewport)).input
    };
  }

  function frameFingerprint(canvas) {
    try {
      const sample = doc.createElement('canvas');
      const scale = 128 / Math.max(canvas.width,canvas.height);
      sample.width = Math.max(1,Math.round(canvas.width*scale));
      sample.height = Math.max(1,Math.round(canvas.height*scale));
      const context = sample.getContext('2d', {willReadFrequently:true});
      context.drawImage(canvas, 0, 0, sample.width, sample.height);
      const pixels = context.getImageData(0,0,sample.width,sample.height).data;
      let hash = 2166136261, colorful = 0;
      for (let i=0;i<pixels.length;i++) {
        hash = Math.imul(hash ^ pixels[i], 16777619);
        if (i%4 === 3 && pixels[i] > 0 && pixels[i-3]+pixels[i-2]+pixels[i-1] > 48) colorful++;
      }
      if (colorful < 20) return null; // not a rendered tree yet
      return `${canvas.width}x${canvas.height}:${hash >>> 0}`;
    } catch (_) { return null; }
  }

  function plannerTargets(tree) {
    try {
      const targets=win.__seTreeDebug?.getHoverTargets?.();
      if (!Array.isArray(targets) || targets.length>20000) return [];
      const r=tree.rect;
      return targets.filter(t=>t && !t.ascendancyName && validNode(Number(t.id)) &&
        Number.isFinite(t.x) && Number.isFinite(t.y) && containsPoint(r,t.x,t.y));
    } catch (_) { return []; }
  }

  // WebGL keeps full-color art underneath the score dots, even in high
  // contrast mode. Copy only the renderer's scored centers and the labels
  // it actually drew on the transparent overlay. Never infer scores by hue.
  function splitPowerLayer(tree,targets) {
    const power=win.__seTreeDebug?.getNodePower?.();
    if (!power?.active || power.mode!==powerMode() || !power.nodes || !Array.isArray(power.labels)) return null;
    const labels=new Set(power.labels.map(String));
    const layer=doc.createElement('canvas');
    layer.width=tree.base.width;layer.height=tree.base.height;
    const ctx=layer.getContext('2d'),r=tree.rect;
    ctx.scale(layer.width/r.width,layer.height/r.height);
    ctx.translate(-r.x,-r.y);
    const captions=[];
    ctx.save();
    ctx.beginPath();
    let count=0;
    for (const {id,x,y,size,scale} of targets) {
      const radius=size*scale/2, intensity=power.nodes[id]?.intensity;
      if (!Number.isFinite(intensity) || intensity<=0 || !(radius>0 && radius<=64)) continue;
      ctx.moveTo(x+radius,y);
      ctx.arc(x,y,radius,0,2*Math.PI);
      if (labels.has(String(id))) captions.push([x,y,radius]);
      count++;
    }
    if (!count) return null;
    ctx.clip();
    ctx.drawImage(tree.base,r.x,r.y,r.width,r.height);
    ctx.restore();
    if (captions.length) {
      ctx.beginPath();
      for (const [x,y,radius] of captions) ctx.rect(x-36,y-2*radius-32,72,radius+32);
      ctx.clip();
      ctx.drawImage(tree.canvas,r.x,r.y,r.width,r.height);
    }
    return layer;
  }

  function captureTree(maxSide = 1600, knownFrame = null, power = false) {
    update();
    if (!markerBuildKey || !liveRoute()) return null;
    const tree = siteTreeContext();
    if (!tree) return null;
    try {
      const split=tree.base!==tree.canvas;
      const fingerprint = frameFingerprint(tree.base);
      if (!fingerprint) {
        // Chromium can discard a presented GL buffer when the planner is
        // hidden again. Request a fresh draw and let the host retry.
        if (split) win.__seTreeDebug?.repaintWithoutCaches?.();
        return null;
      }
      const source = doc.createElement('canvas');
      source.width = tree.canvas.width; source.height = tree.canvas.height;
      if (split) source.getContext('2d').drawImage(tree.base, 0, 0);
      source.getContext('2d').drawImage(tree.canvas, 0, 0);
      const side = Math.max(480,Math.min(1920,Number.isFinite(maxSide)?Math.round(maxSide):1600));
      const scale = Math.min(1,side / Math.max(source.width,source.height));
      const image = doc.createElement('canvas');
      image.width = Math.max(1,Math.round(source.width*scale));
      image.height = Math.max(1,Math.round(source.height*scale));
      image.getContext('2d').drawImage(source,0,0,image.width,image.height);
      const data_url = image.toDataURL('image/png');
      if (!data_url.startsWith('data:image/png;base64,') || data_url.length > 6*1024*1024) return null;
      const powerState=readNodePower(tree.viewport);
      const powerRequested=power===true&&powerState.node_power&&!powerState.node_power_loading;
      const metadata = {revision,width:image.width,height:image.height,viewport:tree.viewport,
        rect:tree.rect,stage_rect:tree.stage_rect,blocked_rects:tree.blocked_rects};
      const previous = siteSnapshots.at(-1);
      // A stationary hidden planner does not need to be geometrically
      // registered or sent across IPC again. Compare the exact encoded
      // bitmap as well as the input fingerprint; a tiny new highlight must
      // not be treated as an unchanged camera just because it was small.
      if (previous && previous.frame_id===knownFrame && previous.revision===revision &&
          !previous.consumed && previous.fingerprint===fingerprint && previous.data_url===data_url &&
          previous.powerRequested===powerRequested&&previous.powerKey===powerState.node_power_key &&
          sameRect(previous.rect,tree.rect) && sameRect(previous.stage_rect,tree.stage_rect)) {
        previous.at=Date.now();
        source.width=1;source.height=1;
        return {...metadata,frame_id:previous.frame_id,unchanged:true};
      }
      const targets=split?plannerTargets(tree):[];
      if (targets.length) {
        // Bound the sample sent to the host. Its registration checks the
        // positions against both the pinned graph and this frame's pixels.
        const stride=Math.ceil(targets.length/64),r=tree.rect;
        metadata.planner_targets=targets.filter((_,i)=>i%stride===0).map(({id,x,y})=>
          [Number(id),(x-r.x)*image.width/r.width,(y-r.y)*image.height/r.height]);
      }
      let powerSource=null,power_data_url=null;
      if (powerRequested && split) {
        powerSource=splitPowerLayer(tree,targets);
      } else if (powerRequested) {
        // The private source bitmap is exact renderer evidence. Extract a
        // transparent effect copy, not a second calculation of node power.
        const pixels=source.getContext('2d').getImageData(0,0,source.width,source.height);
        const effect=extractNodePowerPixels(pixels.data,source.width,source.height,
          source.width/tree.rect.width,source.height/tree.rect.height);
        if(effect) {
          powerSource=doc.createElement('canvas');
          powerSource.width=source.width;powerSource.height=source.height;
          const pc=powerSource.getContext('2d');
          pc.putImageData(new win.ImageData(effect,source.width,source.height),0,0);
        }
      }
      if (powerSource) {
        // Geometry can register a 1920px image, but the sparse effect
        // contains small text and antialiased rings. Preserve its native
        // renderer pixels instead of downsampling those labels twice.
        let effectExport=powerSource;
        const effectScale=Math.min(1,4096/Math.max(source.width,source.height));
        if(effectScale<1) {
          effectExport=doc.createElement('canvas');
          effectExport.width=Math.max(1,Math.round(source.width*effectScale));
          effectExport.height=Math.max(1,Math.round(source.height*effectScale));
          effectExport.getContext('2d').drawImage(powerSource,0,0,effectExport.width,effectExport.height);
        }
        const encoded=effectExport.toDataURL('image/png');
        if(encoded.startsWith('data:image/png;base64,')&&encoded.length<=2*1024*1024)
          power_data_url=encoded;
        else {powerSource.width=1;powerSource.height=1;powerSource=null;}
      }
      const frame_id = ++siteFrameCounter;
      // This private bitmap and the exported downsample are from the same
      // render. Never project a subsequently panned live canvas.
      const frame = {frame_id,revision,source,fingerprint,data_url,powerSource,powerRequested,
        powerKey:powerState.node_power_key,rect:tree.rect,
        stage_rect:tree.stage_rect, at:Date.now(), consumed:false};
      for (const old of siteSnapshots.slice(0,-1)) {
        old.source.width=1;old.source.height=1;
        if(old.powerSource){old.powerSource.width=1;old.powerSource.height=1;}
      }
      siteSnapshots = [...siteSnapshots.slice(-1), frame];
      return {...metadata,frame_id,data_url,...(power_data_url?{power_data_url}:{})};
    } catch (_) { return null; }
  }

  function sameRect(a,b) {
    return !!a && !!b && ['x','y','width','height'].every(k =>
      Number.isFinite(a[k]) && Number.isFinite(b[k]) && Math.abs(a[k]-b[k]) <= 0.5);
  }

  function currentActionTree(sourceRevision, frame_id, cameraOnly = false) {
    update();
    if ((cameraOnly?!transparentMode(effectiveMode):effectiveMode!=='planning') ||
        !markerBuildKey || sourceRevision !== revision) return null;
    const last = siteSnapshots.at(-1);
    const tree = siteTreeContext();
    if (!last || last.frame_id !== frame_id || last.revision !== revision || last.consumed ||
        Date.now()-last.at > CAPTURE_ACTION_TTL || !tree ||
        !sameRect(last.rect,tree.rect) || !sameRect(last.stage_rect,tree.stage_rect) ||
        frameFingerprint(tree.base) !== last.fingerprint) return null;
    return {tree,last};
  }

  function dispatchPointer(stage,type,x,y,buttons,dx=0,dy=0) {
    const EventType = type.startsWith('pointer') ? win.PointerEvent : win.MouseEvent;
    stage.dispatchEvent(new EventType(type,{bubbles:true,cancelable:true,clientX:x,clientY:y,
      button:0,buttons,pointerId:1,pointerType:'mouse',isPrimary:true,movementX:dx,movementY:dy}));
  }

  function dispatchTreeDrag(stage,x,y,dx,dy) {
    dispatchPointer(stage,'pointerdown',x,y,1);
    dispatchPointer(stage,'mousedown',x,y,1);
    const steps=8;
    for (let i=1;i<=steps;i++) {
      const cx=x+dx*i/steps,cy=y+dy*i/steps;
      dispatchPointer(stage,'pointermove',cx,cy,1,dx/steps,dy/steps);
      dispatchPointer(stage,'mousemove',cx,cy,1,dx/steps,dy/steps);
    }
    dispatchPointer(stage,'pointerup',x+dx,y+dy,0);
    dispatchPointer(stage,'mouseup',x+dx,y+dy,0);
  }

  function dispatchTreeWheel(stage,delta,x,y) {
    stage.dispatchEvent(new win.WheelEvent('wheel',{
      bubbles:true,cancelable:true,clientX:x,clientY:y,deltaY:delta,deltaMode:0
    }));
  }

  function planAt(x,y,sourceRevision,frame_id) {
    const action = currentActionTree(sourceRevision,frame_id);
    if (!action || !containsPoint(action.tree.stage_rect,x,y) ||
        action.tree.blocked_rects.some(rect=>containsPoint(rect,x,y))) return false;
    const {tree,last} = action;
    last.consumed = true;
    // Standard DOM pointer/mouse sequence on the site's own input
    // surface. It performs all of its own validation and calculation.
    // No events are delivered to any native game window.
    try {
      for (const type of ['pointerdown','mousedown','pointerup','mouseup','click'])
        dispatchPointer(tree.stage,type,x,y,type.endsWith('down')?1:0);
      schedule();
      return true;
    } catch (_) { return false; }
  }

  function panTree(dx,dy,sourceRevision,frame_id) {
    const action = currentActionTree(sourceRevision,frame_id,true);
    if (!action || cameraSync || ![dx,dy].every(Number.isFinite)) return false;
    const {tree,last} = action, r = tree.stage_rect;
    if (Math.hypot(dx,dy) < 16 || Math.abs(dx)>r.width*0.85 || Math.abs(dy)>r.height*0.85) return false;
    // Pick a start/end pair inside the real input surface, avoiding HUD
    // and controls. A drag never sends a click event.
    const x = r.x+r.width/2-dx/2, y = r.y+r.height/2-dy/2;
    if (![ [x,y], [x+dx,y+dy] ].every(([cx,cy]) => containsPoint(r,cx,cy) &&
        !tree.blocked_rects.some(rect=>containsPoint(rect,cx,cy)))) return false;
    last.consumed = true;
    try {
      dispatchTreeDrag(tree.stage,x,y,dx,dy);
      schedule();
      return true;
    } catch (_) { return false; }
  }

  function recenterPowerTree(sourceRevision,frameId) {
    const action=currentActionTree(sourceRevision,frameId,true);
    if (!action || cameraSync || effectiveMode!=='game') return false;
    const power=readNodePower(action.tree.viewport);
    const button=doc.querySelector('#tabpanel-tree button[data-testid="tree-recenter"]');
    if (!power.node_power || power.node_power_loading || !button || button.disabled) return false;
    action.last.consumed=true;
    button.click();
    schedule();
    return true;
  }

  function zoomTree(delta,sourceRevision,frame_id) {
    const action=currentActionTree(sourceRevision,frame_id,true);
    if (!action||cameraSync||!Number.isFinite(delta)||Math.abs(delta)<1||Math.abs(delta)>600) return false;
    const {tree,last}=action,r=tree.stage_rect;
    // Use a clear point of the actual site stage; never zoom a modal or
    // send a pointer action to the game. The site's normal wheel handler
    // controls its own camera and limits.
    const point=[[.5,.55],[.5,.7],[.35,.6],[.65,.6]]
      .map(([a,b])=>[r.x+r.width*a,r.y+r.height*b])
      .find(([x,y])=>!tree.blocked_rects.some(rect=>containsPoint(rect,x,y)));
    if (!point) return false;
    last.consumed=true;
    try {
      dispatchTreeWheel(tree.stage,delta,...point);
      schedule();return true;
    } catch (_) {return false;}
  }

  // Check the complete line, not just its endpoints: no camera gesture
  // may cross a visible HUD, toolbar or popup. Leave one pixel of margin
  // for DOM event coordinate rounding.
  function cameraPathClear(tree,x,y,dx,dy) {
    const r=tree.stage_rect;
    if (![[x,y],[x+dx,y+dy]].every(([cx,cy])=>cx>=r.x+1&&cx<=r.x+r.width-2&&
        cy>=r.y+1&&cy<=r.y+r.height-2)) return false;
    return !tree.blocked_rects.some(b=>{
      let first=0,last=1;
      for (const [p,d,min,max] of [[x,dx,b.x-1,b.x+b.width+1],[y,dy,b.y-1,b.y+b.height+1]]) {
        if (!d) {if (p<min||p>max) return false;continue;}
        const a=(min-p)/d,c=(max-p)/d;
        first=Math.max(first,Math.min(a,c));last=Math.min(last,Math.max(a,c));
        if (first>last) return false;
      }
      return true;
    });
  }

  function cameraDrag(tree,dx,dy) {
    const r=tree.stage_rect;
    if (Math.hypot(dx,dy)<18||Math.abs(dx)>r.width*.7+1e-6||Math.abs(dy)>r.height*.7+1e-6) return null;
    const left=r.x+1+Math.max(0,-dx),right=r.x+r.width-2-Math.max(0,dx);
    const top=r.y+1+Math.max(0,-dy),bottom=r.y+r.height-2-Math.max(0,dy);
    if (left>right||top>bottom) return null;
    const fractions=[.5,.65,.35,.85,.15,0,1];
    for (const fy of fractions) for (const fx of fractions) {
      const x=left+(right-left)*fx,y=top+(bottom-top)*fy;
      if (cameraPathClear(tree,x,y,dx,dy)) return {x,y,dx,dy};
    }
    return null;
  }

  function cameraDrags(tree,dx,dy) {
    const distance=Math.hypot(dx,dy);
    if (distance<1) return [];
    // A short down/up can allocate a site node instead of moving the
    // camera. Overshoot by a safe distance and drag back for small pans.
    if (distance<18) {
      const x=24*dx/distance,y=24*dy/distance;
      const first=cameraDrag(tree,dx+x,dy+y),second=cameraDrag(tree,-x,-y);
      return first&&second?[first,second]:null;
    }
    for (let count=1;count<=4;count++) {
      const drag=cameraDrag(tree,dx/count,dy/count);
      if (drag) return Array(count).fill(drag);
    }
    return null;
  }

  function alignCamera(delta,anchor,pan,sourceRevision,frame_id,syncId) {
    const action=currentActionTree(sourceRevision,frame_id,true);
    const pair=value=>Array.isArray(value)&&value.length===2&&value.every(Number.isFinite);
    if (!action||!cameraSync||cameraSync.id!==syncId||cameraSync.awaitingTree||effectiveMode!=='game'||
        !Number.isFinite(delta)||Math.abs(delta)>1800||!pair(anchor)||!pair(pan)) return false;
    const {tree,last}=action;
    if (!cameraPathClear(tree,...anchor,0,0)) return false;
    const drags=cameraDrags(tree,...pan);
    if (!drags) return false;
    const count=Math.ceil(Math.abs(delta)/600);
    if (!count&&!drags.length) return true;
    // One verified frame permits one bounded gesture sequence. The
    // website handles its own zoom limits and camera; the native host must
    // capture again before confirming or making another adjustment.
    last.consumed=true;
    const stillClear=(x,y,dx,dy)=>{
      if (cameraSync?.id!==syncId||Date.now()>=cameraSync.deadline||
          !cameraSourceMatches(cameraSync,[win.innerWidth,win.innerHeight])) return false;
      const current=siteTreeContext();
      return !!current&&current.stage===tree.stage&&sameRect(current.rect,tree.rect)&&
        sameRect(current.stage_rect,tree.stage_rect)&&cameraPathClear(current,x,y,dx,dy)&&
        JSON.stringify(readCurrentSelection(readUi(current.viewport)))===cameraSync.buildKey;
    };
    try {
      for (let i=0;i<count;i++) {
        if (!stillClear(...anchor,0,0)) return false;
        dispatchTreeWheel(tree.stage,delta/count,...anchor);
      }
      for (const {x,y,dx,dy} of drags) {
        if (!stillClear(x,y,dx,dy)) return false;
        dispatchTreeDrag(tree.stage,x,y,dx,dy);
      }
      return true;
    } catch (_) {return false;}
    finally {schedule();}
  }

  function releaseGameTooltip() {
    if (!gameTooltip) return;
    const {stage,card}=gameTooltip;
    gameTooltip=null;
    card?.removeAttribute('data-overexile-node-tip');
    if (stage.isConnected) {
      // React derives onMouseLeave from mouseout. Only touch the stage
      // on which this bridge dispatched a button-free hover.
      stage.dispatchEvent(new win.MouseEvent('mouseout',{bubbles:true,relatedTarget:null}));
      stage.dispatchEvent(new win.MouseEvent('mouseleave'));
    }
  }

  function setGameTooltip(data,sourceRevision) {
    if (data==null) {releaseGameTooltip();schedule();return true;}
    const viewport=[win.innerWidth,win.innerHeight];
    const validPair=(a,length)=>Array.isArray(a)&&a.length===length&&a.every(Number.isFinite);
    if (!liveRoute()||effectiveMode!=='game'||cameraSync||revision!==sourceRevision||
        !validNode(data.id)||!validPair(data.bounds,4)) return false;
    const [l,t,r,b]=data.bounds;
    if (l<0||t<0||r>viewport[0]||b>viewport[1]||l>=r||t>=b||r-l>viewport[0]*.8) return false;
    const stage=doc.querySelector('#tabpanel-tree [data-testid="tree-input-surface"]');
    if (!stage||stage.getAttribute('data-tree-input-inert')==='true') return false;
    // The site's normal desktop renderer exposes its own coordinates by ID,
    // including nodes outside the visible planner camera. Older renderers can
    // use the native camera estimate. The rendered card must confirm the ID.
    let point=data.site;
    try {
      const target=win.__seTreeDebug?.getNodeTarget?.(String(data.id));
      if (String(target?.id)===String(data.id)&&[target.x,target.y].every(Number.isFinite))
        point=[target.x,target.y];
    } catch (_) { /* The site can replace its renderer between frames. */ }
    if (!validPair(point,2)||point.some(n=>Math.abs(n)>65536)) {
      releaseGameTooltip();schedule();return false;
    }
    const [x,y]=point.map(Math.round);
    const changed=!gameTooltip||gameTooltip.id!==data.id||gameTooltip.stage!==stage||
      gameTooltip.site[0]!==x||gameTooltip.site[1]!==y;
    if (changed) {
      releaseGameTooltip();
      gameTooltip={id:data.id,stage,site:[x,y],revision,card:null};
    }
    gameTooltip.bounds=[l,t,r,b];
    gameTooltip.anchor=validPair(data.anchor,2)?data.anchor:null;
    gameTooltip.expires=releaseCapture?Infinity:Date.now()+1000;
    if (changed||!gameTooltip.card?.isConnected) dispatchPointer(stage,'mousemove',x,y,0);
    schedule();
    return true;
  }

  function gameTooltipRect(viewport) {
    if (!gameTooltip) return null;
    if (effectiveMode!=='game'||cameraSync||gameTooltip.revision!==revision||
        !gameTooltip.stage.isConnected||Date.now()>=gameTooltip.expires) {
      releaseGameTooltip();
      return null;
    }
    // A stale camera can hover a different node with the same display name.
    // Only expose a desktop portal that the site identifies by the exact ID.
    const card=doc.querySelector(TREE_NODE_TIP+'[data-node="'+gameTooltip.id+'"]:not([data-left])');
    if (gameTooltip.card!==card) {
      gameTooltip.card?.removeAttribute('data-overexile-node-tip');
      gameTooltip.card=card;
    }
    if (!rawRect(card)||card.hidden||card.style.visibility==='hidden') return null;
    const [l,t,r,b]=gameTooltip.bounds;
    setCss(card,'--oe-tip-width',(Math.ceil(r)-Math.floor(l))+'px');
    setCss(card,'--oe-tip-height',(Math.ceil(b)-Math.floor(t))+'px');
    setAttr(card,'data-overexile-node-tip','');
    const size=card.getBoundingClientRect();
    // Grow on the far side of the native tooltip so the passive remains visible.
    const place=(start,end,length,limit,anchor)=>{
      const extent=Math.ceil(length);
      const origin=anchor>=end?Math.ceil(end)-extent:Math.floor(start);
      return Math.max(0,Math.min(origin,limit-extent));
    };
    const anchor=gameTooltip.anchor;
    setCss(card,'--oe-tip-x',place(l,r,size.width,viewport[0],anchor?.[0])+'px');
    setCss(card,'--oe-tip-y',place(t,b,size.height,viewport[1],anchor?.[1])+'px');
    return box(card,viewport);
  }

  function setPlanTargets(targets,sourceRevision,frame_generation) {
    if (!Array.isArray(targets)) return false;
    if (!targets.length) {planTargets=[];planTargetsAt=0;return true;}
    update();
    if (effectiveMode !== 'planning' || !markerBuildKey || sourceRevision !== revision ||
        !Number.isSafeInteger(frame_generation) || frame_generation < 0 ||
        frame_generation < planGeneration) return false;
    planTargets=normalizePlanTargets(targets,mainRect).filter(target=>
      !inputPanelRects.some(rect=>containsPoint(rect,target.x,target.y)));
    planGeneration=frame_generation;
    planTargetsAt=Date.now();
    return true;
  }

  function planHit(event) {
    event.preventDefault(); event.stopPropagation();
    // Only the player's real pointer click can request a native plan
    // node. DOM-generated clicks do not emit node requests.
    const down=planPointerDown;planPointerDown=null;
    if (!event.isTrusted || event.button !== 0 || !down || down.dragged ||
        Math.hypot(event.clientX-down.x,event.clientY-down.y)>6) return;
    update();
    if (effectiveMode !== 'planning' ||
        !markerBuildKey || (!releaseCapture && Date.now()-planTargetsAt>PLAN_TARGET_TTL) ||
        !containsPoint(mainRect,event.clientX,event.clientY)) return;
    const target=nearestPlanTarget(planTargets,event.clientX,event.clientY);
    if (!target) return;
    post({type:'plan-node',id:target.id,x:event.clientX,y:event.clientY,revision,frame_generation:planGeneration});
  }

  function paintPath(ctx, path) {
    ctx.beginPath();
    for (let i=0;i<path.points.length;i++) {
      const [x,y]=path.points[i];
      if (!i) ctx.moveTo(x,y); else ctx.lineTo(x,y);
    }
    ctx.lineCap='round'; ctx.lineJoin='round'; ctx.lineWidth=path.width;
    ctx.stroke();
  }

  function glow(ctx, marker) {
    // Fill a subtle tint, never invent an outline/ring around a node.
    const color=(marker.color||'#ffd36c').slice(0,7);
    const fill=ctx.createRadialGradient(marker.x,marker.y,0,marker.x,marker.y,marker.r);
    const difference=marker.kind==='missing'||marker.kind==='incorrect';
    fill.addColorStop(0,color+(difference?'c8':'66'));fill.addColorStop(.65,color+(difference?'70':'40'));fill.addColorStop(1,color+'00');
    ctx.fillStyle=fill;
    ctx.beginPath();ctx.arc(marker.x,marker.y,marker.r,0,Math.PI*2);ctx.fill();
  }

  function searchRing(ctx,marker) {
    // The radius includes the outer half of the two-pixel search stroke.
    ctx.strokeStyle=marker.color.slice(0,7);ctx.lineWidth=2;
    ctx.beginPath();ctx.arc(marker.x,marker.y,Math.max(0,marker.r-1),0,Math.PI*2);ctx.stroke();
  }

  function passiveRing(ctx,n) {
    ctx.save();
    const width=n.step===1?3:2;
    ctx.lineWidth=width;
    ctx.strokeStyle=n.color;
    ctx.beginPath();ctx.arc(n.x,n.y,n.r-width/2,0,Math.PI*2);ctx.stroke();
    ctx.fillStyle=n.color;ctx.strokeStyle='#19150b';ctx.lineWidth=1;
    ctx.beginPath();ctx.arc(n.x,n.y-n.r,8,0,Math.PI*2);ctx.fill();ctx.stroke();
    ctx.font='bold 12px sans-serif';ctx.textAlign='center';ctx.textBaseline='middle';
    ctx.fillStyle='#19150b';ctx.fillText(String(n.step),n.x,n.y-n.r);
    ctx.restore();
  }

  function normalizeProjection(projection,viewport) {
    if (!projection || typeof projection!=='object') return null;
    const color = (value,kind) => {
      if (typeof value==='string' && /^#[0-9a-f]{6}([0-9a-f]{2})?$/i.test(value)) return value;
      return Object.hasOwn(DEFAULT_HIGHLIGHT_COLORS,kind) ? DEFAULT_HIGHLIGHT_COLORS[kind] : '#ffd36c';
    };
    const kind = v => boundedText(v,40);
    let clip_regions=null;
    if (projection.clip_regions!==undefined) {
      if (!Array.isArray(projection.clip_regions)||projection.clip_regions.length>MAX_MARKERS||
          projection.clip_regions.some(r=>!r||![r.x,r.y,r.width,r.height].every(Number.isFinite)||
            Math.abs(r.x)>1e6||Math.abs(r.y)>1e6||r.width<=0||r.height<=0||
            r.width>32768||r.height>32768)) return null;
      // Preserve fractional boundaries. Quantize the union at device
      // pixel centers during drawing rather than widening into the HUD.
      clip_regions=projection.clip_regions.map(r=>({x:r.x,y:r.y,width:r.width,height:r.height}));
    }
    const nodes=(Array.isArray(projection.nodes)?projection.nodes:[]).slice(0,MAX_MARKERS).flatMap(n=>{
      if (!n || ![n.x,n.y,n.r].every(Number.isFinite) || n.r<=0 || n.r>160) return [];
      const k=kind(n.kind);
      if (k==='next' && (!Number.isInteger(n.step)||n.step<1||n.step>5||n.r<2)) return [];
      const margin=clip_regions&&['missing','incorrect','completed'].includes(k)?n.r:0;
      if (n.x< -margin||n.x>viewport[0]+margin||n.y< -margin||n.y>viewport[1]+margin) return [];
      return [{x:n.x,y:n.y,r:n.r,color:color(n.color,k),kind:k,step:n.step}];
    });
    const paths=(Array.isArray(projection.paths)?projection.paths:[]).slice(0,MAX_MARKERS).flatMap(p=>{
      if (!p||!Array.isArray(p.points)||p.points.length<2||p.points.length>64||
          kind(p.kind)==='search'||
          !Number.isFinite(p.width)||p.width<=0||p.width>64||
          p.points.some(v=>!Array.isArray(v)||v.length!==2||!v.every(Number.isFinite)||
            v[0]<-viewport[0]||v[0]>viewport[0]*2||v[1]<-viewport[1]||v[1]>viewport[1]*2)) return [];
      const k=kind(p.kind);
      return [{points:p.points,width:p.width,color:color(p.color,k),kind:k}];
    });
    const m=projection.matrix;
    const matrix=Array.isArray(m)&&m.length===6&&m.every(Number.isFinite)&&
      m[0]>0&&m[0]<=32&&m[3]>0&&m[3]<=32&&m[1]===0&&m[2]===0&&
      Math.abs(m[4])<1000000&&Math.abs(m[5])<1000000 ? m : null;
    const power_clip=(Array.isArray(projection.power_clip)?projection.power_clip:[])
      .slice(0,4096).map(r=>clipRect(r,viewport)).filter(Boolean);
    const clip=projection.clip==null?null:clipRect(projection.clip,viewport);
    if(projection.clip!=null&&!clip)return null;
    return {nodes,paths,matrix,frame_id:projection.frame_id,source_rect:projection.source_rect,
      power_layer:projection.power_layer===true,power_clip,clip,clip_regions};
  }

  function paintProjection(ctx,dpr,width,height,projection) {
    const fallbackKind = k => ['extra','fallback','mismatch','offscreen','missing','incorrect','completed','search','next'].includes(k);
    const source=siteSnapshots.find(f=>f.frame_id===projection.frame_id&&f.revision===revision);
    const m=projection.matrix;
    const frame=source&&m&&sameRect(source.rect,projection.source_rect)?source:null;
    const covered = (x,y) => frame&&containsPoint(frame.rect,(x-m[4])/m[0],(y-m[5])/m[3]);
    const sourceNodes=[],sourcePaths=[],otherNodes=[],otherPaths=[];
    for (const n of projection.nodes)
      (covered(n.x,n.y)&&!fallbackKind(n.kind)?sourceNodes:otherNodes).push(n);
    for (const p of projection.paths)
      (p.points.every(([x,y])=>covered(x,y))&&!fallbackKind(p.kind)?sourcePaths:otherPaths).push(p);
    if (frame && (sourceNodes.length || sourcePaths.length)) {
      // One transformed source image; one union mask; one composite. The
      // visible shape is the captured website pixels, not a painted ring.
      projectionCanvas ||= doc.createElement('canvas');
      maskCanvas ||= doc.createElement('canvas');
      const w=Math.round(width*dpr),h=Math.round(height*dpr);
      for (const c of [projectionCanvas,maskCanvas]) {
        if (c.width!==w) c.width=w;
        if (c.height!==h) c.height=h;
      }
      const image=projectionCanvas.getContext('2d'),mask=maskCanvas.getContext('2d');
      image.setTransform(1,0,0,1,0,0);image.globalCompositeOperation='source-over';image.clearRect(0,0,w,h);
      mask.setTransform(1,0,0,1,0,0);mask.clearRect(0,0,w,h);
      image.setTransform(dpr*m[0],0,0,dpr*m[3],dpr*m[4],dpr*m[5]);
      const r=frame.rect;
      image.drawImage(frame.source,r.x,r.y,r.width,r.height);
      image.setTransform(1,0,0,1,0,0);
      mask.setTransform(dpr,0,0,dpr,0,0);
      mask.fillStyle='#fff';mask.strokeStyle='#fff';
      for (const n of sourceNodes) {mask.beginPath();mask.arc(n.x,n.y,n.r,0,Math.PI*2);mask.fill();}
      for (const p of sourcePaths) paintPath(mask,p);
      image.globalCompositeOperation='destination-in';
      image.drawImage(maskCanvas,0,0);
      image.globalCompositeOperation='source-over';
      ctx.drawImage(projectionCanvas,0,0,width,height);
    }
    for (const p of otherPaths) {
      ctx.strokeStyle=p.color.slice(0,7)+(p.kind==='missing'||p.kind==='incorrect'?'c8':'65');paintPath(ctx,p);
    }
    for (const n of otherNodes) if (n.kind!=='search'&&n.kind!=='next') glow(ctx,n);
    for (const n of otherNodes) if (n.kind==='search') searchRing(ctx,n);
    for (const n of otherNodes) if (n.kind==='next') passiveRing(ctx,n);
    if(projection.power_layer&&frame?.powerSource&&projection.power_clip.length) {
      // Draw the actual extracted labels/dots after comparison paths so
      // their original pixels remain readable. The native host supplies
      // only verified current game-node rectangles as a union clip.
      ctx.save();
      try {
        ctx.beginPath();
        for(const r of projection.power_clip)ctx.rect(r.x,r.y,r.width,r.height);
        ctx.clip();
        ctx.transform(m[0],0,0,m[3],m[4],m[5]);
        const r=frame.rect;
        ctx.drawImage(frame.powerSource,r.x,r.y,r.width,r.height);
      } finally {ctx.restore();}
    }
  }

  function drawMarkers() {
    if (!markerCanvas || !markerContext) return;
    const width = Math.max(0, win.innerWidth);
    const height = Math.max(0, win.innerHeight);
    const dpr = Math.max(1, Math.min(2, win.devicePixelRatio || 1));
    const w = Math.round(width * dpr), h = Math.round(height * dpr);
    if (markerCanvas.width !== w) markerCanvas.width = w;
    if (markerCanvas.height !== h) markerCanvas.height = h;
    markerContext.setTransform(dpr, 0, 0, dpr, 0, 0);
    markerContext.clearRect(0, 0, width, height);
    if (!transparentMode(effectiveMode) || !mainRect || (!markerBuildKey&&!markerSearchActive)) return;
    const c = markerContext;
    c.save();
    c.beginPath();
    c.rect(mainRect.x, mainRect.y, mainRect.width, mainRect.height);
    c.clip();
    try {
      if (projectionData) {
        const r=projectionData.clip;
        if(r){c.beginPath();c.rect(r.x,r.y,r.width,r.height);c.clip();}
        if (projectionData.clip_regions!==null) {
          const pixel=(v,limit)=>Math.max(0,Math.min(limit,Math.ceil(v*dpr-.5)));
          let count=0;
          c.beginPath();
          for(const region of projectionData.clip_regions) {
            const l=pixel(region.x,w),t=pixel(region.y,h),
              right=pixel(region.x+region.width,w),bottom=pixel(region.y+region.height,h);
            if(right<=l||bottom<=t)continue;
            c.rect(l/dpr,t/dpr,(right-l)/dpr,(bottom-t)/dpr);count++;
          }
          if(!count)return;
          c.clip();
        }
        paintProjection(c,dpr,width,height,projectionData);
      } else {
        for (const marker of markerData) if (marker.kind!=='search') glow(c,marker);
        for (const marker of markerData) if (marker.kind==='search') searchRing(c,marker);
      }
    } catch (_) {
      // Failed or lost paint resources must never preserve old pixels.
      c.clearRect(0,0,width,height);
    } finally {c.restore();}
  }

  function selectTreeForAllocation() {
    if (!liveRoute()) return false;
    const viewport=[win.innerWidth,win.innerHeight],layout=websiteLayout(viewport);
    if (layout.dialog) return false;
    if (layout.tab==='tree') {
      return layout.atlasSelected && clickSiteControl('[data-testid="tree-mode-passives"]',viewport);
    }
    if (!clickVisibleControl(guideNavigation('tree')?.button,viewport)) return false;
    // A parked Tree tab can remember Atlas. Wait for the site's new tab
    // to mount before selecting Passives, without clicking through a dialog.
    passiveTabUntil=Date.now()+1000;
    schedule();
    return true;
  }

  function followNativeTree(viewport,layout) {
    const opening=nativeTreeOpening;
    if (opening===null || opening<=handledTreeOpening || !liveRoute() || preferredMode==='collapsed' ||
        restore || awaitingImport || cameraSync || guideSession || (guideLaunchers.length && !guideTree) ||
        layout.dialog || priorGuideDialog()) return false;
    const nav=guideNavigation('tree');
    if (layout.tree) {
      handledTreeOpening=opening;
      return false;
    }
    const editor=editableField(doc.activeElement);
    if (editor && visible(editor,viewport)) return false;
    // A parked tab may mount its Atlas controls after its tab click completes.
    if (layout.tab==='tree') {
      if (!layout.atlasSelected || !clickSiteControl('[data-testid="tree-mode-passives"]',viewport)) return false;
      handledTreeOpening=opening;
      return true;
    }
    // Hydration can replace a visible tab before it has a click handler.
    if (nav?.button===clickedTreeButton || !clickVisibleControl(nav?.button,viewport)) return false;
    clickedTreeButton=nav.button;
    return true;
  }

  function clearCameraSync() {
    if (!cameraSync) return;
    win.clearTimeout(cameraSync.timer);
    cameraSync=null;
    refreshStatus();
  }

  function cameraSourceMatches(sync,viewport) {
    return sync.pathname===win.location.pathname&&sync.viewport.every((v,i)=>v===viewport[i]);
  }

  function startCameraSync(mode,build,awaitingTree,viewport) {
    const id=++cameraSyncCounter;
    if (!Number.isSafeInteger(id)) return;
    const sync={id,mode,buildKey:JSON.stringify(build),awaitingTree,viewport,
      pathname:win.location.pathname,deadline:Date.now()+CAMERA_SYNC_TTL};
    cameraSync=sync;
    // The host is allowed to fail registration or disappear. Never hold
    // the real planner indefinitely waiting on a native callback.
    sync.timer=win.setTimeout(()=>{
      if (cameraSync!==sync) return;
      clearCameraSync();
      update();
    },CAMERA_SYNC_TTL);
    refreshStatus();
  }

  function finishCameraSync(syncId,sourceRevision,frame_id) {
    if (sourceRevision!==undefined||frame_id!==undefined) {
      if (!currentActionTree(sourceRevision,frame_id,true)) return false;
    } else update(); // bounded fallback, e.g. no confidently registered frame
    if (!cameraSync||cameraSync.id!==syncId) return false;
    clearCameraSync();
    update();
    return true;
  }

  function cancelCameraOnInput(event) {
    if (!event.isTrusted) return;
    // A new pointerdown is a new gesture, even if the preceding pointer
    // release happened outside the webview.
    if (event.type==='pointerdown') cameraPointerGuard=null;
    if (!cameraSync) return;
    if (cameraSync.mode==='planner'&&effectiveMode==='game') {
      const inShield=event.type==='keydown'||cameraProgress?.contains(event.target)||
        !inputPanelRects.some(r=>containsPoint(r,event.clientX,event.clientY));
      if (inShield) {
        // Reveal the planner, but do not turn the gesture that canceled
        // the wait into a passive allocation or a camera movement.
        if (event.type==='pointerdown') cameraPointerGuard={id:event.pointerId};
        event.preventDefault();
        event.stopImmediatePropagation();
      }
    }
    clearCameraSync();
    update();
  }

  function guardCameraPointer(event) {
    const guard=cameraPointerGuard;
    if (!guard||!event.isTrusted||(event.type.startsWith('pointer')&&event.pointerId!==guard.id)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (['pointerup','pointercancel','mouseup','click','auxclick'].includes(event.type)) {
      // Include compatibility mouse events and click from this release.
      win.setTimeout(()=>{if(cameraPointerGuard===guard)cameraPointerGuard=null;},50);
    }
  }

  function setMode(mode) {
    if (!['game','planning','planner','collapsed'].includes(mode)) return false;
    settingsRequest=null;
    const previous=preferredMode;
    if (mode!==previous) {
      if (previous==='game') suspendPassiveRoute();
      clearCameraSync();
      // Only explicit switches between the real planner and the game
      // participate. Startup, collapse restore and ordinary tab changes
      // must continue to work without a game camera or linked build.
      if (win.__overexileCameraSyncEnabled===true&&liveRoute()&&
          ((previous==='game'&&mode==='planner')||(previous==='planner'&&mode==='game'))) {
        const viewport=[win.innerWidth,win.innerHeight],layout=websiteLayout(viewport);
        const build=readCurrentSelection(readUi(viewport));
        const ready=!!siteTreeGeometry(layout,viewport);
        const tab=layout.tab;
        const awaitingTree=mode==='game'&&!layout.tree&&!!tab&&tab!=='tree';
        if (build&&!layout.dialog&&((mode==='planner'&&effectiveMode==='game'&&ready)||
            (mode==='game'&&(ready||awaitingTree)))) startCameraSync(mode,build,awaitingTree,viewport);
      }
    }
    if (mode==='collapsed'||preferredMode==='collapsed') {
      searchFocusRequest=null;
      importFocusRequest=null;
      try {doc.activeElement?.blur();} catch (_) {}
    }
    preferredMode = mode;
    update();
    // An explicit switch to Actual allocation should return to the game
    // tree, even from Items/Skills/etc. Do this once after revealing the
    // site's current layout, not on every temporary full-website tab.
    if (mode==='game') {
      const awaitingTree=cameraSync?.awaitingTree;
      if (!selectTreeForAllocation()&&awaitingTree) {
        clearCameraSync();
        update();
      }
    }
    return true;
  }

  // The native shortcut invokes the site's actual toolbar action, never
  // a replacement search UI or a keyboard event directed at the game.
  // A second invocation focuses the existing palette without toggling it
  // closed, losing the query, or clicking another site control.
  function openSearch() {
    if (win.location.origin!==ORIGIN || win.top!==win || !liveRoute() ||
        preferredMode==='collapsed') return false;
    settingsRequest=null;
    const viewport=[win.innerWidth,win.innerHeight];
    const paletteOpen=()=>visible(doc.querySelector(SEARCH_PALETTE),viewport);
    const focusInput=()=>{
      const input=doc.querySelector(SEARCH_INPUT);
      if (!visible(input,viewport,true)||input.disabled) return false;
      try {
        if (doc.activeElement!==input) input.focus({preventScroll:true});
        return doc.activeElement===input;
      } catch (_) { return false; }
    };
    if (focusInput()) {
        searchFocusRequest=null;
      update();
      return true;
    }
    // Avoid double activation when the real site's palette is mounting.
    if (searchFocusRequest) return true;
    const alreadyOpen=paletteOpen();
    const button=doc.querySelector(SEARCH_BUTTON);
    if (!alreadyOpen) {
      if (!visible(button,viewport,true)||button.disabled||
          button.getAttribute('aria-disabled')==='true') return false;
      const rect=box(button,viewport);
      // Do not click through another site's modal/backdrop.
      if (!rect||!button.contains(doc.elementFromPoint(rect.x+rect.width/2,rect.y+rect.height/2))) return false;
    }
    if (restore) finishRestore(true); // same explicit user action as a toolbar click
    const request={deadline:Date.now()+1000,seen:alreadyOpen};
    searchFocusRequest=request;
    try { if (!alreadyOpen) button.click(); }
    catch (_) { searchFocusRequest=null; return false; }
    // The live palette normally focuses itself. This narrow, bounded
    // fallback handles its asynchronous mount in an embedded browser.
    // Stop on close/collapse so there is no delayed focus theft.
    const check=()=>{
      if (searchFocusRequest!==request) return;
      if (!liveRoute()||preferredMode==='collapsed'||Date.now()>request.deadline) {
        searchFocusRequest=null;
        return;
      }
      if (focusInput()) {
        searchFocusRequest=null;
        update();
        return;
      }
      const open=paletteOpen();
      if (request.seen&&!open) {
        searchFocusRequest=null;
        return;
      }
      if (open&&!request.seen) update();
      request.seen=request.seen||open;
      win.setTimeout(check,50);
    };
    schedule();
    check();
    return true;
  }

  function focusBuildImport(event) {
    const toggle=event.target instanceof win.Element?event.target.closest(IMPORT_TOGGLE):null;
    if (!toggle) return;
    importFocusRequest=null;
    if (!event.isTrusted||preferredMode==='collapsed'||!liveRoute()||toggle.disabled) return;
    const panel=toggle.closest(IMPORT_PANEL);
    const viewport=[win.innerWidth,win.innerHeight];
    if (!visible(panel,viewport)||!visible(toggle,viewport,true)||
        visible(panel.querySelector(IMPORT_INPUT),viewport)) return;
    // The site's Paste a build button only opens a disclosure. It does not
    // read the clipboard, and its own focus remains on the button. Focus
    // the real textarea once it mounts so the user's ordinary Ctrl/Cmd+V
    // reaches it. Never read clipboard data or synthesize a paste here.
    const request={panel,toggle,priorFocus:doc.activeElement,path:win.location.pathname,deadline:Date.now()+650};
    importFocusRequest=request;
    const check=()=>{
      if (importFocusRequest!==request) return;
      const viewport=[win.innerWidth,win.innerHeight];
      if (!liveRoute()||win.location.pathname!==request.path||preferredMode==='collapsed'||
          Date.now()>request.deadline||!panel.isConnected||!visible(panel,viewport)) {
        importFocusRequest=null;return;
      }
      const input=panel.querySelector(IMPORT_INPUT);
      if (visible(input,viewport,true)&&!input.disabled&&!input.readOnly) {
        const active=doc.activeElement;
        const currentToggle=panel.querySelector(IMPORT_TOGGLE);
        if (active===input) {importFocusRequest=null;return;}
        if (active&&![toggle,currentToggle,request.priorFocus,panel,doc.body,doc.documentElement].includes(active)) {
          importFocusRequest=null;return; // the website/user chose another control
        }
        try {input.focus();} catch (_) {importFocusRequest=null;return;}
        if (doc.activeElement===input) {importFocusRequest=null;return;}
      }
      win.setTimeout(check,30);
    };
    // Let the site's own disclosure handler run and mount its input first.
    // A subsequent real input action cancels this short focus request.
    win.setTimeout(check,0);
  }

  function setMarkers(markers, sourceRevision) {
    if (!Array.isArray(markers)) return false;
    if (markers.length) update();
    const normalized=normalizeMarkers(markers,[win.innerWidth,win.innerHeight]);
    if (markers.length&&(sourceRevision!==revision||!transparentMode(effectiveMode)||
        (!markerBuildKey&&(!markerSearchActive||normalized.some(n=>n.kind!=='search'))))) return false;
    projectionData = null;
    markerData = normalized.filter(n=>markerSearchActive||n.kind!=='search');
    drawMarkers();
    return true;
  }

  function setProjection(projection,sourceRevision,frame_generation) {
    if (projection == null) {
      projectionData=null;markerData=[];drawMarkers();return true;
    }
    update();
    if (!transparentMode(effectiveMode)||sourceRevision!==revision||
        !Number.isSafeInteger(frame_generation)||frame_generation<0||frame_generation<projectionGeneration) return false;
    const data=normalizeProjection(projection,[win.innerWidth,win.innerHeight]);
    if (!data) return false;
    // No linked calculation means that only active, current search rings
    // may be painted. Site captures, planning targets, and ordinary
    // allocation or power projections still require linked evidence.
    if (!markerBuildKey&&(!markerSearchActive||data.paths.length||data.power_layer||
        data.nodes.some(n=>n.kind!=='search'))) return false;
    if (!markerSearchActive) data.nodes=data.nodes.filter(n=>n.kind!=='search');
    projectionGeneration=frame_generation;
    markerData=[];
    projectionData=data;
    drawMarkers();
    return true;
  }

  const colorEditors = new Map();
  let resetColors;
  function refreshColorEditors() {
    for (const [key,{field,chip,sliders}] of colorEditors) {
      const color=highlightColors[key];
      field.value=color;
      field.removeAttribute('aria-invalid');
      chip.style.backgroundColor=color;
      sliders.forEach((slider,i)=>{slider.value=String(parseInt(color.slice(1+i*2,3+i*2),16));});
    }
    if (resetColors) resetColors.disabled=Object.keys(DEFAULT_HIGHLIGHT_COLORS)
      .every(key=>highlightColors[key]===DEFAULT_HIGHLIGHT_COLORS[key]);
  }

  function saveColors(colors) {
    highlightColors=colors;
    try { storage()?.setItem(HIGHLIGHT_PREF,JSON.stringify(colors)); } catch (_) {}
    refreshColorEditors();
    update();
  }

  function buildColorEditors() {
    const grid=doc.createElement('div');
    grid.setAttribute('data-overexile-colors','');
    for (const [key,name] of Object.entries({
      missing:'Needs allocation',incorrect:'Incorrect allocation',completed:'Allocated',search:'Search matches'
    })) {
      const row=doc.createElement('div'),label=doc.createElement('label'),field=doc.createElement('input');
      row.setAttribute('data-overexile-color-row','');
      bind(label,'textContent',name);
      field.type='text';field.id='overexile-color-'+key;
      field.setAttribute('data-overexile-color',key);
      bind(field,'title','Hex color, for example #00e5ff');field.maxLength=7;field.spellcheck=false;
      field.autocomplete='off';label.htmlFor=field.id;
      const enteredColor=()=>{
        const digits=field.value.trim().replace(/^#/,'');
        return /^[0-9a-f]{6}$/i.test(digits)?'#'+digits.toLowerCase():null;
      };
      field.addEventListener('input',()=>{setAttr(field,'aria-invalid',String(!enteredColor()));});
      const commit=()=>{
        const value=enteredColor();
        if (value && value!==highlightColors[key]) saveColors({...highlightColors,[key]:value});
        else {field.value=highlightColors[key];field.removeAttribute('aria-invalid');}
      };
      field.addEventListener('change',commit);
      field.addEventListener('keydown',event=>{
        if (event.key==='Enter') {event.preventDefault();commit();}
        else if (event.key==='Escape') {field.value=highlightColors[key];field.removeAttribute('aria-invalid');}
      });
      const swatch=doc.createElement('button'),chip=doc.createElement('span'),rgb=doc.createElement('div');
      swatch.type='button';swatch.setAttribute('data-overexile-swatch',key);
      const adjust=()=>t('Adjust {area} color',{area:t(name).toLocaleLowerCase(i18n.locale)});
      bind(swatch,'aria-label',adjust);bind(swatch,'title',adjust);
      swatch.append(chip);rgb.hidden=true;rgb.id=field.id+'-rgb';rgb.setAttribute('data-overexile-rgb','');
      swatch.setAttribute('aria-controls',rgb.id);swatch.setAttribute('aria-expanded','false');
      swatch.addEventListener('click',()=>{rgb.hidden=!rgb.hidden;setAttr(swatch,'aria-expanded',String(!rgb.hidden));});
      const sliders=['Red','Green','Blue'].map(channel=>{
        const channelLabel=doc.createElement('label'),caption=doc.createElement('span'),slider=doc.createElement('input');
        bind(caption,'textContent',channel);slider.type='range';slider.min='0';slider.max='255';
        bind(slider,'aria-label',()=>t('{area} {channel}',{area:t(name),channel:t(channel).toLocaleLowerCase(i18n.locale)}));
        channelLabel.append(caption,slider);rgb.append(channelLabel);return slider;
      });
      for (const slider of sliders) slider.addEventListener('input',()=>{
        const value='#'+sliders.map(input=>Number(input.value).toString(16).padStart(2,'0')).join('');
        saveColors({...highlightColors,[key]:value});
      });
      colorEditors.set(key,{field,chip,sliders});
      row.append(label,swatch,field,rgb);grid.append(row);
    }
    return grid;
  }

  function switchTrack() {
    const track=doc.createElement('span');
    track.className='se-switch-glyph';
    track.setAttribute('aria-hidden','true');
    const tick=doc.createElementNS('http://www.w3.org/2000/svg','svg');
    tick.setAttribute('viewBox','0 0 12 12');
    tick.setAttribute('focusable','false');
    const path=doc.createElementNS(tick.namespaceURI,'path');
    path.setAttribute('d','M2.6 6.2 4.9 8.5 9.4 3.6');
    tick.append(path);track.append(tick);
    return track;
  }

  function tradeCatalogue(path) {
    if (!tradeCatalogues.has(path)) {
      const task=win.fetch(ORIGIN+path,{credentials:'omit',redirect:'error',signal:win.AbortSignal.timeout(5000)})
        .then(async response=>{
          if (!response.ok) throw Error();
          const body=await response.text();
          if (body.length>8*1024*1024) throw Error();
          return JSON.parse(body);
        }).catch(()=>{ tradeCatalogues.delete(path);return null; });
      tradeCatalogues.set(path,task);
    }
    return tradeCatalogues.get(path);
  }

  function tradeFinished(id,error) {
    if (id!==tradeRequest || !tradeButton) return;
    win.clearTimeout(tradeTimeout);
    const button=tradeButton;
    tradeButton=null;button.disabled=false;
    bind(button,'textContent',error?'Retry trade':'Trade');
    const notice=button.nextElementSibling;
    if (notice?.hasAttribute('data-overexile-trade-error')) {
      bind(notice,'textContent',error?i18n.diagnostic('Trade search failed',error):'');notice.hidden=!error;
    }
  }

  // Items in different loadouts can share a name. Use the inspector's stash
  // ID or the item ID attached to its equipped slot before reading a recipe.
  function inspectedItemSource(card,title) {
    const action=card.querySelector('[data-testid^="items-text-stash-delete-"],[data-testid^="items-text-unequip-"]')?.dataset.testid||'';
    const slot=action.match(/^items-text-unequip-(.+)$/)?.[1];
    let id=Number(card.dataset.inspectorItemId || action.match(/^items-text-stash-delete-(\d+)$/)?.[1]);
    if (!id && slot) {
      const equipped=doc.querySelector('[data-item-id][data-drop-slot="'+win.CSS.escape(slot)+'"]');
      id=Number(equipped?.dataset.itemId);
      if (!id) {
        const linked=doc.querySelectorAll('[data-testid^="items-text-stash-slot-"][data-same-item="true"]');
        if (linked.length===1) id=Number(linked[0].dataset.testid.match(/^items-text-stash-slot-(\d+)$/)?.[1]);
      }
    }
    if (!Number.isSafeInteger(id)||id<1) return [];
    const prefix=realmPrefix(win.location.pathname,'poe2');
    const tab=win.sessionStorage,store=tab.getItem(prefix+'model_v1')!==null?tab:storage();
    const model=parseModel(store?.getItem(prefix+'model_v1')),display=parseDisplay(store?.getItem(prefix+'display_v1'));
    if (!matchesCalculation('poe2',model,display)) return [];
    const items=model.meta?.meta?.poe2_items;
    if (!Array.isArray(items)) return [];
    const raw=items.find(row=>row?.[0]===id)?.[1];
    if (typeof raw!=='string'||raw.length>32768) return [];
    const rows=raw.split(/\r?\n/);
    return rows[1]===title?rows.slice(0,128):[];
  }

  async function storedTradeLines(source,category) {
    const recipe=category==='Jewel'&&source.includes('Crafted: true')?source.flatMap(line=>{
      const match=/^(?:Prefix|Suffix):\s*(?:\{[^}]*\})*([A-Za-z0-9_]+)\s*$/.exec(line);
      return match && match[1]!=='None'?[match[1]]:[];
    }):[];
    const runes=source.flatMap(line=>/^Rune(?: ID)?: (.+)$/.exec(line)?.slice(1)||[]);
    const result=[];
    if (recipe.length) {
      const mods=await tradeCatalogue('/poe2-data/client-data/mods-jewel.json');
      for (const affix of recipe) {
        const entry=Array.isArray(mods)&&mods.find(m=>m.id===affix);
        if (!entry?.stat_lines?.length) throw Error('Could not load the selected jewel modifiers. Please retry.');
        for (const line of entry.stat_lines) result.push(['explicit',line.replace(/\(-?\d+(?:\.\d+)?\s*-\s*-?\d+(?:\.\d+)?\)/g,'#')]);
      }
    }
    if (runes.length) {
      const augments=await tradeCatalogue('/poe2-data/client-data/augments.json');
      if (!Array.isArray(augments)) throw Error('Could not load socketed augment modifiers. Please retry.');
      const slot=category.toLowerCase(), slots=[slot];
      if (['gloves','boots','helmet','armour','shield'].includes(slot)) {
        if (slot==='armour') slots.unshift('body armour');
        slots.push('armour');
      } else if (['wand','staff'].includes(slot)) slots.push('wand or staff');
      else if (['axe','bow','claw','crossbow','dagger','flail','mace','quarterstaff','spear','sword'].includes(slot)) slots.push('martial weapon');
      slots.push('all');
      const key=s=>s.toLowerCase().replace(/['’]/g,'');
      const seen=new Set();
      for (const rune of runes) {
        const entries=augments.filter(m=>m?.id===rune||(typeof m?.name==='string'&&key(m.name)===key(rune)));
        const match=slots.map(s=>entries.find(m=>m.slot===s)).find(Boolean);
        if (!match?.lines?.length) throw Error('Could not match a socketed augment to this item.');
        if (seen.has(match.id)) continue;
        seen.add(match.id);
        for (const line of match.lines) result.push(['rune',line]);
      }
    }
    return result;
  }

  async function searchItemTrade(event) {
    if (!event.isTrusted || !liveRoute()) return;
    const button=event.currentTarget,card=button.closest('[data-testid="inspector-item"]');
    const frame=card?.querySelector('[data-rarity]:has(.tt-title)');
    const title=boundedText(frame?.querySelector('.tt-title')?.textContent,160);
    if (!title || tradeButton) return;
    const game=selectedGame, id=tradeRequest=tradeRequest%0xffffffff+1;
    tradeButton=button;button.disabled=true;bind(button,'textContent','Opening…');
    const lines=itemTradeLines(frame,game);
    const rarity=frame.dataset.rarity==='relic'?'uniquefoil':frame.dataset.rarity;
    const unique=rarity==='unique'||rarity==='uniquefoil';
    let base=boundedText(frame.querySelector('.tt-subtitle')?.textContent,160);
    // Market's labels are translated. The Standard option identifies the
    // league picker in both games, even beside the listing and currency filters.
    const select=doc.querySelector('#tabpanel-trade [data-testid="trade-listing-filters"] select:has(option[value="Standard"])') ||
      doc.querySelector('#tabpanel-trade [data-testid="trade-settings"] label:first-child select');
    const league=tradeLeague(storage(),game,select?.value);
    try {
      if (!['normal','magic','rare','unique','uniquefoil'].includes(rarity)) throw Error('Trade does not support this item rarity.');
      const category=frame.querySelector('[data-testid="tooltip-item-class"]')?.textContent.split(':')[0].trim().split(/\s+/).pop()||'';
      if (game==='poe2'&&!lines.length) lines.push(...await storedTradeLines(inspectedItemSource(card,title),category));
      const [catalog,bases]=await Promise.all([
        !lines.length?null:tradeCatalogue(game==='poe1'?'/client-data/trade-stats-poe1.json':'/client-data/trade-query-mods-poe2.json'),
        !base&&rarity==='magic'?tradeCatalogue((game==='poe2'?'/poe2-data':'')+'/client-data/base-items.json'):null
      ]);
      if (!base&&rarity==='magic') {
        const names=(Array.isArray(bases)?bases:[]).map(row=>row?.name).filter(name=>typeof name==='string'&&
          (' '+title.toLowerCase()+' ').includes(' '+name.toLowerCase()+' '));
        base=names.sort((a,b)=>b.length-a.length)[0];
        if (!base) throw Error('Could not identify the base type of this magic item.');
      }
      if (game!==selectedGame || !button.isConnected) { tradeFinished(id,null);return; }
      const unmatched=[], stats=tradeStats(catalog?.entries??catalog?.mods,lines,unmatched,category);
      const item={base:base||(!unique?title:''),name:unique?title:null,rarity,league,stats,unmatched};
      tradeTimeout=win.setTimeout(()=>tradeFinished(id,'Trade took too long to open. Try again.'),45000);
      if (!post({type:'item-trade',request:id,game,item})) throw Error('Could not reach OverExile. Try again.');
    } catch (error) { tradeFinished(id,error.message||'Could not open trade.'); }
  }

  function mountItemTrade() {
    for (const card of doc.querySelectorAll('[data-testid="inspector-item"]')) {
      // Copy moved into the More menu. Keep Trade on the visible action bar.
      const anchor=card.querySelector('button[data-testid="inspector-item-copy"]') ||
        card.querySelector('button[data-testid="inspector-item-trade"]');
      if (!anchor) continue;
      const actions=anchor.parentElement;
      // Solved Exile's inspector-item-trade opens Find upgrades. Only a
      // direct official search link replaces our search for this exact item.
      const directSearch=actions.querySelector('a[href*="pathofexile.com/trade/search/"],a[href*="pathofexile.com/trade2/search/"]');
      const existing=actions.querySelector('[data-overexile-item-trade]');
      if (directSearch) {
        existing?.remove();actions.querySelector('[data-overexile-trade-error]')?.remove();
        continue;
      }
      if (existing) continue;
      const button=doc.createElement('button'),notice=doc.createElement('span');
      button.type='button';button.className=anchor.className;
      button.setAttribute('data-overexile-item-trade','');
      bind(button,'textContent','Trade');bind(button,'title','Search for this item on the official trade site');
      bind(button,'aria-label','Search trade for this item');
      button.addEventListener('click',searchItemTrade);
      notice.setAttribute('data-overexile-trade-error','');notice.setAttribute('role','status');notice.hidden=true;
      anchor.after(button,notice);
    }
  }

  function readPanelOpacity() {
    try { return panelOpacity(storage()?.getItem(OPACITY_PREF)); } catch (_) { return panelOpacity(null); }
  }

  function applyPanelOpacity() {
    const root=doc.documentElement;
    setCss(root,'--oe-projection-opacity',String(opacity.projection/100));
    for (const [key,value] of Object.entries(opacity)) {
      if (key in PANEL_SURFACES) root.toggleAttribute('data-oe-zero-'+key,value===0);
      const pair=opacityEditors.get(key);
      if (pair) { pair.slider.value=String(value); pair.output.value=value+'%'; }
    }
  }

  function rightPanelKey(panel) {
    const selected=panel.querySelector('[role="tab"][aria-selected="true"]')?.dataset.testid;
    return selected==='desk-rp-tab-history'?'history':selected==='desk-rp-tab-notes'?'notes':'right';
  }

  function panelFades(mode,layout,viewport,hud,nodeCard,guide) {
    if (!Object.keys(PANEL_LABELS).some(key=>opacity[key]<100)) return [];
    const covered=[], fades=[];
    // A fade affects everything in its rectangle, including the canvas behind
    // a menu or tree control. Keep the two passive trees from showing together.
    if (mode==='planner' && layout.tab==='tree' && !layout.atlasSelected)
      addBounds(covered,box(layout.dock?layout.pane:layout.main,viewport));
    // Work from front to back. A menu over a 50% panel gets its own opacity
    // once, including the page backing in those pixels.
    const add=(key,rect)=>{
      if (!rect) return;
      if (key && opacity[key]<100)
        for (const piece of subtractRects(rect,covered,Infinity)) fades.push({...piece,percent:opacity[key]});
      addBounds(covered,rect);
    };
    const measure=(key,selector,includeZero=false)=>{
      for (const el of doc.querySelectorAll(selector)) {
        const r=includeZero && win.getComputedStyle(el).visibility==='visible'?box(el,viewport):visibleRect(el,viewport);
        add(key,r);
      }
    };
    if (mode==='collapsed') {add('buttons',box(showControl,viewport));return fades;}
    add('tips',nodeCard);
    if (passiveCard?.isConnected) add('tree',visibleRect(passiveCard,viewport));
    for (const rect of visualRegions([],viewport)) add('tips',rect);
    measure('tips','[role="tooltip"]:not(#se-hint),[data-testid="item-hover-tooltip"],[data-overexile-guide-part="tip"],'+ROLLUP_CARD);
    measure('menus',FLOATING_POPUPS+', [role="menu"],[role="listbox"]');
    measure('notices',SITE_NOTICES+', [data-overexile-guide-notice],[data-overexile-camera-progress]');
    measure('buttons','[data-overexile-guide-toggle]');
    if (guide) {
      add(guide.kind==='inventory'?'itemGuide':'skillGuide',guide.frame);
      return fades;
    }
    measure('dialogs',SITE_DIALOG+', '+SETTINGS_SHEET+','+SEARCH_PALETTE);
    measure('footer','[data-testid="alpha-panel-open"],[data-testid="discord-community-card"],[data-testid^="ad-sponsorship-card-"],[data-testid="ad-slot-bottom-banner"],.desk-foot,[data-testid="ws-status"]');
    for (const [key,selector] of Object.entries(PANEL_SURFACES)) {
      if (key==='right') {
        for (const panel of doc.querySelectorAll(selector)) add(rightPanelKey(panel),visibleRect(panel,viewport));
      } else measure(key,selector,true);
    }
    for (const rect of hud) add('tree',rect);
    const tabKey=name=>name==='tree'?(layout.atlasSelected?'atlas':null):
      name==='stats'?'left':name==='inspector'?'right':
      Object.hasOwn(PANEL_LABELS,name)?name:'workspace';
    if (layout.dock) {
      measure('tabs','[data-testid="ws-dock"] :is(.ws-strip,[data-ws-strip])');
      for (const pane of layout.dock.querySelectorAll('[id^="tabpanel-"]')) {
        if (mode==='planner' || pane!==layout.pane)
          add(tabKey(pane.id.slice(9)),visibleRect(pane,viewport));
      }
    }
    if (mode==='planner') {
      add(tabKey(layout.workstation?'workspace':layout.tab),box(layout.main,viewport));
      add('workspace',{x:0,y:0,width:viewport[0],height:viewport[1]});
    }
    return fades;
  }

  function maskPagePanels(fades) {
    const root=doc.documentElement;
    root.toggleAttribute('data-oe-panel-mask',fades.length>0);
    if (!fades.length) { root.style.removeProperty('--oe-panel-mask'); return; }
    const origin=doc.body.getBoundingClientRect();
    // Subtract the union of the disjoint holes from an opaque page. Clearing
    // the document canvas lets these pixels reach the WebView's alpha channel.
    // Accelerated WebKit needs the mask on the body to preserve the page pixels.
    const holes=fades.map(({x,y,width,height,percent})=>
      'linear-gradient(rgb(0 0 0 / '+(100-percent)+'%) 0 0) '+(x-origin.x)+'px '+(y-origin.y)+'px / '+
        width+'px '+height+'px no-repeat');
    setCss(root,'--oe-panel-mask','linear-gradient(black,black) subtract, '+holes.join(','));
  }

  function buildPanelOpacity() {
    const group=doc.createElement('div');
    group.setAttribute('data-overexile-opacity','');
    for (const [key,caption] of Object.entries({global:'Global opacity',...PANEL_LABELS})) {
      const label=doc.createElement('label'),slider=doc.createElement('input'),output=doc.createElement('output');
      slider.type='range';slider.min='0';slider.max='100';
      slider.id='overexile-opacity-'+key;bind(slider,'aria-label',key==='global'?caption:()=>t('{area} opacity',{area:t(caption)}));
      output.setAttribute('for',slider.id);
      label.append(i18n.node(caption),slider,output);group.append(label);
      opacityEditors.set(key,{slider,output});
      slider.addEventListener('input',()=>{
        opacity=adjustPanelOpacity(opacity,key,Number(slider.value));
        applyPanelOpacity();
        try { storage()?.setItem(OPACITY_PREF,JSON.stringify(opacity)); } catch (_) {}
        schedule();
      });
    }
    applyPanelOpacity();
    return group;
  }

  function markToolbarRows({header,nav,nostalgia}) {
    if (!header) return;
    // In Classic, the tabs may share a row with the build controls. Apply
    // opacity to sibling groups so the two sliders never multiply.
    const mark=element=>{
      const containsTabs=nav && element.contains(nav);
      // The new tablist uses display:contents. Its parent owns the visible
      // bounds of both the tabs and the More overflow menu button.
      if (element===header || (containsTabs && element!==nav &&
          [...element.querySelectorAll('button:not([data-testid="desk-pages-more"]),a[href]')].some(el=>!nav.contains(el)))) {
        element.removeAttribute('data-oe-bar');
        for (const child of element.children) mark(child);
      } else {
        setAttr(element,'data-oe-bar',containsTabs?'tabs':'build');
      }
    };
    mark(header);
    if (nostalgia) {
      for (const button of doc.querySelectorAll(POB_SIDE+' button[data-testid^="pob-mode-"]'))
        setAttr(button.parentElement,'data-oe-bar','tabs');
    } else if (nav && !header.contains(nav)) setAttr(nav,'data-oe-bar','tabs');
  }

  function buildNodeTooltipSwitches() {
    const group=doc.createElement('div');
    group.setAttribute('data-overexile-node-tooltips','');
    group.setAttribute('role','group');
    group.setAttribute('aria-labelledby','overexile-node-tooltips-title');
    for (const [key,label] of NODE_TOOLTIP_OPTIONS) {
      const button=doc.createElement('button');
      button.type='button';
      button.setAttribute('role','switch');
      button.setAttribute('data-overexile-node-tooltip',key);
      button.append(switchTrack(),i18n.node(label));
      button.addEventListener('click',()=>{
        nodeTooltips={...nodeTooltips,[key]:!nodeTooltips[key]};
        try { storage()?.setItem(nodeTooltipsKey(selectedGame),JSON.stringify(nodeTooltips)); } catch (_) {}
        update();
      });
      group.append(button);
      nodeTooltipSwitches.set(key,button);
    }
    return group;
  }

  function ensureElements() {
    if (!doc.body || !doc.documentElement) return false;
    if (!style) {
      // The server initially renders only a loading shell. Inserting our
      // siblings before React hydrates it can force a full client remount.
      if (!doc.querySelector(DESK_HEADER+', [data-build-root], [data-testid="pob-viewport"], '+
          SETTINGS_SHEET+', '+DIALOG)) return false;
      style = doc.createElement('style');
      style.setAttribute('data-overexile-style', '');
      style.textContent = CSS;
      (doc.head || doc.documentElement).appendChild(style);
    }
    if (!guideFrame) {
      guideFrame=doc.createElement('div');
      guideFrame.setAttribute('data-overexile-guide-frame','');
      guideFrame.setAttribute('aria-hidden','true');
      guideFrame.hidden=true;
    }
    if (!guideFrame.isConnected) doc.body.prepend(guideFrame);
    if (!guideBack) {
      guideBack=doc.createElement('button');
      guideBack.type='button';
      guideBack.setAttribute('data-overexile-guide-back','');
      guideBack.addEventListener('click',()=>{
        if (guideSession) guideSession.detail=false;
        update();
        guideToggles.get(guideSession?.kind)?.focus({preventScroll:true});
      });
    }
    if (!guideBack.isConnected) doc.body.appendChild(guideBack);
    if (!markerCanvas) {
      markerCanvas = doc.createElement('canvas');
      markerCanvas.setAttribute('data-overexile-markers', '');
      markerCanvas.setAttribute('aria-hidden', 'true');
      markerContext = markerCanvas.getContext('2d');
      doc.body.appendChild(markerCanvas);
    }
    if (!planHitLayer) {
      planHitLayer=doc.createElement('div');
      planHitLayer.setAttribute('data-overexile-plan-hit','');
      bind(planHitLayer,'aria-label','Plan passives on the visible game tree');
      planHitLayer.addEventListener('click',planHit);
      planHitLayer.addEventListener('pointerdown',e=>{
        planPointerDown=e.isTrusted&&e.button===0?{x:e.clientX,y:e.clientY,dragged:false}:null;
        e.stopPropagation();
      });
      planHitLayer.addEventListener('pointermove',e=>{
        if (planPointerDown&&Math.hypot(e.clientX-planPointerDown.x,e.clientY-planPointerDown.y)>6) planPointerDown.dragged=true;
        e.stopPropagation();
      });
      planHitLayer.addEventListener('pointercancel',()=>{planPointerDown=null;});
      // Full centre is intentionally captured during planning. Even an
      // unregistered click, drag, wheel or context click must never be
      // forwarded through to the native game.
      for (const type of ['pointerup','mousedown','mouseup','auxclick'])
        planHitLayer.addEventListener(type,e=>e.stopPropagation());
      for (const type of ['contextmenu','wheel','touchmove'])
        planHitLayer.addEventListener(type,e=>{e.preventDefault();e.stopPropagation();},{passive:false});
      doc.body.appendChild(planHitLayer);
    }
    if (!cameraProgress&&cameraSync?.mode==='planner') {
      cameraProgress=doc.createElement('div');
      cameraProgress.setAttribute('data-overexile-camera-progress','');
      cameraProgress.setAttribute('role','status');
      bind(cameraProgress,'textContent','Aligning planner camera…');
      doc.body.appendChild(cameraProgress);
    }
    if (!showControl) {
      showControl=doc.createElement('button');
      showControl.type='button';
      showControl.setAttribute('data-overexile-restore','');
      bind(showControl,'textContent','Show OverExile');
      bind(showControl,'title','Restore the overlay in actual allocation mode');
      showControl.addEventListener('click',()=>setMode('game'));
      doc.body.appendChild(showControl);
    }
    if (appVersion && !versionControls) {
      versionControls=doc.createElement('span');
      versionControls.setAttribute('data-overexile-version-controls','');
      versionButton=doc.createElement('button');
      versionButton.type='button';versionButton.textContent='OverExile v'+appVersion;
      bind(versionButton,'title','{version} · Open OverExile settings',{version:versionButton.textContent});
      versionButton.setAttribute('aria-haspopup','dialog');
      versionButton.addEventListener('click',event=>{event.stopPropagation();openSettings();});

      reloadButton=doc.createElement('button');
      reloadButton.type='button';
      reloadButton.setAttribute('data-overexile-reload','');
      const indicator=doc.createElement('span');
      bind(indicator,'textContent','Update');
      reloadButton.append(toolbarIcon('M3 12a9 9 0 0 1 15.4-6.4L21 8M21 3v5h-5M21 12a9 9 0 0 1-15.4 6.4L3 16m0 5v-5h5'),indicator);
      refreshReloadButton();
      reloadButton.addEventListener('click',event=>{
        event.stopPropagation();
        if (!event.isTrusted || preferredMode==='collapsed' || !liveRoute() ||
            reloadButton.parentElement!==versionControls || reloadButton.previousElementSibling!==versionButton ||
            !visible(reloadButton,[win.innerWidth,win.innerHeight],true)) return;
        post(readyUpdate ? {type:'install-update',token:readyUpdate.token} : {type:'reload'});
      });
      const bug=reportBugButton();
      bind(bug,'aria-label','Report an OverExile bug');
      bug.append(toolbarIcon('M8 2l2 2m6-2-2 2M8 8a4 4 0 0 1 8 0M6 13a6 6 0 0 1 12 0v3a6 6 0 0 1-12 0z '+
        'M12 16v6M3 7l4 3m14-3-4 3M2 13h4m12 0h4M3 20l4-2m14 2-4-2'));
      versionControls.addEventListener('keydown',event=>{
        if (['Enter',' ','ArrowLeft','ArrowRight','ArrowUp','ArrowDown','Home','End'].includes(event.key))
          event.stopPropagation();
      });
      versionControls.append(versionButton,reloadButton,bug);
    }
    if (!modeSwitch) {
      modeSwitch=doc.createElement('button');
      modeSwitch.type='button';
      modeSwitch.setAttribute('role','switch');
      bind(modeSwitch,'aria-label','Game tree (off for Planner)');
      modeSwitch.setAttribute('data-overexile-mode-switch','');
      const track=doc.createElement('span');
      track.setAttribute('data-overexile-mode-track','');
      track.setAttribute('aria-hidden','true');
      track.append(doc.createElement('span'));
      modeSwitch.append(track,doc.createElement('span'));
      modeSwitch.addEventListener('click',event=>{
        event.stopPropagation();
        const mode=modeSwitch.getAttribute('aria-checked')==='true'?'planner':'game';
        if (mode==='game') clickSiteControl(EXIT_COMPARE,[win.innerWidth,win.innerHeight]);
        setMode(mode);
        if (mode==='planner') selectTreeForAllocation();
      });
      // Keep the site's parent tablist from handling the switch keys.
      // The button supplies native Enter and Space activation.
      modeSwitch.addEventListener('keydown',event=>{
        if (['Enter',' ','ArrowLeft','ArrowRight','ArrowUp','ArrowDown','Home','End'].includes(event.key))
          event.stopPropagation();
      });
    }
    if (!controls) {
      controls = doc.createElement('section');
      controls.setAttribute('data-overexile-control','');
      controls.id='overexile-options';controls.tabIndex=-1;
      controls.hidden=true;
      controls.setAttribute('aria-labelledby','overexile-settings-tab');
      settingsTab=doc.createElement('button');
      settingsTab.type='button';settingsTab.textContent='OverExile';
      settingsTab.id='overexile-settings-tab';
      settingsTab.setAttribute('data-overexile-settings-tab','');
      settingsTab.setAttribute('aria-controls',controls.id);
      settingsTab.addEventListener('click',()=>selectSettingsTab());
      const brand=doc.createElement('h3');
      brand.textContent='OverExile';
      const reportBug=reportBugButton();
      bind(reportBug,'textContent','Report bug');
      allocatedToggle=doc.createElement('button');
      allocatedToggle.type='button';allocatedToggle.setAttribute('data-overexile-show-allocated','');
      bind(allocatedToggle,'textContent','Show allocated');bind(allocatedToggle,'title','Show matching nodes and connections');
      allocatedToggle.addEventListener('click',toggleAllocated);
      for (const option of poe2GuideOptions) {
        const button=doc.createElement('button');
        option.button=button;
        button.type='button';
        button.setAttribute('role','switch');
        button.setAttribute(option.attribute,'');
        button.append(switchTrack(),i18n.node(option.label));
        bind(button,'title',option.help);
        button.addEventListener('click',()=>{
          if (selectedGame!=='poe2') return;
          option.enabled=!option.enabled;
          try { storage()?.setItem(option.key,String(option.enabled)); } catch (_) {}
          update();
        });
      }
      const opacitySection=doc.createElement('details'),opacityTitle=doc.createElement('summary');
      bind(opacityTitle,'textContent','Panel opacity');
      const opacityHelp=doc.createElement('p');
      bind(opacityHelp,'textContent','Each global step moves every slider by one percentage point. At 0% the game shows through. The Planner tree stays at 100%.');
      opacitySection.append(opacityTitle,opacityHelp,buildPanelOpacity());
      const colorsTitle=doc.createElement('h4');bind(colorsTitle,'textContent','Highlight colors');
      const colors=buildColorEditors();
      const tipsTitle=doc.createElement('h4');
      tipsTitle.id='overexile-node-tooltips-title';
      bind(tipsTitle,'textContent','Solved Exile node tooltips');
      const tips=buildNodeTooltipSwitches();
      resetColors=doc.createElement('button');resetColors.type='button';bind(resetColors,'textContent','Reset colors');
      resetColors.setAttribute('data-overexile-reset-colors','');
      resetColors.addEventListener('click',()=>saveColors({...DEFAULT_HIGHLIGHT_COLORS}));
      const actions=doc.createElement('div');actions.setAttribute('data-overexile-actions','');
      actions.append(allocatedToggle,resetColors,reportBug);
      refreshColorEditors();
      statusNode = doc.createElement('span');
      statusNode.setAttribute('data-overexile-status', '');
      cardToggle=doc.createElement('button');
      cardToggle.type='button';
      cardToggle.setAttribute('role','switch');
      cardToggle.setAttribute('data-overexile-show-ascendancy','');
      cardToggle.append(switchTrack(),i18n.node('Show ascendancy card'));
      cardToggle.addEventListener('click',()=>{
        showAscendancyCard=!showAscendancyCard;
        try { storage()?.setItem(ASCENDANCY_CARD_PREF,String(showAscendancyCard)); } catch (_) {}
        update();
      });
      controls.append(brand,statusNode,opacitySection,colorsTitle,colors,actions,poe2PlannedPath.button,omitAllocated.button,cardToggle,tipsTitle,tips);
      if (guideTracking) controls.append(guideTracking.settings());
      if (currentCharacter) controls.append(currentCharacter.settings());
      watchSettingsAttributes();
      refreshStatus();
    }
    if (!markerCanvas.isConnected) doc.body.appendChild(markerCanvas);
    if (!planHitLayer.isConnected) doc.body.appendChild(planHitLayer);
    if (cameraProgress&&!cameraProgress.isConnected) doc.body.appendChild(cameraProgress);
    if (!showControl.isConnected) doc.body.appendChild(showControl);
    if (!style.isConnected) (doc.head || doc.documentElement).appendChild(style);
    return true;
  }

  function clearPending(id,game) {
    try {
      const store = storage();
      const key=pendingImportKey(game);
      if (store?.getItem(key) === id) store.removeItem(key);
    } catch (_) { /* Site remains usable when storage is unavailable. */ }
  }

  function rememberSavedOpen(event) {
    const control=event.target.closest?.('[data-testid="builds-load"], [data-testid="builds-row-open"], [data-testid="builds-detail-open"], [data-testid="builds-row"]');
    if (!control) return;
    const menuOpen=control.dataset.testid==='builds-row-open';
    const detailOpen=control.dataset.testid==='builds-detail-open';
    const row=detailOpen ? control.closest(IMPORT_PANEL)?.querySelector('[data-testid="builds-row"][aria-selected="true"]') :
      control.closest('[data-testid="builds-row"]') || (menuOpen?savedOpen?.row:null);
    if (!row || !row.closest(IMPORT_PANEL)) return;
    const load=row.querySelector('button[data-testid="builds-load"]');
    if (!load || !load.textContent.trim()) return;
    const attempted=control===load || menuOpen || detailOpen;
    if (savedOpen?.row!==row || attempted) {
      savedOpen?.notice?.remove();
      savedOpen={row,load,attempted,key:row.dataset.buildKey,started:0,
        seen:new Set(doc.querySelectorAll('[data-testid="toast"][data-toast-type="error"]'))};
    }
  }

  function savedOpenAction(container,label,run) {
    const button=doc.createElement('button');
    button.type='button';bind(button,'textContent',label);
    button.addEventListener('click',run);
    container.append(button);
  }

  function showSavedOpenError() {
    const state=savedOpen;
    if (!state) return;
    const sheet=state.row.closest(IMPORT_PANEL);
    if (!state.row.isConnected || state.key!==state.row.dataset.buildKey || !sheet) {
      state.notice?.remove();
      savedOpen=null;
      return;
    }
    const name=state.load.textContent.trim();
    const loading=sheet.querySelector('[data-testid="observatory-loading"]');
    if (loading) {
      if (loading.querySelector('p:last-of-type')?.textContent.trim()===name) state.attempted=true;
      if (!state.attempted) return;
      if (!state.started) state.started=Date.now();
      if (Date.now()-state.started>=8000 && !loading.querySelector('[data-overexile-build-wait]')) {
        const wait=doc.createElement('div');
        wait.setAttribute('data-overexile-build-wait','');
        const text=doc.createElement('p');
        text.setAttribute('role','status');
        bind(text,'textContent','Still waiting for Solved Exile to open this build.');
        wait.append(text);
        // Closing My builds invalidates a pending cloud read in the planner. Its
        // own close handler also protects any evaluation already applying.
        const close=sheet.querySelector('button[data-testid="observatory-close"]');
        if (close) savedOpenAction(wait,'Close My builds',()=>close.click());
        loading.append(wait);
      }
      return;
    }
    if (!state.attempted || state.notice) return;
    const cloud=state.key?.startsWith('cloud:');
    // The site repeats its localized offline hint in the resulting error toast.
    const connectionError=text=>cloud && (text===state.load.getAttribute('data-hint') || text==='Connect to open');
    const toast=[...doc.querySelectorAll('[data-testid="toast"][data-toast-type="error"]')].find(e=> {
      if (state.seen.has(e)) return false;
      const message=e.textContent.trim();
      return connectionError(message) || (name && message.includes(name));
    });
    if (!toast) return;
    // Keep the site's failed-open result beside the exact saved row after
    // its transient toast expires. The planner still owns every action.
    const notice=doc.createElement('div');
    notice.setAttribute('data-overexile-build-error','');
    const message=doc.createElement('p');
    message.setAttribute('role','alert');
    if (connectionError(toast.textContent.trim()))
      bind(message,'textContent','Solved Exile couldn’t retrieve “{name}”. Check your connection and try again.',{name});
    else bind(message,'textContent','{error}. Try again, open a saved version, or import the original build code.',{error:toast.textContent.trim()});
    notice.append(message);
    savedOpenAction(notice,'Retry',()=>state.load.click());
    const more=state.row.querySelector('button[data-testid="builds-row-more"]');
    if (more) savedOpenAction(notice,'Versions',()=>{
      more.click();
      win.requestAnimationFrame(()=>{
        if (savedOpen===state && sheet.isConnected)
          doc.querySelector('[role="menu"] [data-testid="builds-versions"]')?.click();
      });
    });
    const openImport=sheet.querySelector('button[data-testid="builds-import"]');
    if (openImport) savedOpenAction(notice,'Import',()=>openImport.click());
    state.notice=notice;
    state.row.after(notice);
  }

  function finishRestore(clear) {
    if (clear && restore) clearPending(restore.id,restore.game);
    restore = null;
    refreshStatus();
  }

  function updateRestore(viewport, selected) {
    if (!restore) return;
    const prefix=realmPrefix(win.location.pathname,selectedGame);
    if (Date.now() > restore.deadline || !liveRoute() || selectedGame!==restore.game || prefix===PTR_PREFIX) {
      finishRestore(false);
      return;
    }
    if (selected?.id === restore.id) {
      finishRestore(true);
      return;
    }
    const store=storage(), linked=readActive(store,store,prefix);
    if (!linked || linked.active.scope !== 'local' || !validLibraryCode(linked.active.libraryCode) ||
        linked.active.id !== restore.id) {
      finishRestore(!!linked);
      return;
    }
    const test = selector => doc.querySelector('[data-testid="' + selector + '"]');
    const usable = element => visible(element, viewport, true) && !element.disabled;
    const dialog = test('observatory');
    // Only normal site UI actions on the exact imported local build are
    // used. Never resume this one-shot import after user input, never
    // click Save or overwrite a build, and never dismiss a confirmation.
    if (restore.step === 'wait' && !dialog && !visible(test('header-loading-bar'), viewport)) {
      const open = test('desk-builds-button') || test('pob-back') || test('desk-build-menu-button');
      if (usable(open) && ![...doc.querySelectorAll(DIALOG)].some(e => visible(e, viewport))) {
        restore.step = open.dataset.testid==='desk-build-menu-button'?'menu':'library';
        open.click();
      }
    } else if (restore.step === 'menu' && usable(test('desk-builds-button'))) {
      restore.step = 'library';
      test('desk-builds-button').click();
    } else if (restore.step === 'library' && usable(dialog)) {
      const browse = test('browse-place-builds');
      if (usable(browse)) {
        restore.step = 'row';
        if (browse.getAttribute('aria-pressed') !== 'true') browse.click();
      }
    } else if (restore.step === 'row' && usable(dialog)) {
      const row = [...dialog.querySelectorAll('[data-testid="builds-row"]')]
        .find(element => element.getAttribute('data-build-key') === 'local:' + restore.id);
      const load = row?.querySelector('[data-testid="builds-load"]');
      if (usable(load)) {
        restore.step = 'calculation';
        load.click();
      } else if (!restore.all) {
        const all = test('builds-realm-all');
        if (usable(all) && all.getAttribute('aria-pressed') !== 'true') all.click();
        restore.all = true;
      }
    }
  }

  function update() {
    scheduled = false;
    if (correctPlannerRoute()) return;
    if (!ensureElements()) return;
    matchGameControls();
    mountItemTrade();
    showSavedOpenError();
    guideTracking?.mount();
    currentCharacter?.mount(treeVisible());
    guideImport?.mount(liveRoute() && preferredMode !== 'collapsed');
    const viewport = [win.innerWidth, win.innerHeight];
    if (cameraSync&&!cameraSourceMatches(cameraSync,viewport)) clearCameraSync();
    if (!viewport.every(value => Number.isFinite(value) && value > 0)) return;
    if (guideLaunchers.length && !guideSession && restore) {
      // A game panel can already be open on first launch. Finish the
      // existing one-shot imported-build restore against the site's actual
      // controls before measuring the guide. Both happen before a paint
      // or native snapshot, so no full-page region can be published.
      if (doc.documentElement.getAttribute('data-overexile-mode')==='guide')
        setAttr(doc.documentElement,'data-overexile-mode','planner');
      updateRestore(viewport,readCurrentSelection(readUi(viewport)));
    }
    let guide=updateGameGuide(viewport);
    if (!guide && doc.documentElement.getAttribute('data-overexile-mode')==='guide')
      doc.documentElement.setAttribute('data-overexile-mode','planner');
    // Remove collapsed visibility rules before measuring on restore.
    // Both updates happen in this task, before a browser paint.
    if (preferredMode!=='collapsed'&&doc.documentElement.getAttribute('data-overexile-mode')==='collapsed')
      doc.documentElement.setAttribute('data-overexile-mode','planner');
    const layout = websiteLayout(viewport);
    // Folded launchers can accompany the normal passive overlay, including
    // its full planner tabs and search dialog. Keep each press pointer-only.
    const passiveButtons=guide?.foldedOverPassives && guide.input.length===2 &&
      (layout.tree || layout.interactive) ? guide : null;
    if (passiveButtons) guide=null;
    if (followNativeTree(viewport,layout)) {schedule();return;}
    if (passiveTabUntil) {
      if (Date.now()>passiveTabUntil || layout.dialog) passiveTabUntil=0;
      else if (layout.tab==='tree') {
        if (!layout.atlasSelected || clickSiteControl('[data-testid="tree-mode-passives"]',viewport)) passiveTabUntil=0;
      }
    }
    const notice = transparentMode(preferredMode)&&layout.atlasSelected&&!layout.dialog ? 'Atlas planner · Select Passives for Actual allocation' : '';
    if (notice!==layoutNotice) {layoutNotice=notice;refreshStatus();}
    const ui=liveRoute()?readUi(viewport,layout):null;
    const model=win.__seModel;
    guidance?.mount(!guide && preferredMode!=='collapsed' && liveRoute() &&
      selectedGame==='poe2' && visible(layout.right,viewport) ? layout.right : null);
    const guideView={guidance:guidance?.open,track:!!guide?.trackerList && !model?.pending && !model?.error && model?.rev===model?.replyRev};
    const build=ui?readCurrentSelection(ui,guideView):null;
    showCurrentLoadouts(guideView.olderLoadouts);
    showRenamedSupports(guideView.renamed);
    // Read the verified selection once. When the tracker changes size, publish
    // the new input and paint regions together in this very same snapshot.
    if (showMissingGems?.(guide?.trackerList,guideView.gems,guide?.trackerList && currentCharacter.gemState()))
      guide=updateGameGuide(viewport);
    currentAscendancyPlanKey=ascendancyPlanKey(build);
    currentPassiveNodes=build?.nodes;
    if (passivePlanKey && passivePlanKey!==currentAscendancyPlanKey) resetPassiveGuide();
    if (ascendancyGuide&&ascendancyGuidePlanKey!==currentAscendancyPlanKey) clearAscendancyGuide();
    const full = [{x: 0, y: 0, width: viewport[0], height: viewport[1]}];
    const cameraTree=cameraSync?siteTreeGeometry(layout,viewport):null;
    if (cameraSync && (win.__overexileCameraSyncEnabled!==true||cameraSync.mode!==preferredMode||
        Date.now()>=cameraSync.deadline||!liveRoute()||layout.dialog||layout.comparing||
        (!cameraTree&&!cameraSync.awaitingTree)||
        JSON.stringify(build)!==cameraSync.buildKey)) clearCameraSync();
    const holdingCamera=cameraSync?.mode==='planner';
    // Non-tree tabs and dialogs temporarily need the full website. This
    // does not change what the user selected in OverExile settings.
    let mode = guide?'guide':holdingCamera?'game':preferredMode==='collapsed'?'collapsed':
      layout.tree && !layout.dialog && !layout.comparing && transparentMode(preferredMode) ? preferredMode : 'planner';
    mountSettings(viewport);
    markTreeBackdrops(layout.tree?layout.pane:null);
    setAttr(doc.documentElement,'data-overexile-mode',mode);
    if (holdingCamera) setAttr(doc.documentElement,'data-overexile-camera-hold','');
    else doc.documentElement.removeAttribute('data-overexile-camera-hold');
    setAttr(allocatedToggle,'aria-pressed',String(showAllocated));
    setAttr(cardToggle,'aria-checked',String(showAscendancyCard));
    for (const option of poe2GuideOptions) {
      option.button.toggleAttribute('hidden',selectedGame!=='poe2');
      setAttr(option.button,'aria-checked',String(selectedGame==='poe2' && option.enabled));
    }
    for (const [key,button] of nodeTooltipSwitches)
      setAttr(button,'aria-checked',String(nodeTooltips[key]));

    // A full site tab offers a direct return to the game. A modal, including
    // first-run setup, leaves the underlying tree choice intact; a pending
    // camera handoff already has an explicit destination.
    const gameSelected=transparentMode(cameraSync||(layout.dialog&&layout.tree)?preferredMode:mode);
    setAttr(modeSwitch,'aria-checked',String(gameSelected));
    const modeLabel=t(gameSelected?'Game tree':'Planner');
    if (modeSwitch.lastElementChild.textContent!==modeLabel) modeSwitch.lastElementChild.textContent=modeLabel;
    const unavailable=(layout.workstation || layout.nostalgia) && !layout.tree &&
      !visible(guideNavigation('tree')?.button,viewport);
    if (modeSwitch.disabled!==unavailable) modeSwitch.disabled=unavailable;
    setAttr(modeSwitch,'title',t(gameSelected?'Switch to the planner passive tree':'Switch to the in-game passive tree'));
    if (mode!=='collapsed' && !guide) positionControls(layout, viewport);
    if (guideView.stage && model?.loadouts?.length) {
      const label=doc.querySelector('[data-testid="build-loadout-name"]')?.textContent.trim();
      if (Array.isArray(model.loadouts) && model.loadouts.includes(label)) guideView.stage.title=label;
    }
    const guidancePanel=guidance?.sync(build,guideView.stage,guidanceSteps,model,
      realmPrefix(win.location.pathname,selectedGame),treeVisible());
    markToolbarRows(layout);
    positionTreeTools(layout,viewport,mode);
    positionSelectMenu(viewport,mode);
    // An in-flow toolbar can wrap; measure the real tree HUD only after
    // its geometry and safe right inset are current, so native crops
    // never use the old row or the unshifted tools.
    const hud = mode==='collapsed'||guide?[]:hudRects(layout, viewport);
    const centre=box(layout.treeArea,viewport);
    const showRect=mode==='collapsed'?box(showControl,viewport):null;
    const treeRegions=!guide&&transparentMode(mode)?regions(layout,viewport,opacity.tree===0?[]:hud):null;
    let inputPanels=guide?guide.input:mode==='collapsed'?(showRect?[showRect]:[]):
      treeRegions?treeRegions.input:full;
    let visiblePanels=guide?guide.visual:transparentMode(mode)?visualRegions(inputPanels,viewport):inputPanels;
    let rects=inputPanels.slice();
    let planLayoutOk=true;
    if (mode==='planning' && centre) {
      rects.push(centre);
      planLayoutOk=positionPlanHit(centre,inputPanels);
    } else if (holdingCamera) {
      // The native input region covers the centre, but the visual panels
      // retain their actual geometry for unobstructed game registration.
      rects=full;
      planLayoutOk=positionPlanHit(full[0],inputPanels);
    }
    if (transparentMode(mode) && (!rects.length || rects.length > MAX_REGIONS || !planLayoutOk ||
        (holdingCamera&&(!inputPanels.length||inputPanels.length>MAX_REGIONS)) ||
        inputPanels.some(r => r.width >= viewport[0] * 0.8 && r.height >= viewport[1] * 0.8))) {
      // An unrecognized full-screen popup/backdrop must visibly restore the
      // planner, not leave a transparent surface intercepting the game.
      if (cameraSync) {
        clearCameraSync();
        update();
        return;
      }
      guide=passiveButtons;
      mode = guide?'guide':'planner';
      rects = guide?guide.input:full;
      inputPanels=rects;
      visiblePanels=guide?guide.visual:full;
      setAttr(doc.documentElement,'data-overexile-mode',mode);
    }
    if (!guide) updateRestore(viewport, build);
    if (cameraSync) {
      if (JSON.stringify(build)!==cameraSync.buildKey) {
        clearCameraSync();
        if (holdingCamera) {update();return;}
      } else if (mode==='game'&&cameraTree) cameraSync.awaitingTree=false;
    }

    const search_query=mode!=='collapsed'&&layout.tree?ui?.searchQuery||'':'';
    const search_ids=search_query?ui.searchIds:[];
    const planner_dirty=!!ui&&!!doc.querySelector(DESK_HEADER+' [data-testid="desk-save"]:is([data-tone="live"],[data-tone="busy"],[data-tone="fail"],:has(.desk-tb-save-dot)), '+
      ':is('+DESK_HEADER+','+POB_HEADER+',[data-testid="phone-header"]) [data-testid="build-sync-state"][data-state="unsaved"]');
    const planner_game=ui?selectedGame:undefined;
    const wheelChoice=sharedWheelChoice();
    const planner_ptr=planner_game==='poe2'?realmPrefix(win.location.pathname,selectedGame)===PTR_PREFIX:undefined;
    const player=planner_game==='poe2' && !planner_ptr && currentCharacter?.playerPassives();
    followPassiveGuide(mode,build,model,player);
    const state = {mode, tree: !guide&&mode!=='collapsed'&&layout.tree, interactive:guide?true:mode!=='collapsed'&&layout.interactive,
      ...(guide?{game_panel:guide.kind}:{}), ...(guide?.frame?{guide_frame:guide.frame,guide_colors:guideFrameColors()}:{}),
      ...(guideContext?{guide_context:guideContext}:{}),
      ...(mode==='game'&&passiveTarget!==null?{next_passive_target:passiveTarget}:{}),
      ...(mode==='game'&&passiveScope.off?{passive_off_build:true}:{}),
      ...(guidancePanel?{guidance_open:true}:{}),
      ...(player?{player_passives:player}:{}),
      ...(passiveButtons && !guide?{guide_buttons:passiveButtons.input}:{}),
      ...(guide?.editing?{guide_editing:true}:{}),
      show_allocated:showAllocated, ...(wheelChoice?{wheel_choice:wheelChoice}:{}), omit_allocated_passives:selectedGame==='poe2' && omitAllocated.enabled, highlight_colors:highlightColors, node_tooltips:nodeTooltips,
      ...readNodePower(viewport),search_query,search_ids,planner_dirty,planner_game,planner_ptr,rects,panel_rects:inputPanels,build,viewport};
    // Floating menus and hints are masks on the existing tree. Opening or
    // moving them must not discard its registered canvas or pending Node Power.
    const stateKey = JSON.stringify(treeRegions&&transparentMode(mode)
      ? {...state,rects:holdingCamera?full:mode==='planning'&&centre?[...treeRegions.fixed,centre]:treeRegions.fixed,
        panel_rects:treeRegions.fixed} : state);
    if (stateKey !== lastStateKey) {
      // Never carry old marker positions forward after a selection or a
      // viewport/mode change. The host must send fresh registered markers.
      markerData = [];
      projectionData=null;projectionGeneration=-1;
      planTargets=[];planGeneration=-1;planTargetsAt=0;
      planPointerDown=null;
      for (const old of siteSnapshots) {
        old.source.width=1;old.source.height=1;
        if(old.powerSource){old.powerSource.width=1;old.powerSource.height=1;}
      }
      siteSnapshots=[];
      markerBuildKey = build ? JSON.stringify(build) : '';
      markerSearchActive=!!search_query&&transparentMode(mode);
      revision += 1;
      lastStateKey = stateKey;
      effectiveMode = mode;
      mainRect = centre;
      inputPanelRects=inputPanels;
      drawMarkers();
    } else {
      mainRect = centre;
      inputPanelRects=inputPanels;
    }

    // A request ID is an administrative handshake, not camera evidence.
    // Only advertise a real transparent tree; adding/removing the ID does
    // not itself invalidate a previously verified capture or projection.
    // A pointerless tooltip changes only the native visual crop. It is
    // posted immediately but must not discard a verified renderer frame.
    const nodeCard=gameTooltipRect(viewport);
    if (nodeCard && visiblePanels.length<MAX_REGIONS) visiblePanels=[...visiblePanels,nodeCard];
    const wheelRect=positionAscendancyCard(mode,centre,viewport,nodeCard);
    if (wheelRect && visiblePanels.length<MAX_REGIONS) visiblePanels=[...visiblePanels,wheelRect];
    positionPassiveCard(mode,centre,viewport,hud,visiblePanels,state.rects);
    const fades=panelFades(mode,layout,viewport,hud,nodeCard,guide);
    // Fragmented layouts can exceed the native texture budget. The page
    // mask can represent the same regions without dropping a layout update.
    const nativeFades=win.__overexileNativePanelOpacity===true && fades.length<=MAX_REGIONS;
    maskPagePanels(nativeFades?[]:fades);
    const message = {type: 'snapshot', locale:i18n.locale, ...state, panel_rects:visiblePanels, revision,
      highlight_poe2_planned_path:selectedGame==='poe2' && poe2PlannedPath.enabled,
      projection_opacity:opacity.projection,
      ...(nativeFades && fades.length?{panel_opacities:fades}:{}),
      ...(cameraSync&&!cameraSync.awaitingTree&&mode==='game'?{camera_sync:cameraSync.id}:{})};
    const serialized = JSON.stringify(message);
    const now = Date.now();
    // The desktop host's safe input region expires without fresh evidence.
    // Send an unchanged heartbeat as well as immediate layout changes.
    if ((serialized !== lastMessage || now - lastSentAt >= heartbeatMs) && post(message)) {
      lastMessage = serialized;
      lastSentAt = now;
    }
  }

  // The native browser stays mounted while the game panels are closed.
  // Let background DOM and storage changes wait for the next heartbeat.
  // Opening a panel calls update() directly, before the host shows it.
  function betweenPanels() {
    return releaseCapture && nativeTreeOpening===null && !guideLaunchers.length && !guideSession &&
      !restore && !awaitingImport && !cameraSync && win.__seModel?.loaded && Date.now()-lastSentAt<heartbeatMs;
  }

  function schedule() {
    if (scheduled) return;
    scheduled = true;
    // A hidden native host may suspend animation frames while the planner hydrates.
    if (doc.hidden) win.setTimeout(update, 50);
    else win.requestAnimationFrame(update);
  }

  Object.defineProperty(win, '__overexile', {
    value: Object.freeze({refreshLayout:update,resetOpacity(){
      opacity=panelOpacity(null);
      try {storage()?.removeItem(OPACITY_PREF);} catch (_) {}
      applyPanelOpacity();schedule();
    },tradeFinished,setGame,setMode,setGamePanel,setGuideCutouts,setMarkers,setStatus,setUpdateReady,setAscendancyGuide,setObservedAscendancy,setPassiveGuide,setPassiveCandidates,setPassiveRoute,setProjection,setPlanTargets,setGameTooltip,captureTree,planAt,panTree,zoomTree,recenterPowerTree,alignCamera,finishCameraSync,openSearch,
      receiveGuideTracking:payload=>guideTracking?.receive(payload),
      setCharacterGamePresent:value=>currentCharacter?.setPresence(value),
      receiveMobalytics:payload=>guideImport?.receive(payload)}),
    configurable: false, enumerable: false
  });

  // Seeding this ID is an explicit first-run import action by the native
  // host. Ordinary navigation and subsequent launches leave the site alone.
  const initialGame=selectedGame;
  if (awaitingImport || validId(win.__overexileInitialBuild)) {
    let interrupted=false;
    const cancelOnUserInput = event => {
      if (!event.isTrusted) return;
      interrupted=true;
      if (restore) finishRestore(true);
      else if (selectedGame===initialGame && liveRoute() && realmPrefix(win.location.pathname,initialGame)!==PTR_PREFIX)
        clearPending(win.__overexileInitialBuild,initialGame);
      doc.removeEventListener('pointerdown', cancelOnUserInput, true);
      doc.removeEventListener('keydown', cancelOnUserInput, true);
    };
    doc.addEventListener('pointerdown', cancelOnUserInput, {capture: true, passive: true});
    doc.addEventListener('keydown', cancelOnUserInput, {capture: true, passive: true});
    const armRestore=()=>{
      awaitingImport=false;
      const id=win.__overexileInitialBuild;
      if (selectedGame!==initialGame || !liveRoute() || !validId(id) ||
          realmPrefix(win.location.pathname,initialGame)===PTR_PREFIX) return;
      if (interrupted) clearPending(id,initialGame);
      else restore={id,game:initialGame,step:'wait',deadline:Date.now()+30000};
    };
    if (awaitingImport) win.__overexileImportReady.then(()=>{armRestore();schedule();});
    else armRestore();
  }

  if (releaseCapture) {
    // End the drag before reporting the mouse-up that authorizes the new frame.
    listenForTreeDrags(win, active => post({type:'tree-drag',active}));
    listenForPanEdges(win, () => nativeTreeOpening, () => post({type:'pan-edge'}));
    win.addEventListener('keydown', event => {
      if (event.key !== 'Escape' || !event.isTrusted || event.repeat || event.defaultPrevented ||
          event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || !nativeTreeOpening ||
          editableField(event.target) || editableField(doc.activeElement)) return;
      const viewport = [win.innerWidth, win.innerHeight];
      const layout = websiteLayout(viewport);
      if (!layout.tree || layout.dialog || guideSession ||
          [...doc.querySelectorAll(FLOATING_POPUPS + ',[role="menu"],[role="listbox"]')].some(el => visible(el, viewport))) return;
      // Check before the site dismisses a menu, then allow it to consume Escape.
      const opening = nativeTreeOpening;
      win.setTimeout(() => {
        if (!event.defaultPrevented && nativeTreeOpening === opening) post({type:'hide'});
      }, 0);
    }, {capture:true});
    listenForReleases(win, wheel => { if (liveRoute()) post({type:'input-release',wheel}); });
  }

  for (const type of ['pointerdown','click','auxclick','contextmenu','keydown','keyup'])
    doc.addEventListener(type,blockOtherGame,{capture:true,passive:false});

  let waitingForSite=null;
  function start() {
    if (timerStarted) return;
    if (!ensureElements()) {
      if (!waitingForSite && doc.documentElement) {
        waitingForSite=new MutationObserver(start);
        waitingForSite.observe(doc.documentElement,{childList:true,subtree:true});
      }
      return;
    }
    waitingForSite?.disconnect();
    waitingForSite=null;
    timerStarted = true;
    installNativeListboxes();
    for (const type of ['keydown','wheel'])
      win.addEventListener(type,guardLoadoutStep,{capture:true,passive:false});
    new MutationObserver(records => {
      if (betweenPanels()) return;
      // Publish menu openings and closings before the next paint. Waiting for
      // a later animation frame leaves the old native input region in place.
      if (guidePane && guideSession && !guideSession.closing && records.some(guideMenuChanged)) {
        update();
        return;
      }
      // Ignore our own paint/control updates and mode attribute so the
      // adapter cannot create a mutation-observer feedback loop.
      if (records.some(record =>
        record.target !== controls && !controls.contains(record.target) &&
        !modeSwitch.contains(record.target) && record.target !== settingsTab &&
        !reloadButton?.contains(record.target) && !passiveCard?.contains(record.target) &&
        record.target !== markerCanvas && record.target !== planHitLayer && record.target !== showControl && record.target !== cameraProgress && !record.target.hasAttribute?.('data-overexile-guide-toggle') && record.target!==guideFrame &&
        !planHitLayer.contains(record.target) && record.target !== style &&
        !['data-overexile-mode','data-overexile-camera-hold','data-overexile-guide-part','data-overexile-guide-pane','data-overexile-tree-backdrop'].includes(record.attributeName))) schedule();
    }).observe(doc.documentElement, {subtree: true, childList: true, attributes: true, characterData: true});
    const refreshCameraLayout=()=>{
      reloadButton?.removeAttribute('data-overexile-update-compact');
      if(cameraSync)update();else schedule();
    };
    // A resized or navigated page must not retain the old camera request
    // until the next periodic poll or native evaluation.
    win.addEventListener('resize', refreshCameraLayout, {passive: true});
    win.addEventListener('storage',event=>{
      if (event.key===powerContrastKey || event.key===null) powerHighContrast=readOptIn(powerContrastKey,'1');
      if (event.key===ASCENDANCY_CARD_PREF || event.key===null)
        showAscendancyCard=!readOptIn(ASCENDANCY_CARD_PREF,'false');
      if (event.key===OPACITY_PREF || event.key===null) { opacity=readPanelOpacity();applyPanelOpacity(); }
      for (const option of poe2GuideOptions) {
        if (event.key===option.key || event.key===null) option.enabled=readOptIn(option.key);
      }
      if (event.key===nodeTooltipsKey(selectedGame) || event.key===null)
        nodeTooltips=readNodeTooltips(selectedGame);
      if (event.key===HIGHLIGHT_PREF || event.key===null) {
        try { highlightColors=readHighlightColors(storage()?.getItem(HIGHLIGHT_PREF)); } catch (_) {}
        refreshColorEditors();
      }
      schedule();
    });
    win.addEventListener('popstate', refreshCameraLayout);
    doc.addEventListener('visibilitychange',()=>{
      if (doc.hidden) passiveScope.scores?.suspend();
      schedule();
    });
    doc.addEventListener('toggle',event=>{
      if (event.target instanceof win.Element && event.target.hasAttribute('popover')) schedule();
    },true);
    doc.addEventListener('animationend',event=>{
      if (event.target instanceof win.Element && event.target.matches(SITE_NOTICES)) schedule();
    },true);
    win.addEventListener('se:powerhighcontrastchange',event=>{
      powerHighContrast=typeof event.detail==='boolean'?event.detail:readOptIn(powerContrastKey,'1');
      schedule();
    });
    doc.addEventListener('input', schedule, {capture: true, passive: true});
    doc.addEventListener('transitionend',event=>{
      if (event.target instanceof win.Element&&event.target.matches(SITE_HINT+', '+SITE_NOTICES)) schedule();
    },{capture:true,passive:true});
    // Capture before the real site's document-level delegates. Ordinary
    // trusted events still reach those handlers unless a held gesture is
    // the one canceling the handoff.
    for (const type of ['pointerdown','wheel','keydown'])
      win.addEventListener(type,cancelCameraOnInput,{capture:true,passive:false});
    for (const type of ['pointermove','pointerup','pointercancel','mousedown','mousemove','mouseup','click','auxclick','contextmenu'])
      win.addEventListener(type,guardCameraPointer,{capture:true,passive:false});
    doc.addEventListener('click',focusBuildImport,{capture:true,passive:true});
    doc.addEventListener('click',rememberSavedOpen,{capture:true,passive:true});
    doc.addEventListener('click',event=>{
      // Restore the site's own selection before its click handler runs,
      // including clicks on the page that was active behind OverExile.
      if (settingsTab.parentElement?.contains(event.target) && !settingsTab.contains(event.target) &&
          event.target.closest('button')) leaveSettingsTab();
    },{capture:true,passive:true});
    doc.addEventListener('input',event=>{
      if (event.target.matches?.('[data-testid="settings-search"]')) leaveSettingsTab();
    },{capture:true,passive:true});
    doc.addEventListener('click',event=>{
      if (guidePane?.contains(event.target) && event.target.closest(
        '[data-testid^="items-text-row-"], [data-testid^="items-doll-slot-"], [data-testid^="gear-slot-"], [data-picker-anchor]')) {
        guideSession.detail=true;
        schedule();
      }
    },{capture:true,passive:true});
    doc.addEventListener('scroll',()=>{
      if (guideSession && !guideSession.closing) schedule();
    },{capture:true,passive:true});
    doc.addEventListener('pointerdown',event=>{
      if (event.isTrusted) {
        importFocusRequest=null;
        if (guideSession && !guideSession.closing) {
          const editor=guideEditorAt(event.target);
          if (editor) {guideSession.editor=editor;schedule();}
        }
      }
      settingsRequest=null;
    },{capture:true,passive:true});
    doc.addEventListener('focusin',event=>{
      if (guideSession?.editor) {
        const editor=guideEditorAt(event.target);
        if (editor) {guideSession.editor=editor;schedule();}
      }
    },true);
    // Finish the native click before returning keyboard focus to the game.
    // Releasing the KDE browser on pointerdown can swallow the button release.
    doc.addEventListener('click',event=>{
      if (event.isTrusted && guideSession?.editor && !guideEditorAt(event.target)) {
        guideSession.editor=null;schedule();
      }
    },{capture:true,passive:true});
    doc.addEventListener('keyup',event=>{
      if (event.isTrusted && event.key==='Tab' && guideSession?.editor) {
        guideSession.editor=guideEditorAt(doc.activeElement);schedule();
      }
    },true);
    win.addEventListener('blur',()=>{
      if (guideSession?.editor) {guideSession.editor=null;schedule();}
    });
    doc.addEventListener('keydown',event=>{
      if (event.isTrusted) {importFocusRequest=null;settingsRequest=null;}
    },{capture:true});
    doc.addEventListener('wheel',event=>{if (event.isTrusted) settingsRequest=null;},{capture:true,passive:true});
    // Same-document localStorage changes do not dispatch a storage event.
    // A bounded poll catches those and CSS-only layout changes without
    // modifying the site's browser APIs or reading its network traffic.
    win.setInterval(()=>{if (!betweenPanels()) update();},250);
    update();
  }

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start, {once: true});
  else start();
})();
