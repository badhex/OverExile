#!/usr/bin/env python3
"""Run the injection against a real WebKit DOM in a disposable profile.

Linux: GDK_BACKEND=x11 xvfb-run -a /usr/bin/python3 tests/bridge-webkit.py
The fixture has no external assets or network requests. Its HTML uses only
a few known selectors from the live site, not the site's UI or artwork.
"""
import base64
import json
import math
import os
import sys
import zlib
import ctypes
from pathlib import Path

# GTK can otherwise prefer the real Wayland desktop even when xvfb-run
# supplies a temporary X11 display.
os.environ["GDK_BACKEND"] = "x11"
if not os.environ.get("DISPLAY") or not Path(os.environ.get("XAUTHORITY","")).parent.name.startswith("xvfb-run."):
    raise SystemExit("Run this test in xvfb-run")
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import Gtk, Gdk, WebKit2, GLib

BRIDGE = Path(__file__).resolve().parents[1] / "assets" / "bridge.js"
GUIDE_SOURCES = json.loads(BRIDGE.with_name("guide-sources.json").read_text())
OVERLAY_LOCALES = json.loads(BRIDGE.with_name("overlay-locales.json").read_text())
FIXTURE = """<!doctype html><html>
<head><meta name="se-version" content="f00cafe123"><style>
 html,body{margin:0;width:100%;height:100%;background:#171819}
 :root{--se-surface-solid:#263038;--se-ink-2:#dce4e8;--border-card:#647485;--desk-insp-w:180px;--desk-gap:0px}
 @keyframes fixture-shell-entry{from{transform:scale(.98)}to{transform:none}}
 .animate-shell-in{animation:fixture-shell-entry 8s both}
 [data-build-root],.desk-shell{height:100%}
 .desk-shell{display:flex;flex-direction:column}
 .desk-toolbar{height:44px;background:#27313a;position:relative;z-index:3;display:flex;align-items:center;gap:8px}
 .desk-toolbar button{font-family:var(--fixture-header-font,Arial,sans-serif)}
 .desk-tb-l{width:292px;flex:none;display:flex;align-items:center;gap:5px}
 .desk-seg{display:flex;align-items:center;gap:4px}
 .desk-tb-r{margin-left:auto;display:flex;gap:8px;padding-right:8px}
 .desk-panes{display:flex;flex:1}
 .desk-side-pane,.desk-insp{width:180px;background:#263038}
 .desk-shell:not([data-insp="true"]) .desk-insp{position:fixed;left:calc(100vw + 8px);top:44px;bottom:0;pointer-events:none}
 .desk-work{flex:1;position:relative}
 #tabpanel-tree{width:100%;height:100%}
 #tabpanel-items{position:absolute;inset:0}
 #parked-item-card{position:absolute;left:200px;top:200px;width:300px;height:200px;background:#345}
 #parked-portal{position:fixed;left:450px;top:260px;width:220px;height:130px;opacity:0}
 #parked-portal>[role=menu]{width:100%;height:100%;background:#345}
 [data-testid=tree-input-surface]{position:relative;width:100%;height:100%}
 .se-tree-bleed-canvas{position:fixed;inset:0;width:100%;height:100%;background:#556677}
 [data-tree-hud-band]{position:absolute;top:4px;left:8px;right:8px;display:flex;justify-content:space-between;pointer-events:none}
 [data-tree-hud-band]>div{pointer-events:auto}
 [data-tree-hud-band]>[data-tree-hud-tools-col]{position:relative;pointer-events:none;min-width:0}
 [data-tree-hud-tools-col]>div{pointer-events:auto}
 #se-hint{position:fixed;width:230px;height:85px;box-sizing:border-box;padding:8px;background:#263747;color:white;z-index:340;pointer-events:none}
 #embedded-attribute{position:absolute;left:180px;top:200px;width:220px;height:150px;background:#263747;z-index:20}
 #popover{position:fixed;left:300px;top:220px;width:150px;height:90px;background:#283747}
 #dialoghost{position:fixed;inset:0;background:#2229}
 #dialoghost>[role=dialog]{position:absolute;top:110px;left:100px;width:360px;height:200px;background:#345}
 [data-testid=desk-palette]{position:fixed;inset:0;background:#2229;z-index:40}
 [data-testid=desk-palette]>[role=dialog]{position:absolute;top:100px;left:260px;width:500px;height:350px;background:#345}
 [hidden]{display:none!important}
</style></head>
<body><div data-build-root class="animate-shell-in"><div class="desk-shell" data-side="true" data-insp="true">
 <header class="desk-toolbar"><div class="desk-tb-l"><div class="desk-tb-name">Fixture build</div>
  <button data-testid="account-menu-button">Settings</button>
  <button type="button" data-testid="desk-search" aria-label="Search">Search</button>
  </div><nav class="desk-seg" role="tablist" aria-label="Build sections">
   <button id="tab-tree" role="tab" data-desk-view="tree">Tree</button>
   <button id="tab-items" role="tab" data-desk-view="items">Items</button>
   <button id="tab-config" role="tab" aria-controls="tabpanel-config" data-desk-view="config">Config</button>
   <button id="tab-compare" role="tab" data-desk-view="compare" aria-label="Compare" data-hint="Compare current builds">Compare</button>
  </nav><div class="desk-tb-r">
   <a data-testid="header-game-poe1" href="/poe1" data-hint="Switch to Path of Exile 1" title="Original game 1 title">PoE 1</a>
   <a data-testid="header-game-poe2" href="/poe2" data-hint="Path of Exile 2" title="Original game 2 title">PoE 2</a>
   <button data-testid="ptr-open-current-build">PTR</button>
   <button data-testid="desk-toggle-inspector" aria-pressed="true">Inspector</button>
  </div>
 </header>
 <div class="desk-panes">
  <aside class="desk-side-pane" id="desk-side-pane">Statistics</aside>
  <main class="desk-work" data-desk-tab="tree">
   <div id="tabpanel-tree">
    <div data-testid="tree-input-surface">
     <canvas data-tree-stage="passive" class="se-tree-bleed-canvas"></canvas>
     <div data-tree-hud-band><div data-testid="tree-hud-topleft"><button>Passives</button></div><div data-tree-hud-tools-col><div><button id="fixture-tree-search">Search</button>
       <button data-testid="node-power-toggle" aria-pressed="false">Node power</button>
       <span data-testid="node-power-door-computing" hidden>Computing</span>
     </div></div></div>
     <div id="embedded-attribute" data-testid="poe2-attribute-picker" hidden>
       Choose attribute <button id="attr-close" type="button">Close</button>
       <button id="attr-strength" type="button">Strength</button>
     </div>
    </div>
   </div>
   <div id="tabpanel-config" role="tabpanel" hidden>
    <nav data-testid="config-section-index"><button data-testid="config-index-general" aria-current="true">General</button>
      <button data-testid="config-index-notes">Notes</button><button data-testid="config-index-party">Party</button></nav>
    <div data-testid="config-chapter"><div data-browse-anchor="general" data-section-active="true">General</div>
      <div data-browse-anchor="notes">Notes</div><div data-browse-anchor="party">Party</div></div>
   </div>
   <div id="tabpanel-items" role="tabpanel" hidden>
    <label>Item name <input id="fixture-item-name" /></label>
    <div id="parked-item-card" data-state="open">Retained item list</div>
   </div>
  </main>
  <aside class="desk-insp">Inspector
   <button data-testid="node-power-mode-dps" aria-pressed="true">DPS</button>
   <button data-testid="node-power-mode-defence" aria-pressed="false">Defence</button>
   <button data-testid="node-power-mode-both" aria-pressed="false">Both</button>
   <button data-testid="node-power-metric" data-value="">Combined DPS</button>
   <button data-testid="node-power-main-skill" data-value="5:0:SparkPlayer">Spark</button>
  </aside>
 </div></div></div>
 <div data-testid="settings-sheet" role="dialog" aria-modal="true" hidden
      style="position:fixed;z-index:50;inset:0 0 0 auto;width:560px;background:#111;overflow:auto">
   <button data-testid="settings-sheet-close">Close</button>
   <div><input data-testid="settings-search" type="search">
     <nav><button data-testid="settings-nav-appearance" aria-current="page">Appearance</button>
          <button data-testid="settings-nav-general">General</button></nav>
   </div>
   <div><div class="se-settings" data-testid="settings-section-appearance">Native appearance</div></div>
 </div>
 <div id="popover" role="menu" hidden><button>Menu item</button></div>
 <div id="dialoghost" data-modal-action-host hidden><div role="dialog" aria-modal="true">Dialog</div></div>
 <div id="parked-portal" hidden><div role="menu">Retained invisible popup</div></div>
 <div id="se-hint" data-testid="se-hint" role="tooltip" hidden>Compare current builds</div>
 <div data-testid="desk-palette" hidden><div role="dialog" aria-modal="true" aria-label="Search">
  <input data-testid="desk-palette-input" aria-label="Search" type="text" />
 </div></div>
 <script>
  const canvas=document.querySelector('canvas[data-tree-stage=passive]');
  canvas.width=1100;canvas.height=740;
  const context=canvas.getContext('2d');
  for(let x=280;x<850;x+=28)for(let y=150;y<610;y+=28){
    context.fillStyle=(x+y)%3?'#4a81c5':'#ad702e';
    context.fillRect(x,y,13,13);
  }
  context.fillStyle='#ca2b92';context.fillRect(530,280,40,40);
  context.strokeStyle='#4cda81';context.lineWidth=7;
  context.beginPath();context.moveTo(570,300);context.lineTo(674,300);context.stroke();
  window.siteClicks=[];
  window.siteTrustedClicks=[];
  window.treeTabClicks=0;
  window.siteWheels=[];
  window.siteWheelEvents=[];
  window.siteDrags=0;
  window.siteDragGestures=[];
  window.inputEvents=[];
  window.searchOpens=0;
  window.toolbarActions={poe1:0,poe2:0,ptr:0,compare:0};
  document.addEventListener('click',e=>{
    const sheet=document.querySelector('[data-testid=settings-sheet]');
    if(e.target.closest('[data-testid=account-menu-button]'))setTimeout(()=>sheet.hidden=false,40);
    if(e.target.closest('[data-testid=settings-sheet-close]')) {
      sheet.hidden=true;
      // The real drawer removes labels and IDs from its closing content.
      for(const el of sheet.querySelectorAll('[data-overexile-settings-tab],[data-overexile-control],[data-overexile-control] *'))
        for(const name of ['id','for','role','aria-labelledby','title','aria-label'])el.removeAttribute(name);
    }
    const tab=e.target.closest('button[data-testid^="settings-nav-"]');
    if(!tab)return;
    for(const b of tab.parentElement.children)b.removeAttribute('aria-current');
    tab.setAttribute('aria-current','page');
    const pane=sheet.querySelector('.se-settings');
    pane.dataset.testid=tab.dataset.testid.replace('-nav-','-section-');
    pane.textContent=tab.textContent;
  });
  window.navConfigClicks=0;
  window.hudSearchClicks=0;window.hudPowerClicks=0;
  document.querySelector('#fixture-tree-search').addEventListener('click',()=>window.hudSearchClicks++);
  document.querySelector('[data-testid=node-power-toggle]').addEventListener('click',()=>window.hudPowerClicks++);
  const inspectorToggle=document.querySelector('[data-testid=desk-toggle-inspector]');
  inspectorToggle.addEventListener('click',()=>{
    const expanded=inspectorToggle.getAttribute('aria-pressed')==='true';
    inspectorToggle.setAttribute('aria-pressed',String(!expanded));
    const shell=document.querySelector('.desk-shell');
    if(expanded)shell.removeAttribute('data-insp');else shell.setAttribute('data-insp','true');
  });
  const hint=document.querySelector('#se-hint');
  // Like the site's global data-hint portal, retain delegation when the
  // toolbar is remounted in the earlier fixture regression.
  document.addEventListener('pointerover',e=>{
    const anchor=e.target.closest('#tab-compare,[data-testid^="header-game-"][data-hint]');if(!anchor||anchor.contains(e.relatedTarget))return;
    const r=anchor.getBoundingClientRect();hint.style.left=(r.x+r.width/2-115)+'px';hint.style.top=(r.bottom+5)+'px';
    hint.textContent=anchor.dataset.hint;
    hint.hidden=false;hint.setAttribute('data-shown','');
  });
  document.addEventListener('pointerout',e=>{
    const anchor=e.target.closest('#tab-compare,[data-testid^="header-game-"][data-hint]');if(!anchor||anchor.contains(e.relatedTarget))return;
    hint.hidden=true;hint.removeAttribute('data-shown');
  });
  document.querySelector('nav.desk-seg').addEventListener('click',e=>{
    if(e.target.closest('[data-overexile-version]')) window.navConfigClicks++;
  });
  for (const [id,key] of [['header-game-poe1','poe1'],['header-game-poe2','poe2'],['ptr-open-current-build','ptr']]) {
    const item=document.querySelector('[data-testid='+id+']');
    for(const event of ['click','auxclick','keydown'])
      item.addEventListener(event,e=>{window.toolbarActions[key]++;e.preventDefault()});
  }
  document.querySelector('#tab-compare').addEventListener('click',()=>window.toolbarActions.compare++);
  document.addEventListener('click',e=>{
    const tab=e.target.closest('header.desk-toolbar button[role=tab][data-desk-view]');
    if(!tab||tab.disabled||!['tree','items','config'].includes(tab.dataset.deskView))return;
    const tree=tab.dataset.deskView==='tree';
    if(tree)window.treeTabClicks++;
    document.querySelector('main').dataset.deskTab=tab.dataset.deskView;
    document.querySelector('#tabpanel-tree').hidden=!tree;
    const items=document.querySelector('#tabpanel-items');
    const itemView=tab.dataset.deskView==='items';
    items.hidden=!itemView;
    items.classList.toggle('se-tab-parked',!itemView);
    items.style.opacity=itemView?'1':'0';
    document.querySelector('#tabpanel-config').hidden=tab.dataset.deskView!=='config';
  });
  const searchPalette=document.querySelector('[data-testid=desk-palette]');
  const searchInput=searchPalette.querySelector('input');
  document.addEventListener('click',e=>{
    if (!e.target.closest('[data-testid=desk-search]')) return;
    window.searchOpens++;
    // The actual site mounts its palette asynchronously. Deliberately omit
    // autofocus here so the adapter's narrow focus fallback is exercised.
    setTimeout(()=>{searchPalette.hidden=false;},60);
  });
  document.addEventListener('keydown',e=>{
    if (e.key==='Escape'&&!searchPalette.hidden) {
      searchInput.blur();searchPalette.hidden=true;
    }
  });
  for(const type of ['pointerdown','pointerup','mousedown','mouseup','click'])
    document.addEventListener(type,e=>window.inputEvents.push([type,e.isTrusted,e.clientX,e.clientY]),true);
  document.querySelector('[data-testid=tree-input-surface]').addEventListener('click',e=>{
    if(e.isTrusted&&(e.target===e.currentTarget||e.target===canvas))window.siteTrustedClicks.push([e.clientX,e.clientY]);
    if(!e.isTrusted&&e.target===e.currentTarget)window.siteClicks.push([e.clientX,e.clientY]);
  });
  const stage=document.querySelector('[data-testid=tree-input-surface]');
  stage.addEventListener('wheel',e=>{
    window.siteWheels.push(e.deltaY);
    window.siteWheelEvents.push([e.deltaY,e.clientX,e.clientY,e.isTrusted]);
  });
  let drag=null;
  stage.addEventListener('mousedown',e=>{
    if(!e.isTrusted&&e.target===stage) drag=[[e.clientX,e.clientY]];
  });
  stage.addEventListener('mousemove',e=>{
    if(e.buttons===1) {
      window.siteDrags++;
      if(drag)drag.push([e.clientX,e.clientY]);
    }
  });
  stage.addEventListener('mouseup',e=>{
    if(drag){drag.push([e.clientX,e.clientY]);window.siteDragGestures.push(drag);drag=null;}
  });
  document.querySelector('#attr-close').addEventListener('click',()=>document.querySelector('#embedded-attribute').hidden=true);
  document.querySelector('#attr-strength').addEventListener('click',()=>{
    const key='solved_exile_poe2_display_v1',d=JSON.parse(localStorage.getItem(key));
    d.shown.view.nodes=[77,88];localStorage.setItem(key,JSON.stringify(d));
    document.querySelector('#embedded-attribute').hidden=true;
  });
 </script>
</body></html>"""

capture = """(() => {
 const s=window.messages.filter(m=>m.type==='snapshot').at(-1);
 const cv=document.querySelector('[data-overexile-markers]');
 const at=(x,y)=>[...cv.getContext('2d').getImageData(Math.round(x*devicePixelRatio),Math.round(y*devicePixelRatio),1,1).data];
 const p=at(550,300)[3];
 const hit=document.querySelector('[data-overexile-plan-hit]');
 const show=document.querySelector('[data-overexile-restore]');
 const modes=document.querySelector('[data-overexile-mode-switch]');
 const glyph=modes?.querySelector('[data-overexile-mode-track]');
 const thumb=glyph?.firstElementChild;
 const sheet=document.querySelector('[data-testid=settings-sheet]');
 const tabs=[...sheet.querySelectorAll('nav button')];
 const cardToggle=document.querySelector('[data-overexile-show-ascendancy]');
 const updateButton=document.querySelector('[data-overexile-update-ready]');
 const versionButton=document.querySelector('[data-overexile-version]');
 const reload=document.querySelector('[data-overexile-reload]');
 const versionBanner=document.querySelector('[data-testid=ptr-promo-banner],[data-testid=ptr-active-banner]');
 const reportBug=document.querySelector('[data-overexile-control] [data-overexile-report-bug]');
 const toolbarBug=document.querySelector('[data-overexile-version-controls] [data-overexile-report-bug]');
 const header=document.querySelector('header[data-testid="desk-toolbar"],header.desk-toolbar');
 const importInput=document.querySelector('[data-testid="build-import-textarea"]');
 const importOther=document.querySelector('#fixture-import-other');
 const options=document.querySelector('[data-overexile-control]');
 const status=document.querySelector('[data-overexile-status]');
 const ascGuide=document.querySelector('[data-overexile-ascendancy-guide]');
 const wheel=document.querySelector('[data-overexile-wheel]');
 const passives=document.querySelector('[data-overexile-passives]');
 const cameraProgress=document.querySelector('[data-overexile-camera-progress]');
 const treeTools=document.querySelector('[data-tree-hud-tools-col]');
 const treeLeftHud=document.querySelector('[data-testid=tree-hud-topleft]');
 const treeSearch=document.querySelector('#fixture-tree-search');
 const treePower=document.querySelector('[data-testid=node-power-toggle]');
 const inspector=document.querySelector('.desk-insp');
 const hint=document.querySelector('#se-hint');
 const compare=document.querySelector('#tab-compare');
 const p1=document.querySelector('[data-testid=header-game-poe1]');
 const r=e=>{const b=e?.getBoundingClientRect();return b?[b.x,b.y,b.width,b.height]:null};
 const realVisible=e=>!!e&&e.getBoundingClientRect().width>0&&getComputedStyle(e).visibility==='visible';
 const realHit=e=>{const b=e?.getBoundingClientRect();return !!b&&b.width>0&&e.contains(document.elementFromPoint(b.x+b.width/2,b.y+b.height/2))};
 const allocatedToggle=document.querySelector('[data-overexile-show-allocated]');
 const attr=document.querySelector('#embedded-attribute');
 const closeAttr=document.querySelector('#attr-close');
 const closeAttrRect=closeAttr.getBoundingClientRect();
 const closeAttrHit=document.elementFromPoint(closeAttrRect.x+closeAttrRect.width/2,closeAttrRect.y+closeAttrRect.height/2);
 const treeSurface=document.querySelector('[data-testid=tree-input-surface]');
 const itemName=document.querySelector('#fixture-item-name');
 const hudButton=document.querySelector('[data-tree-hud-band] button');
 const hudRect=hudButton?.getBoundingClientRect();
 const hudTop=hudRect&&document.elementFromPoint(hudRect.x+hudRect.width/2,hudRect.y+hudRect.height/2);
 const planMessage=window.messages.filter(m=>m.type==='plan-node').at(-1);
 const pngSize=url=>{if(!url)return null;const s=atob(url.slice(url.indexOf(',')+1));const u32=n=>((s.charCodeAt(n)*256+s.charCodeAt(n+1))*256+s.charCodeAt(n+2))*256+s.charCodeAt(n+3);return [u32(16),u32(20)];};
 return JSON.stringify({s,mode:document.documentElement.getAttribute('data-overexile-mode'),gameGuide:window.inspectGameGuide?.(),
   modifierHit:document.elementFromPoint(392,352)?.id==='fixture-modifier-action',
   languageLabels:[reload?.title, reportBug?.textContent, options?.querySelector('summary')?.textContent,
     options?.querySelector('[data-overexile-highlight-planned-path]')?.textContent,
     options?.querySelector('[data-overexile-highlight-planned-path]')?.title,cardToggle?.textContent],
   languageDraft:options?.querySelector('[data-overexile-track-url]')?.value,
   mobalytics:window.inspectMobalytics?.(), gameControls:window.inspectGameControls?.(),
   beforeMount:window.bridgeModifiedLoadingShell, transfer:window.fixtureTransferResult,
   savedFailure:window.inspectSavedFailure?.(), realmChoice:window.inspectRealmChoice?.(),
   htmlBg:getComputedStyle(document.documentElement).backgroundColor,
   canvasVisibility:getComputedStyle(document.querySelector('.se-tree-bleed-canvas')).visibility,
   toolbarVisibility:getComputedStyle(header).visibility,
   markerOpacity:getComputedStyle(document.querySelector('[data-overexile-markers]')).opacity,
   markerPointer:getComputedStyle(document.querySelector('[data-overexile-markers]')).pointerEvents,
   markerDisplay:getComputedStyle(cv).display,
   edgeClipPixels:window.edgeClipPoints?.map(([x,y])=>at(x,y))??null,
   messageCount:window.messages.length,
   markerAlpha:p,
   markerPixel:at(550,300),
   powerLabelPixel:at(550,280),
   movedPixel:at(630,300),
   pathPixel:at(600,300),
   outsidePixel:at(590,400),
   searchRingPixel:at(563,300),
   searchRingOutside:at(568,300),
   siteClicks:window.siteClicks,
   siteTrustedClicks:window.siteTrustedClicks,
   treeTabClicks:window.treeTabClicks,
   treeHit:treeSurface.contains(document.elementFromPoint(550,300)),
   activeTab:document.querySelector('main').dataset.deskTab,
   itemNameValue:itemName.value,itemNameHit:realHit(itemName),
   siteWheels:window.siteWheels,
   siteWheelEvents:window.siteWheelEvents,
   siteDrags:window.siteDrags,
   siteDragGestures:window.siteDragGestures,
   inputEvents:window.inputEvents.slice(-12),
   planningHit:hit&&getComputedStyle(hit).display!=='none',
   planningTarget:!!hit&&hit.contains(document.elementFromPoint(550,300)),
   hudHit:!!hudButton&&!!hudTop&&hudButton.contains(hudTop),
   planMessage:planMessage??null,
   planMessageCount:window.messages.filter(m=>m.type==='plan-node').length,
   actionResult:window.actionResult??null,
   cacheResult:window.cacheResult??null,
   storedCapture:window.storedCapture&&{revision:window.storedCapture.revision,frame_id:window.storedCapture.frame_id,width:window.storedCapture.width,height:window.storedCapture.height,rect:window.storedCapture.rect,stage_rect:window.storedCapture.stage_rect,blocked_rects:window.storedCapture.blocked_rects,png:window.storedCapture.data_url?.startsWith('data:image/png;base64,')},
   powerCapture:window.powerCapture&&{revision:window.powerCapture.revision,frame_id:window.powerCapture.frame_id,png:window.powerCapture.power_data_url?.startsWith('data:image/png;base64,'),effectSize:pngSize(window.powerCapture.power_data_url)},
   oldRevision:window.oldRevision ?? null,
   cameraTest:window.cameraTest??null,
   layoutTest:window.layoutTest??null,
   consentChoices:window.consentChoices,
   consentControls:[...document.querySelectorAll('[data-consent-toast] :is(button,a)')].map(e=>[r(e),realHit(e)]),
   popupButtons:[...document.querySelectorAll('[data-fixture-popup] button')].map(e=>[e.textContent,r(e),realHit(e)]),
   popupActions:window.popupActions,
   toolsRect:r(treeTools),leftHudRect:r(treeLeftHud),treeSearchHit:realHit(treeSearch),treePowerHit:realHit(treePower),
   hudSearchClicks:window.hudSearchClicks,hudPowerClicks:window.hudPowerClicks,
   stageRect:r(treeSurface),inspectorRect:r(inspector),inspectorExpanded:document.querySelector('.desk-shell').getAttribute('data-insp')==='true',
   hintRect:r(hint),hintShown:hint.hasAttribute('data-shown')&&realVisible(hint),
   badCameraSnapshot:window.messages.some(m=>m.type==='snapshot'&&'camera_sync' in m&&
     (m.mode!=='game'||m.tree!==true||!m.build)),
   cameraProgressVisible:realVisible(cameraProgress),cameraProgressRect:r(cameraProgress),cameraProgressText:cameraProgress?.textContent??'',
   pending:localStorage.getItem('overexile:initial-build-pending'),
   hasColorKey:!!options.querySelector('[data-overexile-legend]'),
   colorFields:Object.fromEntries([...options.querySelectorAll('[data-overexile-color]')].map(e=>[e.dataset.overexileColor,e.value])),
   colorLabels:Object.fromEntries([...options.querySelectorAll('[data-overexile-color]')].map(e=>[e.dataset.overexileColor,e.labels[0]?.textContent.replace(/\\s+/g,' ')])),
   omitAllocatedSwitch:(() => {
     const b=options.querySelector('[data-overexile-omit-allocated]');
     return b && [b.getAttribute('aria-checked'),!b.hidden];
   })(),
   plannedPathSwitch:(() => {
     const b=options.querySelector('[data-overexile-highlight-planned-path]');
     return b && [b.getAttribute('aria-checked'),realHit(b)];
   })(),
   plannedPathPreference:localStorage.getItem('overexile:poe2:highlight-planned-path'),
   nodeTooltipSwitches:[...options.querySelectorAll('[role=switch][data-overexile-node-tooltip]')].map(e=>[
     e.dataset.overexileNodeTooltip,e.getAttribute('aria-checked')==='true',realHit(e)]),
   allocatedToggleVisible:!!allocatedToggle&&getComputedStyle(allocatedToggle).display!=='none'&&getComputedStyle(allocatedToggle).visibility!=='hidden',
   allocatedTogglePressed:allocatedToggle?.getAttribute('aria-pressed')??null,
   allocatedPreference:localStorage.getItem('overexile:show-allocated'),
   hideSent:window.messages.some(m=>m.type==='hide'),
   restoreVisible:!!show&&getComputedStyle(show).display!=='none'&&getComputedStyle(show).visibility!=='hidden',
   restoreText:show?.textContent??'',
   controlsVisibility:getComputedStyle(document.querySelector('[data-overexile-control]')).visibility,
   dialogOpen:!document.querySelector('#dialoghost').hidden,
   portalVisibility:getComputedStyle(document.querySelector('#dialoghost')).visibility,
   popupVisibility:getComputedStyle(document.querySelector('#popover')).visibility,
   parkedItemsVisibility:getComputedStyle(document.querySelector('#tabpanel-items')).visibility,
   switchVisible:realVisible(modes),switchHit:realHit(modes),switchText:modes?.textContent,switchRect:r(modes),
   switchAdjacent:!!modes&&modes.previousElementSibling===compare,switchCount:document.querySelectorAll('[data-overexile-mode-switch]').length,
   switchPosition:modes&&getComputedStyle(modes).position,switchDisabled:modes?.disabled,switchName:modes?.getAttribute('aria-label'),
   switchGlyph:glyph && thumb && {track:r(glyph),thumb:r(thumb),trackRadius:getComputedStyle(glyph).borderTopLeftRadius,
     checked:modes.getAttribute('aria-checked')==='true',hidden:glyph.getAttribute('aria-hidden')},
   switchDeskView:modes?.getAttribute('data-desk-view'),singleSwitch:modes?.matches('button[role=switch]') && !modes.querySelector('button'),
   compareRect:r(compare),sectionVisible:realVisible(options),triggerCount:document.querySelectorAll('[data-overexile-trigger]').length,
   updateVisible:realVisible(updateButton),updateHit:realHit(updateButton),updateRect:r(updateButton),
   reload:{adjacent:!!reload&&versionButton?.nextElementSibling===reload,hit:realHit(reload),rect:r(reload),
     count:document.querySelectorAll('[data-overexile-reload]').length,name:reload?.getAttribute('aria-label'),
     requests:window.messages.filter(m=>m.type==='reload').length,baseline:window.reloadBeforeOffer??0},
   versionText:versionButton?.textContent,versionHit:realHit(versionButton),versionRect:r(versionButton),
   versionCount:document.querySelectorAll('[data-overexile-version]').length,versionNested:!!versionButton?.parentElement?.closest('button,a'),
   versionBannerRect:r(versionBanner),versionBesideBanner:!!versionBanner?.parentElement?.contains(versionButton),
   versionPlacement:versionButton?.dataset.overexileVersion,versionBarOpacity:versionBanner&&getComputedStyle(versionBanner).opacity,
   updateCount:document.querySelectorAll('[data-overexile-update-ready]').length,
   updateIsReload:!!updateButton&&updateButton===reload&&versionButton?.nextElementSibling===reload,
   updateCaption:realVisible(updateButton?.querySelector('span')),
   updateDot:updateButton&&updateButton.hasAttribute('data-overexile-update-compact')&&
     parseFloat(getComputedStyle(updateButton,'::after').width)>=4&&parseFloat(getComputedStyle(updateButton,'::after').height)>=4,
   updateIcon:!!updateButton?.querySelector('svg[aria-hidden=true]'),updateText:updateButton?.textContent,updateTitle:updateButton?.title,
   updateType:updateButton?.type,updateRole:updateButton?.getAttribute('role'),updateDeskView:updateButton?.getAttribute('data-desk-view'),
   reloadZone:reload?.closest('[data-testid=pob-character-controls]')?'nostalgia':versionButton?.dataset.overexileVersion,
   updateRequests:window.messages.filter(m=>m.type==='install-update'),
   reportBug:{visible:realVisible(reportBug),hit:realHit(reportBug),rect:r(reportBug),type:reportBug?.type},
   toolbarBug:{adjacent:!!toolbarBug&&reload?.nextElementSibling===toolbarBug,hit:realHit(toolbarBug),rect:r(toolbarBug),
     iconOnly:!!toolbarBug?.querySelector('svg[aria-hidden="true"]') && !toolbarBug.textContent.trim(),
     name:toolbarBug?.getAttribute('aria-label'),title:toolbarBug?.title,
     actions:window.messages.slice(window.bugStart).filter(m=>['report-bug','reload','install-update'].includes(m.type))},
   reportBugRequests:window.messages.filter(m=>m.type==='report-bug'),
   tradeItem:window.messages.filter(m=>m.type==='item-trade').at(-1)?.item,
   updateLeaks:['b'.repeat(64),'c'.repeat(64)].some(token=>
     (document.documentElement.outerHTML+JSON.stringify(localStorage)+JSON.stringify(sessionStorage)).includes(token)),
   headerRect:r(header),headerWrap:header?.getAttribute('data-overexile-toolbar-wrap'),
   importFocus:{exists:!!importInput,focused:!!importInput&&document.activeElement===importInput,
     otherFocused:!!importOther&&document.activeElement===importOther,value:importInput?.value??null,
     evidence:window.importFixture??null},
   navConfigClicks:window.navConfigClicks,
   configPicker:window.inspectConfigPicker?.(),
   inSettings:sheet.contains(options),configClean:!document.querySelector('#tabpanel-config [data-overexile-control],#tabpanel-config [data-overexile-config-link]'),
   currentSettings:tabs.filter(e=>e.getAttribute('aria-current')==='page').map(e=>e.textContent),
   settingsTabs:tabs.filter(e=>e.textContent==='OverExile' && e.getAttribute('aria-controls')===options.id).length,
   nativeSection:realVisible(sheet.querySelector('.se-settings')),
   cardToggle:cardToggle&&[cardToggle.getAttribute('aria-checked'),realHit(cardToggle)],
   settingsAccessible:!!options.querySelector('#overexile-opacity-left[aria-label="Left panel opacity"]')
     && !!options.querySelector('[data-overexile-rgb] input[aria-label="Incorrect allocation red"]')
     && !!cardToggle?.matches('button[role=switch]')
     && !!sheet.querySelector('nav [id="overexile-settings-tab"][aria-controls="overexile-options"]'),
   cardPreference:localStorage.getItem('overexile:show-ascendancy-card'),
   statusText:status?.textContent,statusTitle:status?.title,statusVisible:realVisible(status),versionTitle:versionButton?.title,
   wheel:{visible:realVisible(wheel),names:[...(wheel?.querySelectorAll('section > div')||[])].map(n=>n.textContent),
     maps:wheel?.querySelectorAll('svg').length||0,rect:r(wheel?.querySelector('svg')),button:r(wheel?.querySelector('button'))},
   passiveGuide:{text:passives?.innerText||'',button:r(passives?.querySelector('button')),
     scope:r(passives?.querySelector('[data-passive-scope][role=switch]')),
     off:passives?.querySelector('[data-passive-scope]')?.getAttribute('aria-checked'),
     priorities:[...(passives?.querySelectorAll('[data-passive-priority]')||[])].map(b=>[b.textContent,b.getAttribute('aria-pressed'),r(b)]),
     picker:!!passives?.querySelector('[data-passive-target]'),details:r(passives?.querySelector('output'))},
   plannedSection:!!ascGuide,
   wheelSelected:wheel?.querySelectorAll('section:last-of-type [data-overexile-ascendancy-node][data-selected="true"]').length,
   wheelPaths:wheel?.querySelectorAll('section:last-of-type polyline').length,
   actions:[...options.querySelectorAll('[data-overexile-actions] button')].map(e=>e.textContent),
   chosenMode:({'true':'Actual allocation','false':'Planning'})[modes?.getAttribute('aria-checked')]??null,
   sectionHit:realHit(options),toolbarActions:window.toolbarActions,
   poe1:{disabled:p1.getAttribute('aria-disabled'),title:p1.title,tabIndex:p1.tabIndex,href:p1.getAttribute('href')},
   legacyPoe1:document.querySelector('[data-testid=pob-game-poe1]')?
     {disabled:document.querySelector('[data-testid=pob-game-poe1]').getAttribute('aria-disabled'),
      href:document.querySelector('[data-testid=pob-game-poe1]').getAttribute('href')}:null,
   poe2Href:document.querySelector('[data-testid=header-game-poe2]').getAttribute('href'),
   shellAnimation:getComputedStyle(document.querySelector('.animate-shell-in')).animationName,
   shellTransform:getComputedStyle(document.querySelector('.animate-shell-in')).transform,
   searchOpen:!document.querySelector('[data-testid=desk-palette]').hidden,
   searchFocused:document.activeElement===document.querySelector('[data-testid=desk-palette-input]'),
   searchOpens:window.searchOpens,
   searchValue:document.querySelector('[data-testid=desk-palette-input]').value,
   attrVisible:!attr.hidden&&getComputedStyle(attr).visibility==='visible',
   attrCloseHit:!!closeAttrHit&&closeAttr.contains(closeAttrHit),
   inspectorVisibility:getComputedStyle(document.querySelector('.desk-insp')).visibility,
   hudVisibility:getComputedStyle(document.querySelector('[data-tree-hud-band]')).visibility
 });
})()"""

checks = []
errors = []


def covers(rects, x, y):
    return any(r["x"] <= x < r["x"] + r["width"] and
               r["y"] <= y < r["y"] + r["height"] for r in rects)


def game(state, held=False, inspector=True):
    assert state["s"]["type"] == "snapshot", state
    assert state["s"]["mode"] == "game", state
    assert state["s"]["tree"] is True, state
    assert state["mode"] == "game", state
    assert state["htmlBg"] == "rgba(0, 0, 0, 0)", state
    assert state["canvasVisibility"] == "hidden", state
    assert state["toolbarVisibility"] == "visible", state
    assert state["inspectorVisibility"] == "visible", state
    assert state["hudVisibility"] == "visible", state
    assert state["markerPointer"] == "none", state
    w, h = state["s"]["viewport"]
    assert covers(state["s"]["rects"], 50, 25), state
    assert covers(state["s"]["rects"], 50, h / 2), state
    if inspector:
        assert covers(state["s"]["rects"], w - 50, h / 2), state
    else:
        assert not covers(state["s"]["panel_rects"], w - 50, h / 2),state
        if not held:
            assert not covers(state["s"]["rects"],w-50,h/2),state
    if held:
        assert state["s"]["rects"]==[{"x":0,"y":0,"width":w,"height":h}],state
        assert not covers(state["s"]["panel_rects"],w/2,h/2),state
        assert state["planningHit"] and state["planningTarget"],state
        assert state["cameraProgressVisible"] and "camera" in state["cameraProgressText"].lower(),state
        x,y,pw,ph=state["cameraProgressRect"]
        assert covers(state["s"]["panel_rects"],x+pw/2,y+ph/2),state
    else:
        assert not covers(state["s"]["rects"], w / 2, h / 2), state


def planner(state):
    assert state["s"]["mode"] == "planner", state
    assert state["canvasVisibility"] == "visible", state
    assert state["htmlBg"] != "rgba(0, 0, 0, 0)", state
    w, h = state["s"]["viewport"]
    assert covers(state["s"]["rects"], w / 2, h / 2), state


def popup(state):
    game(state)
    assert covers(state["s"]["rects"], 330, 240), state


def resized(state):
    game(state)
    assert covers(state["s"]["rects"], 205, 300), state


def unknown(state):
    assert state["s"]["tree"] is False, state
    planner(state)

def interactive_login(state):
    unknown(state)
    assert state["s"]["interactive"] is True, state

def noninteractive_loading(state):
    unknown(state)
    assert state["s"]["interactive"] is False, state

def interactive_legacy_planner(state):
    # A partially mounted Nostalgia shell still exposes the website.
    interactive_login(state)
    assert state["legacyPoe1"] == {"disabled": "true", "href": None}, state
    assert state["switchVisible"] and state["switchDisabled"] and not state["switchAdjacent"], state

def docked_tree(state):
    assert state["s"]["mode"] == "game" and state["s"]["tree"], state["s"]["mode"]
    assert state["s"]["interactive"] and state["switchText"] == "Game tree" and not state["switchDisabled"]
    masks = state["s"]["rects"]
    assert not covers(masks, 620, 240), "Workstation took input from the game inside its Tree tile"
    for x, y in [(280, 240), (620, 575), (620, 62), (50, 240), (1000, 240)]:
        assert covers(masks, x, y), f"The dock or sidebar lost input at {(x, y)}"

def no_nostalgia_build(state):
    assert state["mode"] == "game" and state["s"]["build"] is None

def nostalgia_tree(state):
    assert state["mode"] == "game" and state["s"]["tree"] and not state["switchDisabled"]
    assert state["s"]["build"]["name"] == "Nostalgia draft" and state["s"]["build"]["nodes"] == [77]
    masks = state["s"]["rects"]
    assert covers(masks, 75, 280) and covers(masks, 600, 710), "Sidebar or bottom tree controls lost input"
    assert not covers(masks, 600, 300), "Nostalgia intercepted the game tree"

theme_checks = [
    ("Workstation exposes its Tree tile and keeps the other tiles interactive", """
     const main=document.querySelector('main.desk-work'), shell=document.querySelector('.desk-shell');
     shell.dataset.ws='true'; main.dataset.deskTab='workspace';
     const dock=document.createElement('div');dock.dataset.testid='ws-dock';dock.style.cssText='position:absolute;inset:0;background:#557';
     dock.innerHTML='<section class="ws-group" style="position:absolute;left:245px;top:0;right:0;height:380px;background:#557"><div class="ws-strip"><button role="tab" data-testid="ws-tab-tree" aria-selected="true">Tree</button></div><div data-ws-host="tree" data-on style="height:350px"></div></section>';
     main.append(dock);dock.querySelector('[data-ws-host]').append(document.querySelector('#tabpanel-tree'));
     window.__overexile.setMode('game')""", docked_tree),
    ("Switching to Planner restores the website's Workstation canvas",
     "document.querySelector('[data-overexile-mode-switch]').click()", planner),
    ("Switching back reopens only the Workstation Tree tile",
     "document.querySelector('[data-overexile-mode-switch]').click()", docked_tree),
    ("Closing the Tree tile restores the interactive Workstation", """
     document.querySelector('[data-ws-host]').hidden=true;
     document.querySelector('[data-testid=ws-tab-tree]').setAttribute('aria-selected','false')""",
     interactive_login),
    ("Returning to Classic restores its original tree area", """
     const main=document.querySelector('main.desk-work');main.prepend(document.querySelector('#tabpanel-tree'));
     main.querySelector('[data-testid=ws-dock]').remove();main.dataset.deskTab='tree';delete document.querySelector('.desk-shell').dataset.ws""", game),
    ("Nostalgia uses its live build title, level, skill and points to identify an unsaved build", """
     document.querySelector('.desk-shell').hidden=true;
     const shell=document.createElement('div');shell.dataset.testid='pob-shell';
     shell.style.cssText='position:absolute;inset:0;background:#ededed';
     shell.innerHTML='<div data-testid="pob-top-band" style="height:40px"><span data-testid="build-file-name"><span class="se-hdr-name">Nostalgia draft</span> PoE 2</span><span data-testid="pob-points">1 / 25</span><input data-testid="pob-level" value="2"><button data-testid="pob-options">Options</button></div>'+
       '<div data-testid="pob-sidebar" style="position:absolute;top:40px;bottom:0;width:240px"><div><button data-testid="pob-mode-tree" aria-pressed="true">Tree</button><button data-testid="pob-mode-history">History</button></div><button data-testid="sidebar-selected-skill-select" data-value="0:0:Spark">Spark</button></div>'+
       '<main data-testid="pob-viewport" style="position:absolute;inset:40px 0 0 240px;background:#fafafa"></main>';
     document.querySelector('[data-build-root]').append(shell);
     const pane=document.querySelector('#tabpanel-tree');shell.querySelector('main').append(pane);
     const bar=document.createElement('div');bar.dataset.testid='pob-tree-bar';bar.style.cssText='position:absolute;bottom:0;width:100%;height:38px';
     bar.innerHTML='<button>Search</button>';pane.append(bar);
     const prefix='solved_exile_poe2_',model=JSON.parse(localStorage.getItem(prefix+'model_v1')),display=JSON.parse(localStorage.getItem(prefix+'display_v1'));
     delete model.savedSource;sessionStorage.setItem(prefix+'model_v1',JSON.stringify(model));
     Object.assign(display.shown.view,{points_used:1,level:2,main_group:1,nodes:[77]});sessionStorage.setItem(prefix+'display_v1',JSON.stringify(display));
     window.__overexile.setMode('game')""", nostalgia_tree),
    ("Nostalgia rejects a calculation after the displayed level changes", """
     document.querySelector('[data-testid=pob-level]').value='3';window.__overexile.setMode('game')""",
     no_nostalgia_build),
    ("Changing looks restores the original Classic build and input regions", """
     const pane=document.querySelector('#tabpanel-tree');
     pane.querySelector('[data-testid=pob-tree-bar]').remove();document.querySelector('main.desk-work').prepend(pane);
     document.querySelector('[data-testid=pob-shell]').remove();document.querySelector('.desk-shell').hidden=false;
     for (const suffix of ['model_v1','display_v1']) sessionStorage.removeItem('solved_exile_poe2_'+suffix)""", game),
]

def parked_items(state):
    game(state)
    assert state["parkedItemsVisibility"] == "hidden",state
    assert not covers(state["s"]["panel_rects"],550,300),state

OPEN_SETTINGS="document.querySelector('[data-overexile-version]').click()"
CLOSE_SETTINGS="document.querySelector('[data-testid=settings-sheet-close]').click()"
SETTINGS_TAB="document.querySelector('[data-overexile-settings-tab]').click()"
TREE_TOGGLE="document.querySelector('[data-overexile-mode-switch]').click()"

REPORT_BUG_SELECTOR="[data-overexile-control] [data-overexile-report-bug]"
TOOLBAR_BUG_SELECTOR="[data-overexile-version-controls] [data-overexile-report-bug]"
REPORT_BUG_BUTTON="document.querySelector("+json.dumps(REPORT_BUG_SELECTOR)+")"
REPORT_BUG_REQUEST={"type":"report-bug","channel":"a"*64,"solved_version":"f00cafe123"}

def sliding_switch(state, checked):
    glyph=state.get("switchGlyph")
    assert glyph and glyph["hidden"]=="true", "Missing sliding tree switch and thumb"
    x,y,w,h=glyph["track"]
    tx,ty,tw,th=glyph["thumb"]
    assert w>h and tw==th<h and abs((ty+th/2)-(y+h/2))<1, glyph
    assert (tx+tw/2>x+w/2)==checked and glyph["checked"]==checked, glyph

def toolbar_closed(state):
    game(state)
    sliding_switch(state,True)
    assert state["singleSwitch"] and state["triggerCount"]==0, "Expected one tree toggle and no standalone launcher"
    assert state["switchText"]=="Game tree" and state["switchVisible"] and state["switchHit"],state
    assert state["chosenMode"]=="Actual allocation" and state["switchAdjacent"] and state["switchCount"]==1,state
    assert state["switchName"]=="Game tree (off for Planner)" and not state["switchDisabled"] and not state["sectionVisible"],state
    assert state["switchPosition"] in ("relative","static") and state["switchDeskView"] is None,state
    assert state["versionCount"]==1 and state["versionHit"],state
    x,y,w,h=state["switchRect"];cx,cy,cw,ch=state["compareRect"]
    assert 0 <= x-(cx+cw) <= 12 and abs((y+h/2)-(cy+ch/2))<3,state
    assert covers(state["s"]["panel_rects"],x+w/2,y+h/2),state
    assert state["shellAnimation"]=="none" and state["shellTransform"]=="none",state
    assert state["poe1"]=={"disabled":"true","title":"","tabIndex":-1,"href":None},state
    assert state["poe2Href"]=="/poe2",state

def settings_section(state):
    assert state["s"]["mode"]=="planner" and state["activeTab"]=="tree",state
    assert state["settingsAccessible"],"Missing settings IDs, switch semantics or slider labels"
    assert state["inSettings"] and state["sectionVisible"] and state["sectionHit"],state
    assert state["configClean"] and not state["nativeSection"] and state["navConfigClicks"]==0,state
    assert state["currentSettings"]==["OverExile"] and state["settingsTabs"]==1,state
    assert state["actions"]==["Show allocated","Reset colors","Report bug"],state["actions"]
    assert not state["hasColorKey"], "Settings contains a duplicate highlight color key"
    assert state["colorLabels"] == {"missing":"Needs allocation", "incorrect":"Incorrect allocation",
                                    "completed":"Allocated", "search":"Search matches"}, state["colorLabels"]

def report_bug_open(state,requests=0):
    settings_section(state)
    assert state["reportBug"]["visible"] and state["reportBug"]["hit"],state
    assert state["reportBug"]["type"]=="button",state
    assert state["reportBugRequests"]==[REPORT_BUG_REQUEST]*requests,state

def toolbar_planning(state):
    planner(state)
    sliding_switch(state,False)
    assert not state["sectionVisible"] and state["switchAdjacent"] and state["switchCount"]==1,state
    assert state["chosenMode"]=="Planning",state
    assert not state["planningHit"] and state["markerDisplay"]=="none",state
    assert state["treeHit"] and state["s"]["tree"] is True,state
    w,h=state["s"]["viewport"]
    assert state["s"]["rects"]==state["s"]["panel_rects"]==[{"x":0,"y":0,"width":w,"height":h}],state

def full_planner_clicked(state):
    toolbar_planning(state)
    assert state["siteTrustedClicks"]==[[550,300]],state
    assert state["planMessageCount"]==0,state

def items_mode(state):
    assert state["s"]["mode"]=="planner" and state["s"]["tree"] is False,state
    assert state["s"]["interactive"] is True and state["activeTab"]=="items",state
    assert state["htmlBg"]!="rgba(0, 0, 0, 0)" and state["itemNameHit"],state
    assert state["itemNameValue"]=="Test edit" and state["chosenMode"]=="Planning",state

def full_planner_return_tree(state):
    toolbar_planning(state)
    assert state["treeTabClicks"]==1,state

def actual_return_tree(clicks):
    def expected(state):
        toolbar_closed(state)
        assert state["chosenMode"]=="Actual allocation" and state["activeTab"]=="tree",state
        assert state["treeTabClicks"]==clicks and state["itemNameValue"]=="Test edit",state
    return expected

def blocked_tree_switch(clicks):
    def expected(state):
        assert state["s"]["mode"]=="planner" and state["activeTab"]=="items",state
        assert state["chosenMode"]=="Planning" and state["treeTabClicks"]==clicks,state
        assert state["itemNameValue"]=="Test edit",state
    return expected

def dialog_blocks_tree_switch(state):
    blocked_tree_switch(4)(state)
    assert state["dialogOpen"] and state["portalVisibility"]=="visible",state

def toolbar_fallback(state):
    game(state)
    assert state["switchVisible"] and state["switchHit"] and not state["switchAdjacent"],state
    x,y,w,h=state["switchRect"]
    assert covers(state["s"]["rects"],x+w/2,y+h/2),state

def unsupported_game(state):
    toolbar_closed(state)
    assert state["toolbarActions"]=={"compare":1,"poe1":0,"poe2":1,"ptr":1},state

IMPORT_ERROR = "Unable to import browser builds: the saved library is too large."

def visible_status(message):
    def expected(state):
        settings_section(state)
        assert state["statusVisible"],state
        assert state["statusText"]==state["statusTitle"]==message,state
        assert "Open OverExile settings" in state["versionTitle"],state
    return expected

def native_settings(label):
    def expected(state):
        assert state["currentSettings"]==[label] and state["nativeSection"],state
        assert state["settingsTabs"]==1 and not state["sectionVisible"] and state["configClean"],state
    return expected

toolbar_checks=[
    ("the top bar has one checked Game tree switch beside Compare and one settings launcher", "", toolbar_closed),
    ("the version shortcut opens only the OverExile page in Settings",OPEN_SETTINGS,report_bug_open),
    ("the previously selected native page still works", "document.querySelector('[data-testid=settings-nav-appearance]').click()",native_settings("Appearance")),
    ("the Settings tab opens the same controls",SETTINGS_TAB,settings_section),
    ("another native tab can take over", "document.querySelector('[data-testid=settings-nav-general]').click()",native_settings("General")),
    ("replacing the site navigation keeps exactly one OverExile tab", """
     const nav=document.querySelector('[data-testid=settings-sheet] nav');
     const replacement=nav.cloneNode(true);replacement.querySelector('[data-overexile-settings-tab]').remove();
     nav.replaceWith(replacement)""",native_settings("General")),
    ("closing Settings restores the prior view",CLOSE_SETTINGS,toolbar_closed),
    ("opening Settings normally keeps the site's selection","document.querySelector('[data-testid=account-menu-button]').click()",native_settings("General")),
    ("the remounted tab still opens the full settings page",SETTINGS_TAB,settings_section),
    ("page-generated Report bug click cannot request browser navigation",REPORT_BUG_BUTTON+".click()",report_bug_open),
    ("trusted Report bug click requests only the bug-report action","@report-bug-click",lambda s:report_bug_open(s,1)),
    ("closing the drawer returns directly to Game tree", CLOSE_SETTINGS, toolbar_closed),
    ("the tree toggle opens the actual interactive planner",
     TREE_TOGGLE+";window.treeTabClicks=0",toolbar_planning),
    ("a real pointer click reaches the site's own tree in Planning", "@trusted-click",full_planner_clicked),
    ("Planning can edit the full Items pane","document.querySelector('#tab-items').click();document.querySelector('#fixture-item-name').value='Test edit'",items_mode),
    ("clicking Tree from Items preserves explicit Planning", "@tree-tab-click",full_planner_return_tree),
    ("Planning keeps item edits when switching site sections", "document.querySelector('#tab-items').click()",items_mode),
    ("Actual allocation navigates to the real Tree tab from Items",TREE_TOGGLE,actual_return_tree(2)),
    ("Actual allocation allows temporary full Items editing without changing preference", "document.querySelector('#tab-items').click()",items_mode),
    ("clicking Tree from a temporary Items tab resumes the game overlay", "@tree-tab-click",actual_return_tree(3)),
    ("Actual allocation does not activate a disabled Tree tab", "document.querySelector('#tab-items').click();document.querySelector('#tab-tree').disabled=true;"+TREE_TOGGLE,blocked_tree_switch(3)),
    ("Actual allocation does not activate an aria-disabled Tree tab", "const tree=document.querySelector('#tab-tree');tree.disabled=false;tree.setAttribute('aria-disabled','true');"+TREE_TOGGLE,blocked_tree_switch(3)),
    ("Actual allocation does not click through a popup covering the Tree tab", """
     const tab=document.querySelector('#tab-tree');tab.removeAttribute('aria-disabled');
     const r=tab.getBoundingClientRect(),cover=document.createElement('div');cover.id='tree-tab-cover';
     Object.assign(cover.style,{position:'fixed',left:r.x+'px',top:r.y+'px',width:r.width+'px',height:r.height+'px',zIndex:20});
     document.body.append(cover);"""+TREE_TOGGLE,blocked_tree_switch(3)),
    ("re-enabled Tree remains usable after the blocked mode switch", "document.querySelector('#tree-tab-cover').remove();"+TREE_TOGGLE,actual_return_tree(4)),
    ("Actual allocation leaves any open site dialog untouched", "document.querySelector('#tab-items').click();document.querySelector('#dialoghost').hidden=false;window.__overexile.setMode('game')",dialog_blocks_tree_switch),
    ("closing the dialog does not auto-navigate away from the site's Items pane", "document.querySelector('#dialoghost').hidden=true",items_mode),
    ("manual Tree selection restores the game after the dialog closes", "@tree-tab-click",actual_return_tree(5)),
    ("fallback remains reachable when responsive site removes Compare","document.querySelector('#tab-compare').style.display='none'",toolbar_fallback),
    ("the tree switch re-anchors when Compare returns","document.querySelector('#tab-compare').style.display=''",toolbar_closed),
    ("PoE1 button is inert for click, pointer and keyboard; others remain functional",
     "const p=document.querySelector('[data-testid=header-game-poe1]');p.click();p.dispatchEvent(new MouseEvent('auxclick',{button:1,bubbles:true,cancelable:true}));p.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,cancelable:true}));document.querySelector('[data-testid=header-game-poe2]').click();document.querySelector('[data-testid=ptr-open-current-build]').click();document.querySelector('#tab-compare').click()",unsupported_game),
    ("replacing site's complete toolbar section reattaches one owned normal-flow button",
     "const nav=document.querySelector('nav.desk-seg');const replacement=nav.cloneNode(true);replacement.querySelectorAll('[data-overexile-mode-switch]').forEach(e=>e.remove());nav.replaceWith(replacement)",toolbar_closed),
    ("browser import failure remains visible despite ordinary native status updates",
     "window.__overexileImportError="+json.dumps("  "+IMPORT_ERROR+"  ")+";window.__overexile.setStatus('Actual allocation · differences only');"+OPEN_SETTINGS,visible_status(IMPORT_ERROR)),
    ("ordinary status is visible when the browser import has no error",
     "delete window.__overexileImportError;window.__overexile.setStatus('Waiting for linked build…')",visible_status("Waiting for linked build…")),
    ("Game tree returns from the Settings status",CLOSE_SETTINGS,toolbar_closed)
]

startup_checks = [
        ("native startup preference uses full planner mode", "", toolbar_planning),
        ("planner can opt into game mode", "window.__overexile.setMode('game')", game),
] if "--planner" in sys.argv else []

def native_tree_tab(tab, clicks):
    def check(state):
        assert (state["activeTab"],state["treeTabClicks"])==(tab,clicks),(state["activeTab"],state["treeTabClicks"])
        assert state["itemNameValue"]=="Uncommitted fixture edit",state["itemNameValue"]
    return check

native_tree_checks = [
    ("opening the native passive tree selects the site's real Tree tab",
     "document.querySelector('#tab-items').click();document.querySelector('#fixture-item-name').value='Uncommitted fixture edit';window.treeTabClicks=0;window.__overexile.setGamePanel(null,1,11)",native_tree_tab("tree",1)),
    ("later samples of the open tree respect manual planner navigation",
     "document.querySelector('#tab-config').click();window.__overexile.setGamePanel(null,1,11)",native_tree_tab("config",1)),
    ("temporarily covering the same tree with a guide preserves the user's tab",
     "window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.83],edge:.65},2,null);window.__overexile.setGamePanel(null,3,11)",native_tree_tab("config",1)),
    ("a genuine close and reopen selects Tree again",
     "window.__overexile.setGamePanel(null,4,null);window.__overexile.setGamePanel(null,5,12)",native_tree_tab("tree",2)),
    ("an open dialog keeps the opening request from activating a tab",
     "document.querySelector('#tab-items').click();document.querySelector('#dialoghost').hidden=false;window.__overexile.setGamePanel(null,6,13)",native_tree_tab("items",2)),
    ("a pending native opening takes effect after the player's dialog closes",
     "document.querySelector('#dialoghost').hidden=true",native_tree_tab("tree",3)),
    ("an opening waits for a disabled or unmounted Tree tab",
     "document.querySelector('#tab-items').click();document.querySelector('#tab-tree').disabled=true;window.__overexile.setGamePanel(null,7,14)",native_tree_tab("items",3)),
    ("the native opening selects the Tree tab once it becomes usable",
     "document.querySelector('#tab-tree').disabled=false",native_tree_tab("tree",4)),
    ("closing the real tree cancels a deferred tab switch",
     "document.querySelector('#tab-config').click();document.querySelector('#dialoghost').hidden=false;window.__overexile.setGamePanel(null,8,15);window.__overexile.setGamePanel(null,9,null);document.querySelector('#dialoghost').hidden=true",native_tree_tab("config",4)),
    ("the PoE1 planner also selects its own Tree tab on native opening",
     "history.replaceState(null,'','/poe1');window.__overexile.setGame('poe1');window.__overexile.setGamePanel(null,10,16)",native_tree_tab("tree",5)),
    ("restore the fixture to the PoE2 Tree tab",
     "history.replaceState(null,'','/poe2');window.__overexile.setGame('poe2');window.__overexile.setGamePanel(null,11,null)",game),
    ("an opening waits while the player edits an item",
     """document.querySelector('#tab-items').click();window.__overexile.setGamePanel(null,11,null);
     const edit=document.querySelector('#fixture-item-name');edit.focus();
     if(document.activeElement!==edit)throw Error('The fixture item editor did not receive focus');
     window.__overexile.setGamePanel(null,12,17)""",native_tree_tab("items",5)),
    ("leaving the item editor preserves the draft and lets Tree open",
     "document.querySelector('#fixture-item-name').blur()",native_tree_tab("tree",6)),
    ("an opening waits for the site's Tree tab to mount",
     "document.querySelector('#tab-config').click();window.detachedTreeTab=document.querySelector('#tab-tree');window.detachedTreeTab.remove();window.__overexile.setGamePanel(null,13,18)",native_tree_tab("config",6)),
    ("a newly mounted real Tree tab receives the pending opening",
     "document.querySelector('nav.desk-seg').prepend(window.detachedTreeTab)",native_tree_tab("tree",7)),
    ("opening Tree remembers a pending Passives selection while Atlas mounts",
     """document.querySelector('#tab-items').click();
     const modes=document.createElement('div');modes.id='native-tree-modes';
     modes.style.cssText='position:absolute;left:200px;top:150px;z-index:40';
     modes.innerHTML='<button data-testid=tree-mode-atlas aria-pressed=true>Atlas</button><button data-testid=atlas-strategy-picker>Strategy</button>';
     document.querySelector('#tabpanel-tree').append(modes);window.__overexile.setGamePanel(null,14,19)""",
     lambda s:(native_tree_tab("tree",8)(s),interactive_login(s))),
    ("a delayed Passives control switches from Atlas to the actual passive tree",
     """const modes=document.querySelector('#native-tree-modes'),button=document.createElement('button');
     button.dataset.testid='tree-mode-passives';button.textContent='Passives';
     button.onclick=()=>modes.querySelector('[data-testid=tree-mode-atlas]').setAttribute('aria-pressed','false');
     modes.append(button)""",lambda s:(native_tree_tab("tree",8)(s),game(s))),
    ("an opening stays pending when a temporary Tree button has no site handler",
     """document.querySelector('#native-tree-modes').remove();document.querySelector('#tab-config').click();
     const tab=document.querySelector('#tab-tree'),placeholder=tab.cloneNode(true);window.detachedTreeTab=tab;
     placeholder.addEventListener('click',event=>event.stopPropagation());tab.replaceWith(placeholder);
     window.__overexile.setGamePanel(null,15,20)""",native_tree_tab("config",8)),
    ("the mounted site's replacement Tree tab receives the pending opening",
     "document.querySelector('#tab-tree').replaceWith(window.detachedTreeTab)",native_tree_tab("tree",9)),
    ("an opened Items guide takes precedence over the still-open passive tree",
     """document.querySelector('#tab-config').click();window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.83],edge:.65},16,null);
     document.querySelector('[data-overexile-guide-toggle=inventory]').click()""",native_tree_tab("items",9)),
    ("closing that guide restores the manual Config tab for the same opening",
     "window.__overexile.setGamePanel(null,17,20)",native_tree_tab("config",9)),
    ("an Items guide can also be open before a new passive tree opens",
     """window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.83],edge:.65},18,null);
     document.querySelector('[data-overexile-guide-toggle=inventory]').click()""",native_tree_tab("items",9)),
    ("a new opening selects Tree after the Items guide restores its previous tab",
     "window.__overexile.setGamePanel(null,19,21)",native_tree_tab("tree",10)),
    ("finish native-opening checks on the original passive tree",
     "window.__overexile.setGamePanel(null,0,null)",game),
]
checks.extend(startup_checks)
checks.extend(toolbar_checks)

def linked_game(state):
    settings_section(state)
    assert state["s"]["build"]["nodes"] == [11, 19], state
    assert state["pending"] is None, state
    assert isinstance(state["s"]["revision"], int), state
    assert state["colorFields"] == state["s"]["highlight_colors"], state["colorFields"]

def painted(state):
    game(state)
    assert state["markerAlpha"] > 0, state

def invalidated(state):
    game(state)
    assert state["markerAlpha"] == 0, state
    assert state["s"]["revision"] != state["oldRevision"], state

def planning(state):
    assert state["s"]["mode"] == "planning", state
    assert state["htmlBg"] == "rgba(0, 0, 0, 0)", state
    assert state["canvasVisibility"] == "hidden", state
    assert state["planningHit"] and state["planningTarget"], state
    assert state["hudHit"], state
    assert not state["hasColorKey"], "Planning added a duplicate highlight color key"
    assert covers(state["s"]["rects"], 550, 300), state
    assert not covers(state["s"]["panel_rects"], 550, 300), state

def targets_ready(state):
    planning(state)
    assert state["actionResult"] is True, state
    assert state["planMessage"] is None, state  # untrusted page-generated click
    assert state["siteClicks"] == [], state

def hit_message(state):
    planning(state)
    m=state["planMessage"]
    assert m and m["id"] == 77 and m["frame_generation"] == 345, state
    assert m["revision"] == state["s"]["revision"], state
    assert m["channel"] == "a"*64, state
    assert abs(m["x"]-550)<4 and abs(m["y"]-300)<4, state
    assert state["siteClicks"] == [], state  # planning hit never auto-clicks the site

def captured(state):
    planning(state)
    c=state["storedCapture"]
    assert c and c["png"] and c["width"] == 640, state
    assert c["revision"] == state["s"]["revision"], state
    assert c["rect"]["width"] == 1100 and c["stage_rect"]["width"] == 740, state

def allocated_on(state):
    settings_section(state)
    assert state["sectionVisible"], state
    assert state["s"].get("show_allocated") is True, state
    assert state["allocatedTogglePressed"] == "true", state
    assert state["allocatedPreference"] == "true", state

def allocated_off(state):
    linked_game(state)
    assert state["s"].get("show_allocated") is False, state
    assert state["allocatedToggleVisible"] and state["allocatedTogglePressed"] == "false", state
    assert state["allocatedPreference"] == "false", state

def unchanged_capture(state):
    captured(state)
    assert state["cacheResult"] == {"same": True, "unchanged": True, "hasPixels": False}, state

def projected(state):
    planning(state)
    assert state["actionResult"] is True, state
    assert state["markerPixel"] == [202,43,146,255], state  # exact old frame, not newly green live canvas
    assert state["outsidePixel"][3] == 0, state

def path_projected(state):
    planning(state)
    assert state["markerPixel"][3] == 0, state
    assert state["pathPixel"] == [76,218,129,255], state

def projection_moved(state):
    planning(state)
    assert state["markerPixel"][3] == 0 and state["movedPixel"] == [202,43,146,255], state

def late_projection_rejected(state):
    projection_moved(state)
    assert state["actionResult"] is False, state

def native_panel_clip(state):
    planning(state)
    assert state["actionResult"] is True, state
    assert state["markerPixel"][3] == 0 and state["movedPixel"][3] > 0, state

def site_clicked(state):
    planning(state)
    assert state["actionResult"] is True and state["siteClicks"] == [[550,300]], state

def site_click_rejected(state):
    planning(state)
    assert state["actionResult"] is False and state["siteClicks"] == [[550,300]], state

def camera_zoom(state):
    game(state)
    assert state["actionResult"] is True and state["siteWheels"] == [-120], state
    assert state["siteClicks"] == [[550,300]], state

def camera_pan(state):
    game(state)
    assert state["actionResult"] is True and state["siteDrags"] == 8, state
    assert state["siteClicks"] == [[550,300]], state

def power_loading(state):
    game(state)
    assert state["s"]["node_power"] is True and state["s"]["node_power_loading"] is True, state
    assert "Combined DPS" in state["s"]["node_power_key"] and "SparkPlayer" in state["s"]["node_power_key"], state

def power_captured(state):
    game(state)
    assert state["s"]["node_power"] is True and state["s"]["node_power_loading"] is False, state
    assert state["powerCapture"]["png"], state
    assert state["powerCapture"]["effectSize"] == [1100,740], state  # keep renderer-native label resolution

def power_painted(state):
    game(state)
    assert state["markerPixel"] == [238,54,30,255], state
    assert state["outsidePixel"][3] == 0 and state["pathPixel"][3] == 0, state

def signed_in_power(state):
    power_painted(state)
    power_captured(state)
    assert state["s"]["build"]["id"] == "b_fixture", state
    assert state["s"]["build"]["nodes"] == [77], state
    assert state["s"]["revision"] == state["powerCapture"]["revision"], state

def signed_in_comparison(state):
    power_captured(state)
    assert state["actionResult"] is True and state["s"]["build"]["nodes"] == [77], state
    assert state["markerPixel"] == [238,54,30,255], state
    for key in ("movedPixel", "pathPixel"):
        r,g,b,a=state[key]
        assert r<=2 and g>=220 and b>=250 and a>0, state
    assert state["outsidePixel"][3] == 0, state

SIGNED_IN_COMPARISON = "const f=window.powerCapture;window.actionResult=window.__overexile.setProjection({matrix:[1,0,0,1,0,0],frame_id:f.frame_id,source_rect:f.rect,power_layer:true,power_clip:[{x:540,y:290,width:23,height:23}],nodes:[{x:630,y:300,r:12,kind:'missing',color:'#00e5ff'}],paths:[{points:[[570,300],[630,300]],width:6,kind:'missing',color:'#00e5ff'}]},f.revision,701)"

def signed_in_planner(state):
    toolbar_planning(state)
    assert state["s"]["build"]["id"]=="b_fixture" and state["s"]["build"]["nodes"]==[77],state
    assert state["s"]["node_power"] is True and state["markerAlpha"]==0,state
    assert state["actionResult"] is False,state

def power_cleared(state):
    game(state)
    assert state["markerPixel"][3] == 0, state

def defence_switch(state):
    power_cleared(state)
    assert json.loads(state["s"]["node_power_key"])[0] == "defence", state
    assert state["s"]["node_power_loading"] and state["actionResult"] is False, state

def defence_power(state):
    power_captured(state)
    assert json.loads(state["s"]["node_power_key"])[0] == "defence", state
    assert state["markerPixel"] == [30,173,255,255], state

def both_switch(state):
    power_cleared(state)
    assert json.loads(state["s"]["node_power_key"])[0] == "both", state

def both_power(state):
    power_captured(state)
    assert json.loads(state["s"]["node_power_key"])[0] == "both", state
    assert state["markerPixel"] == [238,54,30,255] and state["movedPixel"] == [30,173,255,255], state

def changed_power_view(state, high_contrast, weapon_set):
    assert json.loads(state["s"]["node_power_key"])[-2:] == [high_contrast, weapon_set], state["s"]["node_power_key"]
    assert state["s"]["revision"] != state["layoutTest"]["beforeRevision"]
    assert state["s"]["build"]["nodes"] == state["layoutTest"]["originalNodes"]

def power_off(state):
    game(state)
    assert state["s"]["node_power"] is False and state["s"]["node_power_loading"] is False, state
    assert state["s"]["node_power_key"] == "", state

def stale_power(state):
    power_off(state)
    assert state["powerCapture"] and not state["powerCapture"].get("png")

def split_tree(state):
    power_captured(state)
    assert state["layoutTest"]["targets"] == [[77, 550, 300]]
    assert state["markerPixel"] == [238,54,30,255], state
    assert state["powerLabelPixel"] == [48,240,112,255], state
    assert state["pathPixel"][3] == 0, "The colored tree background leaked into Node Power"
    assert state["layoutTest"]["stale"] is False, "A moved WebGL base must invalidate the old camera"
    assert state["layoutTest"]["misaligned"] is None
    assert state["layoutTest"]["missing"] is None
    assert state["layoutTest"]["cleared"] is None and state["layoutTest"]["redraws"] == 1

def attribute_open(state):
    planner(state)
    assert state["attrVisible"] and state["attrCloseHit"], state
    assert not state["planningHit"], state

def attribute_chosen(state):
    planning(state)
    assert not state["attrVisible"] and state["s"]["build"]["nodes"] == [77,88], state

def attribute_closed(state):
    planning(state)
    assert not state["attrVisible"] and state["s"]["build"]["nodes"] == [77,88], state

checks.extend([
    ("Settings shows the linked build's highlight colors", OPEN_SETTINGS, linked_game),
    ("show allocated includes completed guide nodes and stores preference", "document.querySelector('[data-overexile-show-allocated]')?.click()", allocated_on),
    ("completed node preference survives full Planning mode", "window.__overexile.setMode('planner');window.__overexile.setMode('game');"+OPEN_SETTINGS, allocated_on),
    ("disable show allocated restores differences-only highlighting", "document.querySelector('[data-overexile-show-allocated]')?.click()", allocated_off),
    ("close allocation options before projecting the guide", CLOSE_SETTINGS, toolbar_closed),
    ("matching snapshot revision draws a filled fallback", "window.oldRevision=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;window.__overexile.setMarkers([{x:550,y:300,r:10,color:'#ffd36c'}],window.oldRevision)", painted),
    ("new calculation clears prior marks", "const key='solved_exile_poe2_display_v1';const d=JSON.parse(localStorage.getItem(key));d.shown.view.nodes=[77];d.shown.view.node_modes=[];localStorage.setItem(key,JSON.stringify(d))", invalidated),
    ("late old-revision marks cannot be painted", "window.__overexile.setMarkers([{x:550,y:300,r:10,color:'#ffd36c'}],window.oldRevision)", invalidated),
    ("matching revision can paint again", "window.__overexile.setMarkers([{x:550,y:300,r:10,color:'#ffd36c'}],window.messages.filter(m=>m.type==='snapshot').at(-1).revision)", painted),
    ("internal direct planning intercepts the whole center but preserves actual site panels", "window.__overexile.setMode('planning')", planning),
    ("registered target accepts bounded native frame and rejects synthetic hit", "window.actionResult=window.__overexile.setPlanTargets([{id:77,x:550,y:300,r:20}],window.messages.filter(m=>m.type==='snapshot').at(-1).revision,345);document.querySelector('[data-overexile-plan-hit]').dispatchEvent(new MouseEvent('click',{bubbles:true,clientX:550,clientY:300}))", targets_ready),
    ("trusted planning click sends authenticated node identity", "@trusted-click", hit_message),
    ("capture reads the hidden real site canvas", "window.storedCapture=window.__overexile.captureTree(640)", captured),
    ("an identical renderer frame retains its registered image without retransmission",
     "const f=window.storedCapture;const repeat=window.__overexile.captureTree(640,f.frame_id);window.cacheResult={same:repeat.frame_id===f.frame_id,unchanged:repeat.unchanged===true,hasPixels:!!repeat.data_url}", unchanged_capture),
    ("projection uses exact captured pixels, not shifted live canvas",
     "const c=document.querySelector('canvas[data-tree-stage=passive]').getContext('2d');c.fillStyle='#00ff00';c.fillRect(530,280,40,40);const f=window.storedCapture;window.actionResult=window.__overexile.setProjection({frame_id:f.frame_id,matrix:[1,0,0,1,0,0],source_rect:f.rect,nodes:[{x:550,y:300,r:13}],paths:[]},f.revision,400)", projected),
    ("edge mask reproduces captured site's path pixels without a synthetic stroke",
     "const f=window.storedCapture;window.actionResult=window.__overexile.setProjection({frame_id:f.frame_id,matrix:[1,0,0,1,0,0],source_rect:f.rect,nodes:[],paths:[{points:[[570,300],[674,300]],width:10}]},f.revision,401)", path_projected),
    ("moving the projection clears its previous pixels",
     "const f=window.storedCapture;window.actionResult=window.__overexile.setProjection({frame_id:f.frame_id,matrix:[1,0,0,1,80,0],source_rect:f.rect,nodes:[{x:630,y:300,r:13}],paths:[]},f.revision,402)", projection_moved),
    ("late previous-generation projection cannot repaint old coordinates",
     "const f=window.storedCapture;window.actionResult=window.__overexile.setProjection({frame_id:f.frame_id,matrix:[1,0,0,1,0,0],source_rect:f.rect,nodes:[{x:550,y:300,r:13}],paths:[]},f.revision,400)", late_projection_rejected),
    ("native game-panel clip clears covered node marks without clearing the tree",
     "const f=window.storedCapture;window.actionResult=window.__overexile.setProjection({frame_id:f.frame_id,matrix:[1,0,0,1,0,0],source_rect:f.rect,nodes:[{x:550,y:300,r:13,kind:'missing',color:'#00e5ff'},{x:630,y:300,r:13,kind:'missing',color:'#00e5ff'}],paths:[],clip:{x:600,y:0,width:100,height:600}},f.revision,403)", native_panel_clip),
    ("one verified native point dispatches the actual hidden site click",
     "const f=window.storedCapture=window.__overexile.captureTree(640);window.actionResult=window.__overexile.planAt(550,300,f.revision,f.frame_id)", site_clicked),
    ("replaying a consumed camera frame cannot click twice",
     "const f=window.storedCapture;window.actionResult=window.__overexile.planAt(550,300,f.revision,f.frame_id)", site_click_rejected),
    ("camera pixel change invalidates click mapping",
     "const f=window.storedCapture=window.__overexile.captureTree(640);const c=document.querySelector('canvas[data-tree-stage=passive]').getContext('2d');c.fillStyle='#ff0000';c.fillRect(300,300,220,180);window.actionResult=window.__overexile.planAt(550,300,f.revision,f.frame_id)", site_click_rejected),
    ("embedded attribute picker escapes hidden tree and blocks planning hit layer",
     "document.querySelector('#embedded-attribute').hidden=false", attribute_open),
    ("attribute choice closes picker and resumes linked planning",
     "document.querySelector('#attr-strength').click()", attribute_chosen),
    ("reopening attribute chooser restores full hit access",
     "document.querySelector('#embedded-attribute').hidden=false", attribute_open),
    ("attribute close leaves plan unchanged and restores planning",
     "document.querySelector('#attr-close').click()", attribute_closed),
    ("restore fixture planned list", "const key='solved_exile_poe2_display_v1',d=JSON.parse(localStorage.getItem(key));d.shown.view.nodes=[77];localStorage.setItem(key,JSON.stringify(d))", planning),
    ("actual allocation returns center pointer input to the game", "window.__overexile.setMode('game')", game),
    ("camera-only zoom can navigate hidden website in allocation mode without node edit",
     "const f=window.__overexile.captureTree(640);window.actionResult=window.__overexile.zoomTree(-120,f.revision,f.frame_id)", camera_zoom),
    ("camera-only pan can navigate hidden website in allocation mode without node edit",
     "const f=window.__overexile.captureTree(640);window.actionResult=window.__overexile.panTree(-160,50,f.revision,f.frame_id)", camera_pan),
    ("live Node power pressed/loading/metric controls reach snapshot",
     "document.querySelector('[data-testid=node-power-toggle]').setAttribute('aria-pressed','true');document.querySelector('[data-testid=node-power-door-computing]').hidden=false", power_loading),
    ("capture extracts the actual sparse Node power layer",
     "document.querySelector('[data-testid=node-power-door-computing]').hidden=true;const c=document.querySelector('canvas[data-tree-stage=passive]').getContext('2d');c.clearRect(0,0,1100,740);c.fillStyle='#444444';c.fillRect(300,150,500,500);c.fillStyle='#ee361e';c.fillRect(548,298,5,5);c.fillStyle='#33ff77';c.fillRect(597,275,10,7);c.fillStyle='#f3f4ee';c.fillRect(597,298,7,7);window.powerCapture=window.__overexile.captureTree(640,null,true)", power_captured),
    ("power projection draws original effect pixels only within verified clip union",
     "const f=window.powerCapture;window.actionResult=window.__overexile.setProjection({matrix:[1,0,0,1,0,0],frame_id:f.frame_id,source_rect:f.rect,power_layer:true,power_clip:[{x:540,y:290,width:23,height:23}],nodes:[],paths:[]},f.revision,700)", power_painted),
    ("sign-in removing the local library keeps the linked build and current Node power frame",
     "localStorage.removeItem('solved_exile_poe2_builds_v1')", signed_in_power),
    ("signed-in comparison and Node power draw together on the transparent game tree",
     SIGNED_IN_COMPARISON, signed_in_comparison),
    ("Planning preserves the linked build and site's Node power but rejects stale game projection",
     TREE_TOGGLE+";"+SIGNED_IN_COMPARISON,signed_in_planner),
    ("Actual allocation restores comparison and Node power using a fresh mapped frame",
     TREE_TOGGLE+";window.powerCapture=window.__overexile.captureTree(640,null,true);"+SIGNED_IN_COMPARISON,signed_in_comparison),
    ("switching from DPS to Defence invalidates the old effect during calculation",
     "const f=window.powerCapture;document.querySelector('[data-testid=node-power-mode-dps]').setAttribute('aria-pressed','false');document.querySelector('[data-testid=node-power-mode-defence]').setAttribute('aria-pressed','true');document.querySelector('[data-testid=node-power-metric]').textContent='Defence';document.querySelector('[data-testid=node-power-door-computing]').hidden=false;window.actionResult=window.__overexile.setProjection({matrix:[1,0,0,1,0,0],frame_id:f.frame_id,source_rect:f.rect,power_layer:true,power_clip:[{x:540,y:290,width:23,height:23}],nodes:[],paths:[]},f.revision,702)", defence_switch),
    ("Defence projects the actual blue/cyan renderer pixels",
     "document.querySelector('[data-testid=node-power-door-computing]').hidden=true;const c=document.querySelector('canvas[data-tree-stage=passive]').getContext('2d');c.fillStyle='#1eadff';c.fillRect(548,298,5,5);const f=window.powerCapture=window.__overexile.captureTree(640,null,true);window.__overexile.setProjection({matrix:[1,0,0,1,0,0],frame_id:f.frame_id,source_rect:f.rect,power_layer:true,power_clip:[{x:540,y:290,width:23,height:23}],nodes:[],paths:[]},f.revision,703)", defence_power),
    ("switching to Both clears the existing Defence frame",
     "document.querySelector('[data-testid=node-power-mode-defence]').setAttribute('aria-pressed','false');document.querySelector('[data-testid=node-power-mode-both]').setAttribute('aria-pressed','true')", both_switch),
    ("Both projects both live power colors in the same frame",
     "const c=document.querySelector('canvas[data-tree-stage=passive]').getContext('2d');c.fillStyle='#ee361e';c.fillRect(548,298,5,5);c.fillStyle='#1eadff';c.fillRect(628,298,5,5);const f=window.powerCapture=window.__overexile.captureTree(640,null,true);window.__overexile.setProjection({matrix:[1,0,0,1,0,0],frame_id:f.frame_id,source_rect:f.rect,power_layer:true,power_clip:[{x:540,y:290,width:100,height:23}],nodes:[],paths:[]},f.revision,704)", both_power),
    ("empty verified power clip cannot draw the effect",
     "const f=window.powerCapture;window.__overexile.setProjection({matrix:[1,0,0,1,0,0],frame_id:f.frame_id,source_rect:f.rect,power_layer:true,power_clip:[],nodes:[],paths:[]},f.revision,705)", power_cleared),
    ("changing the site's high-contrast preference invalidates an existing power projection",
     """window.layoutTest={beforeRevision:window.powerCapture.revision,originalNodes:window.messages.filter(m=>m.type==='snapshot').at(-1).build.nodes};
     localStorage.setItem('se:tree:powerHighContrast','1');window.dispatchEvent(new CustomEvent('se:powerhighcontrastchange',{detail:true}))""",
     lambda s: changed_power_view(s, True, 0)),
    ("switching weapon set invalidates the old tree rendering without changing the planned nodes",
     """window.layoutTest.beforeRevision=window.__overexile.captureTree(640).revision;
     const b=document.createElement('button');b.dataset.testid='tree-alloc-mode-set-2';b.setAttribute('aria-pressed','true');document.querySelector('[data-tree-hud-band]').append(b)""",
     lambda s: changed_power_view(s, True, 2)),
    ("out-of-date Node Power scores stay hidden until the site recalculates", """
     const stale=document.createElement('span');stale.dataset.testid='node-power-stale';
     stale.textContent='Out of date';document.querySelector('.desk-insp').append(stale);
     window.powerCapture=window.__overexile.captureTree(640,null,true);
     """, stale_power),
    ("a new weapon-set calculation restores Node Power", """
     document.querySelector('[data-testid=node-power-stale]').remove();
     window.powerCapture=window.__overexile.captureTree(640,null,true);
     """, power_captured),
    ("disabling Node power clears renderer state", """
     document.querySelector('[data-testid=node-power-toggle]').setAttribute('aria-pressed','false');
     document.querySelector('[data-testid=tree-alloc-mode-set-2]').remove();
     localStorage.removeItem('se:tree:powerHighContrast');window.dispatchEvent(new CustomEvent('se:powerhighcontrastchange',{detail:false}))""", power_off),
    ("WebGL passive tree keeps scored dots and labels separate from the colored base", """
     const api=window.__overexile,t=window.layoutTest={redraws:0};
     const labels=document.querySelector('canvas[data-tree-stage=passive]');
     const base=labels.cloneNode();delete base.dataset.treeStage;base.dataset.treeGl='passive';
     labels.before(base);labels.dataset.treeGlOverlay='1';
     const bg=base.getContext('2d'),fg=labels.getContext('2d');
     bg.fillStyle='#364366';bg.fillRect(0,0,1100,740);
     bg.fillStyle='#ee361e';bg.fillRect(545,295,11,11);
     fg.clearRect(0,0,1100,740);fg.fillStyle='#30f070';fg.fillRect(548,278,6,5);
     window.__seTreeDebug={getHoverTargets:()=>[{id:'77',type:'small',x:550,y:300,size:54,scale:.2}],
       getNodePower:()=>({active:true,mode:'both',nodes:{77:{intensity:.8}},labels:['77']}),
       repaintWithoutCaches:()=>{t.redraws++}};
     document.querySelector('[data-testid=node-power-toggle]').setAttribute('aria-pressed','true');
     const f=window.powerCapture=api.captureTree(1100,null,true);
     t.targets=f?.planner_targets;
     if(f) {
       api.setProjection({matrix:[1,0,0,1,0,0],frame_id:f.frame_id,source_rect:f.rect,
         power_layer:true,power_clip:[{x:530,y:265,width:135,height:60}],nodes:[],paths:[]},f.revision,800);
       bg.fillStyle='#dd9900';bg.fillRect(270,180,400,320);
       t.stale=api.zoomTree(-120,f.revision,f.frame_id);
     }
     base.style.left='5px';t.misaligned=api.captureTree(640)?.frame_id??null;base.style.left='';
     bg.clearRect(0,0,1100,740);t.cleared=api.captureTree(640)?.frame_id??null;
     base.remove();t.missing=api.captureTree(640)?.frame_id??null;
     """, split_tree),
    ("return to a single passive canvas", """
     const c=document.querySelector('canvas[data-tree-stage=passive]');delete c.dataset.treeGlOverlay;
     delete window.__seTreeDebug;
     c.getContext('2d').fillStyle='#444444';c.getContext('2d').fillRect(300,150,500,500);
     document.querySelector('[data-testid=node-power-toggle]').setAttribute('aria-pressed','false')""",power_off),
    ("initial transparent tree with real panels", "", game),
    ("popover becomes interactive without blocking the center",
     "document.querySelector('#popover').hidden=false", popup),
    ("modal restores full interaction",
     "document.querySelector('#popover').hidden=true;document.querySelector('#dialoghost').hidden=false", planner),
    ("closing modal restores game mode",
     "document.querySelector('#dialoghost').hidden=true", game),
    ("sidebar resize becomes interactive",
     "document.querySelector('.desk-side-pane').style.width='230px'", resized),
    ("planner edit mode", "window.__overexile.setMode('planner')", planner),
    ("clicking the real Tree tab preserves explicit planner mode", "@tree-tab-click", planner),
    ("Actual allocation restores game mode at the resized layout", "window.__overexile.setMode('game')", resized),
    ("populated Items tab remains fully interactive",
     "document.querySelector('#tab-items').click()", items_mode),
    ("Tree excludes parked Items descendants with zero-opacity ancestor",
     "document.querySelector('#tab-tree').click();document.querySelector('#tabpanel-items').hidden=false", parked_items),
    ("inactive fading Items tab cannot reclaim the transparent center",
     "document.querySelector('#tabpanel-items').style.opacity='.5'", parked_items),
    ("zero-opacity popup ancestor does not expose invisible child hit regions",
     "document.querySelector('#parked-portal').hidden=false", parked_items),
    ("clear inactive panel fixture", "document.querySelector('#tabpanel-items').hidden=true;document.querySelector('#parked-portal').hidden=true", game),
    ("non-tree tab falls back to planner mode",
     "document.querySelector('main').dataset.deskTab='items'", unknown),
    ("unknown center structure falls back to planner mode",
     "document.querySelector('main').dataset.deskTab='tree';document.querySelector('canvas').dataset.treeStage='unknown'", unknown),
    ("a noninteractive loading surface cannot establish readiness", "", noninteractive_loading),
    ("docked Workstation panels must not hide behind a passive-tree crop",
     "document.querySelector('canvas').dataset.treeStage='passive';document.querySelector('.desk-shell').dataset.ws='true';const d=document.createElement('div');d.dataset.testid='ws-dock';d.style.cssText='position:absolute;top:50px;left:8px;z-index:30';d.innerHTML='<button role=tab data-testid=ws-tab-tree>Tree</button><button data-testid=ws-add-g1>Open panel</button>';document.querySelector('main.desk-work').append(d)", interactive_login),
    ("an unavailable docked Workstation cannot establish readiness",
     "document.querySelector('[data-testid=ws-dock]').hidden=true", noninteractive_loading),
    ("restore the ordinary planner fixture",
     "delete document.querySelector('.desk-shell').dataset.ws;document.querySelector('[data-testid=ws-dock]').remove();document.querySelector('canvas').dataset.treeStage='unknown'", noninteractive_loading),
    ("a visibly active Atlas tree establishes full-planner readiness",
     "const d=document.createElement('div');d.id='fixture-atlas';d.style.cssText='position:absolute;top:50px;left:8px;z-index:30';d.innerHTML='<button data-testid=tree-mode-atlas aria-pressed=true>Atlas</button><button data-testid=atlas-strategy-picker>New strategy</button>';document.querySelector('#tabpanel-tree').append(d)", interactive_login),
    ("parked passive canvas cannot authorize native projection on Atlas",
     "document.querySelector('canvas').dataset.treeStage='passive'", interactive_login),
    ("hidden Atlas controls cannot establish readiness",
     "document.querySelector('canvas').dataset.treeStage='unknown';document.querySelector('#fixture-atlas').hidden=true", noninteractive_loading),
    ("Nostalgia viewport remains a usable full planner with PoE1 disabled",
     "document.querySelector('#fixture-atlas').remove();document.querySelector('.desk-shell').hidden=true;const d=document.createElement('div');d.id='fixture-nostalgia';d.style.cssText='position:fixed;inset:0;background:#222';d.innerHTML='<nav data-testid=pob-game-switch><a data-testid=pob-game-poe1 href=/poe1>PoE 1</a></nav><button data-testid=pob-options>Options</button><button data-testid=pob-mode-tree>Tree</button><main data-testid=pob-viewport style=\"height:500px\">Planner viewport</main>';document.body.append(d)", interactive_legacy_planner),
    ("unavailable Nostalgia viewport does not make a loading skeleton interactive",
     "document.querySelector('[data-testid=pob-viewport]').hidden=true", noninteractive_loading),
    ("remove alternate layout fixtures",
     "document.querySelector('#fixture-nostalgia').remove();document.querySelector('.desk-shell').hidden=false", noninteractive_loading),
    ("a usable sign-in sheet is reported even without the tree canvas",
     "const d=document.createElement('div');d.id='fixture-signin';d.dataset.testid='settings-sheet';d.setAttribute('role','dialog');d.style.cssText='position:fixed;left:400px;top:180px;width:240px;height:160px;z-index:1000;background:#222';d.innerHTML='<button data-testid=signin-poe>Continue with Path of Exile</button>';document.body.append(d)", interactive_login),
    ("closing sign-in restores the loading gate when the tree is unavailable", "document.querySelector('#fixture-signin').remove()", noninteractive_loading),
])

def heartbeat(state):
    # No DOM changes between these reads: the native host still needs a
    # recent snapshot so its input-region freshness timeout does not expire.
    assert state["messageCount"] > heartbeat.previous, state

def remember_heartbeat(state):
    heartbeat.previous = state["messageCount"]

def collapsed(state):
    assert state["s"]["mode"] == "collapsed", state
    assert state["htmlBg"] == "rgba(0, 0, 0, 0)", state
    assert state["restoreVisible"] and state["restoreText"] == "Show OverExile", state
    assert len(state["s"]["rects"]) == 1 and state["s"]["rects"] == state["s"]["panel_rects"], state
    assert not covers(state["s"]["rects"],550,300), state
    assert state["controlsVisibility"] == "hidden" and state["toolbarVisibility"] == "hidden", state
    assert state["inspectorVisibility"] == "hidden" and state["hudVisibility"] == "hidden", state
    assert state["portalVisibility"] == "hidden" and state["popupVisibility"] == "hidden", state
    assert not state["planningHit"] and not state["sectionVisible"], state
    assert state["markerAlpha"] == 0 and not state["hideSent"], state
    assert state["s"]["build"]["nodes"] == [77], state

def restored_game(state):
    game(state)
    assert not state["restoreVisible"] and state["s"]["build"]["nodes"] == [77], state

def search_opened(clicks):
    def expected(state):
        planner(state)
        assert state["actionResult"] is True, state
        assert state["searchOpen"] and state["searchFocused"], state
        assert not state["planningHit"], state
        assert state["searchOpens"] == clicks, state
    return expected

def search_refocused(state):
    search_opened(1)(state)
    assert state["searchValue"] == "fixture query", state

def assert_tab(state, tab):
    assert state['activeTab']==tab and state['s']['mode']=='planner',state

def search_closed(expected_mode,clicks):
    def expected(state):
        expected_mode(state)
        assert not state["searchOpen"] and not state["searchFocused"], state
        assert state["searchOpens"] == clicks, state
    return expected

def search_unavailable(expected_mode,clicks):
    def expected(state):
        search_closed(expected_mode,clicks)(state)
        assert state["actionResult"] is False, state
    return expected

ESCAPE_SEARCH = "document.querySelector('[data-testid=desk-palette-input]').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',code:'Escape',bubbles:true,cancelable:true}))"

checks.extend([
    ("collapse hides all site surfaces, preserving the linked build",
     "document.querySelector('main').dataset.deskTab='tree';document.querySelector('canvas[data-tree-stage]').dataset.treeStage='passive';window.__overexile.setMode('collapsed')", collapsed),
    ("Show restores safe actual allocation mode without losing the build",
     "document.querySelector('[data-overexile-restore]').click()", restored_game),
    ("collapse hides portals even if a site dialog is open",
     "document.querySelector('#dialoghost').hidden=false;document.querySelector('#popover').hidden=false;window.__overexile.setMode('collapsed')", collapsed),
    ("show preserves the open site dialog",
     "document.querySelector('[data-overexile-restore]').click()", planner),
    ("closing dialog after show returns to game",
     "document.querySelector('#dialoghost').hidden=true;document.querySelector('#popover').hidden=true", restored_game),
    ("native Ctrl+K request opens and focuses the real global search control once even during mount",
     "document.querySelector('#tab-config').click();window.actionResult=window.__overexile.openSearch();window.__overexile.openSearch()", search_opened(1)),
    ("search again refocuses rather than toggling or replacing the existing query",
     "const input=document.querySelector('[data-testid=desk-palette-input]');input.value='fixture query';input.blur();window.actionResult=window.__overexile.openSearch()", search_refocused),
    ("site Escape returns to Config when search opened there", ESCAPE_SEARCH, search_closed(lambda s: assert_tab(s,"config"),1)),
    ("native search opens the site palette from internal direct planning",
     TREE_TOGGLE+";window.__overexile.setMode('planning');window.actionResult=window.__overexile.openSearch()", search_opened(2)),
    ("site Escape restores internal direct-planning input capture after global search", ESCAPE_SEARCH, search_closed(planning,2)),
    ("native search remains available in full Planning mode",
     TREE_TOGGLE+";window.actionResult=window.__overexile.openSearch()", search_opened(3)),
    ("site Escape preserves explicit Planning preference", ESCAPE_SEARCH, search_closed(toolbar_planning,3)),
    ("native search cannot expand a collapsed overlay",
     "window.__overexile.setMode('collapsed');window.actionResult=window.__overexile.openSearch()", search_unavailable(collapsed,3)),
    ("unavailable site search control is not activated",
     "window.__overexile.setMode('game');document.querySelector('[data-testid=desk-search]').disabled=true;window.actionResult=window.__overexile.openSearch()", search_unavailable(restored_game,3)),
    ("record stable snapshot count", "", remember_heartbeat),
    ("idle page refreshes native snapshot", "", heartbeat, 1500),
])

# The camera handoff is opt-in by the real game overlay host. Keep the
# legacy fixture checks above without that capability, then exercise the
# same real DOM with a disposable, explicitly enabled host.
CAMERA_SETUP = """
 const api=window.__overexile;
 const startupQuiet=window.messages.every(m=>!('camera_sync' in m));
 delete window.__overexileCameraSyncEnabled;
 document.querySelector('#dialoghost').hidden=true;
 document.querySelector('#embedded-attribute').hidden=true;
 document.querySelector('#tab-tree').disabled=false;
 document.querySelector('#tab-tree').click();
 document.querySelector('.desk-side-pane').style.width='180px';
 api.setMode('game');
 window.__overexileCameraSyncEnabled=true;
 window.siteClicks=[];window.siteTrustedClicks=[];
 window.siteWheels=[];window.siteWheelEvents=[];window.siteDrags=0;window.siteDragGestures=[];
 const snapshot=()=>window.messages.filter(m=>m.type==='snapshot').at(-1);
 const f=api.captureTree(640);
 window.cameraTest={build:snapshot().build,revision:f.revision,frame_id:f.frame_id,startupQuiet};
 window.storedCapture=f;
 api.setMarkers([{x:550,y:300,r:10,color:'#ffd36c'}],f.revision);
"""
CAMERA = "const api=window.__overexile;const snapshot=()=>window.messages.filter(m=>m.type==='snapshot').at(-1);const t=window.cameraTest;"
CAPTURE_CAMERA = "const f=window.storedCapture=api.captureTree(640);t.frame_id=f.frame_id;t.revision=f.revision;t.stage=f.stage_rect;t.blocked=f.blocked_rects;"
START_PLANNING = "api.setMode('planner');t.id=snapshot().camera_sync;"
START_ACTUAL = "api.setMode('game');t.id=snapshot().camera_sync;"
CLEAR_GESTURES = "window.siteWheels=[];window.siteWheelEvents=[];window.siteDrags=0;window.siteDragGestures=[];"

def no_camera_sync(state):
    assert "camera_sync" not in state["s"] and not state["badCameraSnapshot"], state

def camera_pending(state, mode):
    game(state,held=mode=="Planning")
    sync=state["s"].get("camera_sync")
    assert type(sync) is int and 0 < sync <= 2**53 - 1, state
    assert not state["badCameraSnapshot"],state
    assert state["cameraTest"]["id"]==sync, state
    assert state["chosenMode"]==mode, state
    assert "camera" in state["statusText"].lower(), state

def camera_ready(state):
    no_camera_sync(state)
    painted(state)
    assert state["s"]["build"]==state["cameraTest"]["build"],state
    assert state["cameraTest"]["startupQuiet"] and not state["cameraProgressVisible"],state
    assert "aligning planner camera" not in state["statusText"].lower(),state

def camera_held(state):
    camera_pending(state,"Planning")
    assert state["s"]["revision"]!=state["cameraTest"]["previousRevision"],state
    assert state["s"]["revision"]==state["storedCapture"]["revision"],state
    assert state["markerAlpha"]==0 and state["cameraTest"]["oldRejected"] is True,state

def camera_rejected(state):
    camera_pending(state,"Planning")
    assert state["cameraTest"]["rejected"] and all(v is False for v in state["cameraTest"]["rejected"]),state
    assert not state["siteWheels"] and not state["siteDragGestures"] and not state["siteClicks"],state

def camera_gestures(delta, pan, drags=None):
    def expected(state):
        camera_pending(state,"Planning")
        assert state["actionResult"] is True, state
        assert not state["siteClicks"] and not state["siteTrustedClicks"],state
        wheels=state["siteWheelEvents"]
        assert len(wheels)==math.ceil(abs(delta)/600),state
        assert abs(sum(w[0] for w in wheels)-delta)<1e-6,state
        for d,x,y,trusted in wheels:
            assert 0<abs(d)<=600 and not trusted and [x,y]==[550,300],state
        stage=state["cameraTest"]["stage"]
        blockers=state["cameraTest"]["blocked"]
        gestures=state["siteDragGestures"]
        assert 0 < len(gestures) <= 4,state
        if drags is not None:
            assert len(gestures)==drags,state
        total=[0,0]
        for path in gestures:
            first,last=path[0],path[-1]
            dx,dy=last[0]-first[0],last[1]-first[1]
            assert math.hypot(dx,dy)>=16,state
            assert abs(dx)<=.7*stage["width"]+1 and abs(dy)<=.7*stage["height"]+1,state
            for x,y in path:
                assert covers([stage],x,y) and not covers(blockers,x,y),state
            total[0]+=dx
            total[1]+=dy
        assert abs(total[0]-pan[0])<=2 and abs(total[1]-pan[1])<=2,state
    return expected

def camera_consumed(state):
    camera_pending(state,"Planning")
    assert state["cameraTest"]["rejected"]==[False,False],state
    assert len(state["siteDragGestures"])==2,state

def camera_noop(state):
    camera_pending(state,"Planning")
    assert state["actionResult"] is True and not state["siteWheels"] and not state["siteDragGestures"],state

def camera_revealed(state):
    toolbar_planning(state)
    no_camera_sync(state)
    assert state["actionResult"] is True,state
    assert state["s"]["revision"]!=state["cameraTest"]["revision"],state
    assert state["s"]["build"]==state["cameraTest"]["build"],state
    assert not state["cameraProgressVisible"],state

def camera_actual(state):
    camera_pending(state,"Actual allocation")
    assert state["cameraTest"]["id"]!=state["cameraTest"]["oldId"],state
    assert state["s"]["build"]==state["cameraTest"]["build"],state

def camera_fallback(state):
    camera_ready(state)
    assert state["cameraTest"]["rejected"]==[False],state
    assert state["actionResult"] is True,state
    assert state["s"]["revision"]==state["cameraTest"]["revision"],state
    assert state["cameraTest"]["cached"],state

def camera_from_items(state):
    camera_pending(state,"Actual allocation")
    assert state["activeTab"]=="tree" and state["treeTabClicks"]==state["cameraTest"]["tabsBefore"]+1,state
    assert state["cameraTest"]["earlyId"] is None,state

def camera_canceled(expected_mode):
    def expected(state):
        expected_mode(state)
        no_camera_sync(state)
    return expected

def camera_collapsed(state):
    assert state["s"]["mode"]=="collapsed" and state["restoreVisible"],state
    no_camera_sync(state)
    assert state["actionResult"] is False,state

def camera_expired(state):
    camera_canceled(toolbar_planning)(state)
    assert state["actionResult"] is False,state
    assert not state["siteClicks"],state

def camera_pointer_canceled(state):
    camera_canceled(toolbar_planning)(state)
    assert not state["siteTrustedClicks"] and not state["cameraProgressVisible"],state

def camera_planner_click(state):
    camera_canceled(toolbar_planning)(state)
    assert state["siteTrustedClicks"]==[[550,300]],state

def camera_wheel_canceled(state):
    camera_canceled(toolbar_planning)(state)
    assert not state["siteWheels"],state

def camera_resize_canceled(state):
    camera_canceled(toolbar_planning)(state)
    assert state["s"]["viewport"]!=state["cameraTest"]["beforeViewport"],state

camera_checks=[
    ("camera handoff opt-in alone does not begin an alignment", CAMERA_SETUP, camera_ready),
    ("Planning holds the transparent game tree but shields its center and shows progress during alignment",
     CAMERA+"t.previousRevision=t.revision;const oldFrame=t.frame_id;"+START_PLANNING+
     "t.oldRejected=api.alignCamera(100,[550,300],[0,0],t.previousRevision,oldFrame,t.id)===false;"+CAPTURE_CAMERA,camera_held,200),
    ("camera handoff rejects out-of-range gestures and stale or incomplete native evidence without consuming the frame",
     CAMERA+"""
     const f=window.storedCapture,a=[550,300],p=[0,0],h=document.querySelector('[data-tree-hud-band] button').getBoundingClientRect();
     const align=(delta,anchor,pan,rev=f.revision,frame=f.frame_id,id=t.id)=>api.alignCamera(delta,anchor,pan,rev,frame,id);
     t.rejected=[align(1801,a,p),align(-1801,a,p),align(NaN,a,p),align(300,[50,300],p),
       align(300,[h.x+h.width/2,h.y+h.height/2],p),align(300,[550],p),align(300,a,[Infinity,0]),
       align(300,a,[f.stage_rect.width*2.81,0]),align(300,a,p,f.revision+1),
       align(300,a,p,f.revision,f.frame_id-1),align(300,a,p,f.revision,f.frame_id,t.id-1),
       api.zoomTree(100,f.revision,f.frame_id),api.panTree(70,0,f.revision,f.frame_id),
       api.finishCameraSync(t.id,f.revision),api.finishCameraSync(t.id,f.revision,f.frame_id-1),
       api.finishCameraSync(t.id-1)];
     """,camera_rejected,200),
    ("camera fingerprint changes invalidate both movement and confirmation",
     CAMERA+"""
     const f=window.storedCapture,c=document.querySelector('canvas[data-tree-stage=passive]').getContext('2d');
     c.fillStyle='#4ab8ef';c.fillRect(300,300,220,180);
     t.rejected=[api.alignCamera(300,[550,300],[0,0],f.revision,f.frame_id,t.id),api.finishCameraSync(t.id,f.revision,f.frame_id)];
     """,camera_rejected,200),
    ("camera movement preflights the entire pan path before dispatching any wheel event",
     CAMERA+"""
     const cover=document.createElement('div');cover.id='camera-cover';cover.style.cssText='position:fixed;left:400px;top:44px;width:140px;height:696px;z-index:20;background:#222';document.body.append(cover);
     """+CAPTURE_CAMERA+"t.rejected=[api.alignCamera(300,[350,300],[1800,0],f.revision,f.frame_id,t.id)];",camera_rejected,200),
    ("camera alignment splits wheel and pan into bounded site gestures with no clicks or allocation",
     CAMERA+"document.querySelector('#camera-cover').remove();"+CAPTURE_CAMERA+
     "window.actionResult=api.alignCamera(1500,[550,300],[900,-760],f.revision,f.frame_id,t.id);",camera_gestures(1500,[900,-760]),200),
    ("exact wheel and four-drag pan limits remain usable",
     CAMERA+CLEAR_GESTURES+CAPTURE_CAMERA+"window.actionResult=api.alignCamera(-1800,[550,300],[2072,0],f.revision,f.frame_id,t.id);",camera_gestures(-1800,[2072,0],4),200),
    ("subpixel camera motion safely does nothing and keeps the verified frame usable",
     CAMERA+CLEAR_GESTURES+CAPTURE_CAMERA+"window.actionResult=api.alignCamera(0,[550,300],[.25,-.25],f.revision,f.frame_id,t.id);",camera_noop,200),
    ("a small net camera pan uses two safe drags instead of a click",
     CAMERA+"const f=window.storedCapture;window.actionResult=api.alignCamera(0,[550,300],[6,-4],f.revision,f.frame_id,t.id);",camera_gestures(0,[6,-4],2),200),
    ("consumed alignment evidence cannot be replayed or used to reveal Planning",
     CAMERA+"const f=window.storedCapture;t.rejected=[api.alignCamera(100,[550,300],[0,0],f.revision,f.frame_id,t.id),api.finishCameraSync(t.id,f.revision,f.frame_id)];",camera_consumed,200),
    ("verified latest hidden tree frame releases held Planning to the real website",
     CAMERA+CAPTURE_CAMERA+"t.oldId=t.id;window.actionResult=api.finishCameraSync(t.id,f.revision,f.frame_id);",camera_revealed),
    ("Actual allocation returns immediately to the transparent game with a new request",
     CAMERA+START_ACTUAL+CAPTURE_CAMERA+"api.setMarkers([{x:550,y:300,r:10,color:'#ffd36c'}],f.revision);",camera_actual),
    ("fallback completion rejects older IDs and keeps current game projection and revision",
     CAMERA+"t.rejected=[api.finishCameraSync(t.oldId)];window.actionResult=api.finishCameraSync(t.id);const f=api.captureTree(640,t.frame_id);t.cached=f?.unchanged===true;",camera_fallback),
    ("a transition from Items navigates to the real Tree before advertising camera sync",
     CAMERA+START_PLANNING+"api.finishCameraSync(t.id);document.querySelector('#tab-items').click();t.tabsBefore=window.treeTabClicks;api.setMode('game');t.earlyId=snapshot().camera_sync??null;setTimeout(()=>{t.id=snapshot().camera_sync},100);",camera_from_items),
    ("changing mode cancels a pending request and old confirmation cannot restore it",
     CAMERA+"api.setMode('collapsed');window.actionResult=api.finishCameraSync(t.id);",camera_collapsed),
    ("restoring from collapse does not start a mode handoff", CAMERA+"api.setMode('game');",camera_canceled(game)),
    ("untrusted DOM pointer, wheel and key events do not cancel an alignment",
     CAMERA+START_PLANNING+"""
     document.body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));
     document.body.dispatchEvent(new WheelEvent('wheel',{bubbles:true,deltaY:120}));
     document.body.dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,key:'F8'}));
     """, lambda s:camera_pending(s,"Planning")),
    ("a trusted center click cancels the held handoff without reaching either tree", "@trusted-click", camera_pointer_canceled),
    ("the next planner click reaches the real website without a lingering shield", "@trusted-click",camera_planner_click),
    ("switch to Actual allocation for input cancellation",CAMERA+START_ACTUAL, lambda s:camera_pending(s,"Actual allocation")),
    ("a later trusted wheel cancels hidden alignment without changing Actual allocation", "@trusted-wheel",camera_canceled(game)),
    ("start held Planning and clear wheel observations", CAMERA+CLEAR_GESTURES+START_PLANNING,lambda s:camera_pending(s,"Planning")),
    ("a trusted center wheel cancels held handoff without moving the real tree", "@trusted-center-wheel",camera_wheel_canceled),
    ("return to Actual before keyboard cancellation", CAMERA+START_ACTUAL+"api.finishCameraSync(t.id);",camera_canceled(game)),
    ("start another held Planning for keyboard cancellation",CAMERA+START_PLANNING,lambda s:camera_pending(s,"Planning")),
    ("a later trusted key cancels held handoff", "@trusted-key",camera_canceled(toolbar_planning)),
    ("resume actual allocation before testing dialog cancellation",CAMERA+START_ACTUAL+"api.finishCameraSync(t.id);",camera_canceled(game)),
    ("a dialog cancels a held handoff and remains a visible website dialog",
     CAMERA+START_PLANNING+"document.querySelector('#embedded-attribute').hidden=false;",camera_canceled(attribute_open)),
    ("closing a site dialog does not restart canceled alignment",
     "document.querySelector('#embedded-attribute').hidden=true",camera_canceled(toolbar_planning)),
    ("route loss cancels hidden camera alignment",
     CAMERA+START_ACTUAL+"history.pushState({},'', '/not-a-tree');",camera_canceled(unknown)),
    ("returning to the route does not restart canceled alignment",
     "history.replaceState({},'', '/poe2')",camera_canceled(game)),
    ("a same-document PoE2 route change cancels a held request even if the tree is retained",
     CAMERA+START_PLANNING+"history.pushState({},'', '/poe2/another-build');",camera_canceled(toolbar_planning)),
    ("return to Actual after the same-document route change",
     CAMERA+"history.replaceState({},'', '/poe2');"+START_ACTUAL+"api.finishCameraSync(t.id);",camera_canceled(game)),
    ("a missing linked build prevents a delayed Planning transition",
     CAMERA+"t.display=localStorage.getItem('solved_exile_poe2_display_v1');localStorage.removeItem('solved_exile_poe2_display_v1');api.setMode('planner');",camera_canceled(toolbar_planning)),
    ("restored build can begin a fresh hidden handoff",
     CAMERA+"localStorage.setItem('solved_exile_poe2_display_v1',t.display);"+START_ACTUAL,lambda s:camera_pending(s,"Actual allocation")),
    ("a new build calculation invalidates pending camera evidence",
     CAMERA+"const key='solved_exile_poe2_display_v1',d=JSON.parse(t.display);d.shown.view.nodes=[990];d.shown.view.node_modes=[];localStorage.setItem(key,JSON.stringify(d));",camera_canceled(game)),
    ("disabled Tree navigation cannot leave a hidden request to act on a later manual tab change",
     CAMERA+"localStorage.setItem('solved_exile_poe2_display_v1',t.display);"+START_PLANNING+"api.finishCameraSync(t.id);document.querySelector('#tab-items').click();document.querySelector('#tab-tree').disabled=true;api.setMode('game');",camera_canceled(unknown)),
    ("manual Tree selection after blocked navigation has no camera request",
     "document.querySelector('#tab-tree').disabled=false;document.querySelector('#tab-tree').click();",camera_canceled(game)),
    ("begin held Planning before real viewport resize",
     CAMERA+START_PLANNING+"t.beforeViewport=snapshot().viewport;",lambda s:camera_pending(s,"Planning")),
    ("resizing the actual WebKit viewport cancels the held alignment", "@resize-viewport",camera_resize_canceled),
    ("restoring the old viewport does not resurrect the camera request", "@restore-viewport",camera_canceled(toolbar_planning)),
    ("return to Actual after viewport resize",CAMERA+START_ACTUAL+"api.finishCameraSync(t.id);",camera_canceled(game)),
    ("camera synchronization starts only on an explicit new mode switch",
     CAMERA+START_PLANNING+"api.setMode('planner');",lambda s:camera_pending(s,"Planning")),
    ("bounded timeout releases the real Planning website without native intervention",
     "",camera_canceled(toolbar_planning),5500),
    ("expired request cannot act on the freely editable planner",
     CAMERA+CAPTURE_CAMERA+"window.actionResult=api.alignCamera(200,[550,300],[20,0],f.revision,f.frame_id,t.id);",camera_expired),
]

LAYOUT = """
 const api=window.__overexile,snapshot=()=>window.messages.filter(m=>m.type==='snapshot').at(-1);
 const t=window.layoutTest,tools=document.querySelector('[data-tree-hud-tools-col]');
 const inspector=document.querySelector('.desk-insp'),toggle=document.querySelector('[data-testid=desk-toggle-inspector]');
 const leftHud=document.querySelector('[data-testid=tree-hud-topleft]'),hint=document.querySelector('#se-hint');
 const rect=e=>{const r=e.getBoundingClientRect();return [r.x,r.y,r.width,r.height]};
"""
LAYOUT_SETUP = "window.layoutTest={};"+LAYOUT+"""
 delete window.__overexileCameraSyncEnabled;
 if(toggle.getAttribute('aria-pressed')!=='true')toggle.click();
 document.querySelector('.desk-side-pane').style.width='180px';inspector.style.width='180px';
 api.setMode('game');api.captureTree(640);t.expanded=rect(tools);
 window.hudSearchClicks=0;window.hudPowerClicks=0;
"""
def rect_right(rect):
    return rect[0]+rect[2]

def rect_center(rect):
    return rect[0]+rect[2]/2,rect[1]+rect[3]/2

def hud_expanded(state):
    game(state)
    assert state["inspectorExpanded"] and state["treeSearchHit"] and state["treePowerHit"],state
    assert abs(rect_right(state["toolsRect"])-rect_right(state["layoutTest"]["expanded"]))<=1,state

def hud_shifted(state,held=False):
    game(state,held=held,inspector=False)
    assert not state["inspectorExpanded"] and state["inspectorRect"][0]>=state["s"]["viewport"][0],state
    assert abs(rect_right(state["toolsRect"])-rect_right(state["layoutTest"]["expanded"]))<=1,state
    assert state["treeSearchHit"] and state["treePowerHit"],state
    x,y=rect_center(state["toolsRect"])
    assert covers(state["s"]["panel_rects"],x,y),state
    edge=rect_right(state["stageRect"])-18
    assert not covers(state["s"]["panel_rects"],edge,y),state
    if not held:
        assert covers(state["s"]["rects"],x,y) and not covers(state["s"]["rects"],edge,y),state

def hud_capture(state):
    hud_shifted(state)
    x,y=rect_center(state["toolsRect"])
    edge=rect_right(state["stageRect"])-18
    blockers=state["storedCapture"]["blocked_rects"]
    assert covers(blockers,x,y) and not covers(blockers,edge,y),state

def hud_idle(state):
    hud_shifted(state)
    assert state["s"]["revision"]==state["layoutTest"]["shiftRevision"],state

def hud_clicked(state):
    hud_shifted(state)
    assert state["hudSearchClicks"]==1 and state["hudPowerClicks"]==1,state

def hud_poe1_collapsed(state):
    game(state,inspector=False)
    assert not state["inspectorExpanded"] and state["treeSearchHit"] and state["treePowerHit"],state
    assert abs(rect_right(state["toolsRect"])-(rect_right(state["stageRect"])-8))<=1,state
    x,y=rect_center(state["toolsRect"])
    old_x,_=rect_center(state["layoutTest"]["expanded"])
    for regions in (state["s"]["rects"],state["s"]["panel_rects"]):
        assert covers(regions,x,y) and not covers(regions,old_x,y),state

def hud_poe1_search_clicked(state):
    hud_poe1_collapsed(state)
    assert state["hudSearchClicks"]==2,state["hudSearchClicks"]

def hud_planner(state):
    toolbar_planning(state)
    assert not state["inspectorExpanded"],state
    assert abs(rect_right(state["toolsRect"])-(rect_right(state["stageRect"])-8))<=1,state
    assert state["treeSearchHit"] and state["treePowerHit"],state

def hud_responsive(state,keep_width=True):
    game(state,inspector=False)
    assert not state["inspectorExpanded"] and state["treeSearchHit"] and state["treePowerHit"],state
    assert state["toolsRect"][0]>=rect_right(state["leftHudRect"])-1,state
    # Preserve the full width of the real tools. At small widths the
    # available gap, not the inspector's nominal width, limits the shift.
    if keep_width:
        assert state["toolsRect"][2]>=state["layoutTest"]["narrowToolsWidth"]-1,state
    assert rect_right(state["toolsRect"])<=rect_right(state["stageRect"])-7,state
    x,y=rect_center(state["toolsRect"])
    assert covers(state["s"]["rects"],x,y) and covers(state["s"]["panel_rects"],x,y),state

def hud_held(state):
    hud_shifted(state,held=True)
    assert type(state["s"].get("camera_sync")) is int,state

def tooltip_base(state):
    painted(state)
    t=state["layoutTest"]
    assert state["s"]["revision"]==t["tipRevision"] and state["s"]["rects"]==t["tipInput"],state

def tooltip_visible(state):
    tooltip_base(state)
    t=state["layoutTest"];x,y,w,h=state["hintRect"]
    assert state["hintShown"] and w>0 and h>0,state
    assert len(state["s"]["panel_rects"])==len(t["tipPanels"])+1,state
    assert all(covers(state["s"]["panel_rects"],px,py) for px,py in [(x+.5,y+.5),(x+w-.5,y+h-.5)]),state
    assert not covers(state["s"]["rects"],x+w/2,y+h-5),state

def tooltip_moved(state):
    tooltip_visible(state)
    x,y,w,h=state["layoutTest"]["oldHint"]
    assert not covers(state["s"]["panel_rects"],x+w/2,y+h-5),state

def tooltip_entering(state):
    tooltip_visible(state)
    x,y,w,h=state["hintRect"]
    assert covers(state["s"]["panel_rects"],x+w/2,y+h+1),state

def tooltip_oversized(state):
    tooltip_base(state)
    assert state["hintShown"] and state["s"]["panel_rects"]==state["layoutTest"]["tipPanels"],state

def tooltip_hidden(state):
    tooltip_base(state)
    assert not state["hintShown"] and state["s"]["panel_rects"]==state["layoutTest"]["tipPanels"],state
    assert state["layoutTest"]["tipFrameUnchanged"],state

def comparison_tree(state, check):
    check(state)
    assert state["s"]["build"]["nodes"] == state["layoutTest"]["originalNodes"]

MODIFIER_IMPACT = """
 const pop=document.createElement('div');pop.dataset.testid='mod-inspect-popover';pop.setAttribute('role','dialog');
 pop.style.cssText='position:fixed;left:350px;top:330px;width:130px;height:50px;z-index:120';
 pop.innerHTML='<button id="fixture-modifier-action" style="width:84px;height:44px">Unpin</button>';
 document.body.append(pop)"""
CLOSE_IMPACT = "document.querySelector('[data-testid=mod-inspect-popover]').remove()"

def modifier_impact(state, mode):
    assert state["s"]["mode"] == mode and state["modifierHit"], (state["s"]["mode"], state["modifierHit"])
    assert all(covers(state["s"][key], 392, 352) for key in ("rects", "panel_rects"))

layout_checks=[
    ("an empty Home panel waits for the summary", """
     delete window.__overexileCameraSyncEnabled;window.__overexile.setMode('game');
     const main=document.querySelector('main');main.dataset.deskTab='home';
     const pane=document.createElement('div');pane.id='tabpanel-home';pane.style.cssText='position:absolute;inset:0';
     pane.innerHTML='<div data-testid="desk-home"><header data-testid="summary-identity"><h1 data-testid="summary-title"></h1></header></div>';
     main.append(pane)""", noninteractive_loading),
    ("read-only Home with a build title and a usable Tree tab keeps planner input",
     "document.querySelector('[data-testid=summary-title]').textContent='Ranger'", interactive_login),
    ("a read-only summary without working navigation waits for the Tree tab",
     "document.getElementById('tab-tree').disabled=true", noninteractive_loading),
    ("a parked Home summary cannot reveal the planner",
     "document.getElementById('tab-tree').disabled=false;document.getElementById('tabpanel-home').hidden=true", noninteractive_loading),
    ("return from Home restores tree pass-through",
     "document.getElementById('tabpanel-home').remove();document.querySelector('main').dataset.deskTab='tree'", game),
    ("Show on tree reveals the site's comparison canvas and the active build", """
     window.layoutTest={originalNodes:window.messages.filter(m=>m.type==='snapshot').at(-1).build.nodes};
     const bar=document.createElement('div');bar.dataset.testid='compare-bar';bar.setAttribute('role','status');
     bar.style.cssText='position:fixed;top:55px;left:240px;z-index:10';
     bar.innerHTML='<button data-testid="compare-bar-exit">Stop comparing</button>';
     bar.firstChild.onclick=()=>bar.remove();document.querySelector('header').after(bar)""",
     lambda state: comparison_tree(state, planner)),
    ("the Game tree switch leaves comparison through the site and restores pass-through",
     TREE_TOGGLE, lambda state: comparison_tree(state, game)),
    ("a modifier inspection card keeps the rest of the game tree exposed",
     MODIFIER_IMPACT, lambda state: modifier_impact(state, "game")),
    ("dismissing a modifier returns its pixels to the game", CLOSE_IMPACT, game),
    ("expanded inspector keeps the real HUD at its ordinary site position",LAYOUT_SETUP,hud_expanded),
    ("collapsing the inspector holds Search and Node power at their expanded inset and frees right-side game UI",
     LAYOUT+"toggle.click();window.storedCapture=api.captureTree(640);",hud_capture),
    ("stationary collapsed inspector does not accumulate shifts or invalidate the native frame",
     LAYOUT+"t.shiftRevision=snapshot().revision;",hud_idle,700),
    ("offset Search remains a real hit-tested control", "@hud-search-click",hud_shifted),
    ("offset Node power remains a real hit-tested control", "@hud-power-click",hud_clicked),
    ("PoE1 uses the right edge for Search and Node power with the inspector collapsed",
     LAYOUT+"history.replaceState(null,'','/poe1');api.setGame('poe1');",hud_poe1_collapsed),
    ("right-aligned PoE1 Search receives a real click", "@hud-search-click",hud_poe1_search_clicked),
    ("returning to PoE2 reserves room for the game controls again",
     LAYOUT+"history.replaceState(null,'','/poe2');api.setGame('poe2');",hud_shifted),
    ("full visible Planning restores the site's own collapsed-inspector HUD position",LAYOUT+"api.setMode('planner');",hud_planner),
    ("Actual allocation reapplies the safe inset without double offset",LAYOUT+"api.setMode('game');",hud_shifted),
    ("Hide collapses the shifted website to its one restore control",LAYOUT+"api.setMode('collapsed');",lambda s:assert_layout_collapsed(s)),
    ("Show restores the safe HUD inset with the right inspector still collapsed",LAYOUT+"api.setMode('game');",hud_shifted),
    ("expanding the right inspector removes the extra inset",LAYOUT+"toggle.click();",hud_expanded),
    ("a resized expanded inspector establishes its own HUD alignment",LAYOUT+"inspector.style.width='250px';api.captureTree(640);t.expanded=rect(tools);",hud_expanded),
    ("collapsing a custom-width inspector retains that actual alignment",LAYOUT+"toggle.click();",hud_shifted),
    ("limited HUD space clamps the inset rather than overlapping the left controls",LAYOUT+"leftHud.style.cssText='width:344px;flex:none';tools.style.width='480px';tools.style.flex='0 1 auto';t.narrowToolsWidth=480;",hud_responsive),
    ("viewport resizing recalculates the safe inset while keeping the controls reachable", "@layout-narrow",lambda s:assert_hud_narrow(s)),
    ("restoring viewport and normal HUD sizes restores the full measured inset",LAYOUT+"leftHud.removeAttribute('style');tools.style.removeProperty('width');tools.style.removeProperty('flex');",lambda s:game(s,inspector=False)),
    ("restored viewport keeps the full custom inspector inset", "@restore-viewport",hud_shifted),
    ("a held camera handoff uses the same shifted visual HUD, with full input shield",LAYOUT+"window.__overexileCameraSyncEnabled=true;api.setMode('planner');t.sync=snapshot().camera_sync;",hud_held),
    ("camera completion reveals the original full planner layout",LAYOUT+"api.finishCameraSync(t.sync);delete window.__overexileCameraSyncEnabled;",hud_planner),
]
tooltip_checks=[
    ("record native input, visual panels and verified projection before toolbar hover",LAYOUT_SETUP+"""
      const f=api.captureTree(640);t.tipFrame=f.frame_id;t.tipRevision=f.revision;t.tipInput=snapshot().rects;t.tipPanels=snapshot().panel_rects;
      api.setMarkers([{x:550,y:300,r:10,color:'#ffd36c'}],f.revision);
    """,tooltip_base),
    ("real toolbar hover reports the entire pointerless site tooltip as visual-only pixels", "@hover-toolbar-tooltip",tooltip_visible),
    ("a shown tooltip's entry animation reserves both current and settled bounds without renderer invalidation",LAYOUT+"hint.style.opacity='0';hint.style.transform='translateY(-2px)';",tooltip_entering),
    ("moving the site's shown tooltip replaces its visual crop without changing input/revision",LAYOUT+"t.oldHint=rect(hint);hint.style.cssText='left:500px;top:130px;width:190px;height:70px';",tooltip_moved),
    ("an unexpectedly fullscreen tooltip cannot claim an unrestricted visual crop",LAYOUT+"hint.style.cssText='left:0;top:0;width:100vw;height:100vh';",tooltip_oversized),
    ("toolbar hover out removes the tooltip crop immediately", "@leave-toolbar-tooltip",lambda s:assert_tip_removed(s)),
    ("tooltip-only changes preserve the already verified renderer frame",LAYOUT+"t.tipFrameUnchanged=api.captureTree(640,t.tipFrame)?.unchanged===true;",tooltip_hidden),
    ("opening the sidebar skill list keeps the same tree, input hole and registered highlight",LAYOUT+"""
      const backdrop=document.createElement('div'),menu=document.createElement('div');
      backdrop.id='skill-dismiss';backdrop.setAttribute('role','presentation');backdrop.setAttribute('data-modal-inert-exempt','');
      backdrop.style.cssText='position:fixed;inset:0;background:#111';
      menu.id='skill-popup';menu.setAttribute('data-ss-popover','');menu.setAttribute('data-modal-inert-exempt','');
      menu.style.cssText='position:fixed;left:160px;top:160px;width:210px;height:140px';
      menu.innerHTML='<ul role="listbox"><li role="option">Entangle</li><li role="option">Bonestorm</li></ul>';
      document.body.append(backdrop,menu);
    """,lambda s: skill_menu_open(s)),
    ("dismissing the skill list restores the previous input and keeps its verified tree bitmap",LAYOUT+"""
      document.getElementById('skill-popup').remove();document.getElementById('skill-dismiss').remove();
      t.tipFrameUnchanged=api.captureTree(640,t.tipFrame)?.unchanged===true;
    """,tooltip_hidden),
]

def consent_regions(state, choices, visible):
    rects = state["s"]["rects"]
    panels = state["s"]["panel_rects"]
    assert state["s"]["mode"] == "game" and state["consentChoices"] == choices
    assert len(state["consentControls"]) == (3 if visible else 0)
    for bounds, hit in state["consentControls"]:
        x, y = rect_center(bounds)
        assert hit and covers(rects, x, y) and covers(panels, x, y), (bounds, rects)
    width, height = state["s"]["viewport"]
    assert not covers(rects, width / 2, height - 40)
    if not visible:
        assert not covers(rects, width - 80, height - 40)

consent_checks = [
    ("the consent card owns its controls while the rest of the toast row passes through", """
      window.__overexile.setMode('game');
      document.querySelector('.desk-shell').dataset.insp='false';
      const stack=document.createElement('div');
      stack.dataset.seToasts='';
      stack.style.cssText='position:fixed;left:12px;right:12px;bottom:12px;display:flex;justify-content:flex-end;pointer-events:none;z-index:245';
      document.body.append(stack);
      window.consentChoices=[];
      window.showConsent=()=>{
        const card=document.createElement('section');
        card.dataset.consentToast='';
        card.style.cssText='position:relative;width:235px;padding:16px;background:#222;pointer-events:auto';
        card.innerHTML='<a href="#privacy">Privacy</a><div><button>No thanks</button><button>Allow</button></div>';
        card.addEventListener('click', e=>{
          if(e.isTrusted && e.target.matches('button')) {window.consentChoices.push(e.target.textContent);card.remove();}
        });
        stack.append(card);
      };
      window.showConsent();""", lambda s: consent_regions(s, [], True)),
    ("No thanks dismisses consent and releases its input region", "@consent-decline", lambda s: consent_regions(s, ["No thanks"], False)),
    ("a newly mounted consent card is interactive again",
     "window.showConsent()", lambda s: consent_regions(s, ["No thanks"], True)),
    ("Allow dismisses the new consent card", "@consent-allow", lambda s: consent_regions(s, ["No thanks", "Allow"], False)),
    ("restore the Inspector after the consent test", """
      document.querySelector('[data-se-toasts]').remove();
      document.querySelector('.desk-shell').dataset.insp='true';""", game),
]

def popup_regions(state, active, actions):
    snapshot = state["s"]
    assert snapshot["mode"] == "game" and state["popupActions"] == actions
    assert snapshot["revision"] == state["oldRevision"]
    assert {name for name, _, hit in state["popupButtons"] if hit} == set(active)
    for name, bounds, hit in state["popupButtons"]:
        for rects in (snapshot["rects"], snapshot["panel_rects"]):
            assert covers(rects, *rect_center(bounds)) == hit, (name, bounds, rects)
    for rects in (snapshot["rects"], snapshot["panel_rects"]):
        assert covers(rects, 460, 670) == ("Convert" in active)
        assert covers(rects, 460, 580) == ("Retry" in active)
    for x, y in [(300, 680), (890, 680), (530, 400)]:
        assert not covers(snapshot["rects"], x, y), "empty popup space belongs to the game"


popup_checks = [
    ("nested Convert, dismiss and retry cards accept input through a pointerless shelf", """
      window.oldRevision=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
      window.popupActions=[];
      const shelf=document.createElement('div');
      shelf.dataset.seToasts='';shelf.id='fixture-shelf';
      shelf.style.cssText='position:fixed;inset:0;pointer-events:none;z-index:245';
      const host=document.createElement('div');host.style.display='contents';shelf.append(host);
      const add=(parent,x,y,html)=>{
        const card=document.createElement('div');card.dataset.fixturePopup='';
        card.style.cssText='position:absolute;left:'+x+'px;top:'+y+'px;background:#222;padding:6px;pointer-events:auto';
        card.innerHTML=html;parent.append(card);return card;
      };
      add(host,450,660,'A newer passive tree is available. <button>Convert</button><button>Dismiss</button>').dataset.testid='toast';
      add(host,450,570,'<button>Retry</button>').id='fixture-retry';
      add(host,700,520,'<button>Expired</button>').inert=true;
      shelf.addEventListener('click',e=>{
        if(!e.isTrusted||!e.target.matches('button'))return;
        window.popupActions.push(e.target.textContent);
        e.target.closest('[data-fixture-popup]').remove();
      });
      document.body.append(shelf);
    """,lambda s:popup_regions(s,["Convert","Dismiss","Retry"],[])),
    ("dismiss releases the notification while the other card still works", "@popup-dismiss",
     lambda s:popup_regions(s,["Retry"],["Dismiss"])),
    ("a second popup action releases its own input region", "@popup-retry",
     lambda s:popup_regions(s,[],["Dismiss","Retry"])),
    ("an open HTML popover nested in the planner owns just its action area", """
      document.getElementById('fixture-shelf').remove();
      const pop=document.createElement('div');pop.id='fixture-native-pop';pop.popover='manual';
      pop.dataset.fixturePopup='';pop.innerHTML='<button>Apply</button>';
      pop.style.cssText='position:fixed;inset:auto;left:450px;top:530px;margin:0';
      document.querySelector('[data-build-root]').append(pop);pop.showPopover();
    """,lambda s:popup_regions(s,["Apply"],["Dismiss","Retry"])),
    ("an announcement mounted inside the app exposes its action without claiming the game", """
      document.getElementById('fixture-native-pop').remove();
      const notice=document.createElement('div');notice.id='fixture-status';notice.setAttribute('role','status');
      notice.dataset.fixturePopup='';notice.style.cssText='position:fixed;inset:0;pointer-events:none';
      notice.innerHTML='<button style="position:absolute;top:515px;left:465px;pointer-events:auto">Undo</button>';
      document.querySelector('[data-build-root]').append(notice);
    """,lambda s:popup_regions(s,["Undo"],["Dismiss","Retry"])),
    ("a nested alert dialog can receive its confirmation over the hidden passive canvas", """
      document.getElementById('fixture-status').remove();
      const dialog=document.createElement('div');dialog.id='fixture-alert';dialog.setAttribute('role','alertdialog');
      dialog.style.cssText='position:absolute;top:170px;left:120px';dialog.innerHTML='<button>Confirm</button>';
      document.querySelector('#tabpanel-tree').append(dialog);
    """,planner),
    ("dismissing the confirmation restores game input", "document.getElementById('fixture-alert').remove()",game),
]


def skill_menu_open(state):
    painted(state)
    assert state["s"]["revision"] == state["layoutTest"]["tipRevision"], state
    assert covers(state["s"]["rects"], 333, 275) and covers(state["s"]["panel_rects"], 333, 275), state


def game_node_card(shown, above_node=False):
    def check(state):
        t = state["layoutTest"]
        snap = state["s"]
        assert snap["revision"] == t["gameTipRevision"] and snap["rects"] == t["gameTipInput"]
        assert state["siteClicks"] == t["gameTipClicks"], "hover must not allocate a passive"
        covers = any(r["x"] <= 420.8 and r["y"] <= 260.9 and r["x"]+r["width"] >= 644.5
                     and r["y"]+r["height"] >= 345.8 for r in snap["panel_rects"])
        assert covers == shown, (shown, snap["panel_rects"])
        if above_node:
            assert any(r["x"] <= 420.8 and r["x"]+r["width"] >= 644.5
                       and r["y"] <= 260.9 and 345.8 <= r["y"]+r["height"] < 355
                       for r in snap["panel_rects"]), "the larger card covered the hovered node"
        if shown:
            assert t["siteMouse"] == [599, 300, 0], t
    return check

tooltip_checks += [
    ("the matching site node card covers the native tooltip without taking game input", LAYOUT_SETUP+"""
      t.gameTipRevision=snapshot().revision;t.gameTipInput=snapshot().rects;t.gameTipClicks=window.siteClicks.slice();
      const stage=document.querySelector('[data-testid="tree-input-surface"]');
      window.fixtureGameTipMove=e=>{
        t.siteMouse=[e.clientX,e.clientY,e.buttons];
        let card=document.querySelector('[data-testid="tree-node-tooltip"]');
        if(!card){card=document.createElement('div');card.dataset.testid='tree-node-tooltip';
          card.style.cssText='position:fixed;left:800px;top:50px;width:180px;height:64px;pointer-events:none';
          card.innerHTML='<div class="tt-frame tt-tree-tooltip">Fixture passive stats</div>';document.body.append(card);}
        card.dataset.node='11';
      };
      stage.addEventListener('mousemove',window.fixtureGameTipMove);
      api.setGameTooltip?.({id:11,site:[599,300],bounds:[420.8,260.9,644.5,345.8]},t.gameTipRevision);
    """,game_node_card(True)),
    ("another node's site card never covers the game tooltip",LAYOUT+"""
      api.setGameTooltip?.({id:19,site:[600,300],bounds:[420.8,260.9,644.5,345.8]},t.gameTipRevision);
    """,game_node_card(False)),
    ("the site locates its own node when its camera differs from the game",LAYOUT+"""
      window.__seTreeDebug={getNodeTarget:id=>String(id)==='11'?{id:'11',x:599,y:300}:null};
      api.setGameTooltip?.({id:11,site:null,bounds:[420.8,260.9,644.5,345.8]},t.gameTipRevision);
    """,game_node_card(True)),
    ("a taller site card opens away from the hovered game node",LAYOUT+"""
      document.querySelector('[data-overexile-node-tip]').style.height='180px';
      api.setGameTooltip?.({id:11,site:null,anchor:[550,355],bounds:[420.8,260.9,644.5,345.8]},t.gameTipRevision);
    """,game_node_card(True, above_node=True)),
    ("leaving the passive restores the native visual and input regions",LAYOUT+"""
      api.setGameTooltip?.(null,t.gameTipRevision);delete window.__seTreeDebug;
      document.querySelector('[data-testid="tree-input-surface"]').removeEventListener('mousemove',window.fixtureGameTipMove);
      document.querySelector('[data-testid="tree-node-tooltip"]')?.remove();
    """,game_node_card(False)),
]

def assert_layout_collapsed(state):
    assert state["s"]["mode"]=="collapsed" and len(state["s"]["rects"])==1 and state["restoreVisible"],state

NODE_TOOLTIP_KEYS = ["allocated_planned","unallocated_unplanned","unallocated_planned","allocated_unplanned"]

def tooltip_options(values):
    def check(state):
        expected=dict(zip(NODE_TOOLTIP_KEYS,values))
        assert state["nodeTooltipSwitches"]==[[key,enabled,True] for key,enabled in expected.items()],state["nodeTooltipSwitches"]
        assert state["s"].get("node_tooltips")==expected,state["s"].get("node_tooltips")
    return check

def toggle_node_tip(key):
    return f"document.querySelector('[data-overexile-node-tooltip={key}]').click();"

def poe2_guide_options(*, highlight=False, omit=False, visible=True, saved=None):
    def check(state):
        assert state['omitAllocatedSwitch'] == [str(omit).lower(),visible],state['omitAllocatedSwitch']
        assert state['s']['omit_allocated_passives'] is omit
        assert state['plannedPathSwitch'] == [str(highlight).lower(),visible],state['plannedPathSwitch']
        assert state['s']['highlight_poe2_planned_path'] is highlight
        assert state['plannedPathPreference'] == saved
    return check

tooltip_checks += [
    ("Settings offers four individually reachable passive tooltip switches",OPEN_SETTINGS,tooltip_options([True,False,True,True])),
    ("PoE2 uses its full native guide by default","",poe2_guide_options()),
    ("OverExile highlights can accompany the full native guide",
     "document.querySelector('[data-overexile-highlight-planned-path]').click()",poe2_guide_options(highlight=True,saved="true")),
    ("the native guide filter publishes and saves its independent setting",
     "document.querySelector('[data-overexile-omit-allocated]').click()",poe2_guide_options(highlight=True,omit=True,saved="true")),
    ("PoE1 hides both PoE2 guide switches",
     "history.replaceState(null,'','/poe1');window.__overexile.setGame('poe1');",poe2_guide_options(visible=False,saved="true")),
    ("returning to PoE2 restores both guide settings",
     "history.replaceState(null,'','/poe2');window.__overexile.setGame('poe2');",poe2_guide_options(highlight=True,omit=True,saved="true")),
    ("turning off the colored path keeps the native filter enabled",
     "document.querySelector('[data-overexile-highlight-planned-path]').click()",poe2_guide_options(omit=True,saved="false")),
    ("turning off the native guide filter restores the full export",
     "document.querySelector('[data-overexile-omit-allocated]').click()",poe2_guide_options(saved="false")),
    ("a highlight preference changed in another window updates the current overlay",
     "localStorage.setItem('overexile:poe2:highlight-planned-path','true');"
     "dispatchEvent(new StorageEvent('storage',{key:'overexile:poe2:highlight-planned-path'}))",
     poe2_guide_options(highlight=True,saved="true")),
    ("removing the saved preference restores the default",
     "localStorage.removeItem('overexile:poe2:highlight-planned-path');"
     "dispatchEvent(new StorageEvent('storage',{key:'overexile:poe2:highlight-planned-path'}))",poe2_guide_options()),
    ("disabling allocated planned tooltips preserves the other categories",toggle_node_tip("allocated_planned"),tooltip_options([False,False,True,True])),
    ("enabling unallocated unplanned tooltips preserves the other categories",toggle_node_tip("unallocated_unplanned"),tooltip_options([False,True,True,True])),
    ("disabling the remaining tooltip categories updates the settings snapshot",
     toggle_node_tip("unallocated_planned")+toggle_node_tip("allocated_unplanned"),tooltip_options([False,True,False,False])),
    ("switching to PoE1 restores its tooltip defaults","history.replaceState(null,'','/poe1');window.__overexile.setGame('poe1');",tooltip_options([True,False,True,True])),
    ("returning to PoE2 reads its saved tooltip choices","history.replaceState(null,'','/poe2');window.__overexile.setGame('poe2');",tooltip_options([False,True,False,False])),
    ("reset the disposable tooltip choices and return to the game",
     "".join(toggle_node_tip(key) for key in NODE_TOOLTIP_KEYS)+CLOSE_SETTINGS,game),
]

def assert_hud_narrow(state):
    hud_responsive(state,keep_width=False)  # the site's flexible column can shrink on resize
    assert state["s"]["viewport"][0]==900,state

def assert_tip_removed(state):
    tooltip_base(state)
    assert not state["hintShown"] and state["s"]["panel_rects"]==state["layoutTest"]["tipPanels"],state

UPDATE_TOKEN = "b"*64
UPDATE_SET = "window.actionResult=window.__overexile.setUpdateReady?.('0.2.0','b'.repeat(64))??false"
UPDATE_CLEAR = "window.actionResult=window.__overexile.setUpdateReady?.(null,null)??false"
UPDATE_BUTTON = "document.querySelector('[data-overexile-reload]')"
UPDATE_REQUEST = {"type":"install-update","token":UPDATE_TOKEN,"channel":"a"*64}
REPLACEMENT_REQUEST = {**UPDATE_REQUEST,"token":"c"*64}

def update_absent(state, requests=()):
    assert not state["updateVisible"] and state["updateCount"]==0,state
    assert state["updateRequests"]==list(requests) and not state["updateLeaks"],state

def update_ready(state, requests=(), version="0.2.0"):
    toolbar_bug_location(state)
    assert state["updateCount"]==1 and state["updateVisible"] and state["updateHit"],state
    assert state["updateIsReload"],"The ready offer belongs inside the Reload button beside the version"
    assert state["updateType"]=="button" and state["updateRole"] is None and state["updateDeskView"] is None,state
    assert state["updateIcon"] and state["updateText"]=="Update",state["updateText"]
    assert state["updateCaption"]!=bool(state["updateDot"]),state["updateRect"]
    for label in [state["reload"]["name"],state["updateTitle"]]:
        assert version in label and "update" in label.lower() and "relaunch" in label.lower(),label
    assert state["updateRequests"]==list(requests) and not state["updateLeaks"],state
    assert state["reload"]["requests"]==state["reload"]["baseline"],state["reload"]
    x,y,w,h=state["updateRect"];vx,vy,vw,vh=state["versionRect"]
    assert vx+vw<=x+1 and abs((vy+vh/2)-(y+h/2))<=1 and w<=74,state["updateRect"]
    for px,py in [(x+.5,y+.5),(x+w-.5,y+h-.5)]:
        assert covers(state["s"]["rects"],px,py) and covers(state["s"]["panel_rects"],px,py),state

def update_invalid(state):
    update_absent(state)
    assert state["actionResult"] is True,state

def update_accepted(state):
    assert state["actionResult"] is True,state
    update_ready(state)

def update_clicked(state):
    update_ready(state,[UPDATE_REQUEST])
    assert any(e[0]=="click" and e[1] is True for e in state["inputEvents"]),state

def ready_location(state, zone):
    update_ready(state,[UPDATE_REQUEST])
    assert state["reloadZone"]==zone,state["reloadZone"]

def update_wide(state):
    update_ready(state,[UPDATE_REQUEST])
    assert state["updateCaption"] and not state["updateDot"],state["updateRect"]

def update_collapsed(state):
    assert_layout_collapsed(state)
    assert not state["updateVisible"] and not state["updateLeaks"],state
    assert state["updateRequests"]==[UPDATE_REQUEST],state

update_test_width = None

def measure_update_toolbar(state):
    global update_test_width
    update_absent(state,[UPDATE_REQUEST])
    update_test_width = state["layoutTest"]["updateWidth"]
    assert update_test_width > 0,state

def update_narrow(state, ready):
    game(state)
    assert state["s"]["viewport"][0]==update_test_width,state
    if ready:
        update_ready(state,[UPDATE_REQUEST])
        assert state["updateDot"],"Only the compact update mark fits this measured toolbar"
        assert state["headerWrap"] is None,state
        assert state["headerRect"][3]==state["layoutTest"]["updateBaseHeight"],state
    else:
        update_absent(state,[UPDATE_REQUEST])
        assert state["headerWrap"] is None,state

def update_cleared(state):
    update_narrow(state,False)
    assert state["actionResult"] is True,state
    assert state["layoutTest"]["immediateClear"],state
    assert state["s"]["rects"]==state["layoutTest"]["updateBaseInput"],state
    assert state["s"]["panel_rects"]==state["layoutTest"]["updateBasePanels"],state

def update_dirty(state, expected):
    update_absent(state)
    assert state["s"]["planner_dirty"] is expected,state

def ptr_banner(state, height):
    update_absent(state)
    viewport = state["s"]["viewport"]
    for x, y in [(15, 5), (viewport[0]-15, height-3)]:
        assert covers(state["s"]["rects"], x, y),state
        assert covers(state["s"]["panel_rects"], x, y),state
    assert not covers(state["s"]["rects"], viewport[0]/2, 300),state

def reload_location(state):
    button=state["reload"]
    assert button["count"]==1 and button["adjacent"] and button["hit"],"Reload must be clickable beside OverExile"
    assert button["name"]=="Reload OverExile",button
    x,y,w,h=button["rect"]
    assert 16<=w<=32 and covers(state["s"]["rects"],x+w/2,y+h/2) and covers(state["s"]["panel_rects"],x+w/2,y+h/2),button
    toolbar_bug_location(state)

def toolbar_bug_location(state):
    bug=state["toolbarBug"]
    assert bug["adjacent"] and bug["iconOnly"] and bug["hit"],bug
    assert bug["name"]=="Report an OverExile bug" and bug["title"],bug
    x,y,w,h=bug["rect"]
    assert 16<=w<=32 and 0<=x and x+w<=state["s"]["viewport"][0]+1,bug
    assert all(covers(state["s"][key],x+w/2,y+h/2) for key in ("rects","panel_rects")),bug

def expect_toolbar_reports(state, count):
    toolbar_bug_location(state)
    assert state["toolbarBug"]["actions"]==[REPORT_BUG_REQUEST]*count,state["toolbarBug"]

def version_location(state, collapsed=False):
    reload_location(state)
    assert state["versionText"]=="OverExile v4.12.3-dev.2" and state["versionCount"]==1,state
    assert state["versionHit"] and state["versionBesideBanner"] and not state["versionNested"],state
    x,y,w,h=state["versionRect"]
    bx,by,bw,bh=state["versionBannerRect"]
    assert x > state["s"]["viewport"][0]*.7 and by <= y+h/2 < by+bh,state
    if collapsed:
        assert bx+bw <= x+1,state
    assert covers(state["s"]["rects"],x+w/2,y+h/2),state

def expect_reload(state, count):
    reload_location(state)
    assert state["reload"]["requests"]==count,state["reload"]

def transparent_version_bar(state):
    assert state["versionBarOpacity"] == "0" and state["versionPlacement"] == "revision-strip",state

def panel_pixels(left, right):
    def check_panels(state):
        w, h = state["s"]["viewport"]
        for x, expected in [(30, left), (w-30, right)]:
            pixel = Gdk.pixbuf_get_from_window(view.get_window(), x, h//2, 1, 1).get_pixels()[:3]
            assert all(abs(a-b) <= 2 for a,b in zip(pixel, expected)), (x, tuple(pixel), expected)
    return check_panels

# The WebView's blue backing represents scenery beneath both dark side panels.
# Sample the actual Xvfb window after each UI transition.
def require_marker_opacity(state, percent):
    assert abs(float(state["markerOpacity"])*100-percent)<.01 and state["s"]["projection_opacity"]==percent

def opaque_planner_tree(state):
    assert state["mode"]=="planner" and state["canvasVisibility"]=="visible"
    w,h=state["s"]["viewport"]
    pixel=Gdk.pixbuf_get_from_window(view.get_window(),w//2,h//2,1,1).get_pixels()[:3]
    assert tuple(pixel)==(202,43,146), ("Planner tree blended with game",tuple(pixel))

def native_planner_opacity(state):
    assert state["mode"]=="planner" and state["s"]["tree"]
    fades=state["s"].get("panel_opacities",[])
    w,h=state["s"]["viewport"]
    assert not covers(fades,w//2,h//2), fades
    x,y,width,height=state["leftHudRect"]
    assert not covers(fades,x+width/2,y+height/2), "Tree controls punched a hole in Planner"
    assert covers([r for r in fades if r["percent"]==30],30,h//2), fades

panel_opacity_checks = [
    ("open the overlay settings from Config", "document.querySelector('#tab-config').click();"+OPEN_SETTINGS,
     lambda s: assert_tab(s,"config")),
    ("opacity settings blend both panels independently after the drawer closes", """
     window.__overexile.refreshLayout();
     document.querySelector('.desk-shell').dataset.insp='true';
     document.querySelector('.desk-panes').style.background='white';
     for(const [side,value] of [['left',50],['right',25]]){
       const slider=document.querySelector('#overexile-opacity-'+side);
       slider.value=value;slider.dispatchEvent(new Event('input',{bubbles:true}));
     }""" + CLOSE_SETTINGS, panel_pixels((19,101,130),(10,127,167))),
    ("Game tree preserves the same panel blend", "document.querySelector('#tab-tree').click();window.__overexile.setMode('game')",
     panel_pixels((19,101,130),(10,127,167))),
    ("reopen the same opacity controls over the game", OPEN_SETTINGS, settings_section),
    ("a ten-point global adjustment preserves the panel offset on the game", """
     document.querySelector('#overexile-opacity-global').value=90;
     document.querySelector('#overexile-opacity-global').dispatchEvent(new Event('input',{bubbles:true}));
     """ + CLOSE_SETTINGS, panel_pixels((15,111,145),(6,138,182))),
    ("the global opacity reaches the projected tree marks without moving the camera", "",
     lambda state: require_marker_opacity(state,90)),
    ("reopen the opacity controls before switching to Planner", OPEN_SETTINGS, settings_section),
    ("set global opacity to 80% before switching to Planner", """
     if (document.querySelector('#overexile-opacity-passives')) throw new Error('Planner opacity slider still available');
     const slider=document.querySelector('#overexile-opacity-global');
     slider.value=80;slider.dispatchEvent(new Event('input',{bubbles:true}));
     """+CLOSE_SETTINGS, lambda state: require_marker_opacity(state,80)),
    ("Planner shows its own tree pixels at 100% over the game", """
     const tree=document.querySelector('#tabpanel-tree canvas[data-tree-stage=passive]');
     const ctx=tree.getContext('2d');
     ctx.fillStyle='#ca2b92';ctx.fillRect(tree.width/2-10,tree.height/2-10,20,20);
     """+TREE_TOGGLE, opaque_planner_tree),
    ("native rendering ignores a saved 0% Planner tree while retaining the side panel blend", """
     window.__overexileNativePanelOpacity=true;
     const key='overexile:panel-opacity';
     localStorage.setItem(key,JSON.stringify({...JSON.parse(localStorage.getItem(key)),passives:0}));
     window.dispatchEvent(new StorageEvent('storage',{key}));""",native_planner_opacity),
    ("switching back to Game tree preserves the chosen opacity", """
     delete window.__overexileNativePanelOpacity;
     """+TREE_TOGGLE, lambda state: require_marker_opacity(state,80)),
    ("clearing the preferences restores fully opaque panels", """
     localStorage.removeItem('overexile:panel-opacity');
     window.dispatchEvent(new StorageEvent('storage',{key:'overexile:panel-opacity'}));
     document.querySelector('.desk-panes').style.removeProperty('background');""", panel_pixels((38,48,56),(38,48,56))),
]

version_checks=[
    ("running app version sits beside the site's release controls", """
     const root=document.querySelector('[data-build-root]'),desk=document.querySelector('.desk-shell');
     root.style.cssText='display:flex;flex-direction:column;height:100vh;overflow:hidden';
     desk.style.cssText='flex:1;min-height:0;height:auto';
     document.querySelector('header.desk-toolbar').dataset.testid='desk-toolbar';
     const banner=document.createElement('div');
     banner.dataset.testid='ptr-active-banner';
     banner.style.cssText='height:37px;display:flex;width:100%';
     banner.innerHTML='<span style="flex:1">1.0 PTR · Rev 8</span><div style="display:flex;align-items:center;gap:3px"><button data-testid="ptr-changelog-button">What’s new (Rev 8)</button><button data-testid="ptr-banner-toggle">Collapse</button></div>';
     document.querySelector('.desk-shell').before(banner);""",version_location),
    ("zero opacity keeps the version controls in their strip", """
     localStorage.setItem('overexile:panel-opacity','{"version":0}');
     window.dispatchEvent(new StorageEvent('storage',{key:'overexile:panel-opacity'}));
    """,transparent_version_bar),
    ("restoring version strip opacity restores its controls in place", """
     localStorage.removeItem('overexile:panel-opacity');
     window.dispatchEvent(new StorageEvent('storage',{key:'overexile:panel-opacity'}));
    """,version_location),
    ("a scripted bug-icon click leaves the external browser closed",
     "window.bugStart=window.messages.length;document.querySelector("+json.dumps(TOOLBAR_BUG_SELECTOR)+").click()",
     lambda s:expect_toolbar_reports(s,0)),
    ("clicking the bug icon requests one report independently of Reload",
     "@toolbar-bug-click",lambda s:expect_toolbar_reports(s,1)),
    ("the keyboard can focus the bug shortcut",
     "document.querySelector("+json.dumps(TOOLBAR_BUG_SELECTOR)+").focus()",lambda s:expect_toolbar_reports(s,1)),
    ("Enter on the bug icon requests the same report",
     "@button-enter",lambda s:expect_toolbar_reports(s,2)),
    ("a synthetic reload click leaves the overlay running",
     "document.querySelector('[data-overexile-reload]').click()",lambda s:expect_reload(s,0)),
    ("a user click beside the version requests one native reload", "@reload-click",lambda s:expect_reload(s,1)),
    ("version button opens the same OverExile settings", "document.querySelector('[data-overexile-version]').click()",settings_section),
    ("a collapsed site revision remains clickable alongside its separate app version", CLOSE_SETTINGS+""";
     const old=document.querySelector('[data-testid=ptr-active-banner]'),b=document.createElement('button');
     b.dataset.testid='ptr-active-banner';b.style.cssText='display:block;width:100%;height:24px';b.textContent='1.0 PTR';old.replaceWith(b);
    """,lambda s:version_location(s,True)),
    ("removing the revision strip retains one visible version control in the actual desk toolbar",
     """document.documentElement.style.setProperty('--fixture-header-font','monospace');
     document.querySelector('[data-testid=ptr-active-banner]').remove()""",lambda s:version_fallback(s)),
    ("switching back to the regular toolbar font restores the single clickable row",
     "document.documentElement.style.removeProperty('--fixture-header-font')",lambda s:single_version_row(s)),
]

def version_fallback(state):
    reload_location(state)
    assert state["versionCount"]==1 and state["versionHit"] and not state["versionNested"],state
    x,y,w,h=state["versionRect"]
    hx,hy,hw,hh=state["headerRect"]
    assert hx<=x and x+w<=hx+hw+1 and hy<=y and y+h<=hy+hh+1,state

def single_version_row(state):
    version_fallback(state)
    assert state["headerWrap"] is None,state["headerRect"]

update_checks=[
    ("no update indicator without native readiness", "window.__overexile.setMode('game')",update_absent),
    ("active PTR revision banner and What's new control are both drawn",
     """
     const banner=document.createElement('div');
     banner.setAttribute('data-testid','ptr-active-banner');
     banner.style.cssText='height:37px;width:100%;background:#263038;display:flex;align-items:center;';
     banner.innerHTML='<span>1.0 PTR Rev 4 Conquerors of Wraeclast Updated</span><button data-testid="ptr-changelog-button">What&#39;s new (Rev 4)</button>';
     const shell=document.querySelector('.desk-shell');shell.before(banner);
     """,lambda s:ptr_banner(s,37)),
    ("collapsed active PTR banner retains its actual top crop",
     "const old=document.querySelector('[data-testid=ptr-active-banner]');const b=document.createElement('button');b.setAttribute('data-testid','ptr-active-banner');b.style.cssText='height:24px;width:100%;display:block';b.textContent='1.0 PTR';old.replaceWith(b)",
     lambda s:ptr_banner(s,24)),
    ("removing the active PTR banner restores the normal toolbar layout",
     "document.querySelector('[data-testid=ptr-active-banner]').remove()",update_absent),
    ("the site's own Save dot reports unsaved planner work", """
     const save=document.createElement('button');
     save.setAttribute('data-testid','desk-save');
     save.innerHTML='<span class="desk-tb-save-dot"></span><span>Save</span>';
     document.querySelector('header.desk-toolbar .desk-tb-l').append(save);
    """,lambda s:update_dirty(s,True)),
    ("saving removes the unsaved-work state",
     "document.querySelector('[data-testid=desk-save] .desk-tb-save-dot').remove()",lambda s:update_dirty(s,False)),
    ("Classic's live Save button protects edits to an existing build",
     "document.querySelector('[data-testid=desk-save]').dataset.tone='live'",lambda s:update_dirty(s,True)),
    ("the quiet Save button clears the unsaved-work state",
     "document.querySelector('[data-testid=desk-save]').dataset.tone='quiet'",lambda s:update_dirty(s,False)),
    ("remove the fixture Save button",
     "document.querySelector('[data-testid=desk-save]').remove()",update_absent),
    ("malformed release versions and capabilities never create a ready indicator", r"""
     const api=window.__overexile;
     const token='b'.repeat(64);
     window.actionResult=[
       ['v0.2.0',token],['0.2.0-beta',token],['01.2.0',token],['0.2.0\n',token],['18446744073709551616.2.0',token],
       ['0.2.0','b'.repeat(63)],['0.2.0','B'.repeat(64)],['0.2.0',token+'\n'],
       ['0.2.0',null],[null,token],[null,123]
     ].every(([version,value])=>(api.setUpdateReady?.(version,value)??false)===false);
    """,update_invalid),
    ("the reload button beside the version displays the verified update",
     "window.reloadBeforeOffer=window.messages.filter(m=>m.type==='reload').length;"+UPDATE_SET,update_accepted),
    ("synthetic events cannot install an update",
     UPDATE_BUTTON+".click();"+UPDATE_BUTTON+".dispatchEvent(new MouseEvent('click',{bubbles:true,cancelable:true}));",update_ready),
    ("repeated native readiness refreshes the existing button",UPDATE_SET,update_accepted),
    ("header remount preserves the single ready reload button beside the version", """
     const header=document.querySelector('header.desk-toolbar');
     const rebuilt=header.cloneNode(true);
     rebuilt.querySelectorAll('[data-overexile-version-controls],[data-overexile-update-ready],[data-overexile-mode-switch]').forEach(e=>e.remove());
     header.replaceWith(rebuilt);
    """,update_ready),
    ("a real click on Reload posts only the ready install capability", "@reload-click",update_clicked),
    ("collapse hides the ready indicator and leaves only the restore crop","window.__overexile.setMode('collapsed')",update_collapsed),
    ("hidden update cannot be activated by synthetic events",UPDATE_BUTTON+"?.click()",update_collapsed),
    ("restoring shows the same ready update","window.__overexile.setMode('game')",lambda s:update_ready(s,[UPDATE_REQUEST])),
    ("full planner remains opaque, with its usual controls and ready indicator","window.__overexile.setMode('planner')",lambda s:(toolbar_planning(s),update_ready(s,[UPDATE_REQUEST]))),
    ("the compact revision strip keeps its own clickable area beside the ready reload", """
     const banner=document.createElement('button');banner.dataset.testid='ptr-active-banner';
     banner.style.cssText='width:100%;height:24px';banner.textContent='Revision';
     document.querySelector('.desk-shell').before(banner)""",lambda s:ready_location(s,"collapsed-strip")),
    ("Workstation keeps the ready reload in the version group", """
     document.querySelector('[data-testid=ptr-active-banner]').remove();
     document.querySelector('.desk-shell').dataset.ws='true';const dock=document.createElement('div');
     dock.dataset.testid='ws-dock';dock.innerHTML='<button role=tab data-testid=ws-tab-tree>Tree</button>';
     document.querySelector('main.desk-work').append(dock)""",lambda s:ready_location(s,"toolbar")),
    ("Nostalgia keeps the ready reload beside its version within the character controls", """
     document.querySelector('[data-testid=ws-dock]').remove();delete document.querySelector('.desk-shell').dataset.ws;
     document.querySelector('.desk-shell').hidden=true;const shell=document.createElement('div');shell.id='ready-nostalgia';
     shell.innerHTML='<div data-testid=pob-top-band><div data-testid=pob-character-controls><button data-testid=pob-options>Options</button></div></div><button data-testid=pob-mode-tree>Tree</button><main data-testid=pob-viewport style="height:400px">Tree</main>';
     document.body.prepend(shell)""",lambda s:ready_location(s,"nostalgia")),
    ("a mobile header with only Build actions retains the version and ready reload", """
     document.querySelector('#ready-nostalgia').remove();const header=document.createElement('header');
     header.id='ready-onebar';header.className='se-onebar';header.style.cssText='height:44px';
     header.innerHTML='<div class=se-onebar-row><button data-testid=header-more-button>Build actions</button></div>';
     document.body.prepend(header)""",lambda s:ready_location(s,"toolbar")),
    ("measure the narrow toolbar with the tree switch", """
     document.querySelector('#ready-onebar').remove();document.querySelector('.desk-shell').hidden=false;
     window.__overexile.setMode('game');window.__overexile.setUpdateReady(null,null);
     const header=document.querySelector('header.desk-toolbar');header.setAttribute('data-testid','desk-toolbar');
     header.querySelector('nav.desk-seg').style.flex='none';header.querySelector('.desk-tb-r').style.flex='none';
     // Pick a viewport that just fits the normal controls with this system's fonts.
     const wrapped=header.hasAttribute('data-overexile-toolbar-wrap');
     header.removeAttribute('data-overexile-toolbar-wrap');
     header.style.width='max-content';
     window.layoutTest={updateWidth:Math.ceil(header.getBoundingClientRect().width)+1};
     header.style.removeProperty('width');
     if (wrapped) header.setAttribute('data-overexile-toolbar-wrap','true');
    """,measure_update_toolbar),
    ("toolbar fits the tree switch before an update is ready", "@update-width",lambda s:update_narrow(s,False),600),
    ("the ready reload button fits in the same narrow toolbar row", """
     const s=window.messages.filter(m=>m.type==='snapshot').at(-1);
     window.layoutTest={updateBaseInput:s.rects,updateBasePanels:s.panel_rects,
       updateBaseHeight:document.querySelector('header.desk-toolbar').getBoundingClientRect().height};
    """+UPDATE_SET,lambda s:update_narrow(s,True),800),
    ("a wider toolbar shows the update caption beside the arrow again", "@update-wide",update_wide),
    ("returning to the constrained toolbar restores its compact update mark",
     "@update-width",lambda s:update_narrow(s,True),800),
    ("native clear removes the update and old extended crop in the same call",UPDATE_CLEAR+"""
     const s=window.messages.filter(m=>m.type==='snapshot').at(-1);
     window.layoutTest.immediateClear=!document.querySelector('[data-overexile-update-ready]')&&
       JSON.stringify(s.rects)===JSON.stringify(window.layoutTest.updateBaseInput)&&
       JSON.stringify(s.panel_rects)===JSON.stringify(window.layoutTest.updateBasePanels);
    """,update_cleared),
    ("clearing the offer restores the ordinary native reload action",
     "@reload-click",lambda s:(update_absent(s,[UPDATE_REQUEST]),expect_reload(s,s["reload"]["baseline"]+1))),
    ("a newly staged offer replaces the version and capability on the same button",
     """window.reloadBeforeOffer=window.messages.filter(m=>m.type==='reload').length;
     const reload=document.querySelector('[data-overexile-reload]');
     window.__overexile.setUpdateReady('0.2.0','b'.repeat(64));window.__overexile.setUpdateReady('0.3.1','c'.repeat(64));reload.focus()""",
     lambda s:update_ready(s,[UPDATE_REQUEST],"0.3.1")),
    ("keyboard activation of Reload installs only the current offer", "@button-enter",
     lambda s:update_ready(s,[UPDATE_REQUEST,REPLACEMENT_REQUEST],"0.3.1")),
    ("clearing a replacement offer restores the ordinary reload button",UPDATE_CLEAR+"""
     const header=document.querySelector('header.desk-toolbar');
     header.querySelector('nav.desk-seg').style.removeProperty('flex');
     header.querySelector('.desk-tb-r').style.removeProperty('flex');""",
     lambda s:(update_absent(s,[UPDATE_REQUEST,REPLACEMENT_REQUEST]),reload_location(s))),
]

NODE_QUERY = "document.querySelector('#fixture-node-query')"
SEARCH_SNAPSHOT = "window.messages.filter(m=>m.type==='snapshot').at(-1)"
SEARCH_MARKER = "{x:550,y:300,r:15,color:'#ff6767',kind:'search'}"
SEARCH_PROJECTION = "{nodes:["+SEARCH_MARKER+"],paths:[]}"
SEARCH_API = "window.__overexile"
SEARCH_RING = "window.actionResult="+SEARCH_API+".setProjection("+SEARCH_PROJECTION+","+SEARCH_SNAPSHOT+".revision,1)"

def node_query(state, query, matches=(), linked=True):
    assert state["s"]["search_query"]==query,state
    assert state["s"]["search_ids"]==list(matches),state
    if linked:
        assert state["s"]["build"] is not None,state
        assert state["s"]["build"].get("search_query","")==query,state
        assert state["s"]["build"]["search_ids"]==list(matches),state
    else:
        assert state["s"]["build"] is None,state

def linked_node_query(state):
    game(state)
    node_query(state,"life",[7,42,4294967295])

def coral_ring(state):
    r,g,b,a=state["searchRingPixel"]
    assert r>=250 and 100<=g<=106 and 100<=b<=106 and a>=200,state
    assert state["searchRingOutside"][3]==0 and state["outsidePixel"][3]==0,state

def hollow_search_ring(state):
    coral_ring(state)
    assert state["markerPixel"][3]==0,state
    assert state["pathPixel"][3]==0,state

def linked_search_ring(state):
    linked_node_query(state)
    assert state["actionResult"] is True,state
    hollow_search_ring(state)

def comparison_search_ring(state):
    linked_node_query(state)
    assert state["actionResult"] is True,state
    coral_ring(state)
    r,g,b,a=state["markerPixel"]
    assert r<=2 and g>=220 and b>=250 and a>0,state

def custom_highlight_pixels(state):
    assert state["actionResult"] is True,state
    pixels=state["edgeClipPixels"]
    for pixel,expected in zip(pixels,[(34,68,204),(34,136,68),(170,51,136),(221,221,0)]):
        assert pixel[3]>55 and all(abs(a-b)<=3 for a,b in zip(pixel,expected)),(pixel,expected)
    assert pixels[4][3]==0,pixels

def node_search_cleared(state,linked=True):
    node_query(state,"",linked=linked)
    assert state["searchRingPixel"][3]==0,state
    assert state["s"]["revision"]!=state["oldRevision"] and state["actionResult"] is False,state

def only_node_search(state, result=True):
    game(state)
    node_query(state,"damage",linked=False)
    assert state["actionResult"] is result,state
    hollow_search_ring(state)

def bounded_node_search(state):
    node_query(state,"é"*128,range(1,6001),linked=False)

node_search_checks=[
    ("the active node search exports trimmed query and unique valid semantic match IDs alongside the linked build", """
     window.__overexile.setMode('game');
     const input=document.createElement('input');
     input.id='fixture-node-query';input.placeholder='Search nodes...';input.setAttribute('aria-label','Search passive tree nodes');
     input.style.width='120px';input.value='  life  ';
     document.querySelector('[data-tree-hud-tools-col] > div').append(input);
     const results=document.createElement('div');results.id='fixture-node-results';results.hidden=true;
     for(const id of ['42','7','42','0','4294967296','invalid']){
       const node=document.createElement('span');node.setAttribute('data-node-id',id);
       node.setAttribute('data-search-match','true');results.append(node);
     }
     const maximum=document.createElement('span');maximum.setAttribute('data-passive-id','4294967295');maximum.setAttribute('data-search-match','true');results.append(maximum);
     document.querySelector('#tabpanel-tree').append(results);
    """,linked_node_query),
    ("search overlays are hollow coral rings even when a matching site bitmap is available; search paths are ignored", """
     const api=window.__overexile,f=api.captureTree(640);
     window.actionResult=!!f&&api.setProjection({frame_id:f.frame_id,matrix:[1,0,0,1,0,0],source_rect:f.rect,
       nodes:[{x:550,y:300,r:15,color:'#ff6767',kind:'search'}],
       paths:[{points:[[580,300],[620,300]],width:6,color:'#ff6767',kind:'search'}]},f.revision,1);
    """,linked_search_ring),
    ("a search ring and ordinary comparison mark coexist without filling the search extent", """
     const api=window.__overexile,s=window.messages.filter(m=>m.type==='snapshot').at(-1);
     window.actionResult=api.setProjection({nodes:[{x:550,y:300,r:8,kind:'missing',color:'#00e5ff'},
       {x:550,y:300,r:15,kind:'search',color:'#ff6767'}],paths:[]},s.revision,2);
    """,comparison_search_ring),
    ("portable comparison fills and hollow search ring use all four chosen colors", """
     const s=window.messages.filter(m=>m.type==='snapshot').at(-1);
     window.edgeClipPoints=[[450,300],[500,300],[550,300],[613,300],[600,300]];
     window.actionResult=window.__overexile.setProjection({nodes:[
       {x:450,y:300,r:8,kind:'missing',color:'#2244cc'},
       {x:500,y:300,r:8,kind:'incorrect',color:'#228844'},
       {x:550,y:300,r:8,kind:'completed',color:'#aa3388'},
       {x:600,y:300,r:15,kind:'search',color:'#dddd00'}],paths:[]},s.revision,3);
    """,custom_highlight_pixels),
    ("clearing node search discards retained semantic IDs and rejects late old-revision rings",
     "window.oldRevision="+SEARCH_SNAPSHOT+".revision;"+NODE_QUERY+".value='';window.actionResult="+SEARCH_API+".setProjection("+SEARCH_PROJECTION+",window.oldRevision,3)",node_search_cleared),
    ("a draft without a linked build still exports its real node-search query",
     "window.beforeSearchDraft=localStorage.getItem('solved_exile_poe2_active_build');"+
     "localStorage.removeItem('solved_exile_poe2_active_build');document.querySelector('#fixture-node-results').replaceChildren();"+NODE_QUERY+".value='damage'",
     lambda s:node_query(s,"damage",linked=False)),
    ("search-only projection can paint on an unlinked game tree without a site capture",SEARCH_RING,only_node_search),
    ("search-only state cannot paint ordinary allocation-comparison projections",
     "window.actionResult="+SEARCH_API+".setProjection({nodes:[{x:550,y:300,r:10,kind:'missing',color:'#00e5ff'}],paths:[]},"+SEARCH_SNAPSHOT+".revision,2)",
     lambda s:only_node_search(s,False)),
    ("portable marker normalization preserves search ring kind without a linked build",
     "window.actionResult="+SEARCH_API+".setMarkers(["+SEARCH_MARKER+"],"+SEARCH_SNAPSHOT+".revision)",only_node_search),
    ("unlinked search-only state cannot use the legacy painter for ordinary allocation marks",
     "window.actionResult="+SEARCH_API+".setMarkers([{x:550,y:300,r:10,color:'#00e5ff'}],"+SEARCH_SNAPSHOT+".revision)",lambda s:only_node_search(s,False)),
    ("node-search IPC bounds UTF-8 query bytes and semantic match IDs independently of build size", """
     const results=document.querySelector('#fixture-node-results'),fragment=document.createDocumentFragment();
     for(let id=1;id<=6003;id++) {const e=document.createElement('span');e.setAttribute('data-node-id',String(id));e.setAttribute('data-search-match','true');fragment.append(e);}
     results.replaceChildren(fragment);
    """+NODE_QUERY+".value='  '+'é'.repeat(200)+'  '",bounded_node_search),
    ("explicit clear exports empty query and IDs even with stale retained semantic match attributes",
     "window.oldRevision="+SEARCH_SNAPSHOT+".revision;"+NODE_QUERY+".value=' ';window.actionResult="+SEARCH_API+".setProjection("+SEARCH_PROJECTION+",window.oldRevision,4)",
     lambda s:node_search_cleared(s,False)),
    ("full planner keeps its real search and suppresses native rings",
     "document.querySelector('#fixture-node-results').replaceChildren();"+NODE_QUERY+".value='life';"+SEARCH_API+".setMode('planner');"+SEARCH_RING,
     lambda s:assert_full_node_search(s)),
    ("collapsed overlay sends explicit inactive search state and no game projection",
     SEARCH_API+".setMode('collapsed')",lambda s:(assert_layout_collapsed(s),node_query(s,"",linked=False))),
    ("restored transparent tree publishes the retained search query",
     SEARCH_API+".setMode('game')",lambda s:(game(s),node_query(s,"life",linked=False))),
    ("closing the search fixture restores the linked guide for subsequent panels", """
     document.querySelector('#fixture-node-query').remove();
     document.querySelector('#fixture-node-results').remove();
     localStorage.setItem('solved_exile_poe2_active_build',window.beforeSearchDraft);
     delete window.beforeSearchDraft;
    """,lambda s:node_query(s,"")),
]

def assert_full_node_search(state):
    planner(state)
    node_query(state,"life",linked=False)
    assert state["actionResult"] is False and state["searchRingPixel"][3]==0,state

IMPORT_TOGGLE='button[data-testid="import-paste-toggle"]'
IMPORT_BUTTON="document.querySelector("+json.dumps(IMPORT_TOGGLE)+")"
PRIVATE_PASTE_TEXT="SEB1:OVEREXILE-private-paste-fixture"
IMPORT_FIXTURE=r"""
 const modal=document.createElement('div');modal.setAttribute('data-testid','observatory');
 modal.setAttribute('role','dialog');modal.setAttribute('aria-modal','true');
 modal.style.cssText='position:fixed;left:220px;top:120px;width:500px;height:300px;background:#283747;z-index:50;padding:12px';
 const toggle=document.createElement('button');toggle.type='button';toggle.setAttribute('data-testid','import-paste-toggle');toggle.textContent='Paste a build';
 const fieldHost=document.createElement('div');fieldHost.style.cssText='height:100px;margin-top:12px';
 const other=document.createElement('input');other.id='fixture-import-other';other.setAttribute('aria-label','Another import control');
 modal.append(toggle,fieldHost,other);document.body.append(modal);
 const t=window.importFixture={open:false,serial:0,mountDelay:60,pastes:[],inputs:[],lastClick:null};
 toggle.addEventListener('click',event=>{
   t.lastClick=event.isTrusted;t.open=!t.open;const serial=++t.serial;
   if(!t.open){fieldHost.replaceChildren();return;}
   // Deliberately mount asynchronously, without autofocus, like a
   // disclosure whose real textarea is installed after its click.
   setTimeout(()=>{
     if(!t.open||serial!==t.serial||!modal.isConnected)return;
     const area=document.createElement('textarea');area.setAttribute('data-testid','build-import-textarea');
     area.setAttribute('aria-label','PoB import code');area.placeholder='A link, a code, XML or a .build file.';
     area.addEventListener('paste',e=>t.pastes.push({trusted:e.isTrusted,match:e.clipboardData?.getData('text/plain')==='SEB1:OVEREXILE-private-paste-fixture'}));
     area.addEventListener('input',e=>t.inputs.push({trusted:e.isTrusted,match:area.value==='SEB1:OVEREXILE-private-paste-fixture'}));
     fieldHost.append(area);
   },t.mountDelay);
 });
"""

def import_disclosed(state,trusted,focused):
    planner(state)
    f=state["importFocus"]
    assert f["exists"] and f["focused"] is focused,state
    assert f["evidence"]["lastClick"] is trusted,state

def import_paste_success(state):
    import_disclosed(state,True,True)
    f=state["importFocus"]
    assert f["value"]==PRIVATE_PASTE_TEXT,state
    assert f["evidence"]["pastes"]==[{"trusted":True,"match":True}],state
    assert f["evidence"]["inputs"]==[{"trusted":True,"match":True}],state

def import_closed(state):
    planner(state)
    assert not state["importFocus"]["exists"] and not state["importFocus"]["focused"],state

def import_other_focus(state):
    import_disclosed(state,True,False)
    assert state["importFocus"]["otherFocused"],state

paste_checks=[
    ("an import disclosure begins with its real textarea closed",IMPORT_FIXTURE,import_closed),
    ("a synthetic disclosure click cannot steal keyboard focus",IMPORT_BUTTON+".click()",lambda s:import_disclosed(s,False,False)),
    ("close the synthetic disclosure",IMPORT_BUTTON+".click()",import_closed),
    ("a trusted Paste a build click focuses the asynchronously mounted real import textarea","@import-toggle-click",lambda s:import_disclosed(s,True,True)),
    ("Ctrl+V immediately reaches the real import field using the private clipboard","@import-paste-key",import_paste_success),
    ("closing the disclosure does not refocus a removed textarea","@import-toggle-click",import_closed),
    ("delay opening to exercise cancellation by a later real input action","window.importFixture.mountDelay=300",import_closed),
    ("a real click on another control cancels pending import autofocus","@import-open-then-other",import_other_focus,600),
]

# A tab-local source-backed calculation is not necessarily a saved-library
# selection. Verify the actual bridge reads all three live UI counters in
# Game mode, rather than relying only on a matching model/display token.
SOURCE_PLAN_SETUP = r"""
 const prefix='solved_exile_poe2_',keys=['active_build','builds_v1','model_v1','display_v1'].map(k=>prefix+k);
 const title=document.querySelector('header.desk-toolbar .desk-tb-name');
 window.sourcePlanBefore={title:title.textContent,unnamed:title.hasAttribute('data-unnamed'),entries:[localStorage,sessionStorage].map(s=>keys.map(k=>[k,s.getItem(k)]))};
 for(const s of [localStorage,sessionStorage]){
   s.removeItem(prefix+'active_build');s.removeItem(prefix+'builds_v1');
 }
 sessionStorage.setItem(prefix+'model_v1',JSON.stringify({v:1,game:'poe2',token:'source-model',item_view:'source-items',savedSource:'code:external-fixture',saved:true,savedClean:false}));
 sessionStorage.setItem(prefix+'display_v1',JSON.stringify({v:1,token:'source-model',item_view:'source-items',shown:{view:{reply:'view',game:2,ascend:0,tree_version:5,points_used:3,level:69,main_group:6,nodes:[11,19,42],node_modes:[]}}}));
 title.textContent='Current external plan';
 const field=(id,text,host)=>{
   const el=document.createElement('span');el.setAttribute('data-testid',id);el.setAttribute('data-source-plan-fixture','');
   el.textContent=text;document.querySelector(host).append(el);return el;
 };
 field('tree-points-allocated','3','[data-testid=tree-hud-topleft]');
 const level=field('character-readout-name','Lv 69 Fixture','header.desk-toolbar');level.style.position='absolute';level.style.left='15px';level.style.bottom='0';
 field('sidebar-selected-skill-select','Fixture skill','#desk-side-pane').setAttribute('data-value','5:0:Fixture');
 window.__overexile.setMode('game');
"""

def source_plan_selected(state):
    game(state)
    assert state["s"]["build"] == {"game":"poe2","id":"overexile-current-draft","name":"Current external plan",
        "tree_version":5,"nodes":[11,19,42],"weapon_sets":[],"search_ids":[],"selected_ids":[]},state

def cloud_plan_selected(state):
    saved_source_plan_selected(state,"b_cloud")

def saved_source_plan_selected(state,build_id,name="Current external plan"):
    game(state)
    assert state["s"]["build"] == {"game":"poe2","id":build_id,"name":name,
        "tree_version":5,"nodes":[11,19,42],"weapon_sets":[],"search_ids":[],"selected_ids":[]},state

def source_plan_unverified(state):
    game(state)
    assert state["s"]["build"] is None,state

def gemcutting_cloud_plan(state, expected):
    assert state["s"]["mode"] == "guide", state["s"]["mode"]
    assert state["s"]["game_panel"] == "inventory", state["s"]["game_panel"]
    build = state["s"]["build"]
    if expected:
        assert build and build["id"] == "b_cloud" and build["nodes"] == [11,19,42], build
    else:
        assert build is None, build

def compressed_calculation(value):
    data = zlib.compress(json.dumps(value).encode())
    return "z1:" + base64.urlsafe_b64encode(data).decode().rstrip("=")


# Use a new calculation, so the test cannot pass by retaining the previous build.
compressed_model = {"v":1, "game":"poe2", "token":"telos:fixture", "savedSource":"code:external-fixture"}
compressed_display = {"v":1, "token":"telos:fixture", "engine":"poe2|poe2|test",
                      "shown":{"outputs":{}, "view":{"game":2, "tree_version":100, "ascend":0,
                        "level":69, "points_used":3, "main_group":6, "nodes":[16395], "node_modes":[]}}}


def compressed_plan_selected(state):
    game(state)
    build = state["s"]["build"]
    assert build and build["id"] == "b_cloud" and build["tree_version"] == 100 and build["nodes"] == [16395], build


source_selection_checks = [
    ("a visible current source-backed tab calculation exports its nodes without a saved library selection",SOURCE_PLAN_SETUP,source_plan_selected),
    ("a source-backed calculation cannot survive a changed live point counter",
     "document.querySelector('[data-testid=tree-points-allocated]').textContent='4'",source_plan_unverified),
    ("saving a current cloud plan without a local library code retains its guide", """
     document.querySelector('[data-testid=tree-points-allocated]').textContent='3';
     const key='solved_exile_poe2_model_v1',model=JSON.parse(sessionStorage.getItem(key));
     model.saved=true;model.savedClean=true;sessionStorage.setItem(key,JSON.stringify(model));
     sessionStorage.setItem('solved_exile_poe2_active_build',JSON.stringify({id:'b_cloud',name:'Current external plan',scope:'cloud',sourceValue:'code:external-fixture',cloudUpdatedAt:5,autoNamed:true}));
    """,cloud_plan_selected),
    ("the named cloud save can still display its current auto-generated title", """
     const title=document.querySelector('header.desk-toolbar .desk-tb-name');
     title.textContent='Generated current skill title';title.setAttribute('data-unnamed','');
     const save=document.createElement('button');save.setAttribute('data-source-plan-fixture','');
     save.setAttribute('data-testid','desk-save');save.setAttribute('data-tone','quiet');
     save.setAttribute('aria-disabled','true');save.textContent='Saved';
     document.querySelector('header.desk-toolbar .desk-tb-l').append(save);
    """,lambda s:saved_source_plan_selected(s,"b_cloud","Generated current skill title")),
    ("the Items guide beside Gemcutting keeps the cloud build while the tree HUD and Saved button are hidden", """
     const key='solved_exile_poe2_display_v1',display=JSON.parse(sessionStorage.getItem(key));
     Object.assign(display.shown.view,{active_spec:0,specs:2});sessionStorage.setItem(key,JSON.stringify(display));
     const select=document.createElement('select');select.dataset.testid='tree-spec-select';
     select.setAttribute('data-source-plan-fixture','');
     select.innerHTML='<option value="1">Act 1</option><option value="2">Act 2</option><option value="manage">Manage trees</option>';
     document.querySelector('[data-testid=tree-hud-topleft]').append(select);
     window.__overexile.setGamePanel({kind:'inventory',anchor:[.72,.836],edge:.19,gemcutting_space:[0,.19]});
    """,lambda s:gemcutting_cloud_plan(s,True)),
    ("a parked tree for a different spec cannot supply the current build's points",
     "document.querySelector('[data-testid=tree-spec-select]').value='2'",lambda s:gemcutting_cloud_plan(s,False)),
    ("return from Gemcutting to the verified cloud tree", """
     document.querySelector('[data-testid=tree-spec-select]').value='1';
     window.__overexile.setGamePanel(null);
    """,lambda s:saved_source_plan_selected(s,"b_cloud","Generated current skill title")),
    ("a new unnamed draft with matching counters must not inherit an older generated title's guide", """
     const save=document.querySelector('[data-testid=desk-save]');
     save.setAttribute('data-tone','live');save.setAttribute('aria-disabled','false');save.textContent='Save';
    """,source_plan_unverified),
    ("a different explicitly named clean title must suppress the old guide",
     """
     const save=document.querySelector('[data-testid=desk-save]');
     save.setAttribute('data-tone','quiet');save.setAttribute('aria-disabled','true');save.textContent='Saved';
     document.querySelector('header.desk-toolbar .desk-tb-name').removeAttribute('data-unnamed');
     """,source_plan_unverified),
    ("matching counters do not authorize a different active build's source", """
     document.querySelector('header.desk-toolbar .desk-tb-name').textContent='Current external plan';
     sessionStorage.setItem('solved_exile_poe2_active_build',JSON.stringify({id:'b_other',name:'Current external plan',scope:'cloud',sourceValue:'code:other',cloudUpdatedAt:6,autoNamed:true}));
    """,source_plan_unverified),
    ("removing the unrelated active selection restores the independently verified plan",
     "sessionStorage.removeItem('solved_exile_poe2_active_build')",source_plan_selected),
    ("the first local save can publish its source before its library code", """
     const prefix='solved_exile_poe2_',model=JSON.parse(sessionStorage.getItem(prefix+'model_v1'));
     model.savedSource='code:597ebbc0bf0afade';sessionStorage.setItem(prefix+'model_v1',JSON.stringify(model));
     localStorage.setItem(prefix+'builds_v1',JSON.stringify([{id:'b_local',name:'Current external plan',code:'SEB1:fixture-new'}]));
     sessionStorage.setItem(prefix+'active_build',JSON.stringify({id:'b_local',name:'Current external plan',scope:'local',sourceValue:model.savedSource}));
    """,lambda s:saved_source_plan_selected(s,"b_local")),
    ("the linked local guide survives its library moving out of localStorage", """
     const key='solved_exile_poe2_active_build',active=JSON.parse(sessionStorage.getItem(key));
     active.libraryCode='SEB1:fixture-new';sessionStorage.setItem(key,JSON.stringify(active));
     localStorage.removeItem('solved_exile_poe2_builds_v1');
    """,lambda s:saved_source_plan_selected(s,"b_local")),
    ("a local guide can retain a planner-loaded compressed PoB code", """
     const prefix='solved_exile_poe2_',model=JSON.parse(sessionStorage.getItem(prefix+'model_v1'));
     const active=JSON.parse(sessionStorage.getItem(prefix+'active_build'));
     active.libraryCode='eJyzCUgsyfBPcyrNzEnJzEu3swkpSk21swkuSE1WyMtPSS22VTI01DG01DExUtK3s9GHSOuj6QIAM40Wvw==';
     model.savedSource=active.sourceValue='code:9a421a146aefdf7a';
     sessionStorage.setItem(prefix+'active_build',JSON.stringify(active));sessionStorage.setItem(prefix+'model_v1',JSON.stringify(model));
    """,lambda s:saved_source_plan_selected(s,"b_local")),
    ("a cloud save with later edits can link its source-less saved baseline", """
     const prefix='solved_exile_poe2_',model=JSON.parse(sessionStorage.getItem(prefix+'model_v1'));
     delete model.savedSource;
     model.saved={token:'baseline-state',item_view:'baseline-items',inactive:'inactive-fixture',
       meta:{prefix:'fixture',meta:{labels:['Fixture'],specs:[{nodes:[11,19]}]}}};
     sessionStorage.setItem(prefix+'model_v1',JSON.stringify(model));
     sessionStorage.setItem(prefix+'active_build',JSON.stringify({id:'b_cloud',name:'Current external plan',scope:'cloud',sourceValue:'build:da7bd49ee4ad47f8283215ba'}));
    """,cloud_plan_selected),
    ("a local save racing later edits can retain the exact baseline before receiving its library code", """
     const prefix='solved_exile_poe2_',active=JSON.parse(sessionStorage.getItem(prefix+'active_build'));
     active.scope='local';active.id='b_local';
     localStorage.setItem(prefix+'builds_v1',JSON.stringify([{id:'b_local',name:active.name,code:'SEB1:new-export'}]));
     sessionStorage.setItem(prefix+'active_build',JSON.stringify(active));
    """,lambda s:saved_source_plan_selected(s,"b_local")),
    ("a different baseline cannot project the old calculation even with matching counters", """
     const key='solved_exile_poe2_model_v1',model=JSON.parse(sessionStorage.getItem(key));
     model.saved.token='wrong-baseline';sessionStorage.setItem(key,JSON.stringify(model));
    """,source_plan_unverified),
    ("compressed calculation records repopulate the native guide after a planner reload", """
     sessionStorage.setItem('solved_exile_poe2_active_build',JSON.stringify({id:'b_cloud',name:'Current external plan',scope:'cloud',sourceValue:'code:external-fixture'}));
     sessionStorage.setItem('solved_exile_poe2_model_v1','%s');
     sessionStorage.setItem('solved_exile_poe2_display_v1','%s');
     window.__overexile.refreshLayout();
    """ % (compressed_calculation(compressed_model), compressed_calculation(compressed_display)), compressed_plan_selected),
    ("compressed calculations still require matching versions",
     "sessionStorage.setItem('solved_exile_poe2_model_v1','%s');window.__overexile.refreshLayout()" %
     compressed_calculation(dict(compressed_model, token='telos:older')), source_plan_unverified),
    ("an oversized expanded calculation cannot authorize a guide",
     "sessionStorage.setItem('solved_exile_poe2_model_v1','%s');window.__overexile.refreshLayout()" %
     compressed_calculation(dict(compressed_model, pad='x' * (2 * 1024 * 1024))), source_plan_unverified),
    ("restore the synthetic linked-build fixture", """
     for(const [i,s] of [localStorage,sessionStorage].entries()){
       for(const [k,v] of window.sourcePlanBefore.entries[i]){
         if(v===null)s.removeItem(k);else s.setItem(k,v);
       }
     }
     document.querySelector('header.desk-toolbar .desk-tb-name').textContent=window.sourcePlanBefore.title;
     document.querySelector('header.desk-toolbar .desk-tb-name').toggleAttribute('data-unnamed',window.sourcePlanBefore.unnamed);
     document.querySelectorAll('[data-source-plan-fixture]').forEach(e=>e.remove());
    """,game),
]

def check_passive(text, target=None, active='Best of both', off=False):
    def check(state):
        game(state)
        card=state["passiveGuide"]
        assert text in card["text"],card
        assert state["s"].get("next_passive_target")==target,state["s"]
        assert not card["picker"],card
        assert card.get('off')==str(off).lower() and state["s"].get("passive_off_build",False)==off,card
        assert 'On build' in card['text'] and 'Off build' in card['text'],card
        x,y,w,h=card["scope"]
        assert w>0 and h>0 and covers(state["s"]["rects"],x+w/2,y+h/2),card
        assert [row[0] for row in card["priorities"]]==['DPS','Defenses','Best of both'],card
        for label,pressed,(x,y,w,h) in card["priorities"]:
            assert pressed==str(active==label).lower(),card
            assert w>0 and h>0 and covers(state["s"]["rects"],x+w/2,y+h/2),card
        if card["details"]:
            x,y,w,h=card["details"]
            assert covers(state["s"]["panel_rects"],x+w/2,y+h/2),card
            assert not covers(state["s"]["rects"],x+w/2,y+h/2),card
    return check

def passive_invalidated(state):
    assert state["actionResult"] is False
    assert not state["passiveGuide"]["button"] and "next_passive_target" not in state["s"]

author_loadout_checks=[
    ("opening a full guide keeps its saved stages and original selection", """
     const key='solved_exile_poe2_';
     const m=localStorage.getItem(key+'model_v1'),d=localStorage.getItem(key+'display_v1');
     window.loadoutOriginal=[m,d];
     const model=JSON.parse(m),display=JSON.parse(d);
     model.meta={meta:{specs:[[1,'Author — Maps'],[2,'Maps'],[3,'Author — Solo']]}};
     Object.assign(display.shown.view,{specs:3,spec_ids:[1,2,3],spec_tree_versions:[5,100,5],active_spec:1});
     localStorage.setItem(key+'model_v1',JSON.stringify(model));
     localStorage.setItem(key+'display_v1',JSON.stringify(display));
     const host=document.createElement('div');host.id='loadout-fixture';
     host.style.cssText='position:fixed;left:8px;top:60px';
     host.innerHTML='<select data-testid="tree-spec-select"><option value="1">Author — Maps — Monk</option>'+
       '<option value="2" selected>Maps — Monk</option><option value="3">Author — Solo — Monk</option>'+
       '<option value="manage" data-wheel-skip="">Manage trees…</option></select>';
     for (const menu of ['build-loadout-menu','skill-set-menu','item-set-menu','config-set-menu','loadout-manager']) {
       const el=document.createElement('div');el.dataset.testid=menu;
       for (const name of ['Author — Maps','Maps','Author — Solo','Manage']) {
         const row=document.createElement('div');row.className='se-setmenu-row';
         const btn=document.createElement('button');btn.textContent=name;
         btn.dataset.setMenuRow='true';btn.dataset.testid='build-loadout-option-exact:'+name;
         row.append(btn);el.append(row);
       }
       host.append(el);
     }
     const door=document.createElement('button');
     door.dataset.testid='build-loadout-name';door.dataset.hint='Loadout: Maps ([ / ])';door.textContent='Maps';
     host.append(door);
     window.originalLoadoutModel=window.__seModel;
     window.__seModel={loadouts:['Author — Maps','Maps','Author — Solo']};
     window.loadoutSteps=[];
     window.trackLoadoutStep=e=>{if(e.key==='[' || e.key===']')loadoutSteps.push(e.key)};
     document.addEventListener('keydown',trackLoadoutStep);
     document.body.append(host);door.focus();window.__overexile.refreshLayout();
    """,game),
    ("the previous shortcut stops before a hidden loadout", "@previous-loadout",game),
    ("the next shortcut still reaches an unmatched author stage", "@next-loadout",game),
    ("only outdated paired choices are hidden in regular menus", """
     document.removeEventListener('keydown',trackLoadoutStep);
     window.__seModel=window.originalLoadoutModel;
     if(loadoutSteps.join()!==']')throw Error('Unexpected loadout navigation: '+loadoutSteps);
     const host=document.getElementById('loadout-fixture'),select=host.querySelector('select');
     const visible=e=>getComputedStyle(e).display!=='none';
     if(select.value!=='2'||select.options.length!==4||Array.from(select.options).filter(visible).map(o=>o.value).join()!=='2,3,manage')
       throw Error('The passive tree choices are incorrect');
     if(!select.options[0].hasAttribute('data-wheel-skip'))throw Error('Wheel still selects an outdated tree');
     for (const menu of host.querySelectorAll(':scope > div')) {
       const labels=Array.from(menu.children).filter(visible).map(e=>e.textContent);
       const expected=menu.dataset.testid==='loadout-manager'?'Author — Maps,Maps,Author — Solo,Manage':'Maps,Author — Solo,Manage';
       if(labels.join()!==expected)throw Error(menu.dataset.testid+': '+labels);
     }
     const k='solved_exile_poe2_display_v1',d=JSON.parse(localStorage.getItem(k));
     d.shown.view.spec_tree_versions[0]=100;localStorage.setItem(k,JSON.stringify(d));
     window.__overexile.refreshLayout();
    """,game),
    ("current Author sets reappear without reopening the menu", """
     const host=document.getElementById('loadout-fixture');
     if([...host.querySelectorAll('option,.se-setmenu-row')].some(e=>getComputedStyle(e).display==='none'))
       throw Error('A current author row is still hidden');
     if([...host.querySelectorAll('option[data-wheel-skip]')].map(o=>o.value).join()!=='manage')
       throw Error('Incorrect wheel order after changing builds');
     host.remove();
     ['model_v1','display_v1'].forEach((key,i)=>localStorage.setItem('solved_exile_poe2_'+key,window.loadoutOriginal[i]));
     window.__overexile.refreshLayout();
    """,game),
]

def guidance_open(state):
    assert state['s'].get('guidance_open'),state['s']
    assert 'GuidanceHero' not in json.dumps(state['s']),state['s']

guidance_checks=[
    ("the right panel offers Guidance beside Notes", """
      window.__overexile.setGamePanel(null,0,1);
      const right=document.querySelector('.desk-insp'),header=document.createElement('div');
      header.id='fixture-right-tabs';
      right.style.cssText='display:flex;flex-direction:column;min-height:0;max-height:calc(100vh - 44px)';
      header.innerHTML='<div role="tablist"><button role="tab" data-testid="desk-rp-tab-inspector" aria-selected="true">Inspector</button><button role="tab" data-testid="desk-rp-tab-notes">Notes</button></div>';
      const body=document.createElement('div');body.className='desk-rp-body';body.textContent='Existing notes';
      right.append(header,body);
    """,game),
    ("Guidance opens beside Notes with a verified PoE2 character", """
      const tab=document.querySelector('[data-overexile-guidance-tab]');
      if(tab?.previousElementSibling?.dataset.testid!=='desk-rp-tab-notes')throw Error('Guidance not next to Notes');
      const displayKey='solved_exile_poe2_display_v1';
      window.savedGuidance={model:window.__seModel,last:localStorage.getItem('overexile:poe2:current:last'),
        display:localStorage.getItem(displayKey),profile:{...fixtureProfile}};
      const who={name:'GuidanceHero',account:'Fixture'};
      localStorage.setItem('overexile:poe2:current:last',JSON.stringify({name:who.name,identity:'guidance-hero',
        code:'private',accountKey:JSON.stringify([who.account,who.name]),fetched:Date.now(),base:{player:{},minion:{}},effects:[],
        passives:{tree_version:5,nodes:[11]}}));
      fixtureProfile.roster=async()=>({active:who,characters:[who]});
      fixtureProfile.unpack=async()=>'<fixture/>';
      const plan=target=>({game:2,build:{level:20,mainSocketGroup:1},trees:{active:1,
        specs:[{title:'Act 2',classInternalId:1,treeVersion:'0_5',nodes:target?[11,19]:[11]}]},
        items:{activeSet:6,sets:[{id:6,title:'Act 2',slots:[]}],list:[]},
        skills:{activeSet:7,sets:[{id:7,title:'Act 2',groups:[{enabled:true,
          gems:[{enabled:true,nameSpec:'Spark',skillId:'Spark',level:target?12:10}]}]}]}});
      // Seed the selected tree from the same guide the fixture exports. Other
      // tests change the selection and a mismatched tree must be rejected.
      const display=JSON.parse(savedGuidance.display);
      Object.assign(display.shown.view,{nodes:plan(true).trees.specs[0].nodes,node_modes:[]});
      localStorage.setItem(displayKey,JSON.stringify(display));
      fixtureProfile.modules=async()=>()=>({R:async function exportDoc(){return plan(true)}});
      window.upgradeRuns=0;
      fixtureProfile.engine=()=>({close(){},run(signal,task){
        window.upgradeRuns++;
        return task(async(op,data)=>{
          if(op==='exportDoc')return plan(false);
          if(op==='evalCandidates')return {ok:true,results:data.candidates.map(([e])=>({ok:true,
            outputs:{CombinedDPS:e.op==='gem_level'?110:100,TotalEHP:e.op==='alloc_node'?130:100}}))};
          const d=data?.doc || plan(false),nodes=d.trees.specs[0].nodes,level=d.skills.sets[0].groups[0].gems[0].level;
          return {ok:true,view:{level:20,nodes,groups:[{index:1,gems:[{skill_id:'Spark',level}]}]},
            main_skill:{group:1,name:'Spark'},outputs:{CombinedDPS:level*10,TotalEHP:nodes.length>1?130:100}};
        });
      }});
      window.__seModel={loaded:true,game:'poe2',rev:1,replyRev:1,docEpoch:1,token:'current'};
      window.__overexile.setCharacterGamePresent(true);
      tab.click();
     """,guidance_open),
    ("Guidance only requests guide edges and keeps player details local", """
      const player="""+SEARCH_SNAPSHOT+""".player_passives;
      if(!Number.isSafeInteger(player?.session)||player.tree_version!==5||player.nodes.join()!=='11'||
        Object.keys(player).sort().join()!=='nodes,session,tree_version')throw Error('Missing or excessive player data');
      window.__overexile.setPassiveGuide([],"""+SEARCH_SNAPSHOT+""".revision,[[19,'Ward',[11]]]);
    """,guidance_open,800),
    ("the highest positive upgrade leads and the whole panel takes input", """
      const panel=document.querySelector('#oe-guidance'),r=panel.getBoundingClientRect();
      const inside=rect=>rect.x<=r.left+3&&rect.x+rect.width>=r.right-3&&rect.y<=r.top+3&&rect.y+rect.height>=r.bottom-3;
      const snapshot="""+SEARCH_SNAPSHOT+""";
      if(!panel.querySelector('.oe-next')?.innerText.includes('Ward'))throw Error('Unexpected upgrade: '+panel.innerText);
      if(!snapshot.rects.some(inside)||!snapshot.panel_rects.some(inside))
        throw Error('Guidance panel '+JSON.stringify([r,snapshot.rects,snapshot.panel_rects]));
      window.beforePriority=upgradeRuns;
      if(!panel.closest('.desk-insp') || document.querySelector('.desk-rp-body').offsetHeight)throw Error('Sidebar overlap');
      panel.querySelector('[data-guidance-fullscreen]').click();
    """,guidance_open),
    ("full-screen Guidance keeps the ranked list and returns to the same tab", """
      const dlg=document.querySelector('[data-overexile-guidance-fullscreen][open]');
      if(!dlg?.querySelector('.oe-next')?.innerText.includes('Ward') || dlg.offsetWidth<innerWidth*.8 ||
          """+SEARCH_SNAPSHOT+""".mode!=='planner')throw Error('Full screen did not open');
      dlg.querySelector('[data-guidance-priority=dps]').click();
    """,guidance_open),
    ("return to the sidebar without another calculation", """
      const dlg=document.querySelector('[data-overexile-guidance-fullscreen][open]');
      if(!dlg.querySelector('.oe-next')?.innerText.includes('Spark'))throw Error('Fullscreen priority');
      dlg.querySelector('[data-guidance-close]').click();
    """,guidance_open),
    ("the sidebar owns the list again", """
      if(!document.querySelector('.desk-insp #oe-guidance') || document.querySelector('dialog[open]'))throw Error('No sidebar');
    """,guidance_open),
    ("priority changes reuse the scores and a dismissal hides only that step", """
      const row=document.querySelector('#oe-guidance .oe-next');
      if (!row?.innerText.includes('Spark')||!row.innerText.includes('+10% DPS')||beforePriority!==upgradeRuns)
        throw Error('Priority did not update');
      row.querySelector('.oe-upgrade-actions button:last-child').click();
    """,guidance_open),
    ("dismissed upgrades can be reviewed", """
      const panel=document.querySelector('#oe-guidance');
      if(panel.querySelector('.oe-next'))throw Error('Dismissed choice still shown');
      panel.querySelectorAll('.oe-guidance-heading')[1].querySelector('button').click();
    """,guidance_open),
    ("restore returns the upgrade to its original priority", """
      document.querySelector('#oe-guidance .oe-upgrade-actions button').click();
    """,guidance_open),
    ("an in-flight loadout switch clears recommendations immediately", """
      if (!document.querySelector('#oe-guidance .oe-next')?.innerText.includes('Spark'))throw Error('No restored gem');
      window.__seModel.pending=true;window.__overexile.refreshLayout();
      if (document.querySelector('#oe-guidance .oe-upgrade'))throw Error('Stale result');
    """,guidance_open),
    ("an open Guidance tab cannot start upgrade calculations behind a hidden overlay", """
      window.hiddenUpgradeCount=upgradeRuns;
      if(!window.__overexileReleaseCapture)Object.defineProperty(document,'hidden',{configurable:true,value:true});
      window.__overexile.setGamePanel(null,1,null);
      window.__seModel.pending=false;
      window.__seModel.rev=window.__seModel.replyRev=2;
      window.__overexile.refreshLayout();
    """,game,600),
    ("closing Guidance returns input to the game", """
      delete document.hidden;
      if(upgradeRuns!==hiddenUpgradeCount)throw Error('Hidden upgrade calculation');
      delete window.hiddenUpgradeCount;
      document.querySelector('[data-testid=desk-rp-tab-notes]').click();
      if (document.querySelector('#oe-guidance') || !document.querySelector('.desk-rp-body').offsetHeight)
        throw Error('Notes body not restored');
      document.getElementById('fixture-right-tabs').remove();document.querySelector('.desk-rp-body').remove();
      document.querySelector('.desk-insp').style.cssText='';
      window.__overexile.setCharacterGamePresent(false);
      window.__seModel=savedGuidance.model;
      localStorage.setItem('solved_exile_poe2_display_v1',savedGuidance.display);
      Object.assign(fixtureProfile,savedGuidance.profile);
      const key='overexile:poe2:current:last';
      if(savedGuidance.last)localStorage.setItem(key,savedGuidance.last);else localStorage.removeItem(key);
      localStorage.removeItem('overexile:guidance-priority');
    """,toolbar_closed),
]

passive_checks=[
    ("three visible priorities default to the best combined route", """
     const api=window.__overexile, s=window.messages.filter(m=>m.type==='snapshot').at(-1);
     const key='solved_exile_poe2_display_v1';
     window.originalAutoDisplay=localStorage.getItem(key);
     const display=JSON.parse(originalAutoDisplay);
     display.shown.view.nodes=[11,19,77];display.shown.view.node_modes=[];
     localStorage.setItem(key,JSON.stringify(display));
     window.originalAutoModel=window.__seModel;
     window.__seModel={loaded:true,rev:1,replyRev:1,docEpoch:5,game:'poe2',token:'fixture'};
     window.originalAutoApi={modules:fixtureProfile.modules,engine:fixtureProfile.engine};
     fixtureProfile.modules=async()=>()=>({R:async function exportDoc(){
       return {game:2,trees:{active:1,specs:[{nodes:[11,19,77]}]}};
     }});
     window.passiveCalculations=0;
     window.passiveGate=new Promise(resolve=>window.finishPassiveComparison=resolve);
     fixtureProfile.engine=()=>({close(){},async run(signal,fn){
       window.passiveCalculations++;
       window.heldRouteSignals?.push(signal);
       await window.passiveGate;
       signal.throwIfAborted();
       return fn(async (op,data)=>op==='loadDoc'?{ok:true,view:{nodes:data.doc.trees.specs[0].nodes}}:
         {ok:true,base:{dps:100,ehp:100},path_results:data.req.nodes.map(node=>({
           node,dps:({11:110,19:100,77:107,90:125})[node],ehp:({11:100,19:112,77:107,90:100})[node]}))});
     }});
     window.sendPassiveGuide=()=>{
       const rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
       if (!api.setPassiveGuide([{id:11,name:'Offence',set:0},{id:19,name:'Defence',set:0},{id:77,name:'Flow State',set:1}],rev) ||
           !api.setPassiveCandidates({unspent:[11,19,77],routes:[{id:11,path:[11]},{id:19,path:[19]},{id:77,path:[77]}]},rev))
         throw Error('Fresh guide rejected');
     };
     api.setGamePanel(null,0,1);
     sendPassiveGuide();
    """,check_passive("Comparing routes"),550),
    ("clicks, a pending reply and a new camera opening keep the same comparison", """
     if(window.passiveCalculations!==1)throw Error('Expected a running comparison');
     const api=window.__overexile;
     window.__seModel.pending=true;
     document.querySelector('[data-passive-priority=dps]').click();
     window.__seModel.pending=false;
     window.__seModel.rev=window.__seModel.replyRev=2;
     document.querySelector('[data-passive-priority=both]').click();
     api.setGamePanel(null,0,null);
     api.setGamePanel(null,0,1);
     sendPassiveGuide();
     window.finishPassiveComparison();
    """,check_passive("+7% DPS · +7% EHP",77),700),
    ("closing the tree drops the marker until the new opening confirms its routes", """
     const api=window.__overexile;
     api.setGamePanel(null,1,null);
     api.setGamePanel(null,1,2);
    """,check_passive("Aligning visible tree")),
    ("the same routes restore the best node without waiting for the calculator",
     "sendPassiveGuide()",check_passive("+7% DPS · +7% EHP",77),150),
    ("temporarily losing the guide hides the previous result", """
     const api=window.__overexile;
     api.setGamePanel(null,2,null);
     const rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     api.setPassiveGuide(null,rev);
     window.actionResult=api.setPassiveRoute(77,null,rev);
    """,passive_invalidated),
    ("reopening a verified guide reuses its completed calculation", """
     window.__overexile.setGamePanel(null,2,3);
     sendPassiveGuide();
    """,check_passive("+7% DPS · +7% EHP",77),150),
    ("the DPS priority immediately changes the automatic target",
     """if(window.passiveCalculations!==1)throw Error('Reopening recalculated the tree');
        document.querySelector('[data-passive-priority=dps]').click();""",check_passive("+10% DPS",11,"DPS")),
    ("the Defenses priority switches to effective health",
     "document.querySelector('[data-passive-priority=defence]').click();",check_passive("+12% EHP",19,"Defenses")),
    ("a planner revision alone leaves the chosen result in place", """
     if(localStorage.getItem('overexile:passive-priority')!=='defence')throw Error('Priority was not saved');
     window.__seModel.rev=window.__seModel.replyRev=3;
    """,check_passive("+12% EHP",19,"Defenses"),650),
    ("Best of both returns to the balanced suggestion and its weapon set",
     "document.querySelector('[data-passive-priority=both]').click()",check_passive("Flow State · I",77)),
    ("guidance reports the next passive and estimated point cost in a click-through area",
     "window.__overexile.setPassiveRoute(77,{remaining:7,estimated:true,next:'Attack Damage'},"+SEARCH_SNAPSHOT+".revision)",
     check_passive("Up to 7 points",77)),
    ("numbered guidance is hollow and renders without a search",
     """const rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
        const api=window.__overexile;
        api.setPassiveRoute(77,{remaining:1,estimated:false,next:'Flow State'},rev);
        api.setProjection({nodes:[{kind:'next',x:550,y:300,r:20,step:1,color:'#ffd36c'}]},rev,810);
        const ctx=document.querySelector('[data-overexile-markers]').getContext('2d');
        const alpha=(x,y)=>ctx.getImageData(x*devicePixelRatio,y*devicePixelRatio,1,1).data[3];
        if(alpha(550,300)>0 || alpha(569,300)<150 || alpha(555,280)<150)throw Error('Bad route markers');
     """,check_passive("1 point left",77)),
    ("unconnected stages offer a recovery hint",
     "window.__overexile.setPassiveRoute(77,null,"+SEARCH_SNAPSHOT+".revision)",check_passive("Pan to",77)),
    ("a spent target is marked as allocated",
     "window.__overexile.setPassiveRoute(77,{remaining:0,estimated:false,next:null},"+SEARCH_SNAPSHOT+".revision)",check_passive("Allocated",77)),
    ("pause removes the route and keeps the priorities available",
     "document.querySelector('[data-passive-clear]').click()",check_passive("Guidance paused",None,None)),
    ("resuming on the same build reuses the completed calculation",
     "document.querySelector('[data-passive-priority=both]').click()",check_passive("Aligning visible tree",77),150),
    ("switching off build drops the previous route and rejects late guide results", """
     const api=window.__overexile, rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     document.querySelector('[data-passive-scope]').click();
     const now=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     if(api.setPassiveRoute(77,null,rev)||api.setPassiveCandidates({unspent:[11],routes:[{id:11,path:[11]}]},now))
       throw Error("Stale guide results");
     if(localStorage.getItem('overexile:passive-off-build')!=='true')throw Error("Switch not saved");
    """,check_passive('Comparing routes',off=True)),
    ("off-build routes can use shared travel to reach an outside notable", """
     const api=window.__overexile,rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     const nearby={unspent:[11,19,77],allocated:[81],routes:[{id:90,name:'Outside',path:[11,90]}]};
     if(api.setPassiveCandidates({...nearby,routes:[{id:77,name:'Inside',path:[77]}]},rev,true) ||
        api.setPassiveCandidates({...nearby,routes:[{id:90,name:'Bad',path:[81,90]}]},rev,true))
       throw Error('Invalid detour');
     api.setPassiveCandidates(nearby,rev,true);
    """,check_passive('Outside',90,off=True),700),
    ("a priority without a measured off-build gain clears the previous target",
     "document.querySelector('[data-passive-priority=defence]').click()",
     check_passive('No measured upgrade for this priority.',None,'Defenses',True)),
    ("the chosen priority still works off build",
     "document.querySelector('[data-passive-priority=dps]').click()",check_passive('+25% DPS',90,'DPS',True)),
    ("reopening off build restores its own recommendation and priority", """
     const api=window.__overexile;
     api.setGamePanel(null,3,null);
     api.setGamePanel(null,3,4);
     const rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     api.setPassiveCandidates({unspent:[11,19,77],allocated:[81],routes:[{id:90,name:'Outside',path:[11,90]}]},rev,true);
    """,check_passive('+25% DPS',90,'DPS',True),150),
    ("a completed guide can switch back without showing a stale detour", """
      const api=window.__overexile;
      document.querySelector('[data-passive-scope]').click();
      const rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
      api.setPassiveCandidates({unspent:[11,19,77],routes:[{id:11,path:[11]},{id:19,path:[19]},{id:77,path:[77]}]},rev,false);
    """,check_passive('+10% DPS',11,'DPS'),150),
    ("a point spent between openings replaces the old target", """
     if(window.passiveCalculations!==2)throw Error('Unexpected route recalculation');
     const api=window.__overexile;
     api.setGamePanel(null,4,null);
     api.setGamePanel(null,4,5);
     const rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     api.setPassiveCandidates({unspent:[19,77],routes:[{id:19,path:[19]},{id:77,path:[77]}]},rev);
    """,check_passive('+7% DPS',77,'DPS'),700),
    ("a refund starts a parallel comparison while the game tree is visible", """
     if(window.passiveCalculations!==3)throw Error('Spent point should cause one new calculation');
     window.heldRouteSignals=[];
     window.passiveGate=new Promise(resolve=>window.finishPassiveComparison=resolve);
     const modules=fixtureProfile.modules;
     fixtureProfile.modules=async()=>{
       const load=await modules();
       return id=>id===674706?{O:['low','balanced','turbo','overdrive'],V:()=>2}:load(id);
     };
     sendPassiveGuide();
    """,check_passive("Comparing routes",None,"DPS"),550),
    ("closing the game tree stops a comparison even with a live browser", """
     if(heldRouteSignals.length!==3 || heldRouteSignals.some(s=>s.aborted))throw Error('Expected three active workers');
     window.__overexile.setGamePanel(null,5,null);
    """,game),
    ("a hidden overlay rejects late candidates and ignores aborted results", """
     if(!heldRouteSignals.every(s=>s.aborted))throw Error('Route workers kept running after close');
     const api=window.__overexile, rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     if(api.setPassiveCandidates({unspent:[11,19,77],routes:[{id:11,path:[11]}]},rev))
       throw Error('Late routes accepted after close');
     window.finishPassiveComparison();
     api.refreshLayout();
    """,game,450),
    ("closing during the debounce prevents any workers from starting", """
     const api=window.__overexile;
     if(heldRouteSignals.length!==3)throw Error('Background job started');
     api.setGamePanel(null,5,6);
     sendPassiveGuide();
     api.refreshLayout();
     api.setGamePanel(null,6,null);
    """,game,450),
    ("reopening waits for the host to confirm the routes", """
     if(heldRouteSignals.length!==3)throw Error('Debounced job ran after close');
     window.__overexile.setGamePanel(null,6,7);
    """,check_passive("Aligning visible tree",None,"DPS"),350),
    ("verified visible routes can be scored again", """
     if(heldRouteSignals.length!==3)throw Error('Unconfirmed routes ran');
     sendPassiveGuide();
    """,check_passive("+10% DPS",11,"DPS"),550),
    ("changing the build discards the target and rejects late guidance",
     """if(heldRouteSignals.length!==6)throw Error('Expected one fresh comparison');
        const key='solved_exile_poe2_display_v1',old=localStorage.getItem(key);
        const rev=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
        const d=JSON.parse(old);d.shown.view.nodes=[888];d.shown.view.node_modes=[];
        localStorage.setItem(key,JSON.stringify(d));
        window.actionResult=window.__overexile.setPassiveRoute(77,null,rev);
     """,passive_invalidated),
    ("restore the previous guide","""
      window.__overexile.setGamePanel(null,0,null);
      delete window.sendPassiveGuide;
      delete window.passiveGate;
      delete window.finishPassiveComparison;
      delete window.heldRouteSignals;
      Object.assign(fixtureProfile,window.originalAutoApi);
      window.__seModel=window.originalAutoModel;
      localStorage.setItem('solved_exile_poe2_display_v1',window.originalAutoDisplay);
     """,game),
]

ASCENDANCY_GUIDE = {
    "name":"Fixture guide ascendancy",
    "nodes":[
        {"x":0.15,"y":0.5,"name":"Start","selected":False,"start":True,"notable":False},
        {"x":0.50,"y":0.3,"name":"Planned small","selected":True,"start":False,"notable":False},
        {"x":0.85,"y":0.5,"name":"Planned notable","selected":True,"start":False,"notable":True},
    ],
    "paths":[
        {"points":[[0.15,0.5],[0.5,0.3]],"selected":True},
        {"points":[[0.5,0.3],[0.85,0.5]],"selected":True},
    ],
}

def ascendancy_switch(state,accepted=True):
    settings_section(state)
    assert state["actionResult"] is accepted and not state["plannedSection"],state
    assert state["cardToggle"]==["true",True],state

ascendancy_guide_checks=[
    ("Settings offers the card switch by default without a separate planned map",
     "window.fixtureAscendancyGuide="+json.dumps(ASCENDANCY_GUIDE)+
     ";window.actionResult=window.__overexile.setAscendancyGuide?.(window.fixtureAscendancyGuide,"+
     SEARCH_SNAPSHOT+".revision);"+OPEN_SETTINGS,ascendancy_switch),
    ("a changed weapon assignment invalidates the previous reference even at the same node locations", """
     window.oldGuideWeapons=localStorage.getItem('solved_exile_poe2_display_v1');
     const display=JSON.parse(window.oldGuideWeapons);
     const view=display.shown.view,id=view.nodes[0],modes=view.node_modes||[];
     const previous=modes.find(row=>row[0]===id);
     view.node_modes=[...modes.filter(row=>row[0]!==id),[id,previous?.[1]===1?2:1,0]];
     const oldRevision=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     localStorage.setItem('solved_exile_poe2_display_v1',JSON.stringify(display));
     window.actionResult=window.__overexile.setAscendancyGuide?.(window.fixtureAscendancyGuide,oldRevision);
    """,lambda s:ascendancy_switch(s,accepted=False)),
    ("the current revision can restore a verified reference after the plan changes", """
     localStorage.setItem('solved_exile_poe2_display_v1',window.oldGuideWeapons);
     window.__overexile.setAscendancyGuide?.(null,0);
     window.actionResult=window.__overexile.setAscendancyGuide?.(
       window.fixtureAscendancyGuide,window.messages.filter(m=>m.type==='snapshot').at(-1).revision);
    """,ascendancy_switch),
    ("closing settings without an open wheel leaves the tree clear",
     CLOSE_SETTINGS,lambda state:(toolbar_closed(state),wheel_hidden(state))),
    ("an obsolete guide cannot survive a changed selected build", """
     window.oldAscGuideRevision=window.messages.filter(m=>m.type==='snapshot').at(-1).revision;
     window.oldAscDisplay=localStorage.getItem('solved_exile_poe2_display_v1');
     const display=JSON.parse(window.oldAscDisplay);
     display.shown.view.nodes=[11,42];
     localStorage.setItem('solved_exile_poe2_display_v1',JSON.stringify(display));
     window.actionResult=window.__overexile.setAscendancyGuide?.(window.fixtureAscendancyGuide,window.oldAscGuideRevision);
     """+OPEN_SETTINGS,lambda s:ascendancy_switch(s,accepted=False)),
    ("restore linked fixture and close the reference",
     "localStorage.setItem('solved_exile_poe2_display_v1',window.oldAscDisplay);"+CLOSE_SETTINGS,
     toolbar_closed),
]

def wheel_visible(state):
    wheel=state["wheel"]
    assert state["actionResult"] and wheel["maps"]==1 and wheel["visible"], wheel
    assert wheel["names"]==["Fixture guide ascendancy"] and not wheel["button"],wheel
    assert state["wheelSelected"]==2 and state["wheelPaths"]==2,state
    x,y,w,h=wheel["rect"]
    assert covers(state["s"]["panel_rects"],x+w/2,y+h/2) and not covers(state["s"]["rects"],x+w/2,y+h/2),wheel

def wheel_hidden(state):
    assert not state["wheel"]["visible"], state["wheel"]

ascendancy_guide_checks += [
    ("an expanded wheel with a different ascendancy shows just the click-through guide map",
     "const api=window.__overexile; const rev="+SEARCH_SNAPSHOT+".revision;"+
     "api.setAscendancyGuide(window.fixtureAscendancyGuide,rev);"+
     "window.wheelData={session:'test.1',x:.8,names:['Character wheel','Character variant'],diagram:{...window.fixtureAscendancyGuide,name:'Character wheel'}};"+
     "window.actionResult=api.setObservedAscendancy(window.wheelData,rev)",wheel_visible),
    ("matching ascendancy hides the card even when the player's allocations differ",
     "const name=window.fixtureAscendancyGuide.name;"+
     "window.actionResult=window.__overexile.setObservedAscendancy({...window.wheelData,names:[name],"+
     "diagram:{...window.wheelData.diagram,name,nodes:window.wheelData.diagram.nodes.map(n=>({...n,selected:false}))}},"+SEARCH_SNAPSHOT+".revision)",wheel_hidden),
    ("an ambiguous shared wheel is not a confirmed mismatch",
     "window.actionResult=window.__overexile.setObservedAscendancy({...window.wheelData,names:['Other',window.fixtureAscendancyGuide.name]},"+SEARCH_SNAPSHOT+".revision)",wheel_hidden),
    ("a missing guide cannot leave a character diagram",
     "window.__overexile.setAscendancyGuide(null,"+SEARCH_SNAPSHOT+".revision);"+
     "window.actionResult=window.__overexile.setObservedAscendancy(window.wheelData,"+SEARCH_SNAPSHOT+".revision)",wheel_hidden),
    ("a different guide restores the reference",
     "window.actionResult=window.__overexile.setAscendancyGuide(window.fixtureAscendancyGuide,"+SEARCH_SNAPSHOT+".revision)",wheel_visible),
    ("closing or moving the wheel clears the diagram",
     "window.__overexile.setObservedAscendancy(null)",wheel_hidden),
    ("a delayed wheel from the previous revision cannot reopen the card",
     "window.actionResult=window.__overexile.setObservedAscendancy(window.wheelData,0)",wheel_hidden),
]

def saved_card(state,checked):
    settings_section(state)
    assert state["cardToggle"]==[str(checked).lower(),True],state
    assert state['cardPreference']==str(checked).lower(),state

CARD_TOGGLE="document.querySelector('[data-overexile-show-ascendancy]').click()"
SHOW_WHEEL="window.actionResult=window.__overexile.setObservedAscendancy(window.wheelData,"+SEARCH_SNAPSHOT+".revision)"
ascendancy_guide_checks += [
    ("open card settings again",OPEN_SETTINGS,settings_section),
    ("turn off the ascendancy comparison card",CARD_TOGGLE,lambda s:saved_card(s,False)),
    ("close settings with the card disabled",CLOSE_SETTINGS,toolbar_closed),
    ("a fresh wheel has no card or buttons when disabled",SHOW_WHEEL,
     lambda s:(wheel_hidden(s),assert_no_wheel(s))),
    ("reopening Settings retains the disabled choice",OPEN_SETTINGS,lambda s:saved_card(s,False)),
    ("turn the card back on",CARD_TOGGLE,lambda s:saved_card(s,True)),
    ("return to the tree before reading a new wheel",CLOSE_SETTINGS,toolbar_closed),
    ("a fresh wheel draws the guide again",SHOW_WHEEL,wheel_visible),
    ("closing the wheel clears its restored card","window.__overexile.setObservedAscendancy(null)",wheel_hidden),
]

def assert_no_wheel(state):
    assert state["actionResult"] and not state["wheel"]["button"] and not state["wheel"]["maps"],state

EDGE_CLIP_POINTS = [[400,610],[400,650],[475,690],[460,690],[600,734],
                    [400,300],[720,300],[550,300],[550,731],[550,737]]
EDGE_CLIP_PROJECTION = {
    "clip_regions":[{"x":300,"y":100,"width":500,"height":180},
                    {"x":300,"y":280,"width":160,"height":50},
                    {"x":640,"y":280,"width":160,"height":50},
                    {"x":300,"y":330,"width":500,"height":290},
                    {"x":470,"y":620,"width":160,"height":115}],
    "nodes":[{"x":465,"y":690,"r":12,"kind":"incorrect","color":"#ff3545"},
             {"x":600,"y":742,"r":12,"kind":"missing","color":"#00e5ff"}],
    "paths":[{"points":[[400,590],[400,700]],"width":6,"kind":"incorrect","color":"#ff3545"},
             {"points":[[350,300],[750,300]],"width":6,"kind":"missing","color":"#00e5ff"},
             {"points":[[550,660],[550,760]],"width":6,"kind":"missing","color":"#00e5ff"}],
}

def edge_fragments(state):
    game(state)
    assert state["actionResult"] is True,state
    alpha=[p[3] for p in state["edgeClipPixels"]]
    assert alpha[0]>170 and alpha[1]==0,alpha
    assert alpha[2]>0 and alpha[3]==0 and alpha[4]>0,alpha
    assert alpha[5]>170 and alpha[6]>170 and alpha[7]==0,alpha
    assert alpha[8]>170 and alpha[9]==0,alpha

def edge_hidden(state):
    game(state)
    assert state["actionResult"] is True,state
    assert all(p[3]==0 for p in state["edgeClipPixels"]),state

CURVED_PROJECTION = {
    "clip_regions":[{"x":300,"y":100,"width":500,"height":500}],
    "nodes":[],"paths":[{"points":[[450,300],[457,262],[479,229],[512,207],
        [550,200],[588,207],[621,229],[643,262],[650,300]],
        "width":5,"kind":"missing","color":"#00e5ff"}],
}

def curved_path(state):
    game(state)
    assert state["actionResult"] is True,state
    assert state["edgeClipPixels"][0][3]>170 and state["edgeClipPixels"][1][3]==0,state

edge_clip_checks = [
    ("restore full fixture viewport before edge clipping", "@restore-viewport", game),
    ("keep exposed portions of HUD/tooltip-clipped comparisons",
     "window.edgeClipPoints="+json.dumps(EDGE_CLIP_POINTS)+";window.edgeProjection="+json.dumps(EDGE_CLIP_PROJECTION)
     +";window.actionResult=window.__overexile.setProjection(window.edgeProjection,"+SEARCH_SNAPSHOT+".revision,901)",edge_fragments),
    ("empty clip union clears every previously painted fragment",
     "window.actionResult=window.__overexile.setProjection({...window.edgeProjection,clip_regions:[]},"
     +SEARCH_SNAPSHOT+".revision,902)",edge_hidden),
    ("curved comparison paints the arc instead of its chord",
     "window.edgeClipPoints=[[550,200],[550,300]];window.edgeProjection="+json.dumps(CURVED_PROJECTION)
     +";window.actionResult=window.__overexile.setProjection(window.edgeProjection,"+SEARCH_SNAPSHOT+".revision,903)",curved_path),
    ("clear the curved comparison without leaving old arc pixels",
     "window.actionResult=window.__overexile.setProjection({...window.edgeProjection,clip_regions:[]},"
     +SEARCH_SNAPSHOT+".revision,904)",edge_hidden),
]

GEM_FIXTURE = """
const originalFetch=window.fetch;
window.fetch=async function(url,...args){
  const sha256='a'.repeat(64),pin='fixture',filename='poe2-display.'+sha256+'.json';
  const json=value=>new Response(JSON.stringify(value),{headers:{'Content-Type':'application/json'}});
  if(String(url).endsWith('/data/poe2/e4-display.json'))return json({game:'poe2',pin,filename,sha256});
  if(String(url).endsWith('/'+filename))return json({game:'poe2',pin,
    gems:['Spark','Pierce','Arc','Tempo'].map((label,i)=>({id:i+1,gameId:i+1,skillId:label,label,support:i%2===1})),
    native:{spaces:{'import/selector':['','Metadata/Items/Gems/SkillGemSpark','Metadata/Items/Gems/SupportGemPierce',
      'Metadata/Items/Gems/SkillGemArc','Metadata/Items/Gems/SupportGemTempo']}}});
  if(String(url).startsWith('/api/poe/me/characters?'))return json({accountName:'Test',characters:[{name:'FixtureHero',current:true}]});
  return originalFetch.call(this,url,...args);
};
"""

GUIDE_SETUP = """
document.querySelector('[data-testid=observatory]')?.remove();
document.querySelector('[data-testid=desk-search]').disabled=false;
const main=document.querySelector('main.desk-work'), items=document.querySelector('#tabpanel-items');
const scroll=document.createElement('div');scroll.id='guide-scroll';
scroll.style.cssText='position:absolute;top:60px;left:20px;width:200px;height:116px;overflow-y:auto';
for(let n=0;n<12;n++){
  const row=document.createElement('div');row.dataset.testid='items-text-slot-Fixture'+n;
  row.style.cssText='height:34px;margin-bottom:12px;background:#213044';
  const b=document.createElement('button');b.id='guide-item-'+n;b.textContent='Fixture boots '+n;row.append(b);scroll.append(row);
}
items.append(scroll);
const button=document.createElement('button');button.id='tab-skills';button.dataset.deskView='skills';
button.setAttribute('role','tab');button.textContent='Skills';document.querySelector('nav[role=tablist]').append(button);
const skills=document.createElement('div');skills.id='tabpanel-skills';skills.hidden=true;
skills.innerHTML='<section data-testid="skills-group-0" style="width:180px;margin:32px"><button id="guide-skill" data-picker-anchor="0:0">Fixture skill</button></section>';
const orrery=document.createElement('div');orrery.dataset.testid='skills-orrery';
orrery.innerHTML='<header><button data-testid="skill-set-door">Act 1</button></header><div><div data-skills-list style="height:160px"></div></div>';
orrery.querySelector('[data-skills-list]').append(skills.firstElementChild);skills.append(orrery);
main.append(skills);
const detail=document.createElement('div');detail.dataset.testid='inspector-gem';
detail.innerHTML='<div style="height:42px"><button id="guide-gem-level">Gem level</button></div>';document.querySelector('.desk-insp').append(detail);
document.addEventListener('click',e=>{
 const tab=e.target.closest('button[data-desk-view]');if(!tab)return;
 skills.hidden=tab!==button;
 if(tab===button){main.dataset.deskTab='skills';items.hidden=true;document.querySelector('#tabpanel-tree').hidden=true;}
});
const draft=document.createElement('textarea');draft.value='Unsaved planner note';draft.id='guide-draft';
document.querySelector('#tabpanel-config').append(draft);
document.querySelector('#tab-config').click();
window.inspectGameGuide=()=>{
 const toggles=[...document.querySelectorAll('[data-overexile-guide-toggle]')].filter(e=>e.getBoundingClientRect().width);
 const toggle=toggles.find(e=>e.getAttribute('aria-expanded')==='true') || toggles[0],s=window.messages.filter(m=>m.type==='snapshot').at(-1);
 const box=e=>{const r=e?.getBoundingClientRect();return r&&[r.x,r.y,r.width,r.height]};
 const contains=(r,x,y)=>!!r && r.x<=x && x<r.x+r.width && r.y<=y && y<r.y+r.height;
 const hit=(x,y,k)=>s[k].some(r=>contains(r,x,y));
 const sc=box(scroll),buttonHit=id=>{const e=document.getElementById(id),r=e.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2;
   return [hit(x,y,'rects'),e.contains(document.elementFromPoint(x,y))];};
 const labelFits=e=>{
   if(e.scrollWidth>e.clientWidth)return false;
   if(!e.hasAttribute('data-overexile-inventory-guide') || e.disabled)return true;
   const caption=e.firstElementChild||e,text=caption.firstChild,b=caption.getBoundingClientRect();
   const space=text.textContent.indexOf(' '),range=document.createRange();
   range.setStart(text,0);range.setEnd(text,space<0?text.length:space);
   const inside=r=>r.left>=b.left-1 && r.right<=b.right+1 && r.top+r.height/2<b.bottom;
   if(!inside(range.getBoundingClientRect()))return false;
   if(space<0)return true;
   range.setStart(text,space+1);range.setEnd(text,text.length);
   const suffix=range.getBoundingClientRect();
   return inside(suffix) || suffix.top>=b.bottom-1;
 };
 const buttons=Object.fromEntries(toggles.map(e=>{
   const r=e.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2;
   return [e.getAttribute('aria-controls'),{box:box(e),label:e.innerText,open:e.getAttribute('aria-expanded')==='true',fits:labelFits(e),
     hit:e.contains(document.elementFromPoint(x,y)) && hit(x,y,'rects') && hit(x,y,'panel_rects')}];
 }));
 const tracker=document.querySelector('[data-overexile-missing-gems]'),summary=tracker?.querySelector('summary');
 const r=summary?.getBoundingClientRect(),x=r?.x+r?.width/2,y=r?.y+r?.height/2;
 return {tracker:tracker?{open:tracker.open,text:tracker.innerText,box:box(tracker),
   hit:hit(x,y,'rects') && hit(x,y,'panel_rects') && summary.contains(document.elementFromPoint(x,y))}:null,
   buttons,toggle:box(toggle),open:toggle?.getAttribute('aria-expanded'),name:toggle?.getAttribute('aria-label'),
   disabled:toggle?.disabled,gear:buttonHit('guide-item-'+(scroll.scrollTop?5:0)),skill:buttonHit('guide-skill'),
   detail:buttonHit('guide-gem-level'),back:!!document.querySelector('[data-overexile-guide-back][data-overexile-guide-part]'),
   gap:sc&&[hit(sc[0]+58,sc[1]+40,'rects'),contains(s.guide_frame,sc[0]+58,sc[1]+40)],tab:main.dataset.deskTab,
   pane:box(document.querySelector('[data-overexile-guide-pane]')),
   oldRow:buttonHit('guide-item-0'),draft:draft.value,restored:window.restorationGuard};
};
"""

def guide_launcher(state,kind):
    guide,s=state["gameGuide"],state["s"]
    assert (s["mode"],s["tree"],s["interactive"],s["game_panel"])==("guide",False,True,kind),s
    assert len(s["rects"])==1 and s["rects"]==s["panel_rects"] and not s.get("guide_frame"),s
    assert guide["open"]=="false",guide
    tab="items" if kind=="inventory" else "skills"
    label=guide["buttons"]["tabpanel-"+tab]["label"]
    assert label==(guide["name"] if guide["disabled"] else tab.title()+" guide"),guide
    x,y,w,h=guide["toggle"]
    vw,vh=s["viewport"]
    inside_edge = x if kind == "inventory" else x+w
    assert abs(inside_edge/vw - (.67 if kind == "inventory" else .34)) < .002, guide
    assert abs(y/vh - .835) < .002, guide
    assert covers(s["rects"],x+w/2,y+h/2) and not covers(s["rects"],550,370),s
    return guide

def check_guide_cutout(state):
    assert state['actionResult'] and state['gameGuide']['open']=='true', state['gameGuide']

def guide_theme(state):
    guide_items(state)
    assert state['s'].get('guide_colors') == [[248,244,240],[75,85,96]], state['s'].get('guide_colors')

def guide_items(state):
    guide=state["gameGuide"]
    assert guide["open"]=="true" and guide["tab"]=="items" and guide["gear"]==[True,True], guide
    assert guide["gap"]==[False,True] and not covers(state["s"]["rects"],900,450),guide
    assert guide["pane"][2] <= 440, guide["pane"]

def guide_between_panels(state, left, right, kind):
    guide = state["gameGuide"]
    pane = guide["pane"]
    assert guide["open"] == "true" and state["s"]["game_panel"] == kind, guide
    assert left < pane[0] < pane[0]+pane[2] < right, pane
    assert abs(pane[0] + pane[2]/2 - (left+right)/2) < 2, pane
    frame = state["s"]["guide_frame"]
    assert left < frame["x"] < pane[0] and pane[0]+pane[2] < frame["x"]+frame["width"] < right, frame
    for rect in state["s"]["panel_rects"]:
        if covers([rect], guide["toggle"][0]+3, guide["toggle"][1]+3):
            continue
        assert rect["x"] >= left and rect["x"]+rect["width"] <= right, rect

def guide_without_room(state):
    guide,s=state["gameGuide"],state["s"]
    assert guide["open"]=="true" and guide["tab"]=="items" and not s.get("guide_frame"), guide
    assert len(s["rects"])==1 and s["rects"]==s["panel_rects"],s
    x,y,w,h=guide["toggle"]
    assert covers(s["rects"],x+w/2,y+h/2),s

def guide_skills(state):
    guide=state["gameGuide"]
    assert guide["open"]=="true" and guide["tab"]=="skills" and guide["skill"]==[True,True], guide
    assert not covers(state["s"]["rects"],160,450),state["s"]

def tracker_state(state, expanded, *labels, gemcutting=False):
    tracker=state["gameGuide"]["tracker"]
    assert tracker and tracker["open"]==expanded and tracker["hit"],tracker
    assert all(label in tracker["text"] for label in ("Missing gems",*labels)),tracker
    assert "FixtureHero" not in json.dumps(state["s"]),state["s"]
    if gemcutting:
        x,y,w,h=tracker["box"]
        assert 0<=x and x+w<=state["s"]["viewport"][0]*.26,tracker

def no_tracker(state):
    assert state["gameGuide"]["tracker"] is None,state["gameGuide"]["tracker"]

def guide_original_tab(state):
    guide=state["gameGuide"]
    assert guide["tab"]=="config" and guide["draft"]=="Unsaved planner note",guide

def guide_restored(state):
    guide_original_tab(state)
    assert state["s"]["mode"]=="planner" and state["gameGuide"]["restored"]==["guide",0],state["gameGuide"]

def guide_details(state):
    no_tracker(state)
    guide=state["gameGuide"]
    assert guide["back"] and guide["detail"]==[True,True] and guide["skill"]!=[True,True], guide

def check_skill_anchor(measurements):
    assert measurements["after"] > measurements["before"] and measurements["movement"] == 0, measurements
    assert measurements["modeWrites"] == 0, measurements

def check_skill_menu(measurements):
    assert measurements == {"hit": True, "covered": True, "settled": True}, measurements

DUAL_GUIDE = "{kind:'skills',anchor:[.32,.69],edge:.35,opposite_anchor:[.67,.835],opposite_edge:.65}"

def both_guides(state, expanded=None, *, moved=False, tree=False, context=17):
    guide,s=state["gameGuide"],state["s"]
    buttons=guide["buttons"]
    assert set(buttons)=={"tabpanel-items","tabpanel-skills"},buttons
    assert (s["mode"],s["tree"])==(("game",True) if tree else ("guide",False)),s
    assert s["guide_context"]==context,s
    vw,vh=s["viewport"]
    for tab,(ax,ay) in {"items":(.70,.77) if moved else (.67,.835),"skills":(.32,.69)}.items():
        button=buttons["tabpanel-"+tab]
        assert button["label"]==tab.title()+" guide",button
        x,y,w,h=button["box"]
        assert abs((x if tab=="items" else x+w)-vw*ax)<=1 and abs(y-vh*ay)<=1,button
        assert button["open"]==(expanded==tab) and button["hit"],button
    assert guide["draft"]=="Unsaved planner note",guide
    if expanded:
        assert s["game_panel"]==("inventory" if expanded=="items" else "skills") and guide["tab"]==expanded,guide
        assert guide["gear" if expanded=="items" else "skill"]==[True,True],guide
        assert guide["skill" if expanded=="items" else "gear"]!=[True,True],guide
    elif not tree:
        assert not s.get("guide_frame") and len(s["rects"])==2 and s["rects"]==s["panel_rects"],s
        assert guide["tab"]=="config",guide
    else:
        assert guide["tab"]=="tree" and state["hudVisibility"]=="visible",guide
        assert not covers(s["rects"],vw/2,vh/2),s

def dual_search(state):
    assert state["s"]["mode"]=="planner" and state["searchOpen"] and state["searchFocused"],state["s"]
    assert len(state["s"]["guide_buttons"])==2,state["s"]

CLASSIC_INVENTORY = "{kind:'inventory',anchor:[.662,.883],edge:.653,inventory_skills:true}"

def assert_no_guide_buttons(state):
    assert not state["gameGuide"]["buttons"] and not state["s"].get("guide_buttons"),state

def classic_inventory_guides(state, expanded=None, character=False, tree=False):
    no_tracker(state)
    guide,s=state["gameGuide"],state["s"]
    assert set(guide["buttons"])=={"tabpanel-items","tabpanel-skills"},guide
    items,skills=(guide["buttons"]["tabpanel-"+tab] for tab in ("items","skills"))
    assert items["label"].split()==["Items","guide"] and skills["label"].split()==["Skills","guide"],guide
    x,y,w,h=items["box"]
    sx,sy,sw,sh=skills["box"]
    vw,vh=s["viewport"]
    assert abs(x-.662*vw)<=1 and abs(sx-x)<=1 and abs(y-.883*vh)<=1,guide
    assert 2<=sy-y-h<=6 and sy+sh<=vh,guide
    assert max(w,sw)<=vh*.11 and items["fits"] and skills["fits"],guide
    assert not covers(s["rects"],x+min(w,sw)/2,(y+h+sy)/2),s
    assert items["hit"] and skills["hit"],guide
    assert items["open"]==(expanded=="items") and skills["open"]==(expanded=="skills"),guide
    if expanded:
        assert s["game_panel"]==("inventory" if expanded=="items" else "skills") and guide["tab"]==expanded,guide
        assert guide["gear" if expanded=="items" else "skill"]==[True,True],guide
        pane=guide["pane"]
        assert (.347*vw if character else 0)<pane[0] and pane[0]+pane[2]<.653*vw,pane
    elif tree:
        assert s["mode"]=="game" and s["tree"] and len(s["guide_buttons"])==2,s
    else:
        assert s["mode"]=="guide" and not s.get("guide_frame") and len(s["rects"])==2,s

TOGGLE_GUIDE="document.querySelector('[data-overexile-guide-toggle]').click()"
game_guide_checks=[
    ("game Inventory starts with only its anchored guide launcher",
     GUIDE_SETUP+"window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.835],edge:.65})",
     lambda s:guide_launcher(s,"inventory")),
    ("Items controls are clickable while inter-row space and game inventory are exposed",TOGGLE_GUIDE,guide_items),
    ("an item modifier opens its interactive impact card inside the guide",
     MODIFIER_IMPACT, lambda state: modifier_impact(state, "guide")),
    ("dismissing the impact card restores the Items guide", CLOSE_IMPACT, guide_items),
    ("An open guide immediately follows the new surface and border colors", """
     const root=document.documentElement;root.style.setProperty('--se-surface-solid','#f8f4f0');
     root.style.setProperty('--border-card','#4b5560')""", guide_theme),
    ("Restore the fixture palette while keeping Items open", """
     document.documentElement.style.removeProperty('--se-surface-solid');
     document.documentElement.style.removeProperty('--border-card')""", guide_items),
    ("native game tooltip cuts the Items row and its opaque canvas backing", r"""
      const row=document.getElementById('guide-item-0'),r=row.getBoundingClientRect();
      const x=r.x+r.width/2,y=r.y+r.height/2;
      window.__overexile.setGuideCutouts([{x:x-8,y:y-8,width:16,height:16}]);
      const backing=document.documentElement.style.getPropertyValue('--oe-guide-background');
      const rectangles=[...backing.matchAll(/(\d+)px (\d+)px \/ (\d+)px (\d+)px/g)].map(m=>m.slice(1).map(Number));
      window.actionResult=rectangles.length>0 && !rectangles.some(([l,t,w,h])=>l<=x&&x<l+w&&t<=y&&y<t+h)
        && !row.contains(document.elementFromPoint(x,y));
    """,check_guide_cutout),
    ("a cleared native tooltip immediately restores the open Items guide",
     "window.__overexile.setGuideCutouts([])",guide_items),
    ("opening and resizing the opposite pane recenters the same Items guide between measured edges",
     "window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.835],edge:.65,opposite_edge:.39})",
     lambda s:guide_between_panels(s,429,715,"inventory")),
    ("overlapping side panels leave only the launcher visible and clickable",
     "window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.835],edge:.65,opposite_edge:.67})",
     guide_without_room),
    ("closing the opposite panel restores the open Items guide at the screen center",
     "window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.835],edge:.66})",
     lambda s:(guide_items(s),guide_between_panels(s,374,726,"inventory"))),
    ("scroll clips old item rows and measures the real visible row",
     "document.querySelector('#guide-scroll').scrollTop=230",guide_items),
    ("switching to game Skills discards the Inventory surfaces",
     "window.__overexile.setGamePanel({kind:'skills',anchor:[.34,.835],edge:.35})",lambda s:guide_launcher(s,"skills")),
    ("the website's actual Skills card responds inside the clear viewport",TOGGLE_GUIDE,guide_skills),
    ("the PoE2 tracker starts folded", "",lambda s:tracker_state(s,False)),
    ("an unavailable character never shows an all-clear", """
     document.querySelector('[data-overexile-missing-gems] summary').click();
     """,lambda s:tracker_state(s,True,"Waiting for PoE2.")),
    ("the last character refresh supplies grouped cuts, moves and levels", """
     window.fixtureOriginalDisplay=localStorage.getItem('solved_exile_poe2_display_v1');
     window.fixtureStage=(groups,gems,stage)=>{
       const display=JSON.parse(window.fixtureOriginalDisplay);
       Object.assign(display.shown.view,{groups,gems,active_skill_set:stage});
       localStorage.setItem('solved_exile_poe2_display_v1',JSON.stringify(display));
       document.querySelector('#tabpanel-skills [data-testid=skill-set-door]').textContent='Act '+stage;
     };
     window.fixtureStage([[1,0,3],[1,3,1]],[[1,9,0,1],[2,1,0,1],[4,1,0,1],[3,1,0,1]],1);
     const gem=(id,level)=>({id,name:id,level});
     localStorage.setItem('overexile:poe2:current:last',JSON.stringify({name:'FixtureHero',fetched:Date.now(),passives:null,
       code:'private',accountKey:JSON.stringify(['Test','FixtureHero']),base:{},effects:[],
       gems:{groups:[{...gem('Spark',5),supports:[]},{...gem('Nova',1),supports:[gem('Pierce',1)]}]}}));
     window.__seModel={loaded:true,rev:1,replyRev:1};
     window.__overexile.setCharacterGamePresent(true);
     """,lambda s:tracker_state(s,True,"FixtureHero","Spark","Level 5 → 9","Pierce","Move from Nova",
                                "Missing support","Tempo","Arc","Missing skill"),450),
    ("the tracker follows the next stage in narrow Gemcutting space", """
     window.fixtureStage([[1,0,1]],[[1,5,0,1]],2);
     window.__overexile.setGamePanel({kind:'skills',anchor:[.27,.835],edge:.26,gemcutting_space:[0,.26]});
     """,lambda s:tracker_state(s,True,"All gems match",gemcutting=True)),
    ("a pending calculation hides the previous skill set even before storage changes", """
     window.__seModel.rev=2;
     window.__overexile.refreshLayout();
     """,lambda s:tracker_state(s,True,"Guide gems unavailable")),
    ("a pending selection clears the previous result", """
     window.__seModel.replyRev=2;
     const key='solved_exile_poe2_display_v1',d=JSON.parse(localStorage.getItem(key));
     d.token='pending';localStorage.setItem(key,JSON.stringify(d));
     window.__overexile.refreshLayout();
     """,lambda s:tracker_state(s,True,"Guide gems unavailable")),
    ("folding restores the Skills list and preserves the guide controls", """
     document.querySelector('[data-overexile-missing-gems] summary').click();
     localStorage.setItem('solved_exile_poe2_display_v1',window.fixtureOriginalDisplay);
     window.__overexile.setCharacterGamePresent(false);delete window.__seModel;
     localStorage.removeItem('overexile:poe2:current:last');
     window.__overexile.setGamePanel({kind:'skills',anchor:[.34,.835],edge:.35});
     """,lambda s:(guide_skills(s),tracker_state(s,False))),
    ("Skills fits in the middle while the inventory stays visible",
     "window.__overexile.setGamePanel({kind:'skills',anchor:[.34,.835],edge:.35,opposite_edge:.61})",
     lambda s:guide_between_panels(s,385,671,"skills")),
    ("the Skills header stays under the pointer when a longer skill set is selected", """
     const door=document.querySelector('#tabpanel-skills [data-testid=skill-set-door]');
     window.skillHeaderTop=door.getBoundingClientRect().top;
     const before=document.querySelector('[data-overexile-guide-frame]').offsetHeight;
     const observe=new MutationObserver(()=>{});
     observe.observe(document.documentElement,{attributes:true,attributeFilter:['data-overexile-mode']});
     document.querySelector('#tabpanel-skills [data-skills-list]').style.height='390px';
     window.__overexile.setGamePanel({kind:'skills',anchor:[.34,.835],edge:.35,opposite_edge:.61});
     window.actionResult={before,after:document.querySelector('[data-overexile-guide-frame]').offsetHeight,
       movement:door.getBoundingClientRect().top-window.skillHeaderTop,modeWrites:observe.takeRecords().length};
     observe.disconnect();
     """,lambda s:check_skill_anchor(s['actionResult'])),
    ("a new skill-set dropdown publishes clickable options for its first paint", """
     const style=document.createElement('style');
     style.textContent='@keyframes guideMenuEnter{from{opacity:0;transform:translateY(-8px)}to{opacity:1;transform:none}}'+
       '.se-setmenu-panel{animation:guideMenuEnter 200ms both}';
     document.head.append(style);
     const menu=document.createElement('div');menu.className='se-setmenu-panel';
     menu.style.cssText='position:fixed;left:47vw;top:16px;width:130px;height:46px;z-index:99999';
     menu.innerHTML='<button>Act 2</button>';
     requestAnimationFrame(()=>{
       const option=menu.firstElementChild,r=option.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2;
       const snapshot=window.messages.filter(m=>m.type==='snapshot').at(-1);
       window.actionResult={hit:option.contains(document.elementFromPoint(x,y)),
         covered:['rects','panel_rects'].every(key=>snapshot[key].some(b=>b.x<=x && x<b.x+b.width && b.y<=y && y<b.y+b.height)),
         settled:Math.abs(menu.getBoundingClientRect().top-16)<1};
       menu.remove();style.remove();
     });
     document.body.append(menu);
     """,lambda s:check_skill_menu(s['actionResult'])),
    ("a selected gem opens its site Inspector inside the available width",
     "document.querySelector('#guide-skill').click()",guide_details),
    ("the Inspector Back button restores the gem list before a context change",
     "document.querySelector('[data-overexile-guide-back]').click()",guide_skills),
    ("panel close keeps asynchronous tab restoration out of native input", """
     document.addEventListener('click',function delay(e){
       if(e.target.id!=='tab-config')return;e.stopImmediatePropagation();document.removeEventListener('click',delay,true);
       setTimeout(()=>document.querySelector('#tab-config').click(),90);
     },true);
     window.__overexile.setGamePanel(null);
     const pending=window.messages.filter(m=>m.type==='snapshot').at(-1);
     window.restorationGuard=[pending.mode,pending.rects.length];
     """,guide_restored),
    ("an unrelated open planner dialog retains its draft and tab", """
     document.querySelector('#dialoghost').hidden=false;
     window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.835]});
     """+TOGGLE_GUIDE,
     lambda s:(guide_launcher(s,"inventory"),assert_dialog_preserved(s))),
    ("physical reopen after the dialog starts collapsed",
     "window.__overexile.setGamePanel(null);document.querySelector('#dialoghost').hidden=true;"
     "window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.835]})",lambda s:guide_launcher(s,"inventory")),
    ("two native panels publish separate measured and clickable folded buttons",
     "window.__overexile.setGamePanel("+DUAL_GUIDE+",17)",both_guides),
    ("a physical Items click opens its real tab while both buttons remain available",
     "@items-guide-click",lambda s:both_guides(s,"items")),
    ("the next capture moves the selected Items button without reverting to Skills",
     "window.__overexile.setGamePanel({..."+DUAL_GUIDE+",opposite_anchor:[.70,.77]},17);document.querySelector('#guide-scroll').scrollTop=230",
     lambda s:both_guides(s,"items",moved=True)),
    ("resizing preserves both measured buttons and the selected guide",
     "@resize-viewport",lambda s:both_guides(s,"items",moved=True)),
    ("a physical Skills click switches the open guide",
     "@skills-guide-click",lambda s:both_guides(s,"skills",moved=True)),
    ("a physical Items click switches back from Skills",
     "@items-guide-click",lambda s:both_guides(s,"items",moved=True)),
    ("a second physical Items click folds both guides and restores the original draft",
     "@items-guide-click",lambda s:both_guides(s,moved=True)),
    ("Skills can also open first from two folded buttons",
     "@skills-guide-click",lambda s:both_guides(s,"skills",moved=True)),
    ("closing the other native panel keeps the open Skills guide",
     "window.__overexile.setGamePanel({kind:'skills',anchor:[.34,.835],edge:.35},18)",guide_skills),
    ("reopening both native panels keeps the selected guide",
     "window.__overexile.setGamePanel("+DUAL_GUIDE+",19)",lambda s:both_guides(s,"skills",context=19)),
    ("closing the active native Skills panel releases its guide and restores the original tab",
     "window.__overexile.setGamePanel({kind:'inventory',anchor:[.67,.835],edge:.65},20)",
     lambda s:(guide_launcher(s,"inventory"),guide_original_tab(s))),
    ("switching the remaining folded launcher drops the old button from the input mask",
     "window.__overexile.setGamePanel({kind:'skills',anchor:[.34,.835],edge:.35},21)",
     lambda s:guide_launcher(s,"skills")),
    ("restore the normal viewport and keep the remaining Skills button anchored",
     "@restore-viewport",lambda s:guide_launcher(s,"skills")),
    ("a foreground passive tree keeps its overlay and both folded launchers",
     "window.__overexile.setGamePanel(null,22);document.querySelector('#tab-tree').click();window.__overexile.setMode('game');"
     "window.__overexile.setGamePanel({..."+DUAL_GUIDE+",tree:true},23)",lambda s:both_guides(s,tree=True,context=23)),
    ("the folded passive tree buttons accept physical Skills clicks",
     "@skills-guide-click",lambda s:both_guides(s,"skills",context=23)),
    ("folding the guide restores the foreground passive tree and both launchers",
     "@skills-guide-click",lambda s:both_guides(s,tree=True,context=23)),
    ("the real Ctrl+K palette remains interactive over the folded passive tree buttons",
     "window.__overexile.openSearch()",dual_search),
    ("closing the search palette returns to the passive tree with both buttons",
     ESCAPE_SEARCH,lambda s:both_guides(s,tree=True,context=23)),
    ("PoE1 Inventory stacks both guides with a click-through gap",
     "window.__overexile.setGamePanel(null);history.replaceState(null,'','/poe1');window.__overexile.setGame('poe1');"
     "document.querySelector('#tab-config').click();window.__overexile.setGamePanel("+CLASSIC_INVENTORY+",24)",classic_inventory_guides),
    ("PoE1 Inventory labels still fit with wider system glyphs",
     "const style=document.createElement('style');style.id='fixture-wide-guide-font';"
     "style.textContent='[data-overexile-inventory-guide]{letter-spacing:1.8px !important}';document.head.append(style);",classic_inventory_guides),
    ("restoring the normal font preserves both guide hit targets",
     "document.querySelector('#fixture-wide-guide-font').remove();",classic_inventory_guides),
    ("Inventory Skills works with Character closed","@skills-guide-click",lambda s:classic_inventory_guides(s,"skills")),
    ("opening Character preserves the guide and both Inventory buttons",
     "window.__overexile.setGamePanel({..."+CLASSIC_INVENTORY+",opposite_edge:.347},24)",lambda s:classic_inventory_guides(s,"skills",character=True)),
    ("the Inventory Items button switches from Skills","@items-guide-click",lambda s:classic_inventory_guides(s,"items",character=True)),
    ("closing Inventory while Character remains removes both guides and restores the draft",
     "window.__overexile.setGamePanel(null,25)",lambda s:(guide_original_tab(s),assert_no_guide_buttons(s))),
    ("the foreground PoE1 passive tree keeps both folded Inventory buttons",
     "document.querySelector('#tab-tree').click();window.__overexile.setMode('game');window.__overexile.setGamePanel({..."+CLASSIC_INVENTORY+",tree:true},26)",
     lambda s:classic_inventory_guides(s,tree=True)),
    ("closing the PoE1 inventory removes the folded buttons",
     "window.__overexile.setGamePanel(null,27);history.replaceState(null,'','/poe2');window.__overexile.setGame('poe2')",assert_no_guide_buttons),
]

def assert_dialog_preserved(state):
    guide=state["gameGuide"]
    assert guide["disabled"] and "dialog" in guide["name"] and guide["tab"]=="config",guide

MOBA_SETUP = """
window.__overexile.setGamePanel(null);
document.querySelector('[data-testid="observatory"]')?.remove();
const sheet=document.createElement('div');sheet.dataset.testid='observatory';sheet.setAttribute('role','dialog');
sheet.style.cssText='position:fixed;z-index:320;top:80px;left:230px;width:490px;background:#273443;padding:18px';
sheet.innerHTML='<section data-testid="import-paste-section"><button data-testid="import-paste-toggle">Paste a build</button></section>';
document.body.append(sheet);
window.guideFiles=[];
sheet.querySelector('button').addEventListener('click',()=>setTimeout(()=>{
 if(sheet.querySelector('input[type=file]'))return;
 const f=document.createElement('input');f.type='file';f.dataset.testid='build-import-file-input';
 f.addEventListener('change',async()=>{window.guideFiles.push([f.files[0].name,await f.files[0].text()])});
 sheet.append(f);
},70));
window.mobaReply=(extra={})=>{
 const request=window.messages.filter(m=>m.type==='mobalytics-load').at(-1).request;
 window.__overexile.receiveMobalytics({request,title:'Campaign guide',selected:1,
   variants:[{name:'Early',code:'EARLY'},{name:'Endgame',code:'LATE'}],...extra});
};
window.guideToast=(message,type='error')=>{
 const toast=document.createElement('div');toast.dataset.testid='toast';toast.dataset.toastType=type;
 toast.textContent=message;document.body.append(toast);return toast;
};
window.reopenGuideSheet=()=>{document.body.append(sheet);setTimeout(()=>{
 const root=sheet.querySelector('[data-overexile-guide]');root.open=true;
 root.querySelector('input[type=url]').value='https://mobalytics.gg/poe-2/builds/fixture';
},300)};
window.inspectMobalytics=()=>{
 const root=sheet.querySelector('[data-overexile-guide]'),full=root?.querySelector('[data-overexile-guide-full]');
 const picked=root?.querySelector('#overexile-guide-variant');
 const help=root?.querySelector('[data-overexile-guide-help]'),helpRegion=help&&document.getElementById(help.getAttribute('aria-controls'));
 const messages=window.messages.filter(m=>m.type==='mobalytics-load');
 return {mounted:!!root,requests:messages.length,lastUrl:messages.at(-1)?.url,game:messages.at(-1)?.game,summary:root?.querySelector('summary')?.textContent,
   invalid:root?.querySelector('input[type=url]')?.getAttribute('aria-invalid'),helpName:help?.getAttribute('aria-label'),
   helpOpen:help?.getAttribute('aria-expanded'),helpVisible:!!helpRegion?.getClientRects().length,helpFocus:document.activeElement===help,
   sources:helpRegion&&[...helpRegion.querySelectorAll('dt')].map(e=>[e.textContent,e.nextElementSibling.textContent]),
   full:!!full?.getClientRects().length,choice:picked?.selectedIndex,
   single:root?.querySelector('[data-overexile-guide-create]')?.textContent,status:root?.querySelector('#overexile-guide-status')?.textContent,
   statusRole:root?.querySelector('#overexile-guide-status')?.getAttribute('role'),
   notice:document.querySelector('[data-overexile-guide-notice] p')?.innerText,
   noticeRole:document.querySelector('[data-overexile-guide-notice] p')?.getAttribute('role'),
   noticeVisible:!!document.querySelector('[data-overexile-guide-notice]')?.getClientRects().length,
   files:window.guideFiles,submits:window.guideSubmits,anchor:root?.previousElementSibling?.dataset.testid};
};
"""

def moba_expect(**fields):
    def check(state):
        result=state["mobalytics"]
        assert all(result.get(k)==v for k,v in fields.items()),result
    return check

mobalytics_checks=[
    ("the website's Import sheet mounts the guide importer",MOBA_SETUP,
     moba_expect(mounted=True,summary="Import a guide",helpName="Supported guide sites")),
    ("opening a guide starts with no previously loaded export", """
     const root=document.querySelector('[data-overexile-guide]');root.open=true;
     root.querySelector('input[type=url]').value='https://mobalytics.gg/poe-2/builds/fixture';
     """,moba_expect(full=False,files=[])),
    ("guide help starts collapsed and is keyboard-focusable",
     "document.querySelector('[data-overexile-guide-help]').focus()",
     moba_expect(helpOpen="false",helpVisible=False,helpFocus=True)),
    ("Enter shows all supported sites and their import capabilities","@guide-help-key",
     moba_expect(helpOpen="true",helpVisible=True,sources=[[s["name"],s["help"]] for s in GUIDE_SOURCES])),
    ("Escape closes help and returns focus to the question button","@guide-help-escape",
     moba_expect(helpOpen="false",helpVisible=False,helpFocus=True)),
    ("a trusted click requests the PoE2 guide","@moba-load",moba_expect(requests=1,game="poe2")),
    ("a full guide exposes both import actions while retaining the linked variant",
     "window.mobaReply({fullGuide:{name:'Campaign guide',code:'FULL'}})",moba_expect(full=True,choice=1,single="Import selected variant")),
    ("an earlier import error can still be present when a different guide is sent",
     "window.guideToast('This build could not be imported (old error).')",moba_expect(noticeVisible=False)),
    ("the complete guide is delivered as exactly one file through the real file input",
     "@moba-full",moba_expect(files=[["Campaign guide.txt","FULL"]],noticeRole="status",notice="Opening “Campaign guide”…")),
    ("unrelated sync notifications while the sheet is open cannot complete an import",
     "window.guideToast('Cloud save failed.');window.dispatchEvent(new CustomEvent('se-active-build-changed'))",
     moba_expect(notice="Opening “Campaign guide”…")),
    ("a parser error remains visible after the sheet closes and the site toast expires",
     """
     document.querySelector('[data-testid=observatory]').remove();
     const toast=window.guideToast('This build could not be imported (code: poe2:invalid_tree_version).');
     setTimeout(()=>toast.remove(),300);
     """,moba_expect(noticeVisible=True,noticeRole="alert",
                     notice="Solved Exile couldn’t open “Campaign guide” because it uses an unsupported passive tree version (poe2:invalid_tree_version)."),750),
    ("the player can dismiss the persistent import error",
     "document.querySelector('[data-overexile-guide-notice] button').click()",moba_expect(noticeVisible=False)),
    ("Import can be reopened after a rejection","window.reopenGuideSheet()",moba_expect(mounted=True),550),
    ("the same guide can be retried","@moba-load",moba_expect(requests=2)),
    ("the retry offers the selected variant",
     "window.mobaReply({fullGuide:{name:'Campaign guide',code:'FULL'}})",moba_expect(choice=1)),
    ("the separate variant action delivers only the selected build",
     "@moba-single",moba_expect(files=[["Campaign guide.txt","FULL"],["Campaign guide - Endgame.txt","LATE"]])),
    ("closing the Import sheet alone leaves the guide unconfirmed",
     "document.querySelector('[data-testid=observatory]').remove()",moba_expect(notice="Opening “Campaign guide - Endgame”…")),
    ("an unconfirmed import explains the delay and can still receive its result",
     """
     const now=Date.now;Date.now=()=>now()+31000;
     setTimeout(()=>{Date.now=now},350);
     """,moba_expect(noticeRole="alert",notice="Solved Exile hasn’t confirmed the import of “Campaign guide - Endgame”. Check the open build before trying again."),600),
    ("the planner's build-change event identifies the build that actually opened",
     """
     document.querySelector('.desk-tb-name').textContent='Imported Druid';
     window.dispatchEvent(new Event('se-close-observatory'));
     window.dispatchEvent(new CustomEvent('se-active-build-changed'));
     """,moba_expect(noticeRole="status",notice="Opened “Imported Druid” from “Campaign guide - Endgame”. Save it to keep this build.")),
    ("reopening Import offers another guide","window.reopenGuideSheet()",moba_expect(mounted=True),550),
    ("reloading clears the old complete export","@moba-load",moba_expect(full=False,requests=3)),
    ("an oversized full guide leaves single imports available with the native explanation",
     "window.mobaReply({fullGuideError:'Full guide exceeds the import size limit.'})",
     moba_expect(full=False,single="Import as new build",statusRole="alert",status="Full guide exceeds the import size limit.")),
    ("a subsequent guide starts a new request","@moba-load",moba_expect(requests=4)),
    ("legacy single-variant replies work without a full-guide warning","window.mobaReply()",
     moba_expect(full=False,choice=1,single="Import as new build",status="")),
]
guide_test_hosts=[host for source in GUIDE_SOURCES for host in source["hosts"]]
for index,host in enumerate(guide_test_hosts, start=5):
    sample_url=f"https://{host}/example-guide"
    mobalytics_checks.append((f"the guide importer accepts the published host {host}","@guide-url:"+sample_url,
                              moba_expect(requests=index,lastUrl=sample_url,invalid=None),100))
for url in ("https://mobalytics.gg.example.invalid/build", "http://mobalytics.gg/build", "https://user@mobalytics.gg/build"):
    mobalytics_checks.append((f"invalid guide address stays in the import sheet ({url})","@guide-url:"+url,
                              moba_expect(requests=4+len(guide_test_hosts),invalid="true",statusRole="alert",
                                          status="Enter an HTTPS guide URL from a supported site."),100))

mobalytics_checks.extend([
    ("the importer can load another URL after a validation error",
     "@guide-url:https://mobalytics.gg/poe-2/builds/fixture",moba_expect(statusRole="status",invalid=None)),
    ("the publisher's actual fetch error stays beside the URL",
     "window.mobaReply({variants:[],error:'The publisher could not find this guide.'})",
     moba_expect(statusRole="alert",status="The publisher could not find this guide.")),
    ("the guide can be loaded again after a fetch error","@moba-load",moba_expect(status="Loading guide…")),
    ("the guide is available when the planner file field fails to mount",
     """
     window.mobaReply({fullGuide:{name:'Campaign guide',code:'FULL'}});
     document.querySelector('[data-testid=build-import-file-input]').remove();
     document.querySelector('[data-testid=import-paste-toggle]').disabled=true;
     """,moba_expect(full=True)),
    ("a failed file handoff leaves a dismissible error and permits a retry",
     "@moba-full",moba_expect(noticeRole="alert",noticeVisible=True,
        notice="The planner could not open its build importer. Reopen Import and try again."),1900),
    ("the failed handoff can be dismissed","document.querySelector('[data-overexile-guide-notice] button').click()",
     moba_expect(noticeVisible=False)),
    ("the file importer is available for the retry",
     "document.querySelector('[data-testid=import-paste-toggle]').disabled=false",moba_expect(full=True)),
    ("retrying a handoff starts a new import","@moba-full",moba_expect(notice="Opening “Campaign guide”…")),
    ("a native unsaved-build prompt waits for the player's choice",
     """
     const gate=document.createElement('div');gate.dataset.testid='unsaved-changes-gate';gate.setAttribute('role','alertdialog');
     gate.innerHTML='<button data-testid="unsaved-gate-cancel">Cancel</button>';
     gate.addEventListener('click',()=>gate.remove());document.body.append(gate);
     const now=Date.now;Date.now=()=>now()+31000;setTimeout(()=>{Date.now=now},350);
     """,moba_expect(noticeRole="status",notice="Choose whether to save your current build in Solved Exile to continue."),600),
    ("canceling the site's unsaved-build prompt resolves the guide import",
     "document.querySelector('[data-testid=unsaved-gate-cancel]').click()",
     moba_expect(noticeRole="status",notice="Canceled the import of “Campaign guide”.")),
    ("the cancellation can be dismissed","document.querySelector('[data-overexile-guide-notice] button').click()",
     moba_expect(noticeVisible=False)),
    ("the tabbed importer exposes guides beside Your characters before Paste is mounted", """
     const sheet=document.querySelector('[data-testid=observatory]');
     sheet.innerHTML='<div data-testid="import-destination" data-value="current"><button data-testid="import-dest-new" aria-checked="false">New</button></div>'+
       '<div data-testid="import-source-tabs" role="tablist"><button aria-selected="true">Your characters</button>'+
       '<button data-testid="import-source-file" aria-selected="false">File</button></div>'+
       '<div id="source-panel"></div><button data-testid="build-import-analyze" disabled>Import</button>';
     window.guideFiles=[];window.guideSubmits=[];
     const dest=sheet.querySelector('[data-testid=import-destination]'),tab=sheet.querySelector('[data-testid=import-source-file]');
     const panel=sheet.querySelector('#source-panel'),submit=sheet.querySelector('[data-testid=build-import-analyze]');
     dest.firstChild.onclick=()=>{dest.dataset.value='new';dest.firstChild.setAttribute('aria-checked','true')};
     submit.onclick=()=>window.guideSubmits.push(dest.dataset.value);
     // Your characters has no destination controls. File mounts them with the last choice.
     dest.remove();
     tab.onclick=()=>setTimeout(()=>{
       if(panel.querySelector('input[type=file]'))return; // reselecting File is a no-op
       tab.setAttribute('aria-selected','true');
       panel.after(dest);
       panel.innerHTML='<input type="file" data-testid="build-import-file-input">';
       panel.firstChild.onchange=async e=>{
         const file=e.target.files[0];e.target.value='';
         window.guideFiles.push([file.name,await file.text()]);
         if(window.changeTarget) {dest.dataset.value='current';dest.firstChild.setAttribute('aria-checked','false')}
         setTimeout(()=>{
           const label=document.createElement('span');label.dataset.testid='import-file-selected';
           label.textContent=file.name;panel.append(label);submit.disabled=false;
         },70);
       };
     },50);
     """,moba_expect(mounted=True,anchor="import-source-tabs",files=[])),
    ("the branded Import a guide tab opens its own panel and returns to the other sources", """
     const tabs=document.querySelector('[data-testid=import-source-tabs]'), guide=tabs.querySelector('[data-overexile-guide-tab]');
     const field=document.querySelector('[data-overexile-guide]'), panel=document.querySelector('#source-panel');
     panel.textContent='Character panel';
     if (!guide || guide.textContent!=='Import a guide' || !guide.querySelector('img')?.naturalWidth ||
         guide.getAttribute('aria-selected')!=='false' || field.getClientRects().length)throw Error('Guide tab missing');
     guide.click();
     if (guide.getAttribute('aria-selected')!=='true' || !field.open || panel.getClientRects().length ||
         tabs.querySelectorAll('[aria-selected=true]').length!==1)throw Error('Overlapping import sources');
     tabs.firstElementChild.click();
     if (field.open || !panel.getClientRects().length || tabs.firstElementChild.getAttribute('aria-selected')!=='true')
       throw Error('Cannot switch back to character import');
     guide.click();
     """,moba_expect(mounted=True)),
    ("load a guide from the account tab","@guide-url:https://mobalytics.gg/poe-2/builds/fixture",
     moba_expect(status="Loading guide…")),
    ("mounting the Paste panel preserves the pending request and its reply", """
     document.getElementById('source-panel').innerHTML='<div data-testid="import-paste-section">Paste</div>';
     window.mobaReply({fullGuide:{name:'Campaign guide',code:'FULL'}});
     window.changeTarget=true;
     """,moba_expect(anchor="import-source-tabs",full=True)),
    ("a late New build choice is selected before staging and a later destination change stops submission",
     "@moba-single",moba_expect(submits=[],files=[["Campaign guide - Endgame.txt","LATE"]],noticeRole="alert"),650),
    ("a retry with a different file still staged cannot submit that file",
     "@moba-full",moba_expect(submits=[],files=[["Campaign guide - Endgame.txt","LATE"]],noticeRole="alert")),
    ("clear the staged file for a new guide import","""
     window.changeTarget=false;window.guideFiles=[];
     document.querySelector('[data-testid=import-file-selected]').remove();
     document.querySelector('[data-testid=build-import-analyze]').disabled=true;
     """,moba_expect(full=True)),
    ("return to the already mounted File tab before importing a full guide", """
     document.querySelector('[data-testid=import-source-file]').click();
     """,moba_expect(full=False)),
    ("open Import a guide over File and load another guide", """
     document.querySelector('[data-overexile-guide-tab]').click();
     """,moba_expect(mounted=True)),
    ("request the guide from File","@guide-url:https://mobalytics.gg/poe-2/builds/fixture",
     moba_expect(status="Loading guide…")),
    ("offer a full guide while File is still mounted",
     "window.mobaReply({fullGuide:{name:'Campaign guide',code:'FULL'}})",moba_expect(full=True)),
    ("the tabbed importer reuses File and submits the full guide as a new build exactly once",
     "@moba-full",moba_expect(submits=["new"],files=[["Campaign guide.txt","FULL"]],noticeRole="status"),650),
    ("the new build confirms the guide import", """
     document.querySelector('[data-testid=observatory]').remove();
     window.dispatchEvent(new CustomEvent('se-active-build-changed'));
     """,moba_expect(notice="Opened “Imported Druid” from “Campaign guide”. Save it to keep this build.")),
    ("dismiss the new build notice","document.querySelector('[data-overexile-guide-notice] button').click()",
     moba_expect(noticeVisible=False)),
])

GAME_SWITCH_SETUP = """
const headerLink=document.querySelector('[data-testid=header-game-poe1]');
headerLink.replaceWith(headerLink.cloneNode(true));
document.querySelector('[data-testid=header-game-poe1]').dataset.hint='Path of Exile 1';
document.querySelector('[data-testid=header-game-poe2]').dataset.hint='Switch to Path of Exile 2';
history.replaceState(null, '', '/poe1');
window.__overexile.setGame?.('poe1');
window.__overexile.setGamePanel(null);
document.querySelector('[data-testid=observatory]')?.remove();
document.querySelector('#tab-tree').click();
const container = document.createElement('div');
container.id='game-pickers'; document.body.append(container);
window.mountGamePickers = selected => {
  container.replaceChildren();
  for (const group of ['first-run-game','builds-game','library-build-game','import-account-game']) {
    const picker = document.createElement('div'), radio = group!=='import-account-game';
    const attr = radio ? 'aria-checked' : 'aria-pressed';
    if (radio) picker.setAttribute('role','radiogroup');
    for (const game of ['poe1','poe2']) {
      const button=document.createElement('button');
      button.dataset.testid=group+'-'+game;
      if (radio) button.setAttribute('role','radio');
      button.setAttribute(attr,String(game===selected)); picker.append(button);
    }
    // Mount the interactive handlers after the first bridge correction,
    // just as a pre-rendered picker can survive client hydration.
    setTimeout(()=>picker.addEventListener('click',e=>{
      for (const b of picker.children) b.setAttribute(attr,String(b===e.target));
    }),360);
    container.append(picker);
  }
};
window.inspectGameControls=()=>({
  hrefs:['poe1','poe2'].map(g=>document.querySelector('[data-testid=header-game-'+g+']').getAttribute('href')),
  hints:window.headerHints,
  pickerTitles:[...container.firstElementChild.children].map(b=>b.getAttribute('title')),
  pickers:[...container.children].map(p=>[...p.children].map(b=>
    [b.disabled,b.getAttribute('aria-checked')||b.getAttribute('aria-pressed')]))
});
window.hoverGameLinks=()=>{
  window.headerHints=['poe1','poe2'].map(g=>{
    const link=document.querySelector('[data-testid=header-game-'+g+']');
    link.dispatchEvent(new PointerEvent('pointerover',{bubbles:true}));
    const text=document.querySelector('#se-hint[data-shown]')?.textContent;
    link.dispatchEvent(new PointerEvent('pointerout',{bubbles:true}));
    return [text,link.getAttribute('title')];
  });
};
window.mountGamePickers('poe2');
"""

def check_game_pickers(which):
    def check(state):
        one=which=="poe1"
        controls=state["gameControls"]
        assert controls["hrefs"]==(["/poe1",None] if one else [None,"/poe2"]),controls
        assert controls["pickers"]==[[[not one,str(one).lower()],[one,str(not one).lower()]]]*4,controls
        reason=f"OverExile is following Path of Exile {1 if one else 2}"
        assert controls["pickerTitles"]==([None,reason] if one else [reason,None]),controls
        assert state["s"]["planner_game"]==which,state["s"]
    return check

def check_game_hints(which):
    def check(state):
        actual=state["gameControls"]["hints"]
        assert actual==[[f"Path of Exile {n}",f"Original game {n} title"] if n==which else [f"OverExile is following Path of Exile {which}",None]
                        for n in (1,2)],actual
    return check

poe1_game_checks=[
    ("PoE1 selects the hydrated Welcome, Library and Import pickers and locks PoE2",
     GAME_SWITCH_SETUP,check_game_pickers("poe1"),1100),
    ("a remounted PoE1 Library cannot retain an opposite-game selection",
     "window.mountGamePickers('poe2')",check_game_pickers("poe1"),1100),
    ("the Classic header tooltip explains why PoE2 is locked in a PoE1 session",
     "window.hoverGameLinks()",check_game_hints(1)),
    ("a late React update keeps the native PoE2 hint available for unlocking",
     "window.headerHints=null;document.querySelector('[data-testid=header-game-poe2]').dataset.hint='Path of Exile 2';setTimeout(window.hoverGameLinks,180)",
     check_game_hints(1),400),
    ("changing the active client restores PoE2 controls on the same document",
     "history.replaceState(null,'','/poe2');window.__overexile.setGame('poe2')",check_game_pickers("poe2")),
    ("switching to PoE2 restores its Classic tooltip and explains the disabled PoE1 link",
     "window.hoverGameLinks()",check_game_hints(2)),
    ("the PoE1 Import sheet keeps the site's native input and its matching guide publishers",
     "document.querySelector('#game-pickers').remove();history.replaceState(null,'','/poe1');window.__overexile.setGame('poe1');"+MOBA_SETUP,
     moba_expect(mounted=True)),
    ("PoE1 guide help lists only publishers that carry PoE1 exports",
     "document.querySelector('[data-overexile-guide]').open=true;document.querySelector('[data-overexile-guide-help]').click()",
     moba_expect(helpOpen="true",sources=[[s["name"],s["poe1"]] for s in GUIDE_SOURCES if s.get("poe1")])),
    ("a PoE1 URL request reaches its matching native importer","@guide-url:https://pobb.in/fixture",
     moba_expect(game="poe1",lastUrl="https://pobb.in/fixture")),
    ("a reply carrying the opposite game's export cannot populate the PoE1 importer",
     "window.mobaReply({game:'poe2',fullGuide:{name:'Wrong game',code:'WRONG'}})",
     moba_expect(full=False,status="Loading guide…")),
    ("a complete guide remains importable when no individual variant fits",
     "window.mobaReply({game:'poe1',variants:[],fullGuide:{name:'Campaign',code:'POE1'}})",moba_expect(full=True,choice=-1)),
    ("PoE1 import uses the site's native file action exactly once",
     "@moba-full",moba_expect(files=[["Campaign.txt","POE1"]])),
    ("a PoE2-only publisher stays in the PoE1 Import sheet","@guide-url:https://poe2vault.com/fixture",
     moba_expect(invalid="true",lastUrl="https://pobb.in/fixture")),
]

DEVICE_LIBRARY_SETUP = """
history.replaceState(null,'','/poe1');window.__overexile.setGame('poe1');
window.fixtureTransferResult=null;
const key='solved_exile_builds_v1',active='solved_exile_active_build';
const code='eJyzCUgsyfBPcyrNzEnJzEu3swkpSk21swkuSE1WyMtPSS22VTI01DG01DExUtK3s9GHSOuj6QIAM40Wvw==';
const one={id:'b_shared',name:'Device PoE1',code,savedAt:14},two={...one,name:'Device PoE2',code:'SEB1:fixture-new'};
localStorage.setItem(key,JSON.stringify([{...one,name:'Legacy copy',code:'SEB1:old'}]));
localStorage.setItem(active,JSON.stringify({scope:'local',id:one.id,name:one.name,sourceValue:code,libraryCode:code}));
const open=indexedDB.open('solved_exile_local_builds_v1');
open.onupgradeneeded=()=>open.result.createObjectStore('libraries');
open.onsuccess=()=>{
  const db=open.result,tx=db.transaction('libraries','readwrite'),store=tx.objectStore('libraries');
  const packed=Uint8Array.from([3,...atob(code).split('').map(c=>c.charCodeAt(0))]);
  const {code:unused,...metadata}=one;
  store.put({rows:[{...metadata,codeBytes:packed}],updatedAt:14},key);
  store.put({rows:[{...two,codeBytes:new Uint8Array([1,...new TextEncoder().encode(two.code)])}],updatedAt:14},'solved_exile_poe2_builds_v1');
  tx.oncomplete=async()=>{
    db.close();const exported=await window.fixtureCollectBuilds();
    window.fixtureTransferResult={game:exported.bundle?.game,names:exported.bundle?.builds.map(b=>b.name),
      active:exported.bundle?.active?.id,raw:exported.bundle?.active?.sourceValue===code};
  };
};
"""

def device_exported(state):
    assert state.get("transfer")=={"game":"poe1","names":["Device PoE1"],"active":"b_shared","raw":True},state.get("transfer")

DEVICE_IMPORT = """
window.fixtureTransferResult=null;
const key='solved_exile_builds_v1',activeKey='solved_exile_active_build',otherKey='solved_exile_poe2_builds_v1';
const priorOther=localStorage.getItem(otherKey);
const active=localStorage.getItem(activeKey), added={id:'b_added',name:'Imported build',code:'SEB1:fixture',savedAt:55};
const conflicting={...added,id:'b_shared',name:'Conflicting active save',savedAt:100};
const incoming={[key]:JSON.stringify([added,conflicting]),[otherKey]:JSON.stringify([conflicting]),[activeKey]:JSON.stringify({
  id:added.id,scope:'local',name:added.name,libraryCode:added.code,sourceValue:'code:fixture'
})};
window.fixtureImportBuilds({game:'poe1',force:true,preserveActive:true,run:'device-test'},incoming);
window.__overexileImportReady.then(async()=>{
  const one=await window.fixtureCollectBuilds();
  history.replaceState(null,'','/poe2');window.__overexile.setGame('poe2');
  const two=await window.fixtureCollectBuilds();
  window.fixtureTransferResult={one:one.bundle?.builds.map(b=>b.name),two:two.bundle?.builds.map(b=>b.name),
    active:localStorage.getItem(activeKey)===active,otherUntouched:localStorage.getItem(otherKey)===priorOther,
    pending:localStorage.getItem('overexile:poe1:initial-build-pending')};
});
"""

def device_imported(state):
    assert state.get("transfer")=={"one":["Device PoE1","Imported build"],"two":["Device PoE2"],
                                  "active":True,"otherUntouched":True,"pending":None},state.get("transfer")

DEVICE_FIRST_SAVE_IMPORT = """
window.fixtureTransferResult=null;
const key='solved_exile_poe2_builds_v1',activeKey='solved_exile_poe2_active_build';
const active={scope:'local',id:'b_shared',name:'Device PoE2',sourceValue:'code:597ebbc0bf0afade'};
localStorage.removeItem(key);
localStorage.removeItem(activeKey);
sessionStorage.setItem(activeKey,JSON.stringify(active));
const conflict={id:active.id,name:active.name,code:'SEB1:other',savedAt:99};
window.fixtureImportBuilds({game:'poe2',force:true,preserveActive:true,run:'first-save'},{
  [key]:JSON.stringify([conflict])
});
window.__overexileImportReady.then(async()=>{
  const result=await window.fixtureCollectBuilds();
  window.fixtureTransferResult={code:result.bundle?.builds[0].code,error:window.__overexileImportError,
    active:sessionStorage.getItem(activeKey)===JSON.stringify(active),legacy:localStorage.getItem(key)};
});
"""

def device_first_save_imported(state):
    assert state.get("transfer")=={"code":"SEB1:fixture-new","error":"","active":True,"legacy":None},state.get("transfer")

browser_transfer_checks=[
    ("the companion exports the current game's IndexedDB device library and compressed active source",
     DEVICE_LIBRARY_SETUP,device_exported,650),
    ("the import merges the active game's device rows and preserves the retained and opposite-game builds",
     DEVICE_IMPORT,device_imported,650),
    ("a tab's first local save survives a newer browser import into IndexedDB",
     DEVICE_FIRST_SAVE_IMPORT,device_first_save_imported,650),
]

SAVED_FAILURE_SETUP = """
// Start this saved-build scenario with only its own pre-existing error.
document.querySelectorAll('[data-testid="toast"]').forEach(toast=>toast.remove());
window.__overexile.setGamePanel(null);
document.querySelector('[data-testid=observatory]')?.remove();
const sheet=document.createElement('div');sheet.dataset.testid='observatory';sheet.setAttribute('role','dialog');
sheet.innerHTML='<button data-testid="builds-import">Import</button><button data-testid="observatory-close">Close</button><section data-testid="builds-list"></section>';
document.body.append(sheet);
window.savedActions=[];
for(const key of ['local:a','cloud:b']){
 const row=document.createElement('div');row.dataset.testid='builds-row';row.dataset.buildKey=key;
 row.innerHTML='<button data-testid="builds-load">Twin guide</button><button data-testid="builds-row-more">More</button>';
 row.firstElementChild.onclick=()=>window.savedActions.push('open '+key);
 row.lastElementChild.onclick=()=>{
  const menu=document.createElement('div');menu.setAttribute('role','menu');
  menu.innerHTML='<button data-testid="builds-versions">Versions</button>';sheet.append(menu);
  menu.firstElementChild.onclick=()=>{window.savedActions.push('versions '+key);menu.remove()};
 };
 sheet.lastElementChild.append(row);
}
sheet.firstElementChild.onclick=()=>window.savedActions.push('import');
sheet.querySelector('[data-testid=observatory-close]').onclick=()=>{window.savedActions.push('close');sheet.remove()};
window.savedToast=(name,expires=false)=>{
 const toast=document.createElement('div');toast.dataset.testid='toast';toast.dataset.toastType='error';
 toast.textContent=name?'Couldn’t load “'+name+'”':'Connect to open';document.body.append(toast);
 if(expires)setTimeout(()=>toast.remove(),180);
};
window.savedAction=label=>[...sheet.querySelectorAll('[data-overexile-build-error] button')].find(e=>e.textContent===label)?.click();
window.savedLoading=()=>{
 const loading=document.createElement('div');loading.dataset.testid='observatory-loading';
 loading.innerHTML='<p>Loading</p><p>Twin guide</p>';sheet.append(loading);
 window.__overexile.setGamePanel(null);
};
window.savedSlow=()=>{
 const now=Date.now;Date.now=()=>now()+8100;
 try{window.__overexile.setGamePanel(null)}finally{Date.now=now}
};
window.inspectSavedFailure=()=>{
 const notice=sheet.isConnected&&sheet.querySelector('[data-overexile-build-error]');
 return {row:notice?.previousElementSibling?.dataset.buildKey||null,actions:window.savedActions,
  message:notice?notice.querySelector('[role=alert]').textContent:'',toast:!!document.querySelector('[data-testid=toast]'),
  waiting:!!document.querySelector('[data-overexile-build-wait]'),open:sheet.isConnected};
};
window.savedToast('Twin guide');sheet.querySelector('[data-build-key="cloud:b"] [data-testid=builds-load]').click();
"""

def saved_failure(**fields):
    def check(snapshot):
        state=snapshot["savedFailure"]
        assert all(state.get(key)==value for key,value in fields.items()),state
    return check

saved_build_checks=[
    ("a saved-row open ignores prior errors even when two builds share a title",
     SAVED_FAILURE_SETUP,saved_failure(row=None,actions=["open cloud:b"])),
    ("a different operation's error leaves the saved row alone",
     "document.querySelector('[data-testid=toast]').remove();window.savedToast('Other guide',true)",saved_failure(row=None,toast=False)),
    ("the real load failure stays next to its exact cloud row after its toast expires",
     "window.savedToast('Twin guide',true)",saved_failure(row="cloud:b",toast=False)),
    ("Versions opens that same saved build’s native history",
     "window.savedAction('Versions')",saved_failure(row="cloud:b",actions=["open cloud:b","versions cloud:b"])),
    ("Retry reopens the same row and clears its old error",
     "window.savedAction('Retry')",saved_failure(row=None,actions=["open cloud:b","versions cloud:b","open cloud:b"])),
    ("a second failure leaves the original code import available",
     "window.savedToast('Twin guide',true)",saved_failure(row="cloud:b")),
    ("Import invokes the planner’s build import",
     "window.savedAction('Import')",saved_failure(actions=["open cloud:b","versions cloud:b","open cloud:b","import"])),
    ("selecting a different saved row discards the previous failure",
     "document.querySelector('[data-build-key=\"local:a\"] [data-testid=builds-load]').click()",saved_failure(row=None)),
    ("a generic connection error cannot attach to a device build","window.savedToast(null,true)",saved_failure(row=None)),
    ("a disconnected cold cloud build keeps its own error after the toast expires",
     "document.querySelector('[data-build-key=\"cloud:b\"] [data-testid=builds-load]').click();window.savedToast(null,true)",
     saved_failure(row="cloud:b",toast=False,message="Solved Exile couldn’t retrieve “Twin guide”. Check your connection and try again.")),
    ("there is no duplicate retry while the cloud request is in flight",
     "window.savedAction('Retry');window.savedLoading()",saved_failure(row=None,waiting=False)),
    ("a long cloud read provides the planner’s own close action","window.savedSlow()",saved_failure(waiting=True)),
    ("finishing the native open clears the wait alongside its loading mask",
     "document.querySelector('[data-testid=observatory-loading]').remove()",saved_failure(row=None,waiting=False)),
    ("closing a subsequent slow read delegates to the planner",
     "document.querySelector('[data-build-key=\"cloud:b\"] [data-testid=builds-load]').click();window.savedLoading();window.savedSlow();document.querySelector('[data-overexile-build-wait] button').click()",
     saved_failure(row=None,waiting=False,open=False)),
]

# Solved Exile mounts each sheet in a sibling body portal. Its modal manager
# gives pointer and keyboard ownership to the portal with the higher z-index.
REALM_CHOICE_SETUP = """
document.querySelector('[data-testid=observatory]')?.remove();
function portal(z,inner) {
  const host=document.createElement('div');
  host.setAttribute('data-modal-action-host','');
  host.style.cssText='position:fixed;inset:0;display:grid;place-items:center;z-index:'+z;
  host.innerHTML=inner;document.body.append(host);
  return host;
}
const library=portal(210,'<div role="dialog" data-testid="observatory"><button>My builds</button></div>');
const prompt=portal(200,'<div role="dialog"><button data-testid="ptr-choice-open-live">Switch to Live</button></div>');
const choice=prompt.querySelector('button');
window.inspectRealmChoice=()=>{
  const rect=choice.getBoundingClientRect();
  return {reachable:document.elementFromPoint(rect.x+rect.width/2,rect.y+rect.height/2)===choice,
    priority:Number(getComputedStyle(prompt).zIndex)>Number(getComputedStyle(library).zIndex),
    normal:getComputedStyle(prompt).zIndex==='200'};
};
window.closeRealmLibrary=()=>library.remove();
"""

def realm_choice(**expected):
    def check(snapshot):
        actual=snapshot["realmChoice"]
        assert all(actual[k]==v for k,v in expected.items()),actual
    return check

realm_choice_checks=[
    ("the right-hand Open reports a failure on its currently selected row",
     SAVED_FAILURE_SETUP+"""
     sheet.querySelector('[data-build-key="local:a"]').setAttribute('aria-selected','true');
     const open=document.createElement('button');open.dataset.testid='builds-detail-open';
     open.textContent='Open';sheet.append(open);open.click();window.savedToast('Twin guide',true);
     """,saved_failure(row="local:a")),
    ("the realm prompt receives the click above My builds", REALM_CHOICE_SETUP,
     realm_choice(reachable=True,priority=True)),
    ("a realm prompt outside My builds keeps the site's normal layer","window.closeRealmLibrary()",
     realm_choice(reachable=True,normal=True)),
]

def current_config(state):
    settings_section(state)
    assert state["s"]["interactive"]
    assert state["configPicker"]["options"] == ["general", "notes", "party"]
    assert state["configPicker"]["value"] == "general", state["configPicker"]


def assert_native_config(state, value):
    picker = state["configPicker"]
    assert picker["value"] == value and picker["nativeChanges"] == ["notes"], picker


def compare_ready(state):
    snap = state["s"]
    assert state["activeTab"] == "compare" and snap["mode"] == "planner"
    assert snap["interactive"] and covers(snap["rects"], 550, 300)


def current_tree(state):
    snap = state["s"]
    assert snap["tree"] and snap["mode"] == "game", (snap["mode"], snap["tree"])
    sliding_switch(state, True)
    assert not covers(snap["rects"], 550, 300) and covers(snap["rects"], 20, 20)
    assert state["switchAdjacent"] and state["switchHit"] and state["reload"]["hit"]


def staff_trade(state):
    item = state["tradeItem"]
    assert item["base"] == "Chiming Staff", item
    assert item["league"] == "Hardcore", item
    assert item["unmatched"] == [], item
    assert [(s["id"], s["value"]["min"]) for s in item["stats"]] == [
        ("explicit.stat_2231156303", 149), ("explicit.stat_3278136794", 28),
        ("explicit.stat_1545858329", 5), ("explicit.stat_293638271", 91),
    ], item


def unique_trade(state):
    item = state["tradeItem"]
    assert (item["name"], item["base"], item["rarity"]) == ("Wanderlust", "Wrapped Sandals", "unique"), item
    assert item["league"] == "Standard", item
    assert [(s["id"], s["value"]["min"]) for s in item["stats"]] == [
        ("implicit.stat_3299347043", 8), ("explicit.stat_2250533757", 20),
    ], item
    assert item["unmatched"] == [], item


def recipe_trade(state):
    item = state["tradeItem"]
    assert item["base"] == "Sapphire" and item["unmatched"] == [], item
    assert item["stats"] == [{"id": "explicit.stat_1782086450"}], item


trade_checks = [
    ("mount the current Solved Exile Chiming Staff inspector", """
     history.replaceState(null,'','/poe2');window.__overexile.setGame('poe2');window.__overexile.setMode('planner');
     localStorage.removeItem('se:lab:trade');
     const trade=document.createElement('div');trade.id='tabpanel-trade';
     trade.innerHTML='<section data-testid="trade-listing-filters">'+
       '<div><select aria-label="Ligue"><option value="Standard">Standard</option>'+
       '<option value="Hardcore" selected>Hardcore</option></select></div>'+
       '<div><select aria-label="Listings"><option value="securable">Instant buyout</option></select></div></section>';
     document.body.append(trade);
     const card=document.createElement('div');card.dataset.testid='inspector-item';
     const mods=[
       ['explicit.stat_2231156303','#% increased Lightning Damage','149% increased Lightning Damage'],
       ['explicit.stat_3278136794','Gain #% of Damage as Extra Lightning Damage','Gain 28% of Damage as Extra Lightning Damage'],
       ['explicit.stat_1545858329','# to Level of all Lightning Spell Skills','+5 to Level of all Lightning Spell Skills'],
       ['explicit.stat_293638271','#% increased chance to Shock','91% increased chance to Shock'],
     ];
     const catalogue=mods.concat([
       ['implicit.stat_3299347043','+# to maximum Life'],
       ['explicit.stat_2250533757','#% increased Movement Speed'],
     ]);
     catalogue.push(['explicit.stat_1782086450','#% faster start of Energy Shield Recharge']);
     window.fetch=async url=>new Response(JSON.stringify(String(url).endsWith('/mods-jewel.json')?
       [{id:'JewelEnergyShieldDelay',stat_lines:['(10-15)% faster start of Energy Shield Recharge']}]:
       {mods:catalogue.map(([id,t])=>({id,t}))}));
     card.innerHTML='<div data-rarity="rare"><p class="tt-title">Chiming Staff</p><div class="tt-body"><div data-testid="tt-explicit-lines">'+
       mods.map(([,,text])=>'<p class="tt-line text-rarity-magic"><span class="se-mod-inspectable-text">'+text+
       '</span><button data-testid="mod-line-hotspot">Δ</button></p>').join('')+
       '</div></div></div><div><button data-testid="inspector-item-trade" aria-label="Find upgrades"></button>'+
       '<button data-testid="inspector-item-copy" aria-label="Copy item"></button></div>';
     card.id='trade-test-inspector';document.body.append(card);""", lambda s: None),
    ("Trade sits beside Copy and preserves the site's Find upgrades action", """
     const card=document.getElementById('trade-test-inspector');
     const trade=card.querySelector('[data-testid="inspector-item-copy"] + [data-overexile-item-trade]');
     if (trade?.textContent!=='Trade' || card.querySelectorAll('[data-overexile-item-trade]').length!==1 ||
         !card.querySelector('[data-testid="inspector-item-trade"][aria-label="Find upgrades"]'))
       throw Error('Expected one OverExile Trade button beside Copy and a separate Find upgrades button');
     trade.focus();""", lambda s: None),
    ("Trade sends the live Market league and all four Chiming Staff modifiers without saved preferences", "@button-enter", staff_trade),
    ("switch the inspector to a unique item with advanced details visible", """
     const request=window.messages.filter(m=>m.type==='item-trade').at(-1).request;
     window.__overexile.tradeFinished(request,null);
     document.querySelector('#tabpanel-trade select').remove();
     localStorage.setItem('se:lab:trade',JSON.stringify({leagues:{poe2:'Standard',poe1:'Hardcore'}}));
     const card=document.getElementById('trade-test-inspector'),frame=card.querySelector('[data-rarity]');
     frame.dataset.rarity='unique';
     frame.innerHTML='<p class="tt-title">Wanderlust</p><p class="tt-subtitle">Wrapped Sandals</p><div class="tt-body">'+
       '<div data-testid="tt-implicit-group"><p class="tt-line"><span class="se-mod-inspectable-text">+8 to maximum Life</span></p></div>'+
       '<div data-testid="tt-unique-group"><p class="tt-line"><span class="se-mod-inspectable-text">20<span class="tt-mod-range">(15–25)</span>% increased <span data-testid="mod-keyword">Movement Speed</span></span><button>Δ</button></p>'+
       '<p class="tt-line"><button data-testid="mod-line-toggle" aria-checked="false">91% increased chance to Shock</button></p></div></div>';
     card.querySelector('[data-overexile-item-trade]').focus();""", lambda s: None),
    ("Trade falls back to the saved league and sends only enabled implicit and unique rolls", "@button-enter", unique_trade),
    ("inspect the second of two same-name Sapphire recipes", r"""
     const request=window.messages.filter(m=>m.type==='item-trade').at(-1).request;
     window.__overexile.tradeFinished(request,null);
     const card=document.getElementById('trade-test-inspector'),frame=card.querySelector('[data-rarity]');
     const model={v:1,game:'poe2',token:'fixture',item_view:'fixture',meta:{meta:{poe2_items:[
       [1,'Rarity: RARE\nSapphire\nSapphire\nCrafted: true\nPrefix: {range:0.5}None\nImplicits: 0'],
       [2,'Rarity: RARE\nSapphire\nSapphire\nCrafted: true\nPrefix: {range:0.5}JewelEnergyShieldDelay\nImplicits: 0']]}}};
     sessionStorage.setItem('solved_exile_poe2_model_v1',JSON.stringify(model));
     sessionStorage.setItem('solved_exile_poe2_display_v1',JSON.stringify({v:1,token:'fixture',item_view:'fixture',shown:{view:{reply:'view'}}}));
     frame.dataset.rarity='rare';frame.innerHTML='<p class="tt-title">Sapphire</p><div class="tt-body"><p data-testid="tooltip-item-class">Jewel</p></div>';
     const action=document.createElement('button');action.dataset.testid='items-text-stash-delete-2';card.append(action);
     card.querySelector('[data-overexile-item-trade]').focus();""", lambda s: None),
    ("Trade resolves only the selected jewel's declared recipe", "@button-enter", recipe_trade),
    ("move the selected recipe into an equipped socket", """
     const request=window.messages.filter(m=>m.type==='item-trade').at(-1).request;
     window.__overexile.tradeFinished(request,null);
     const card=document.getElementById('trade-test-inspector');
     card.querySelector('[data-testid="items-text-stash-delete-2"]').dataset.testid='items-text-unequip-Socket 7960';
     const row=document.createElement('div');row.dataset.dropSlot='Socket 7960';row.dataset.itemId='2';
     document.body.append(row);
     card.querySelector('[data-overexile-item-trade]').focus();""", lambda s: None),
    ("Trade finds the same recipe in the equipped item row", "@button-enter", recipe_trade),
    ("switch to an equipment layout that marks the matching stash row", """
     const request=window.messages.filter(m=>m.type==='item-trade').at(-1).request;
     window.__overexile.tradeFinished(request,null);
     const row=document.querySelector('[data-drop-slot="Socket 7960"]');delete row.dataset.itemId;
     row.dataset.testid='items-text-stash-slot-2';row.dataset.sameItem='true';
     document.querySelector('#trade-test-inspector [data-overexile-item-trade]').focus();""", lambda s: None),
    ("Trade recovers the exact item from its linked stash row", "@button-enter", recipe_trade),
    ("a direct search link becomes available in the action bar", """
     window.__overexile.tradeFinished(window.messages.filter(m=>m.type==='item-trade').at(-1).request,null);
     const link=document.createElement('a');
     link.href='https://www.pathofexile.com/trade2/search/poe2/Standard/example';
     document.querySelector('#trade-test-inspector [data-testid="inspector-item-copy"]').after(link);""", lambda s: None),
    ("a direct trade search link suppresses the duplicate action", """
     const card=document.getElementById('trade-test-inspector');
     if (card.querySelector('[data-overexile-item-trade],[data-overexile-trade-error]'))
       throw Error('Duplicate Trade action');
     card.remove();""", lambda s: None),
]

if "--current-toolbar-only" in sys.argv:
    # The site now nests its build tablist in a second row and uses generated
    # classes. Its toolbar test ID, tab roles and controlled panel IDs remain.
    for old, new in [("desk-toolbar", "fixture-header"), ("desk-seg", "fixture-tabs"),
                     ("desk-tb-l", "fixture-left"), ("desk-tb-r", "fixture-right")]:
        FIXTURE = FIXTURE.replace(old, new)
    FIXTURE = FIXTURE.replace('<header class="fixture-header">','<header data-testid="desk-toolbar" class="fixture-header">')
    FIXTURE = FIXTURE.replace("</body>", """<script>
        const h=document.querySelector('header'), nav=h.querySelector('nav');
        const actions=document.createElement('div'), sections=document.createElement('div');
        actions.style.cssText='display:flex;width:100%'; sections.style.width='100%';
        actions.append(h.firstElementChild,h.lastElementChild);sections.append(nav);h.append(actions,sections);
        h.style.cssText='height:76px;flex-direction:column;align-items:stretch;gap:0';
        for (const tab of nav.querySelectorAll('[role=tab]')) tab.setAttribute('aria-controls','tabpanel-'+tab.dataset.deskView);
        const compare=document.createElement('div');
        compare.id='tabpanel-compare';compare.hidden=true;
        compare.innerHTML='<textarea aria-label="Build link or code"></textarea><button disabled>Compare</button>';
        const main=document.querySelector('main');main.append(compare);
        nav.addEventListener('click',event=>{
          const tab=event.target.closest('[role=tab]');
          if (!tab) return;
          compare.hidden=tab.dataset.deskView!=='compare';
          if (!compare.hidden) {
            main.dataset.deskTab='compare';
            document.querySelector('#tabpanel-tree').hidden=true;
          }
        });
        const index=document.querySelector('[data-testid=config-section-index]'), picker=document.createElement('select');
        picker.dataset.testid='config-section-select';
        for (const value of ['general','notes','party']) picker.add(new Option(value,value));
        index.before(picker);
        const nativeChanges=[];
        picker.addEventListener('change',()=>nativeChanges.push(picker.value));
        window.chooseConfig=value=>{
          picker.value=value;
          for (const type of ['input','change']) picker.dispatchEvent(new Event(type,{bubbles:true}));
        };
        window.inspectConfigPicker=()=>({options:Array.from(picker.options,o=>o.value),value:picker.value,nativeChanges});
    </script></body>""")
    checks = [
        ("current toolbar keeps the central tree click-through and its switch on the navigation row", "", current_tree),
        ("the Settings shortcut leaves the compact Config picker intact", OPEN_SETTINGS, current_config),
        ("closing Settings restores the click-through tree", CLOSE_SETTINGS, current_tree),
        ("the narrow Config picker still belongs to Solved Exile",
         "document.querySelector('#tab-config').click();window.chooseConfig('notes')", lambda s: assert_native_config(s, "notes")),
        ("the switch returns from Config to the click-through game tree", TREE_TOGGLE, current_tree),
        ("Compare opens with the build link field as its only enabled control",
         "document.querySelector('#tab-compare').click()", compare_ready),
        ("the switch returns from Compare to the game tree", TREE_TOGGLE, current_tree),
    ] + game_guide_checks
elif "--poe1-only" in sys.argv:
    checks=poe1_game_checks+browser_transfer_checks
elif "--browser-transfer-only" in sys.argv:
    checks=browser_transfer_checks
elif "--realm-choice-only" in sys.argv:
    checks=realm_choice_checks
elif "--saved-builds-only" in sys.argv:
    checks=saved_build_checks+realm_choice_checks
elif "--mobalytics-only" in sys.argv:
    checks=mobalytics_checks
elif "--game-guides-only" in sys.argv:
    checks=game_guide_checks
elif "--trade-only" in sys.argv:
    checks=trade_checks
elif "--consent-only" in sys.argv:
    checks=consent_checks+popup_checks
elif "--edge-clip-only" in sys.argv:
    checks=edge_clip_checks
elif "--source-selection-only" in sys.argv:
    checks=source_selection_checks
elif "--ascendancy-guide-only" in sys.argv:
    checks=ascendancy_guide_checks
elif "--author-loadouts-only" in sys.argv:
    checks=author_loadout_checks
elif "--guidance-only" in sys.argv:
    checks=guidance_checks
elif "--next-passives-only" in sys.argv:
    checks=passive_checks
elif "--paste-only" in sys.argv:
    checks=paste_checks
elif "--node-search-only" in sys.argv:
    checks=node_search_checks
elif "--update-only" in sys.argv:
    checks=update_checks
elif "--version-only" in sys.argv:
    checks=version_checks
elif "--panel-opacity-only" in sys.argv:
    checks=panel_opacity_checks
elif "--tooltip-only" in sys.argv:
    checks=tooltip_checks
elif "--layout-only" in sys.argv:
    checks=layout_checks+tooltip_checks
elif "--themes-only" in sys.argv:
    checks=theme_checks
elif "--camera-sync-only" in sys.argv:
    checks=camera_checks
elif "--toolbar-only" in sys.argv:
    checks=startup_checks+toolbar_checks
elif "--locale-only" in sys.argv:
    def localized(code, draft=None):
        def verify(state):
            assert state["s"]["locale"] == code, state["s"]["locale"]
            labels = ["Reload OverExile", "Report bug", "Panel opacity", "Highlight planned passives in PoE2",
                      "Draw unallocated nodes and their paths in the Needs allocation color alongside the in-game guide.", "Show ascendancy card"]
            expected = [OVERLAY_LOCALES.get(code, {}).get(key, key) for key in labels]
            assert state["languageLabels"] == expected, state["languageLabels"]
            if draft:
                assert state["languageDraft"] == draft, state["languageDraft"]
        return verify

    checks = [("the saved interface language is used on first open", OPEN_SETTINGS, localized("fr"))]
    draft = "https://example.test/guide-draft"
    for code in [*OVERLAY_LOCALES, "en"]:
        action = ("document.querySelector('[data-overexile-track-url]').value="+json.dumps(draft)+";"
                  "document.documentElement.lang="+json.dumps(code)+";"
                  "dispatchEvent(new CustomEvent('se:localechange',{detail:document.documentElement.lang}));"
                  "dispatchEvent(new CustomEvent('se:gamelocalechange',{detail:'ja'}));")
        checks.append((code+" updates existing controls and preserves the edit", action, localized(code, draft)))
    checks.append(("the HTML language fallback also updates detached controls", "document.documentElement.lang='zh-Hant-HK'", localized("zh-TW", draft)))
    german, japanese = OVERLAY_LOCALES["de"], OVERLAY_LOCALES["ja"]
    checks += [
        ("guide import uses the selected language for its own summary and help",
         "document.documentElement.lang='de';"+MOBA_SETUP,
         moba_expect(summary=german["Import a guide"],helpName=german["Supported guide sites"])),
        ("open guide help keeps the publishers' names during a language change",
         """const guide=document.querySelector('[data-overexile-guide]');guide.open=true;
         guide.querySelector('[data-overexile-guide-help]').click();document.documentElement.lang='ja';""",
         moba_expect(helpOpen="true",sources=[[s["name"],japanese[s["help"]]] for s in GUIDE_SOURCES])),
    ]
elif "--passive-shortcut-only" in sys.argv:
    def hidden(expected):
        def check_hide(state):
            assert state["hideSent"] == expected, (state["activeTab"], state["hideSent"])
        return check_hide
    checks = [
        ("prepare the existing Game tree", "window.__overexile.setMode('game');window.__overexile.setGamePanel(null,1,1);document.activeElement.blur()", game),
        ("bare Escape dismisses the displayed passive tree", "@escape", hidden(True)),
        ("prepare the site's node search", "window.messages=window.messages.filter(m=>m.type!=='hide');const search=document.createElement('input');document.querySelector('#fixture-tree-search').after(search);search.focus();if(document.activeElement!==search)throw Error('search did not take focus')", hidden(False)),
        ("the site receives Escape in its node-search field", "@escape", hidden(False)),
        ("prepare a site dialog", "document.activeElement.blur();document.querySelector('#dialoghost').hidden=false", hidden(False)),
        ("an open site dialog owns Escape", "@escape", hidden(False)),
        ("prepare the planner passive tab", "document.querySelector('#dialoghost').hidden=true;window.__overexile.setMode('planner');document.activeElement.blur()", hidden(False)),
        ("bare Escape also dismisses the planner passive tab", "@escape", hidden(True)),
    ]
elif "--native-tree-only" in sys.argv:
    checks=native_tree_checks
else:
    checks[0:0] = theme_checks
    checks.extend(consent_checks+popup_checks+native_tree_checks)
    checks.extend(camera_checks+layout_checks+tooltip_checks+version_checks+panel_opacity_checks+update_checks+edge_clip_checks+source_selection_checks+ascendancy_guide_checks+author_loadout_checks+passive_checks+guidance_checks+node_search_checks+paste_checks+game_guide_checks+mobalytics_checks+saved_build_checks+realm_choice_checks+poe1_game_checks+browser_transfer_checks)

    checks.extend(trade_checks)

# The live server renders a loading shell before React mounts the planner.
# Retain fixture listeners while withholding its app DOM for the first frame.
FIXTURE=FIXTURE.replace("</body>", """<script>
const siteContent=document.createDocumentFragment();
siteContent.append(...document.body.childNodes);
setTimeout(()=>{
  window.bridgeModifiedLoadingShell=!!document.querySelector('[data-overexile-style],[data-overexile-markers]');
  document.body.append(siteContent);
},130);
</script></body>""")

def hydrated(state):
    assert state["beforeMount"] is False, "Bridge changed the site's loading shell before hydration"
    assert state["s"]["interactive"],state["s"]

checks.insert(0,("the client mounts its own loading shell before overlay regions are published","",hydrated))

checks.insert(1,("Current has a separate column and preserves planner number positions", """
const panes=document.createElement('div');
panes.className='desk-panes';
panes.style.cssText='position:fixed;left:0;top:0;width:900px;display:grid;--desk-sw:300px;--desk-sg:1px;--desk-ig:0px;--desk-iw:0px';
const sheet=document.createElement('style');
sheet.textContent='.desk-panes[data-column-test]{grid-template-columns:var(--desk-sw) var(--desk-sg) minmax(0,1fr) var(--desk-ig) var(--desk-iw)} [data-column-test] .desk-side-in{width:var(--desk-sw)}';
panes.dataset.columnTest='';
panes.innerHTML='<aside class="desk-side-pane" data-open style="width:auto;min-width:0"><div class="desk-side-in"><div data-testid="stats-sidebar"><div class="hero">Skill DPS</div><div data-sidebar-stat-row style="display:flex;justify-content:space-between"><span>Crit chance</span><b>19.90%</b></div></div></div></aside>';
document.head.append(sheet);document.body.append(panes);
try {
  const row=panes.querySelector('[data-sidebar-stat-row]'), number=row.querySelector('b'), hero=panes.querySelector('.hero');
  const right=e=>e.getBoundingClientRect().right, original=right(number), nativeWidth=right(panes.firstElementChild);
  hero.dataset.overexileCurrentHeading='';
  const add=(parent,kind)=>{const c=document.createElement('span');c.dataset.overexileCurrentCell=kind;parent.append(c);return c};
  const header=add(hero,'headline'), delta=add(row,'row');
  for (const text of ['+1','-123,456','']) {
    delta.textContent=text;
    if (Math.abs(original-right(number))>1 || delta.getBoundingClientRect().left<original ||
        Math.abs(right(delta)-right(header))>1 || right(delta)>right(panes.firstElementChild)+1)
      throw Error('Planner number or Current column moved: '+[original,right(number),right(header),right(delta)]);
  }
  const side=panes.querySelector('[data-testid="stats-sidebar"]');
  for (const [paper,ink,font] of [['#eee','#171717','17px serif'],['#181818','#ddd','14px monospace']]) {
    side.style.backgroundColor=paper;side.style.color=ink;side.style.font=font;
    const theme=getComputedStyle(side), cell=getComputedStyle(delta), shade=getComputedStyle(side,'::after');
    if (cell.fontFamily!==theme.fontFamily || cell.fontSize!==theme.fontSize ||
        shade.backgroundColor!=='rgba(0, 0, 0, 0.12)' || shade.pointerEvents!=='none')
      throw Error('Current did not follow the sidebar theme');
  }
  panes.firstElementChild.removeAttribute('data-open');panes.style.setProperty('--desk-sw','0px');
  if (panes.firstElementChild.offsetWidth>1) throw Error('Collapsed sidebar still reserves Current');
  if (nativeWidth!==300) throw Error('Invalid sidebar baseline');
} finally {panes.remove();sheet.remove()}
""",lambda state: None,0))

def current_toggle_works(state):
    assert state["actionResult"] is True, state["actionResult"]

checks.insert(2,("the native-style Skill DPS button toggles only Current and preserves focus and preference", """
window.actionResult='waiting';
(async()=>{
 const data=new Map(),host=document.createElement('div');
 host.innerHTML='<button data-testid="desk-toggle-side" class="site-panel-icon" aria-pressed="true"><svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="2"/><path d="M9 3v18"/></svg></button><div data-testid="stats-sidebar"><div data-testid="sidebar-hero-card"><div class="desk-hd-top" style="display:flex"><span>Skill DPS</span></div><span data-testid="desk-hero-dps" data-dps-value="100">100</span></div><div data-sidebar-stat-row data-breakdown-keys="Str" data-breakdown-shown="5"><span>Str</span><b>5</b></div></div>';
 document.body.append(host);
 const spinner=document.createElement('style');spinner.textContent='.desk-hd-top:has(> [data-overexile-current-toggle])::after{content:"";width:12px;height:12px;order:1}';host.append(spinner);
 const resistance=document.createElement('div');
 resistance.setAttribute('data-sidebar-stat-row','');
 resistance.dataset.breakdownKeys='LightningResist';
 resistance.dataset.breakdownShown='28';
 resistance.innerHTML='<span>Lightning</span><b>28%</b>';
 host.querySelector('[data-testid="stats-sidebar"]').append(resistance);
 const localStorage={getItem:k=>data.get(k),setItem:(k,v)=>data.set(k,v)}, profile={code:'x',base:{weapon:1,
   player:{Str:8,LightningResist:75,LightningResistOverCap:14}},effects:[],name:'Example',fetched:Date.now()};
 const w={document:{createElement:t=>document.createElement(t),querySelector:s=>host.querySelector(s),querySelectorAll:s=>host.querySelectorAll(s)},localStorage,
   Date,AbortController,addEventListener(){},setTimeout:setTimeout.bind(window),clearTimeout:clearTimeout.bind(window),__seModel:{loaded:true,rev:2,replyRev:2}};
 const who={account:'A',name:'Example'};
 const api={engine:()=>({}),selection:()=>null,roster:async()=>({active:who,characters:[who]}),character:async()=>({}),snapshot:async()=>({...profile,whoKey:'example'}),save:async()=>{}};
 w.__seModel.stats={poe2_display_stats:[{id:'player:0',key:'LightningResist',actor:'player',value:28}]};
 api.presentation=async()=>({player:[{stat:'LightningResist',fmt:'d%%',overCapStat:'LightningResistOverCap'}]});
 const create=()=>window.fixtureCharacterComparison(w,()=>'poe2',{t:k=>k,bind:(e,k,s)=>e[k]=s,locale:'en'},()=>{},x=>x,{},api);
 const button=()=>host.querySelector('[data-overexile-current-toggle]'),delta=()=>host.querySelector('[data-overexile-current-cell=row]');
 let ui=create();
 try {
   ui.setPresence(true);await new Promise(r=>setTimeout(r,20));
   if (delta()?.textContent!=='+3' || button()?.getAttribute('aria-expanded')!=='true') throw Error('Missing open toggle');
   const lightning=resistance.querySelector('[data-overexile-current-cell]');
   if (lightning?.textContent!=='+47' || !lightning.getAttribute('aria-label')?.endsWith('75% (+14%)'))
     throw Error('Compact resistance row lost its cap or counted excess resistance in the difference');
   delete resistance.dataset.breakdownKeys;
   delete resistance.dataset.breakdownShown;
   resistance.dataset.row='player:0';
   ui.mount();
   if (resistance.querySelector('[data-overexile-current-cell]')?.textContent!=='+47')
     throw Error('Missing comparison for a stat identified by calculation row ID');
   delete resistance.dataset.row;
   resistance.querySelector('span').setAttribute('data-resist-label','');
   resistance.querySelector('span').style.setProperty('--row-ink','var(--wb-light)');
   ui.mount();
   if (resistance.querySelector('[data-overexile-current-cell]')?.textContent!=='+47')
     throw Error('Missing comparison for compact Lightning resistance');
   const b=button(),native=host.querySelector('[data-testid="desk-toggle-side"]'),heading=host.querySelector('.desk-hd-top');
   if (b.parentElement!==heading || !b.querySelector('svg')?.isEqualNode(native.firstElementChild) ||
       !b.classList.contains('site-panel-icon') || Math.abs(b.getBoundingClientRect().right-heading.getBoundingClientRect().right)>1)
     throw Error('The panel icon must match Solved Exile and sit at the right edge of Skill DPS');
   b.focus();b.click();
   if (delta() || button()!==b || document.activeElement!==b || host.querySelector('b').textContent!=='5') throw Error('Collapse disturbed planner or focus');
   if (native.getAttribute('aria-pressed')!=='true' || b.getAttribute('aria-expanded')!=='false') throw Error('Toggled the original sidebar');
   const replacement=heading.cloneNode(false);replacement.textContent='Skill DPS';heading.replaceWith(replacement);ui.mount();
   if (button()?.parentElement!==replacement || host.querySelectorAll('[data-overexile-current-toggle]').length!==1) throw Error('Lost or duplicated button on header replacement');
   ui.setPresence(false);ui=create();ui.setPresence(true);await new Promise(r=>setTimeout(r,20));
   if (button()?.getAttribute('aria-expanded')!=='false' || delta()) throw Error('Lost preference on remount');
   button().click();
   if (button().getAttribute('aria-expanded')!=='true' || delta()?.textContent!=='+3') throw Error('Failed to reopen');
   window.actionResult=true;
 } finally {ui.setPresence(false);host.remove()}
})().catch(e=>window.actionResult=e.message);
""",current_toggle_works,300))

checks.insert(3,("Current tooltips keep snapshot totals and ignore late breakdowns after a selection or dismissal", """
window.actionResult='waiting';
(async()=>{
  const host=document.createElement('div'), first=document.createElement('span'), second=document.createElement('span');
  host.style.cssText='position:fixed;top:50px;left:40px';host.append(first,second);document.body.append(host);
  first.textContent='+2';second.dataset.overexileCurrentCell='row';second.style.minWidth='20px';
  let resolveFirst;
  const renderer={styles:{},tr:s=>s,createRoot:el=>({render:v=>el.textContent=v,unmount:()=>el.replaceChildren()}),
    content:(spec,sheet)=>({body:sheet?.detail})};
  const tips=window.fixtureCharacterTooltip(window,{t:s=>s},async()=>renderer);
  const spec={actor:'player',source:{},keys:['Str'],label:'Strength',value:9,display:'9'};
  const card=()=>document.querySelector('[data-overexile-current-tip]'), tick=()=>new Promise(r=>setTimeout(r,0));
  try {
    tips.bind(first,spec,()=>new Promise(r=>resolveFirst=r),'Ranger');
    tips.bind(second,{...spec,value:7,display:'7'},async()=>({detail:'Character gear'}),'Ranger');
    first.click();await tick();
    if (card()?.querySelector('[data-testid="stat-rollup-total"] > div')?.textContent!=='Strength9') throw Error('The pending tip must show the actual value');
    first.click();second.focus();second.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}));await tick();
    resolveFirst({detail:'Obsolete gear'});await tick();
    if (second.textContent!=='' || !card()?.textContent.includes('Character gear') || card().textContent.includes('Obsolete')) throw Error('A stale read replaced an equal-value tooltip');
    if (second.getAttribute('aria-describedby')!==card().id) throw Error('Missing keyboard description');
    second.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
    if (card() || second.hasAttribute('aria-describedby')) throw Error('Escape left the tooltip open');
    second.click();await tick();tips.forget(second);
    if (card() || second.hasAttribute('tabindex')) throw Error('A removed comparison is still interactive');
    window.actionResult=true;
  } finally {tips.close();host.remove()}
})().catch(e=>window.actionResult=e.message);
""",current_toggle_works,300))

seed_state = {
    "solved_exile_poe2_active_build": {"id":"b_fixture","name":"Fixture build","scope":"local","sourceValue":"code:fixture","libraryCode":"SEB1:fixture"},
    "solved_exile_poe2_builds_v1": [{"id":"b_fixture","name":"Fixture build","code":"SEB1:fixture"}],
    "solved_exile_poe2_model_v1": {"v":1,"game":"poe2","token":"model-fixture","item_view":"item-fixture","savedSource":"code:fixture"},
    "solved_exile_poe2_display_v1": {"v":1,"token":"model-fixture","item_view":"item-fixture","shown":{"view":{"reply":"view","game":2,"ascend":0,"tree_version":5,"nodes":[11,19],"node_modes":[]}}}
}
seed_values = {k:json.dumps(v) for k,v in seed_state.items()}
seed_values["overexile:initial-build-pending"] = "b_fixture"
seed_script = ("for(const [key,value] of Object.entries(" + json.dumps(seed_values) +
               "))localStorage.setItem(key,value);window.__overexileInitialBuild='b_fixture';")

app = Gtk.Window()
app.set_default_size(1100, 740)
context = WebKit2.WebContext.new_ephemeral()
view = WebKit2.WebView.new_with_context(context)
view.set_background_color(Gdk.RGBA(0, 0.6, 0.8, 1))
manager = view.get_user_content_manager()
companion=BRIDGE.parents[1]/"browser-import"
manager.add_script(WebKit2.UserScript.new(
    "(()=>{const module={exports:{}};"+(companion/"device-library.js").read_text()+"\n"+
    (companion/"collect.js").read_text()+"\n"+BRIDGE.with_name("import-builds.js").read_text()+
    "\nwindow.fixtureCollectBuilds=collectLocalBuilds;window.fixtureImportBuilds=importPlannerBuilds;})();",
    WebKit2.UserContentInjectedFrames.TOP_FRAME, WebKit2.UserScriptInjectionTime.START, None, None))
manager.add_script(WebKit2.UserScript.new(
    seed_script + (GEM_FIXTURE if game_guide_checks[0] in checks else "") +
    ("localStorage.setItem('se:locale','fr');" if "--locale-only" in sys.argv else "") +
    # Moving controls into a crowded toolbar must finish on an idle page.
    ("window.setInterval=()=>0;" if "--version-only" in sys.argv else "") +
    "window.messages=[];window.__overexileChannel='a'.repeat(64);window.ipc={postMessage(s){window.messages.push(JSON.parse(s));}};" +
    "window.__overexileVersion='4.12.3-dev.2';" +
    ("window.__overexileReleaseCapture=true;" if any(flag in sys.argv for flag in
      ("--passive-shortcut-only","--next-passives-only","--guidance-only")) else "") +
    ("window.__overexileStartMode='planner';" if "--planner" in sys.argv else "") +
    ("window.__overexileCameraSyncEnabled=true;" if "--camera-sync-only" in sys.argv else ""),
    WebKit2.UserContentInjectedFrames.TOP_FRAME,
    WebKit2.UserScriptInjectionTime.START, None, None,
))
manager.add_script(WebKit2.UserScript.new(
    "(()=>{const overlayLocales="+json.dumps(OVERLAY_LOCALES)+";\nconst guideSources="+json.dumps(GUIDE_SOURCES)+";\n"+
    "const overexileIcon="+json.dumps(BRIDGE.with_name("overexile-icon.svg").read_text())+";\n"+
    (companion/"device-library.js").read_text()+"\n"+
    "\n".join(BRIDGE.with_name(name).read_text() for name in ("guide-history.js","guide-tracking.js","character-tooltip.js","missing-gems.js","character-profile.js","passive-scoring.js","guidance.js","character-comparison.js","mobalytics.js"))+"\n"+
    "window.fixtureProfile=characterProfiles;window.fixtureCharacterComparison=createCharacterComparison;window.fixtureCharacterTooltip=characterTooltip.controller;\n"+BRIDGE.read_text()+"\n})();", WebKit2.UserContentInjectedFrames.TOP_FRAME,
    WebKit2.UserScriptInjectionTime.START, None, None,
))
app.add(view)
app.show_all()


def fail(exc):
    errors.append(exc)
    Gtk.main_quit()
    return False


def trusted_input(action,point=None):
    # Real input is exclusively into this synthetic WebKit fixture on the
    # disposable Xvfb display. Never send anything to the user's desktop.
    assert Path(os.environ.get("XAUTHORITY","")).parent.name.startswith("xvfb-run.")
    assert Gdk.Display.get_default().get_name()==os.environ["DISPLAY"]
    x11=ctypes.CDLL("libX11.so.6")
    xtst=ctypes.CDLL("libXtst.so.6")
    x11.XOpenDisplay.argtypes=[ctypes.c_char_p]
    x11.XOpenDisplay.restype=ctypes.c_void_p
    dpy=x11.XOpenDisplay(os.environ["DISPLAY"].encode())
    assert dpy
    origin=view.get_window().get_origin()
    x,y=origin[-2],origin[-1]
    xtst.XTestFakeMotionEvent.argtypes=[ctypes.c_void_p,ctypes.c_int,ctypes.c_int,ctypes.c_int,ctypes.c_ulong]
    xtst.XTestFakeButtonEvent.argtypes=[ctypes.c_void_p,ctypes.c_uint,ctypes.c_int,ctypes.c_ulong]
    x11.XFlush.argtypes=[ctypes.c_void_p]
    x11.XCloseDisplay.argtypes=[ctypes.c_void_p]
    if action in ("@trusted-key","@import-paste-key","@guide-help-key","@guide-help-escape","@escape","@button-enter","@previous-loadout","@next-loadout"):
        x11.XKeysymToKeycode.argtypes=[ctypes.c_void_p,ctypes.c_ulong]
        x11.XKeysymToKeycode.restype=ctypes.c_uint
        xtst.XTestFakeKeyEvent.argtypes=[ctypes.c_void_p,ctypes.c_uint,ctypes.c_int,ctypes.c_ulong]
        if action=="@import-paste-key":
            # The selection owner and all key events live solely in the
            # verified Xvfb display. Never access an external clipboard.
            Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text(PRIVATE_PASTE_TEXT,-1)
            ctrl=x11.XKeysymToKeycode(dpy,0xffe3)
            key=x11.XKeysymToKeycode(dpy,ord('v'))
            assert ctrl and key
            for code,pressed in ((ctrl,1),(key,1),(key,0),(ctrl,0)):
                assert xtst.XTestFakeKeyEvent(dpy,code,pressed,0)
        else:
            view.grab_focus()
            keysym={"@button-enter":0xff0d,"@guide-help-key":0xff0d,"@escape":0xff1b,"@guide-help-escape":0xff1b,
                    "@previous-loadout":ord("["),"@next-loadout":ord("]")}.get(action,0xFFC5)
            key=x11.XKeysymToKeycode(dpy,keysym)
            assert key and xtst.XTestFakeKeyEvent(dpy,key,1,0)
            assert xtst.XTestFakeKeyEvent(dpy,key,0,0)
    else:
        px,py=point or {"@trusted-header-click":(50,22),"@trusted-wheel":(50,300)}.get(action,(550,300))
        assert xtst.XTestFakeMotionEvent(dpy,-1,x+round(px),y+round(py),0)
        if action not in ("@hover-toolbar-tooltip","@leave-toolbar-tooltip"):
            button=4 if action in ("@trusted-wheel","@trusted-center-wheel") else 1
            assert xtst.XTestFakeButtonEvent(dpy,button,1,0)
            assert xtst.XTestFakeButtonEvent(dpy,button,0,0)
    x11.XFlush(dpy)
    x11.XCloseDisplay(dpy)


def check(index):
    if index == len(checks):
        Gtk.main_quit()
        return False
    name, action, expected, *delay = checks[index]

    def after_action(v, result):
        try:
            v.evaluate_javascript_finish(result)
        except Exception as exc:
            return fail(exc)

        def after_wait():
            def read(v, result):
                try:
                    actual = json.loads(v.evaluate_javascript_finish(result).to_string())
                    expected(actual)
                    print("PASS", name, flush=True)
                except Exception as exc:
                    return fail(AssertionError(f"{name}: {exc}"))
                GLib.idle_add(check, index + 1)
            view.evaluate_javascript(capture, -1, None, None, None, read)
            return False

        GLib.timeout_add(delay[0] if delay else 400, after_wait)

    if action in ("@resize-viewport", "@restore-viewport", "@layout-narrow", "@update-width", "@update-wide"):
        app.resize({"@resize-viewport":1120,"@restore-viewport":1100,"@layout-narrow":900,"@update-width":update_test_width,"@update-wide":1440}[action],740)
        view.evaluate_javascript("'ok'", -1, None, None, None, after_action)
    elif action in ("@tree-tab-click","@reload-click","@hud-search-click","@hud-power-click","@hover-toolbar-tooltip","@import-toggle-click","@report-bug-click","@toolbar-bug-click","@moba-load","@moba-full","@moba-single","@items-guide-click","@skills-guide-click","@consent-decline","@consent-allow","@popup-dismiss","@popup-retry") or action.startswith("@guide-url:"):
        setup=""
        if action.startswith("@guide-url:"):
            setup="const url=document.querySelector('#overexile-guide-url');url.value="+json.dumps(action.removeprefix("@guide-url:"))+";url.dispatchEvent(new Event('input',{bubbles:true}));"
            action="@moba-load"
        selector={"@tree-tab-click":"#tab-tree","@reload-click":"[data-overexile-reload]","@hud-search-click":"#fixture-tree-search","@hud-power-click":"[data-testid=node-power-toggle]","@hover-toolbar-tooltip":"#tab-compare","@import-toggle-click":IMPORT_TOGGLE,"@report-bug-click":REPORT_BUG_SELECTOR,"@toolbar-bug-click":TOOLBAR_BUG_SELECTOR,
                  "@moba-load":"[data-overexile-guide-load]","@moba-full":"[data-overexile-guide-full]","@moba-single":"[data-overexile-guide-create]",
                  "@items-guide-click":"[data-overexile-guide-toggle][aria-controls=tabpanel-items]",
                  "@skills-guide-click":"[data-overexile-guide-toggle][aria-controls=tabpanel-skills]",
                  "@consent-decline":"[data-consent-toast] button:first-child","@consent-allow":"[data-consent-toast] button:last-child",
                  "@popup-dismiss":"[data-fixture-popup][data-testid=toast] button:last-child","@popup-retry":"#fixture-retry button"}[action]
        def located(v,result):
            try:
                point=json.loads(v.evaluate_javascript_finish(result).to_string())
                trusted_input(action,point)
            except Exception as exc:
                return fail(exc)
            view.evaluate_javascript("'ok'", -1, None, None, None, after_action)
        view.evaluate_javascript("(()=>{"+setup+"const r=document.querySelector("+json.dumps(selector)+").getBoundingClientRect();return JSON.stringify([r.x+r.width/2,r.y+r.height/2]);})()",-1,None,None,None,located)
    elif action=="@import-open-then-other":
        def located(v,result):
            try:
                toggle,other=json.loads(v.evaluate_javascript_finish(result).to_string())
                trusted_input("@import-toggle-click",toggle)
                def later():
                    trusted_input("@import-other-click",other)
                    view.evaluate_javascript("'ok'", -1, None, None, None, after_action)
                    return False
                GLib.timeout_add(60,later)
            except Exception as exc:
                return fail(exc)
        view.evaluate_javascript("(()=>{const p=e=>{const r=e.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]};return JSON.stringify([p(document.querySelector("+json.dumps(IMPORT_TOGGLE)+")),p(document.querySelector('#fixture-import-other'))]);})()",-1,None,None,None,located)
    elif action in ("@trusted-click", "@trusted-header-click", "@trusted-wheel", "@trusted-center-wheel", "@trusted-key", "@leave-toolbar-tooltip","@import-paste-key","@guide-help-key","@guide-help-escape","@escape","@button-enter","@previous-loadout","@next-loadout"):
        trusted_input(action)
        view.evaluate_javascript("'ok'", -1, None, None, None, after_action)
    else:
        view.evaluate_javascript("(()=>{"+action+";return 'ok';})()", -1, None, None, None, after_action)
    return False


def loaded(v, event):
    if event == WebKit2.LoadEvent.FINISHED:
        GLib.timeout_add(600, check, 0)


view.connect("load-changed", loaded)
scheduled_waits = sum(case[3] if len(case) > 3 else 400 for case in checks)
# Each check also runs an action and captures the DOM across the WebKit process boundary.
timeout_seconds = math.ceil((scheduled_waits + 150 * len(checks)) / 1000) + 35
GLib.timeout_add_seconds(max(120, timeout_seconds), lambda: fail(RuntimeError("WebKit fixture timed out")))
view.load_html(FIXTURE, "https://app.solvedexile.com/poe2")
Gtk.main()
if errors:
    raise errors[0]
