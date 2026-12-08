'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const bridgePath = path.join(__dirname, '../assets/bridge.js');
const load = () => require(bridgePath);
const KEY = 'solved_exile_poe2_';

// This synthetic fixture follows the observed Solved Exile local-build,
// model, and display records. The opaque strings stand in for calculation
// state; they are deliberately not passed through the native interface.
function fixture() {
  const values = {
    active_build: {
      id: 'b_test', name: 'Fixture build', scope: 'local',
      sourceValue: 'code:synthetic-fingerprint', libraryCode: 'SEB1:fixture'
    },
    builds_v1: [{id: 'b_test', code: 'SEB1:fixture', name: 'Fixture build',
      savedAt: 5, createdAt: 1, summary: {ascendancy: 'Gemling Legionnaire', level: 74}}],
    model_v1: {
      v: 1, game: 'poe2', identity: 'model-identity',
      savedSource: 'code:synthetic-fingerprint', token: 'model-state-A',
      item_view: 'item-state-A', saved: true, savedClean: true
    },
    display_v1: {
      v: 1, token: 'model-state-A', item_view: 'item-state-A',
      shown: {outputs: {reply: 'outputs'}, view: {
        reply: 'view', game: 2, class: 9, ascend: 3, level: 74,
        tree_version: 5, nodes: [19, 11, 42], node_modes: [[19, 0, 3], [11, 1, 0], [42, 2, 1]]
      }}
    }
  };
  return {
    values,
    storage: {getItem(key) {
      if (!key.startsWith(KEY)) throw Error('Unexpected storage access');
      const value = values[key.slice(KEY.length)];
      return value === undefined ? null : JSON.stringify(value);
    }},
    ui: {name: 'Fixture build', ascendancy: 'Gemling Legionnaire', loading: false}
  };
}

test('the injected script does not touch the wrong origin or embedded frames', () => {
  // Observe actual script behavior; wrong-origin execution must never even
  // read browser storage or install an IPC/control interface.
  const source = fs.readFileSync(bridgePath, 'utf8');
  for (const {origin, framed} of [
    {origin: 'http://app.solvedexile.com', framed: false},
    {origin: 'https://app.solvedexile.com.attacker.test', framed: false},
    {origin: 'https://app.solvedexile.com', framed: true}
  ]) {
    const window = {location: {origin, pathname: '/poe2'}};
    window.top = framed ? {} : window;
    Object.defineProperty(window, 'localStorage', {get() {
      throw Error('Unexpected access to storage in ineligible page');
    }});
    Object.defineProperty(window, 'document', {get() {
      throw Error('Unexpected DOM access in ineligible page');
    }});
    vm.runInNewContext(source, {window});
    assert.equal(window.__overexile, undefined);
  }
});

test('selected build snapshot uses the linked calculation and weapon-set assignment, not attribute choice', () => {
  const {readSelection} = load();
  const f = fixture();
  assert.deepEqual(readSelection(f.storage, f.ui), {
    id: 'b_test', name: 'Fixture build', tree_version: 5,
    nodes: [11, 19, 42],
    weapon_sets: [{id: 11, set: 1}, {id: 42, set: 2}],
    ascendancy: 'Gemling Legionnaire', search_ids: [], selected_ids: []
  });
});

test('pending selection never exports the old calculation', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.active_build = {...f.values.active_build, id: 'b_new',
    name: 'New build', sourceValue: 'code:next', libraryCode: 'SEB1:next'};
  f.values.builds_v1.push({id: 'b_new', name: 'New build', code: 'SEB1:next'});
  f.ui.name = 'New build';
  assert.equal(readSelection(f.storage, f.ui), null);
  f.values.model_v1.savedSource = 'code:next';
  f.values.model_v1.token = 'state-B';
  assert.equal(readSelection(f.storage, f.ui), null); // old display remains
  f.values.display_v1.token = 'state-B';
  f.values.display_v1.shown.view.nodes = [88];
  f.values.display_v1.shown.view.node_modes = [];
  assert.deepEqual(readSelection(f.storage, f.ui).nodes, [88]);
});

test('linked dirty build keeps its identity when the live title changes', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.active_build.autoNamed = true;
  // The site retains a saved calculation object as the baseline of a
  // dirty edit. Its generated title can now describe the current skill
  // rather than the saved library title.
  f.values.model_v1.saved = {token:'model-state-A', item_view:'item-state-A'};
  f.values.model_v1.token = 'model-state-edited';
  f.values.display_v1.token = 'model-state-edited';
  f.values.display_v1.shown.view.nodes = [11, 19, 42, 88];
  f.values.display_v1.shown.view.main_group = 6;
  f.ui.name = 'Spark Gemling Legionnaire';
  f.ui.skillGroup = 6;
  const selected = readSelection(f.storage, f.ui);
  assert.equal(selected.id, 'b_test');
  assert.equal(selected.name, 'Spark Gemling Legionnaire');
  assert.deepEqual(selected.nodes, [11,19,42,88]);
  f.ui.skillGroup = 2;
  assert.equal(readSelection(f.storage, f.ui), null);
  f.ui.skillGroup = 6;

  // Dirty title tolerance must not bypass the calculation or library
  // identity checks on a pending build change.
  f.values.model_v1.savedSource = 'code:another-build';
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('the currently linked guide survives sign-in removing its local library row', () => {
  const {readSelection} = load();
  for (const library of [[], undefined, [{id:'another_build',code:'SEB1:other'}]]) {
    const f = fixture();
    const before = readSelection(f.storage, f.ui);
    f.values.builds_v1 = library;
    assert.deepEqual(readSelection(f.storage, f.ui), before);
  }
});

test('a cloud selection uses its own linked calculation, not the local library', () => {
  const {readSelection} = load();
  const f = fixture();
  const before = readSelection(f.storage, f.ui);
  f.values.active_build.scope = 'cloud';
  // A local record with the same ID belongs to a different library.
  f.values.builds_v1[0].code = 'SEB1:local';
  assert.deepEqual(readSelection(f.storage, f.ui), before);
});

test('a linked dirty guide still follows edits after sign-in migrates the library', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.builds_v1 = [];
  f.values.model_v1.saved = {token:'model-state-A', item_view:'item-state-A'};
  f.values.model_v1.token = 'edited-state';
  f.values.display_v1.token = 'edited-state';
  f.values.display_v1.shown.view.main_group = 6;
  f.values.display_v1.shown.view.nodes.push(88);
  f.ui.name = 'Renamed from current skill';
  f.ui.skillGroup = 6;
  const selected = readSelection(f.storage, f.ui);
  assert.equal(selected.id, 'b_test');
  assert.equal(selected.name, f.ui.name);
  assert.deepEqual(selected.nodes, [11,19,42,88]);
  f.ui.skillGroup = 2;
  assert.equal(readSelection(f.storage, f.ui), null);
  delete f.ui.skillGroup;
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('missing local rows do not allow stale, unrelated or unverified build calculations', () => {
  const {readSelection} = load();
  for (const corrupt of [
    f => f.values.active_build.scope = 'unknown',
    f => delete f.values.active_build.libraryCode,
    f => f.values.model_v1.savedSource = 'code:another',
    f => f.values.display_v1.token = 'stale',
    f => f.values.display_v1.item_view = 'stale',
    f => f.ui.name = 'Pending clean build switch',
    f => { delete f.ui.name; delete f.values.active_build.name; },
    f => f.ui.loading = true
  ]) {
    const f = fixture();
    f.values.builds_v1 = [];
    corrupt(f);
    assert.equal(readSelection(f.storage, f.ui), null);
  }
});

test('an unreadable library cannot be mistaken for an absent, migrated library', () => {
  const {readSelection} = load();
  for (const raw of ['null', '{broken', '', 'x'.repeat(2*1024*1024+1), undefined]) {
    const f=fixture();
    const storage={getItem(key) {
      if (key!==KEY+'builds_v1') return f.storage.getItem(key);
      if (raw===undefined) throw Error('Storage unavailable');
      return raw;
    }};
    assert.equal(readSelection(storage, f.ui), null);
  }
});

test('the imported active ID paired with a default draft cannot become a guide', () => {
  const {readSelection} = load();
  const f = fixture();
  // Observed in an isolated profile immediately after first-run import.
  delete f.values.model_v1.savedSource;
  f.values.display_v1.shown.view.nodes = [];
  f.ui.name = 'Default character';
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('no snapshot is sent when the item/calculation pair, library identity or game is incompatible', () => {
  const {readSelection} = load();
  for (const corrupt of [
    f => f.values.display_v1.item_view = 'stale-items',
    f => f.values.builds_v1[0].code = 'SEB1:different',
    f => f.values.builds_v1.push({...f.values.builds_v1[0]}),
    f => f.values.builds_v1 = {},
    f => f.values.display_v1.shown.view.game = 1,
    f => f.values.display_v1.shown.view.tree_version = 0,
    f => f.values.display_v1.shown.view.nodes = [1, 'bad'],
    f => f.ui.name = 'A different current build',
    f => f.ui.loading = true
  ]) {
    const f = fixture();
    corrupt(f);
    assert.equal(readSelection(f.storage, f.ui), null);
  }
});

test('only valid planned node IDs and bounded explicitly exposed highlights reach IPC', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.display_v1.shown.view.nodes.push(19);
  f.values.display_v1.shown.view.node_modes.push([900, 1, 3]);
  f.values.display_v1.shown.view.node_modes.push([19, 0, 1]);
  f.ui.searchIds = [51, 51, -1, NaN, '12'];
  f.ui.selectedIds = [19, 0, 4294967296];
  const selection = readSelection(f.storage, f.ui);
  assert.deepEqual(selection.nodes, [11, 19, 42]);
  assert.deepEqual(selection.weapon_sets, [{id: 11, set: 1}, {id: 42, set: 2}]);
  assert.deepEqual(selection.search_ids, [51]);
  assert.deepEqual(selection.selected_ids, [19]);
  assert.deepEqual(Object.keys(selection).sort(),
    ['ascendancy','id','name','nodes','search_ids','selected_ids','tree_version','weapon_sets']);
  assert.equal(readSelection({getItem: () => '{malformed'},{name:'Fixture build'}), null);
  assert.equal(readSelection({getItem: () => 'x'.repeat(2 * 1024 * 1024 + 1)},{}), null);
});

test('an implausibly large plan fails closed rather than overrunning the native IPC budget', () => {
  const {readSelection} = load();
  const f = fixture();
  f.values.display_v1.shown.view.nodes = Array.from({length: 4097}, (_, i) => i + 1);
  f.values.display_v1.shown.view.node_modes = [];
  assert.equal(readSelection(f.storage, f.ui), null);
});

test('logical regions are clipped to viewport edges and reject empty or non-finite bounds', () => {
  const {clipRect} = load();
  assert.deepEqual(clipRect({x: -8, y: 10.2, width: 108, height: 100.1}, [100,100]),
    {x: 0, y: 10, width: 100, height: 90});
  assert.equal(clipRect({x: 105, y: 0, width: 20, height: 30}, [100,100]), null);
  assert.equal(clipRect({x: 0, y:0, width:NaN,height:10}, [100,100]), null);
});

test('markers contain only bounded paint data and invalid coordinates are discarded', () => {
  const {normalizeMarkers} = load();
  assert.deepEqual(normalizeMarkers([
    {x: 20, y: 30, r: 7, color: '#aabbcc', label: 'Node', payload: 'discard'},
    {x: NaN, y: 8, r: 5, color: '#aabbcc'},
    {x: 9, y: 8, r: -1, color: '#aabbcc'},
    {x: 9, y: 8, r: 6, color: 'url(https://other.test/x)'},
    {x: 10001, y: 8, r: 5, color: '#aabbcc'}
  ], [100,100]), [
    {x:20, y:30, r:7, color:'#aabbcc', label:'Node'}
  ]);
});

test('planning hit targets are validated and the nearest unambiguous node wins', () => {
  const {normalizePlanTargets, nearestPlanTarget} = load();
  const targets = normalizePlanTargets([
    {id: 12, x: 220, y: 210, r: 12, extra: 'ignore'},
    {id: 13, x: 240, y: 210, r: 12},
    {id: 14, x: 20, y: 20, r: 12}, // outside stage
    {id: 15, x: 250, y: 210, r: -3},
    {id: 0, x: 260, y: 210, r: 8}
  ], {x: 100, y: 100, width: 250, height: 250});
  assert.deepEqual(targets, [
    {id: 12, x: 220, y: 210, r: 12},
    {id: 13, x: 240, y: 210, r: 12}
  ]);
  assert.equal(nearestPlanTarget(targets, 225, 210)?.id, 12);
  assert.equal(nearestPlanTarget(targets, 230, 210), null); // overlapping tie
  assert.equal(nearestPlanTarget(targets, 280, 210), null);
});

test('planning center is covered except for actual website control rectangles', () => {
  const {subtractRects} = load();
  const pieces = subtractRects({x:100,y:100,width:300,height:300},[
    {x:110,y:110,width:70,height:40},
    {x:230,y:120,width:90,height:80}
  ]);
  const covers=(x,y)=>pieces.filter(r=>x>=r.x&&x<r.x+r.width&&y>=r.y&&y<r.y+r.height).length;
  assert.equal(covers(200,300),1);
  assert.equal(covers(120,130),0);
  assert.equal(covers(280,150),0);
  assert.equal(covers(100,100),1);
  assert.equal(pieces.reduce((sum,r)=>sum+r.width*r.height,0),90000-2800-7200);
});

test('node power extraction preserves actual colored pixels and labeled rings but discards grayscale tree art', () => {
  const {extractNodePowerPixels} = load();
  const width=80,height=64,pixels=new Uint8ClampedArray(width*height*4);
  const put=(x,y,rgba)=>pixels.set(rgba,(y*width+x)*4);
  const at=(data,x,y)=>[...data.slice((y*width+x)*4,(y*width+x)*4+4)];
  for(let y=5;y<58;y++)for(let x=5;x<75;x++)put(x,y,[60,60,60,110]);
  put(12,12,[238,54,30,198]); // real colored power dot
  for(let y=10;y<=16;y++)for(let x=35;x<=40;x++)put(x,y,[51,255,119,255]); // green label
  put(37,27,[243,244,238,255]); // associated white ring pixel
  put(36,27,[125,125,125,160]); // its actual antialias edge
  put(70,50,[245,245,245,255]); // unrelated bright grayscale art
  const out=extractNodePowerPixels(pixels,width,height,1,1);
  assert.deepEqual(at(out,12,12),[238,54,30,198]);
  assert.deepEqual(at(out,37,12),[51,255,119,255]);
  assert.deepEqual(at(out,37,27),[243,244,238,255]);
  assert.deepEqual(at(out,36,27),[125,125,125,160]);
  assert.deepEqual(at(out,70,50),[0,0,0,0]);
  assert.deepEqual(at(out,20,20),[0,0,0,0]);

  // A normal colored tree is not a valid Node power layer.
  for(let y=5;y<58;y++)for(let x=5;x<75;x++)put(x,y,[120,70,200,255]);
  assert.equal(extractNodePowerPixels(pixels,width,height,1,1),null);
});
