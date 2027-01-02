'use strict';
// Opt-in, signed-out UI smoke tests. Load the desktop injection in a fresh
// context so testing Appearance and importing a guide cannot edit a real build.
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {deflateSync}=require('node:zlib');
const {chromium}=require('playwright');
const read=file=>fs.readFileSync(path.resolve(__dirname,'..',file),'utf8');

// Follow the desktop concat! order, including the inline JSON and icon.
const source=read('src/desktop.rs').split('const PLANNER_BRIDGE:')[1].split('\n);')[0];
const bridge=Array.from(source.matchAll(/include_str!\("\.\.\/(.*?)"\)|("(?:[^"\\]|\\.)*")/g),
  ([,file,literal])=>file?read(file):JSON.parse(literal)).join('');

async function planner(t,game='poe2') {
  const browser=await chromium.launch({executablePath:process.env.OVEREXILE_CHROMIUM || undefined});
  t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width:1920,height:1080}});
  page.setDefaultTimeout(12000);
  const errors=[];
  page.on('pageerror',error=>errors.push(error.message));
  t.after(()=>assert.deepEqual(errors,[]));
  await page.addInitScript({content:`if (location.origin==='https://app.solvedexile.com') {
    localStorage.setItem('se:firstRunPromptDone','1');
    localStorage.setItem('se_save_local_chosen','1');
    window.__overexileStartMode='planner';
    window.__overexileVersion='0.0.0-test';
    window.ipc={postMessage(text){
      const message=JSON.parse(text);
      if (message.type==='snapshot') window.snapshot=message;
      else if (message.type==='mobalytics-load' || message.type==='item-trade') window[message.type]=message;
    }};
    ${bridge}
  }`});
  await page.goto('https://app.solvedexile.com/'+game,{waitUntil:'domcontentloaded',timeout:60000});
  await page.waitForFunction(()=>window.__seModel?.loaded && !window.__seModel.pending,undefined,{timeout:60000});
  const decline=page.getByText('No thanks',{exact:true});
  if (await decline.isVisible()) await decline.click();
  return page;
}

async function checkModes(page) {
  const toggle=page.locator('[data-overexile-mode-switch]');
  assert.equal(await toggle.getAttribute('role'),'switch');
  for (const mode of ['game','planner']) {
    await toggle.click();
    await page.waitForFunction(value=>window.snapshot?.mode===value && snapshot.tree===true,mode);
    assert.equal(await toggle.getAttribute('aria-checked'),String(mode==='game'));
    await page.waitForFunction(on=>{
      const track=document.querySelector('[data-overexile-mode-track]');
      const rail=track.getBoundingClientRect(),thumb=track.firstElementChild.getBoundingClientRect();
      return rail.width>rail.height && thumb.width>0 &&
        (thumb.x+thumb.width/2>rail.x+rail.width/2)===on;
    },mode==='game');
    if (mode==='game') {
      assert.equal(await page.getByTestId('holiday-snowfall').isVisible(),false);
      if (await page.getByTestId('ws-tab-tree').isVisible()) {
        const background=await page.getByTestId('ws-tab-tree')
          .evaluate(el=>getComputedStyle(el.closest('[data-ws-strip]')).backgroundColor);
        assert.notEqual(background,'rgba(0, 0, 0, 0)');
      }
    }
  }
}

async function checkToolbar(page) {
  await page.waitForFunction(()=>{
    const toolbar=document.querySelector('[data-overexile-toolbar]');
    if (!toolbar) return false;
    const pob=toolbar.dataset.overexileToolbar==='nostalgia';
    const save=document.querySelector(pob?'[data-testid=build-file-save]':'[data-testid=desk-save]');
    if (!save || !toolbar.previousElementSibling?.contains(save)) return false;
    const rect=save.getBoundingClientRect();
    // Save uses the heavier primary style on a dirty build. Compare with
    // a quiet action, which stays the same before and after saving.
    const reference=getComputedStyle(document.querySelector(pob?'[data-testid=pob-options]':'[data-testid=desk-menu-button]'));
    return rect.width>0 && [...toolbar.querySelectorAll('button')].every(button=>{
      const r=button.getBoundingClientRect(),style=getComputedStyle(button);
      return r.left>=rect.right && r.right<=innerWidth && r.width>0 &&
        ['fontFamily','fontSize','fontWeight','height','borderRadius'].every(key=>style[key]===reference[key]);
    });
  });
  for (const id of ['reload','report-bug','track-guide']) {
    const icon=page.locator('[data-overexile-toolbar] [data-overexile-'+id+'] > svg');
    assert.equal(await icon.getAttribute('stroke'),'currentColor');
  }
}

test('every available planner appearance keeps the native settings and Game tree usable',{timeout:420000},async t=>{
  const page=await planner(t);
  const click=id=>page.getByTestId(id).click();
  const picker=page.getByTestId('settings-look-theme');
  const settings=page.locator('[data-overexile-settings-tab]');
  const verify=async()=>{
    await settings.click();
    await page.locator('[data-overexile-control] [data-overexile-show-allocated]').waitFor();
    const colors=await page.locator('[data-overexile-show-allocated]').evaluate(button=>{
      const style=getComputedStyle(button);
      return [style.backgroundColor,style.color,style.getPropertyValue('--oe-panel').trim(),
        style.getPropertyValue('--wb-s1').trim()];
    });
    assert.equal(colors[2],colors[3]);
    assert.ok(colors[2] && colors[0]!=='rgba(0, 0, 0, 0)' && colors[0]!==colors[1],String(colors));
    await click('settings-sheet-close');
    await checkToolbar(page);
    await checkModes(page);
    await page.locator('[data-overexile-version]').click();
    await page.locator('[data-overexile-settings-tab][aria-current=page]').waitFor();
    await click('settings-nav-appearance');
  };
  await click('account-menu-button');
  for (const look of ['classic','workstation']) {
    await click('settings-look-'+look);
    await picker.click();
    const themes=await page.getByTestId('settings-look-theme-list').getByRole('option')
      .evaluateAll(options=>options.map(o=>o.dataset.value));
    assert.ok(themes.includes('ink') && themes.length>1);
    await page.keyboard.press('Escape');
    for (const theme of themes) {
      await picker.click();
      await page.locator('[role=option][data-value="'+theme+'"]').click();
      for (const mode of ['dark','light']) {
        const radio=page.getByTestId('settings-look-mode-'+mode);
        if (await radio.isDisabled()) continue;
        t.diagnostic([look,theme,mode].join(' '));
        await radio.click();
        assert.equal(await picker.getAttribute('data-value'),theme);
        assert.equal(await radio.getAttribute('aria-checked'),'true');
        await verify();
      }
    }
  }
  await click('settings-look-nostalgia');
  await page.getByTestId('pob-options').waitFor({state:'attached'});
  await verify();
  await click('settings-sheet-close');
  await page.setViewportSize({width:1024,height:768});
  await page.locator('[data-testid=pob-top-band] [data-overexile-version]').click();
  await page.locator('[data-overexile-settings-tab][aria-current=page]').waitFor();
  await click('settings-sheet-close');
  await checkModes(page);
});

for (const look of ['classic','workstation','nostalgia']) {
  test(look+' imports a guide and opens its equipment and skills',{timeout:90000},async t=>{
    const page=await planner(t);
    const click=id=>page.getByTestId(id).click();
    if (look!=='classic') {
      await click('account-menu-button');
      await click('settings-look-'+look);
      await click('settings-sheet-close');
    }
    if (look==='classic') {
      await click('desk-build-menu-button');
      await click('desk-import-button');
    } else if (look==='workstation') {
      await click('desk-builds-button');
      await click('builds-import');
    } else await click('pob-mode-import');
    await page.locator('[data-overexile-guide] summary:visible,[data-overexile-guide-tab]:visible').click();
    await page.locator('#overexile-guide-url').fill('https://mobalytics.gg/poe-2/builds/example');
    await page.locator('[data-overexile-guide-load]').click();
    // Supply only the provider response. The live planner must receive the
    // guide, parse its XML and populate the native overlay snapshot itself.
    const code=deflateSync(read('tests/fixtures/game-panel-guides.xml')).toString('base64url');
    await page.evaluate(code=>window.__overexile.receiveMobalytics({
      request:window['mobalytics-load'].request,game:'poe2',title:'Campaign',
      fullGuide:{code,name:'Gear and gems'},variants:[{code,name:'Act 1'}]
    }),code);
    await page.locator('[data-overexile-guide-full]').click();
    await page.waitForFunction(()=>window.snapshot?.build?.skills?.length===6);
    assert.deepEqual(await page.evaluate(()=>snapshot.build.nodes),[50459,56651]);
    const dismiss=page.locator('[data-overexile-guide-notice] button');
    if (await dismiss.isVisible()) await dismiss.click();
    for (const kind of ['inventory','skills']) {
      await page.evaluate(kind=>window.__overexile.setGamePanel({kind,
        edge:kind==='skills'?0.32:0.68,anchor:kind==='skills'?[0.3,0.85]:[0.7,0.85]}),kind);
      const toggle=page.locator('[data-overexile-guide-toggle="'+kind+'"]');
      await toggle.click();
      await page.waitForFunction(()=>window.snapshot?.guide_frame?.width>0);
      if (kind==='inventory') {
        if (look==='nostalgia') {
          assert.match(await page.getByTestId('items-text-row-Boots').innerText(),/Quiet Tracks/);
        } else {
          await click(look==='classic'?'items-doll-slot-Boots':'gear-slot-Boots');
          await page.locator('[data-overexile-item-trade]').click();
          await page.waitForFunction(()=>window['item-trade'] || document.querySelector('[data-overexile-trade-error]:not([hidden])'));
          const item=await page.evaluate(()=>window['item-trade']?.item || document.querySelector('[data-overexile-trade-error]')?.textContent);
          assert.equal(item.base,'Rawhide Boots',JSON.stringify(item));
          assert.ok(item.stats.length,JSON.stringify(item));
        }
      } else {
        await page.getByTestId('skills-text-gem-name-0-0').filter({hasText:'Lightning Arrow'}).waitFor();
        if (look!=='nostalgia') {
          await click('skills-group-open-0');
          await page.getByTestId('inspector-gem-level').waitFor();
        }
      }
      await toggle.click();
      await page.evaluate(()=>window.__overexile.setGamePanel(null));
      await page.waitForFunction(()=>window.snapshot?.mode==='planner' && snapshot.tree);
    }
    if (look==='classic') {
      await click('desk-save');
      const name=page.getByTestId('save-dialog-name');
      await name.fill('Temporary Guide');
      await name.press('Enter');
      await page.locator('[data-testid=desk-save][data-tone=quiet]').waitFor();
      await checkToolbar(page);
      // The tablist is display:contents. The native fade must still cover the
      // actual tab strip, independently of the Save and build controls.
      await page.locator('[data-overexile-version]').click();
      await page.locator('#overexile-opacity-tabs').evaluate(slider=>{
        window.__overexileNativePanelOpacity=true;
        slider.value='50';
        slider.dispatchEvent(new Event('input',{bubbles:true}));
      });
      await click('settings-sheet-close');
      await page.waitForFunction(()=>{
        const covers=el=>{
          const r=el.getBoundingClientRect(),x=r.left+r.width/2,y=r.top+r.height/2;
          return snapshot.panel_opacities?.some(p=>p.percent===50 && x>=p.x && x<p.x+p.width && y>=p.y && y<p.y+p.height);
        };
        return covers(document.querySelector('#tab-tree')) && !covers(document.querySelector('[data-testid=desk-save]'));
      });
      for (const width of [960,390]) {
        await page.setViewportSize({width,height:800});
        await page.getByTestId('mobile-tab-tree').waitFor();
        await page.waitForFunction(w=>window.snapshot?.viewport[0]===w && snapshot.build?.skills?.length===6,width);
        assert.deepEqual(await page.evaluate(()=>snapshot.build.nodes),[50459,56651]);
      }
    }
  });
}

for (const game of ['poe1','poe2']) {
  test(game+' keeps the tree and settings reachable in narrow windows',{timeout:90000},async t=>{
    const page=await planner(t,game);
    for (const width of [1280,1024,960,390]) {
      await page.setViewportSize({width,height:800});
      const phone=width<1024;
      await page.locator(phone?'[data-testid=mobile-tab-tree]':'#tab-tree').waitFor();
      await checkModes(page);
      await page.locator('[data-overexile-version]').click();
      await page.locator('[data-overexile-settings-tab][aria-current=page]').waitFor();
      await page.locator('[data-overexile-control] [data-overexile-show-allocated]').waitFor();
      await page.getByTestId('settings-sheet-close').click();
      if (phone) {
        await page.getByTestId('header-more-button').click();
        await page.locator('[data-testid=header-more-switch-game][aria-disabled=true]:not([href])').waitFor();
        await page.keyboard.press('Escape');
      }
      t.diagnostic(game+' '+width);
    }
  });
}
