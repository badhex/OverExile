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
    const helper = {pid: 13, output, normalWindow: true, skipTaskbar: true, skipPager: true, skipSwitcher: true};
    const projection = {...helper, normalWindow: false, utility: true};
    const constraints = [];
    function constrained(below, above) {
        return constraints.some(edge => edge[0] === below && edge[1] === above);
    }
    const foreign = {pid: 99, output};
    const signal = {connect() {}, disconnect() {}};
    game.stackingOrderChanged = signal;
    let windows = [game, dock, helper, foreign, projection];
    let now = 1000;
    let raised = 0;
    const ws = {
        activeWindow: game, currentDesktop: desktop, currentActivity: 'one',
        windowList: () => windows, getClient: id => id === 42 ? windows[0] : null,
        stackingOrder: [game, dock, foreign, helper],
        constrain(below, above) {
            assert(!constrained(below, above), 'Repeatedly adding the same constraint');
            constraints.push([below, above]);
        },
        unconstrain(below, above) {
            const i = constraints.findIndex(edge => edge[0] === below && edge[1] === above);
            assert(i >= 0);
            constraints.splice(i, 1);
        },
        windowAdded: signal, windowActivated: signal, currentDesktopChanged: signal,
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
    const lease = {target_id: 42, output: 'one', epoch: '1', interactive: true, pointer_at: 0};
    return {ws, game, dock, helper, projection, foreign, policy, lease, ctx, constraints, constrained,
        raised: () => raised, advance(ms) {now += ms;}, replace(w) {windows = [w, dock, helper, foreign, projection];},
        remove() {
            windows = windows.filter(w => w !== game);
            // KWin removes edges incident on a destroyed window.
            for (const edge of [...constraints]) if (edge.includes(game)) ws.unconstrain(...edge);
        }};
}

{
    const f = fixture();
    const poe1 = {...f.game, captionNormal: 'Path of Exile', internalId: 'poe1'};
    f.ws.windowList().push(poe1);
    const getClient = f.ws.getClient;
    f.ws.getClient = id => id === 43 ? poe1 : getClient(id);
    assert.equal(f.policy.update(f.lease), 'ready');
    f.ws.activeWindow = poe1;
    const lease = {...f.lease, target_id: 43, epoch: '2'};
    assert.equal(f.policy.update(lease), 'ready');
    assert.deepEqual(f.constraints, [[poe1, f.projection], [f.projection, f.helper]]);
    f.ws.activeWindow = f.helper;
    assert.equal(f.policy.update(lease), 'ready');
    assert.equal(f.ws.activeWindow, f.helper);
    assert.equal(f.raised(), 0);
}

for (const [caption, expected] of [
    ['Path of Exile (Vulkan)', 'ready'],
    ['Path of Exile 2 (Vulkan)', 'ready'],
    ['Path of Exile 2 (Vulkan) — Firefox', 'denied'],
    ['Path of Exile (Vulkan', 'denied'],
    ['Path of Exile 2 Wiki', 'denied'],
    ['Path of Exile 20', 'denied']
]) {
    const f = fixture();
    f.game.captionNormal = caption;
    assert.equal(f.policy.update(f.lease), expected, caption);
    assert.equal(f.constrained(f.game, f.projection), expected === 'ready');
}

{
    const f = fixture();
    assert.equal(f.policy.update(f.lease), 'ready');
    assert.deepEqual(f.constraints, [[f.game, f.projection], [f.projection, f.helper]],
        'Only the two overlay surfaces should follow the game in the compositor stack');
    assert.equal(f.game.keepAbove, false);
    assert.equal(f.ws.activeWindow, f.game, 'Never activate another window');
    f.ws.activeWindow = null;
    f.advance(100);
    assert.equal(f.policy.update(f.lease), 'ready', 'Tolerate a short focus handover');
    f.ws.activeWindow = f.helper;
    assert.equal(f.policy.update(f.lease), 'ready');
    f.ws.stackingOrder = [f.game, f.dock, f.helper];
    assert.equal(f.policy.update(f.lease), 'ready');
    assert.equal(f.raised(), 0, 'A panel above the game must stay above the overlay');
    assert.equal(f.ws.activeWindow, f.helper, 'Do not take keyboard focus from the overlay');
    f.policy.update({...f.lease, interactive: false});
    assert(f.constrained(f.game, f.projection), 'Click-through guidance follows the game without keyboard focus');
    f.policy.restore();
    assert.equal(f.constraints.length, 0);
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

{
    const f = fixture();
    const chooser = {pid: 13, output: f.game.output, normalWindow: true};
    const otherScreen = {pid: 37, output: {name: 'two'}, normalWindow: true};
    f.ws.windowList().push(chooser, otherScreen);
    f.ws.activeWindow = otherScreen;
    f.policy.update({...f.lease, interactive: false});
    assert.deepEqual(f.constraints, [[f.game, f.projection], [f.projection, f.helper], [f.helper, chooser]]);
    assert.equal(f.ws.activeWindow, otherScreen, 'An idle overlay must not acquire focus from another monitor');
    f.policy.update({...f.lease, target_id: 0});
    assert.equal(f.constraints.length, 0);
}

{
    const f = fixture();
    f.helper.wantsInput = true;
    f.policy.update(f.lease);
    assert.equal(f.ws.activeWindow, f.game);
    const armed = {...f.lease, keyboard_ready: true};
    f.policy.update(armed);
    assert.equal(f.ws.activeWindow, f.helper, 'Only an acknowledged opening may focus the browser');
    f.ws.activeWindow = f.game;
    f.policy.update(armed);
    assert.equal(f.ws.activeWindow, f.game, 'Returning to the game must not replay an old focus request');
}

{
    const f = fixture();
    const toolbar = {dock: true, output: f.game.output};
    const other = {dock: true, output: {name: 'two'}};
    f.ws.windowList().push(toolbar, other);
    f.ws.stackingOrder = [f.dock, other, f.game, f.helper, toolbar];
    const edit = f.lease;
    f.policy.update({...edit, interactive: false, epoch: '0'});
    assert.ok(!f.constrained(f.dock, f.game));
    f.helper.wantsInput = true;
    f.policy.update(edit);
    f.policy.update({...edit, keyboard_ready: true});
    assert.equal(f.ws.activeWindow, f.helper);
    assert.ok(f.constrained(f.dock, f.game), 'Interacting with the planner exposed a previously covered taskbar');
    f.policy.update({...edit, epoch: '2', keyboard_ready: true});
    assert.ok(f.constrained(f.dock, f.game), 'A second planner click exposed the taskbar');
    assert.ok(!f.constrained(toolbar, f.game) && !f.constrained(other, f.game));
    f.ws.activeWindow = f.foreign;
    f.policy.update(edit);
    assert.ok(!f.constrained(f.dock, f.game), 'Switching applications retained the guide dock ordering');
}

{
    const f = fixture();
    f.helper.wantsInput = true;
    let active = f.game, committed = false;
    Object.defineProperty(f.ws, 'activeWindow', {
        get: () => active,
        set: next => { if (committed) active = next; }
    });
    const edit = {...f.lease, keyboard_ready: true};
    f.policy.update(edit);
    assert.equal(active, f.game);
    committed = true;
    f.policy.update(edit);
    assert.equal(active, f.helper, 'The guide field must receive focus once its layer role commits');
    active = f.game;
    f.policy.update(edit);
    assert.equal(active, f.game, 'A completed edit must not reacquire focus');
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
    // A real overlay click while another application owns the keyboard is
    // a new user focus request, not an attempt to activate the game.
    f.ws.activeWindow = f.foreign;
    f.policy.update({...f.lease, interactive: false, epoch: '0'});
    f.advance(50);
    const click = {...f.lease, pointer_at: 1050};
    f.advance(70);
    assert.equal(f.policy.update(click), 'ready', 'Admit a fresh pointer handover from a clipboard source');
    assert.equal(f.game.keepAbove, false, 'Do not promote the game over the unrelated foreground app');
    assert.equal(f.raised(), 0);
    f.advance(30);
    f.ws.activeWindow = null;
    assert.equal(f.policy.update(click), 'ready', 'Allow the short compositor handover');
    f.advance(30);
    f.ws.activeWindow = f.helper;
    assert.equal(f.policy.update(click), 'ready');
    assert.equal(f.game.keepAbove, false, 'Focusing the helper must preserve the native game stack');
    f.ws.activeWindow = f.foreign;
    f.advance(30);
    assert.equal(f.policy.update(click), 'denied', 'Losing actual keyboard focus ends the pointer lease');
    assert.equal(f.game.keepAbove, false);
    f.ws.activeWindow = f.helper;
    assert.equal(f.policy.update(click), 'denied', 'Never acquire focus again on an old click');
}

for (const reason of ['competing activation', 'old click', 'future click', 'application changed',
                      'handover expired', 'handover canceled', 'original app reactivated']) {
    const f = fixture();
    const idle = {...f.lease, interactive: false, epoch: '0'};
    if (reason !== 'competing activation') f.ws.activeWindow = f.foreign;
    f.policy.update(idle);
    f.advance(50);
    const click = {...f.lease, pointer_at: 1050};
    if (reason === 'competing activation') {
        // The user clicked while the game was active, then switched apps
        // before the asynchronous compositor acknowledgement arrived.
        f.advance(20);
        f.ws.activeWindow = f.foreign;
        f.policy.update(idle);
    }
    if (reason === 'old click') f.advance(700);
    if (reason === 'future click') click.pointer_at = 2000;
    if (['application changed', 'handover expired', 'handover canceled', 'original app reactivated'].includes(reason)) {
        f.advance(20);
        assert.equal(f.policy.update(click), 'ready');
        if (reason === 'application changed') f.ws.activeWindow = f.game;
        if (reason === 'handover expired') f.advance(700);
        if (reason === 'handover canceled') f.policy.update({...click, interactive: false});
        if (reason === 'original app reactivated') {
            f.ws.activeWindow = null;
            f.advance(20);
            f.policy.update(click);
            f.ws.activeWindow = f.foreign;
            f.advance(20);
        }
    }
    assert.equal(f.policy.update(click), 'denied', reason);
    assert.equal(f.game.keepAbove, false, reason);
    assert.equal(f.raised(), 0, reason);
}

// KWin can leave no active client after closing a native file dialog.
// Only a fresh physical click on our overlay may acquire the keyboard;
// the game is not promoted until the helper itself owns that focus.
for (const reason of ['fresh', 'shortcut', 'expired', 'competing activation']) {
    const f = fixture();
    assert.equal(f.policy.update(f.lease), 'ready');
    f.ws.activeWindow = f.helper;
    f.policy.update({...f.lease, interactive: false});
    f.ws.activeWindow = null;
    f.advance(50);
    f.policy.observeActivation();
    f.advance(50);
    const click = {...f.lease, epoch: '2', pointer_at: reason === 'shortcut' ? 0 : 1100};
    f.advance(reason === 'expired' ? 700 : 75);
    if (reason === 'fresh' || reason === 'competing activation') {
        const raised = f.raised();
        assert.equal(f.policy.update(click), 'ready', reason);
        assert.equal(f.game.keepAbove, false);
        assert.equal(f.raised(), raised);
        f.ws.activeWindow = reason === 'fresh' ? f.helper : f.foreign;
        assert.equal(f.policy.update(click), reason === 'fresh' ? 'ready' : 'denied');
        assert.equal(f.game.keepAbove, false);
    } else {
        assert.equal(f.policy.update(click), 'denied', reason);
        assert.equal(f.game.keepAbove, false);
    }
}

{
    const f = fixture();
    delete f.ws.getClient;
    assert.equal(f.policy.update(f.lease), 'unavailable');
    assert.equal(f.game.keepAbove, false);
}

// KWin sends callbacks via D-Bus. Keep delivery and compositor ticks separate
// so both an unresponsive helper and a paused compositor can be exercised.
function runningGuard(interactive) {
    const f = fixture();
    let tick, unloaded = false;
    const replies = [], acks = [];
    f.lease.interactive = interactive;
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
    assert(f.constrained(f.game, f.projection));
    return {...f, tick, acks, replies, unloaded: () => unloaded};
}

for (const loss of ['timeout', 'stop']) {
    const f = runningGuard(true);
    const {tick, acks, replies} = f;
    assert.equal(acks.at(-1).epoch, '1');
    assert.equal(acks.at(-1).status, 'ready');
    f.advance(100); tick();
    if (loss === 'stop') replies.shift()(JSON.stringify({stop: true}));
    else {f.advance(2000); tick();}
    assert.equal(f.constraints.length, 0, 'Helper loss releases the stacking relationship');
    assert(f.unloaded(), 'The script must unload itself after restoring');
    for (const late of replies) late(JSON.stringify(f.lease));
    assert.equal(f.constraints.length, 0, 'A late reply cannot reopen a stopped script');
}

{
    const f = runningGuard(false);
    for (let pause = 0; pause < 2; ++pause) {
        for (let i = 0; i < 24; ++i) { f.advance(75); f.tick(); }
        assert(!f.unloaded(), 'A delayed guide must keep both layers above the game');
        assert(f.constrained(f.game, f.projection) && f.constrained(f.projection, f.helper));
        const newest = f.replies.pop();
        newest(JSON.stringify(f.lease));
        for (const stale of f.replies.splice(0))
            stale(JSON.stringify({...f.lease, interactive: true, keyboard_ready: true}));
        assert.equal(f.acks.length, 0, 'A late reply must not renew keyboard focus');
    }
    f.advance(75); f.tick();
    f.replies.shift()(JSON.stringify({stop: true}));
    assert(f.unloaded() && !f.constraints.length, 'Explicit stop releases the guide immediately');
}

for (const reason of ['removed', 'timeout', 'ticks']) {
    const f = runningGuard(false);
    if (reason === 'removed') f.remove();
    if (reason === 'ticks') {
        for (let i = 0; i < 41; ++i) f.tick();
    } else {
        f.advance(reason === 'removed' ? 1600 : 3100);
        f.tick();
    }
    assert(f.unloaded() && !f.constraints.length, 'Pointer-only watchdog cleanup: ' + reason);
}

{
    const f = runningGuard(true);
    const {tick, replies} = f;
    f.advance(75); tick();
    const stale = replies.shift();
    // The old in-flight query is lost. A bounded retry sees cancellation,
    // and its stale predecessor must not reopen the old interactive lease.
    for (let i = 0; i < 4; ++i) { f.advance(75); tick(); }
    replies.shift()(JSON.stringify({...f.lease, epoch: '2', interactive: false, target_id: 0}));
    assert.equal(f.constraints.length, 0);
    stale(JSON.stringify(f.lease));
    assert.equal(f.constraints.length, 0, 'Late lease reply resurrected canceled stacking');
}

console.log('KWin fullscreen focus scope, restoration, identity, lease and watchdog tests passed');
