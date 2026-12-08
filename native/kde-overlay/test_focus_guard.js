// Exercise the production KWin script with a deterministic compositor model.
// No desktop session, processes, or input devices are involved in these tests.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = fs.readFileSync(__dirname + '/kwin_focus_guard.js', 'utf8');

function fixture() {
    const output = {name: 'one'};
    const desktop = {};
    const game = {internalId: 'original', captionNormal: 'Path of Exile 2',
        fullScreen: true, keepAbove: false, keepBelow: false, minimized: false,
        hidden: false, onAllDesktops: false, desktops: [desktop], activities: [],
        output, frameGeometry: {x: 0, y: 0, width: 900, height: 600}};
    const dock = {dock: true, output, frameGeometry: {x: 0, y: 560, width: 900, height: 40}};
    const helper = {pid: 13, output};
    const foreign = {pid: 99, output};
    const signal = {connect() {}, disconnect() {}};
    game.stackingOrderChanged = signal;
    let windows = [game, dock, helper, foreign];
    let now = 1000;
    let raised = 0;
    const ws = {
        activeWindow: game, currentDesktop: desktop, currentActivity: 'one',
        windowList: () => windows, getClient: id => id === 42 ? windows[0] : null,
        stackingOrder: [game, dock, foreign, helper],
        windowActivated: signal, currentDesktopChanged: signal,
        currentActivityChanged: signal, windowRemoved: signal,
        raiseWindow(w) {
            assert.equal(w, windows[0], 'Only the admitted game may be raised');
            raised++;
            this.stackingOrder = [dock, foreign, w, helper];
        }
    };
    const ctx = {Date: {now: () => now}};
    vm.createContext(ctx);
    vm.runInContext(source, ctx);
    const policy = ctx.createFullscreenFocusGuard(ws, 13);
    const lease = {target_id: 42, output: 'one', epoch: '1', interactive: true};
    return {ws, game, dock, helper, foreign, policy, lease, ctx,
        raised: () => raised, advance(ms) {now += ms;}, replace(w) {windows = [w, dock, helper, foreign];},
        remove() {windows = [dock, helper, foreign];}};
}

{
    const f = fixture();
    assert.equal(f.policy.update(f.lease), 'ready');
    assert.equal(f.game.keepAbove, true, 'Prepare stacking while the game still owns focus');
    assert.equal(f.ws.activeWindow, f.game, 'Never activate another window');
    f.ws.activeWindow = null;
    f.advance(100);
    assert.equal(f.policy.update(f.lease), 'ready', 'Tolerate a short focus handover');
    f.ws.activeWindow = f.helper;
    assert.equal(f.policy.update(f.lease), 'ready');
    f.ws.stackingOrder = [f.game, f.dock, f.helper];
    assert.equal(f.policy.update(f.lease), 'ready');
    assert.equal(f.raised(), 2, 'Restack the game if the panel is raised again');
    assert.equal(f.ws.activeWindow, f.helper, 'Do not take keyboard focus from the overlay');
    f.policy.update({...f.lease, interactive: false});
    assert.equal(f.game.keepAbove, false, 'Closing the interaction restores stacking');
}

for (const reason of ['foreign', 'minimized', 'desktop', 'activity', 'output', 'expired handover', 'removed', 'recycled id', 'hidden']) {
    const f = fixture();
    assert.equal(f.policy.update(f.lease), 'ready');
    f.ws.activeWindow = f.helper;
    if (reason === 'foreign') f.ws.activeWindow = f.foreign;
    if (reason === 'minimized') f.game.minimized = true;
    if (reason === 'desktop') f.game.desktops = [];
    if (reason === 'activity') f.game.activities = ['other'];
    if (reason === 'output') f.helper.output = {name: 'other'};
    if (reason === 'expired handover') { f.ws.activeWindow = null; f.advance(251); }
    if (reason === 'removed') f.remove();
    if (reason === 'recycled id') {
        const replacement = {...f.game, internalId: 'replacement', keepAbove: false};
        f.replace(replacement);
        f.ws.activeWindow = replacement;
    }
    if (reason === 'hidden') f.game.hidden = true;
    assert.equal(f.policy.update(f.lease), 'denied', reason);
    if (!['removed', 'recycled id'].includes(reason)) assert.equal(f.game.keepAbove, false, reason);
    // A previously denied intent cannot become a fresh opening just because
    // the old game reappears in focus before the next lease query.
    f.ws.activeWindow = f.game;
    assert.equal(f.policy.update(f.lease), 'denied', reason + ' stale opening');
}

for (const old of [{above: true, below: false}, {above: false, below: true}]) {
    const f = fixture();
    f.game.keepAbove = old.above;
    // Model KWin's mutually exclusive keepAbove/keepBelow setters.
    let below = old.below, above = old.above;
    Object.defineProperties(f.game, {
        keepAbove: {get: () => above, set: value => {above = value; if (value) below = false;}},
        keepBelow: {get: () => below, set: value => {below = value; if (value) above = false;}}
    });
    assert.equal(f.policy.update(f.lease), 'ready');
    f.policy.restore();
    assert.equal(f.game.keepAbove, old.above);
    assert.equal(f.game.keepBelow, old.below);
}

{
    const f = fixture();
    f.game.fullScreen = false;
    assert.equal(f.policy.update(f.lease), 'ready');
    assert.equal(f.game.keepAbove, false);
    assert.equal(f.raised(), 0, 'A normal window must not be restacked');
    f.game.fullScreen = true;
    assert.equal(f.policy.update(f.lease), 'ready');
    f.game.fullScreen = false;
    assert.equal(f.policy.update(f.lease), 'ready');
    assert.equal(f.game.keepAbove, false, 'Leaving fullscreen releases the promotion');
}

for (const reason of ['wrong title', 'wrong output', 'wrong id', 'foreign']) {
    const f = fixture();
    if (reason === 'wrong title') f.game.captionNormal = 'Unrelated game';
    if (reason === 'wrong output') f.lease.output = 'other';
    if (reason === 'wrong id') f.lease.target_id = 77;
    if (reason === 'foreign') f.ws.activeWindow = f.foreign;
    assert.equal(f.policy.update(f.lease), 'denied', reason);
    assert.equal(f.raised(), 0);
    assert.equal(f.game.keepAbove, false);
}

{
    const f = fixture();
    delete f.ws.getClient;
    assert.equal(f.policy.update(f.lease), 'unavailable');
    assert.equal(f.game.keepAbove, false);
}

// Exercise the real lease and watchdog loop. KWin sends callbacks via D-Bus;
// make callbacks explicit so late delivery and disappearance are testable.
for (const loss of ['timeout', 'stop']) {
    const f = fixture();
    let tick, unloaded = false;
    const replies = [], acks = [];
    f.ctx.workspace = f.ws;
    f.ctx.QTimer = function() { this.timeout = {connect(fn) {tick = fn;}};
        this.start = () => {}; this.stop = () => {}; };
    f.ctx.callDBus = (service, path, iface, method, ...args) => {
        if (method === 'lease') replies.push(args.at(-1));
        if (method === 'acknowledge') acks.push(JSON.parse(args[1]));
        if (method === 'unloadScript') unloaded = true;
    };
    f.ctx.startFullscreenFocusGuard(f.ws, 13, 'private.service', 'token', 'private-plugin');
    replies.shift()(JSON.stringify(f.lease));
    assert.equal(acks.at(-1).epoch, '1');
    assert.equal(acks.at(-1).status, 'ready');
    assert.equal(f.game.keepAbove, true);
    f.advance(100); tick();
    if (loss === 'stop') replies.shift()(JSON.stringify({stop: true}));
    else {f.advance(2000); tick();}
    assert.equal(f.game.keepAbove, false, 'Helper loss must restore game stacking');
    assert.equal(unloaded, true, 'The script must unload itself after restoring');
    for (const late of replies) late(JSON.stringify(f.lease));
    assert.equal(f.game.keepAbove, false, 'A late reply cannot reopen a stopped script');
}

{
    const f = fixture();
    const replies = [];
    let tick;
    f.ctx.QTimer = function() { this.timeout = {connect(fn) {tick = fn;}};
        this.start = () => {}; this.stop = () => {}; };
    f.ctx.callDBus = (service, path, iface, method, ...args) => {
        if (method === 'lease') replies.push(args.at(-1));
    };
    f.ctx.startFullscreenFocusGuard(f.ws, 13, 'private.service', 'token', 'private-plugin');
    replies.shift()(JSON.stringify(f.lease));
    assert.equal(f.game.keepAbove, true);
    f.advance(75); tick();
    const stale = replies.shift();
    // The old in-flight query is lost. A bounded retry sees cancellation,
    // and its stale predecessor must not reopen the old interactive lease.
    for (let i = 0; i < 4; ++i) { f.advance(75); tick(); }
    replies.shift()(JSON.stringify({...f.lease, epoch: '2', interactive: false}));
    assert.equal(f.game.keepAbove, false);
    stale(JSON.stringify(f.lease));
    assert.equal(f.game.keepAbove, false, 'Late lease reply resurrected canceled stacking');
}

console.log('KWin fullscreen focus scope, restoration, identity, lease and watchdog tests passed');
