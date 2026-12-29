'use strict';
// Opt-in integration test. Only synthetic builds in a fresh, signed-out
// context. Never issue a character/account request or write a cloud build.
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {chromium}=require('playwright');
const read=file=>fs.readFileSync(path.resolve(__dirname,file),'utf8');

test('public Solved Exile still supports the OverExile calculation bridge',{timeout:180000},async t=>{
  const browser=await chromium.launch({executablePath:process.env.OVEREXILE_CHROMIUM || undefined});
  t.after(()=>browser.close());
  const page=await browser.newPage();
  await page.addInitScript(()=>{
    if (location.origin!=='https://app.solvedexile.com') return;
    localStorage.setItem('se:firstRunPromptDone','1');
    localStorage.setItem('se_save_local_chosen','1');
  });
  await page.goto('https://app.solvedexile.com/poe2',{waitUntil:'domcontentloaded'});
  const ready=()=>page.waitForFunction(()=>window.__seModel?.loaded && !window.__seModel.pending,undefined,{timeout:60000});
  await ready();
  const assets=['character-tooltip','character-profile','passive-scoring','guidance'];
  await page.evaluate('(()=>{'+assets.map(file=>read('../assets/'+file+'.js')).join('\n')+
    '\nwindow.oeContract={characterProfiles,characterTooltip,passiveScoring,upgradeGuidance};})()');
  const xml=read('fixtures/game-panel-guides.xml')
    .replace('10% increased Movement Speed','+50 to Intelligence')
    .replace('nameSpec="Lightning Arrow"','nameSpec="Spark"');
  await t.test('planner modules, read-only guide exporter and sidebar definitions',async()=>{
    const result=await page.evaluate(async()=>{
      const {characterProfiles:api,passiveScoring}=oeContract;
      const load=await api.modules(window);
      const doc=await passiveScoring.guideDocument(window,api,{nodes:__seModel.allocatedNodes},new AbortController().signal);
      const info=await api.presentation(window);
      // Check linked readers without calling them.
      const readers=[load(951987).z,load(951987)._,load(756629).Q,load(756629).k,load(756629).X];
      return {game:doc.game,sidebar:info.player.some(d=>d.stat==='Tribute') && !!info.minion.length && typeof info.fixed==='function',
        readers:readers.every(fn=>typeof fn==='function')};
    });
    assert.deepEqual(result,{game:2,sidebar:true,readers:true});
  });
  await t.test('PoE2 character import and export agree on the allocated tree',async()=>{
    const tree=await page.evaluate(async()=>{
      const api=oeContract.characterProfiles,calculator=api.engine(window);
      const character={name:'Fixture',class:'Ranger',realm:'poe2',level:42,equipment:[],skills:[],jewels:[],
        passives:{hashes:[56651,38143],mastery_effects:{},specialisations:{},skill_overrides:{},jewel_data:{},quest_stats:[]}};
      try {
        return (await api.snapshot(window,calculator,{account:'Test',name:character.name},character,
          new AbortController().signal)).passives;
      } finally {calculator.close();}
    });
    assert.ok(tree.tree_version>0);
    assert.ok(tree.nodes.includes(56651) && tree.nodes.includes(38143));
  });
  await t.test('native edits, node power, skill calculations and independent upgrade previews',async()=>{
    const result=await page.evaluate(async xml=>{
      const {characterProfiles:api,characterTooltip,upgradeGuidance}=oeContract;
      const calculator=api.engine(window);
      try {
        return await calculator.run(new AbortController().signal,async send=>{
          const row=await send('loadXml',{xml});
          const doc=await send('exportDoc');
          const slot=doc.items.sets.find(x=>x.id===doc.items.activeSet).slots.find(s=>s.name==='Boots');
          const boots=doc.items.list.find(item=>item.id===slot.itemId);
          const main=row.main_skill;
          const level={op:'gem_level',group:main.group,gem:1,value:3};
          const edits=[[level],[{op:'alloc_node',node:38143}],[{op:'item_add',slot:'Boots',raw:boots.raw}]];
          const batch=await send('evalCandidates',{candidates:edits,full:true});
          const power=await send('nodePower',{req:{nodes:[38143],paths:[[38143]],full:false}});
          const applied=await send('apply',{edits:[level]});
          const restored=await send('loadDoc',{doc});
          const exported=await send('exportXml');
          const sheet=await characterTooltip.sheet(await api.modules(window));
          const raw=await send('calcs',{req:{mode:'EFFECTIVE',group:main.group,active:main.active_index,
            stat_set:main.stat_set,queries:sheet.queries}});
          const decoded=await sheet.decode(raw,restored,xml);
          const guide=structuredClone(doc);
          guide.skills.sets.find(x=>x.id===guide.skills.activeSet).groups[0].gems[0].level++;
          const preview=await upgradeGuidance.simulate(send,doc,guide,[],new AbortController().signal);
          // Decoding a breakdown alone does not exercise the planner's React providers.
          const tip=characterTooltip.controller(window,{locale:'en',t:key=>key});
          const cell=document.createElement('button'),value=raw.outputs.Life;
          cell.style.cssText='position:fixed;left:10px;top:10px;width:60px;height:30px';
          cell.textContent=String(value);
          document.body.append(cell);
          tip.bind(cell,{source:restored,actor:'player',keys:['Life'],label:'Life',value,display:String(value)},
            async()=>decoded,'Fixture');
          window.closeTestTooltip=()=>{tip.forget(cell);cell.remove();};
          cell.click();
          return {
            imported:row.ok && row.view.nodes.includes(56651),
            exported:exported.xml.includes('<PathOfBuilding2>'),
            nativeBatch:batch.ok && batch.results.length===3 && batch.results.every(r=>r.ok &&
              Number.isFinite(r.outputs.CombinedDPS) && Number.isFinite(r.outputs.TotalEHP)),
            independent:restored.outputs.CombinedDPS===row.outputs.CombinedDPS,
            level:applied.outputs.CombinedDPS===batch.results[0].outputs.CombinedDPS && applied.outputs.CombinedDPS>row.outputs.CombinedDPS,
            path:power.ok && power.path_results?.[0]?.node===38143,
            breakdown:raw.ok && !!decoded.map && !!sheet.queries.length,
            guidance:preview.rows.some(r=>r.gains?.dps>0)
          };
        });
      } finally {calculator.close();}
    },xml);
    try {
      for (const [name,passed] of Object.entries(result)) assert.equal(passed,true,name+' '+JSON.stringify(result));
      await page.locator('#overexile-current-tooltip section').first().waitFor({timeout:8000});
    } finally {await page.evaluate(()=>window.closeTestTooltip());}
  });
  await t.test('route comparisons follow the current Performance mode without changing the tree',async()=>{
    await page.getByTestId('account-menu-button').click();
    const sheet=page.getByTestId('settings-sheet');
    const modes=['Low Power','Balanced','Turbo','Overdrive'];
    let first;
    for (const [i,name] of [...modes,'Tree closed'].entries()) {
      const open=i<modes.length;
      if (open) await sheet.getByRole('button',{name,exact:true}).click();
      const result=await page.evaluate(async treeOpen=>{
        const {characterProfiles:api,passiveScoring}=oeContract;
        const mode=(await api.modules(window))(674706);
        const build={game:'poe2',nodes:[...__seModel.allocatedNodes]};
        const routes=[[56651],[56651,38143],[13828],[13828,49691]].map(path=>({id:path.at(-1),path}));
        let workers=0;
        const counted={...api,engine(win){
          const calc=api.engine(win);
          return {close:calc.close,run(signal,task){workers++;return calc.run(signal,task)}};
        }};
        const rows=await passiveScoring.evaluate(window,counted,build,{unspent:[],allocated:[],routes},
          new AbortController().signal,undefined,()=>treeOpen);
        return {workers,limit:treeOpen?1+mode.V():1,rows,unchanged:passiveScoring.sameNodes(__seModel.allocatedNodes,build.nodes)};
      },open);
      assert.ok(result.unchanged && result.rows.length===5 && result.rows.every(r=>r.ok),name);
      assert.ok(result.limit>=1 && result.limit<=i+1,name);
      assert.equal(result.workers,result.limit,name);
      first??=result.rows;
      assert.deepEqual(result.rows,first,name);
    }
    await sheet.getByRole('button',{name:'Close',exact:true}).click();
  });
  await t.test('classic tree preview remains read-only',async()=>{
    await page.goto('https://app.solvedexile.com/poe1',{waitUntil:'domcontentloaded'});
    await ready();
    const ok=await page.evaluate(async()=>{
      const model=window.__seModel,nodes=[...model.allocatedNodes];
      const preview=await model.probeTreePreview(nodes);
      return Array.isArray(preview.allocation) && Number.isFinite(preview.engineLife) &&
        Number.isFinite(preview.engineFullDps) && JSON.stringify(nodes)===JSON.stringify(model.allocatedNodes);
    });
    assert.equal(ok,true);
  });
});
