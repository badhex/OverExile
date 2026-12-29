// This script runs only inside KWin, not in the embedded website. The
// controller supplies an exact XWayland window ID; the helper grants a
// target for relative stacking and a short-lived lease for keyboard focus.
function createFullscreenFocusGuard(workspace, helperPid) {
    let xid = 0, bound = null, constraints = [], deniedEpoch = null;
    let lastOwnerAt = -Infinity;
    let approvedEpoch = null, activatedEpoch = null, pointerHandover = null;
    let coveredDocks = [];
    let lastActive = workspace.activeWindow, activeSince = Date.now();
    const pointerHandoverMs = 450;
    const gameCaption = /^Path of Exile(?: 2)?(?: \([^()\r\n]+\))?$/;

    function observeActivation() {
        const active = workspace.activeWindow;
        if (active === lastActive) return;
        lastActive = active;
        activeSince = Date.now();
    }

    function setConstraints(desired, windows) {
        const contains = (edges, a, b) => edges.some(([below, above]) => below === a && above === b);
        // KWin removes edges incident on a destroyed window itself.
        for (const [below, above] of constraints) {
            if (!contains(desired, below, above) && windows.includes(below) && windows.includes(above))
                workspace.unconstrain(below, above);
        }
        for (const [below, above] of desired) {
            if (!contains(constraints, below, above)) workspace.constrain(below, above);
        }
        constraints = desired;
    }

    function restore() {
        lastOwnerAt = -Infinity;
        coveredDocks = [];
        setConstraints([], workspace.windowList());
    }

    function deny(lease) {
        deniedEpoch = lease.epoch;
        pointerHandover = null;
        lastOwnerAt = -Infinity;
        return 'denied';
    }

    function update(lease) {
        observeActivation();
        if (xid !== lease.target_id) {
            restore();
            bound = null;
            xid = lease.target_id;
            deniedEpoch = null;
            approvedEpoch = null;
            activatedEpoch = null;
            pointerHandover = null;
        }
        if (!xid) return 'idle';
        if (typeof workspace.getClient !== 'function' || typeof workspace.constrain !== 'function' ||
            typeof workspace.unconstrain !== 'function') return 'unavailable';

        const target = workspace.getClient(xid);
        const windows = workspace.windowList();
        const title = target && String(target.captionNormal || target.caption || '').trim();
        const identity = target && String(target.internalId);
        const output = target && target.output;
        const onDesktop = target && (target.onAllDesktops || (target.desktops || []).includes(workspace.currentDesktop));
        if (!target || !windows.includes(target) || target.deleted || target.minimized || target.hidden ||
            !onDesktop || ((target.activities || []).length && !target.activities.includes(workspace.currentActivity)) ||
            !output || (lease.output && String(output.name) !== lease.output) ||
            !gameCaption.test(title) ||
            !identity || identity === 'undefined' || identity === 'null' ||
            (bound && (bound.window !== target || bound.identity !== identity))) {
            restore();
            return deny(lease);
        }
        bound = {window: target, identity};
        // Both layer surfaces start below normal windows. These constraints
        // move them immediately above the game in KWin's actual stack, with
        // the planner over the raster. Applications and panels above the game
        // keep their pixels and input, including while another monitor is active.
        const owned = windows.filter(w => w.pid === helperPid && !w.deleted);
        const isLayer = w => w.skipTaskbar && w.skipPager && w.skipSwitcher;
        const layers = owned.filter(w => isLayer(w) && w.output === output);
        const projection = layers.find(w => w.utility);
        const browser = layers.find(w => w.normalWindow);
        const edges = [];
        if (projection) edges.push([target, projection]);
        if (browser) edges.push([projection || target, browser]);
        for (const dialog of owned.filter(w => w.dialog || (w.normalWindow && !isLayer(w) && !w.popupWindow)))
            edges.push([browser || projection || target, dialog]);
        // KWin demotes a fullscreen game when the planner takes keyboard focus.
        // Remember the taskbars it actually covered before the handoff, including
        // when Qt has already received focus by the time a new lease arrives.
        const active = workspace.activeWindow;
        if (target.fullScreen && active === target) {
            const order = workspace.stackingOrder || [];
            const index = order.indexOf(target);
            coveredDocks = index < 0 ? [] : order.slice(0, index)
                .filter(w => w.dock && w.output === output && !w.hidden);
        } else if (!target.fullScreen || (active && active !== browser)) {
            coveredDocks = [];
        }
        if (lease.interactive && deniedEpoch !== lease.epoch) {
            coveredDocks = coveredDocks.filter(w => windows.includes(w) && !w.deleted && !w.hidden && w.output === output);
            for (const dock of coveredDocks) edges.push([dock, target]);
        }
        setConstraints(edges, windows);

        if (!lease.interactive) {
            deniedEpoch = lease.epoch;
            pointerHandover = null;
            lastOwnerAt = -Infinity;
            return 'idle';
        }
        if (deniedEpoch === lease.epoch) return deny(lease);
        const owner = active && (active === target || active === browser);
        const now = Date.now();
        const handover = !active && now - lastOwnerAt <= 250;

        // KWin does not automatically focus bottom-layer surfaces when Qt
        // enables keyboard input. Complete one validated user opening after
        // the compositor sees both the acknowledgement and the committed role.
        function ready() {
            if (active === browser) activatedEpoch = lease.epoch;
            if (browser && browser.wantsInput && lease.keyboard_ready && activatedEpoch !== lease.epoch) {
                workspace.activeWindow = browser;
                // The Wayland role change can commit a frame after its DBus
                // acknowledgement. Count only a focus change KWin accepted.
                if (workspace.activeWindow === browser) activatedEpoch = lease.epoch;
            }
            return 'ready';
        }
        if (pointerHandover && pointerHandover.epoch !== lease.epoch) pointerHandover = null;
        if (pointerHandover) {
            if (now > pointerHandover.until) return deny(lease);
            if (owner && active !== target) pointerHandover = null;
            else if (!active || (active === pointerHandover.source && activeSince === pointerHandover.since))
                return ready();
            else return deny(lease);
        }
        if (!owner && !handover) {
            // The overlay remains visible while the user copies a build in
            // another app. Its own native click may acquire keyboard focus
            // from that app (or an ownerless seat after a native dialog).
            // A shortcut, stale click, or a window that became active after
            // the request must never do so. In either case, wait for the
            // helper to own focus before treating this as an ongoing lease.
            const click = lease.pointer_at;
            if (approvedEpoch === lease.epoch || (active && windows.indexOf(active) === -1) ||
                !Number.isSafeInteger(click) || click <= 0 || click <= activeSince || click > now ||
                now - click > pointerHandoverMs) return deny(lease);
            approvedEpoch = lease.epoch;
            pointerHandover = {epoch: lease.epoch, source: active, since: activeSince, until: click + pointerHandoverMs};
            return ready();
        }
        approvedEpoch = lease.epoch;

        if (owner) lastOwnerAt = now;
        return ready();
    }

    function stillStacked() {
        const windows = workspace.windowList();
        return constraints.length > 0 && constraints.every(pair =>
            pair.every(w => windows.includes(w) && !w.deleted));
    }

    return {update, restore, observeActivation, stillStacked};
}

function startFullscreenFocusGuard(workspace, helperPid, service, token, plugin) {
    const policy = createFullscreenFocusGuard(workspace, helperPid);
    const timer = new QTimer();
    const pollMs = 75, leasePulses = 20;
    timer.interval = pollMs;
    let stopped = false, applying = false, snapshot = null;
    let serial = 0, pending = false, pendingPulses = 0, missedPulses = 0;
    let renewedAt = Date.now();

    function stop() {
        if (stopped) return;
        stopped = true;
        timer.stop();
        try { policy.restore(); }
        finally { callDBus('org.kde.KWin', '/Scripting', 'org.kde.kwin.Scripting', 'unloadScript', plugin); }
    }

    function helperCall(method, ...args) {
        callDBus(service, '/FocusGuard', 'org.overexile.FocusGuard', method, token, ...args);
    }

    function expired() {
        const age = Date.now() - renewedAt;
        if (missedPulses <= leasePulses && age <= leasePulses * pollMs) return false;
        // A busy Qt event loop can delay a reply while the visible guide is
        // still valid. Allow one more interval only for existing, live layers
        // with no keyboard request. Never extend an interactive lease.
        return !snapshot || snapshot.interactive || missedPulses > 2 * leasePulses ||
            age > 2 * leasePulses * pollMs || !policy.stillStacked();
    }

    function refresh() {
        if (stopped || applying || !snapshot) return;
        if (expired()) { stop(); return; }
        applying = true;
        try {
            let status;
            try { status = policy.update(snapshot); }
            catch (_) { policy.restore(); status = 'unavailable'; }
            if (snapshot.interactive) helperCall('acknowledge', JSON.stringify({epoch: snapshot.epoch, status}));
        } finally { applying = false; }
    }

    function poll() {
        if (stopped) return;
        ++missedPulses;
        if (expired()) { stop(); return; }
        // Retry one lost reply without letting its late callback revive an
        // obsolete lease. A dead helper cannot extend the watchdog.
        if (pending && ++pendingPulses < 4) return;
        pending = true;
        pendingPulses = 0;
        const request = ++serial;
        helperCall('lease', function(payload) {
            if (stopped || request !== serial) return;
            pending = false;
            let value;
            try { value = JSON.parse(payload); }
            catch (_) { stop(); return; }
            if (!value || value.stop === true) { stop(); return; }
            if (!Number.isInteger(value.target_id) || value.target_id < 0 || value.target_id > 4294967295 ||
                typeof value.epoch !== 'string' || typeof value.output !== 'string' ||
                typeof value.interactive !== 'boolean' || !Number.isSafeInteger(value.pointer_at) ||
                value.pointer_at < 0) { stop(); return; }
            renewedAt = Date.now();
            missedPulses = 0;
            snapshot = value;
            refresh();
        });
    }

    workspace.windowActivated.connect(() => { policy.observeActivation(); refresh(); });
    workspace.currentDesktopChanged.connect(refresh);
    workspace.currentActivityChanged.connect(refresh);
    workspace.windowAdded.connect(refresh);
    workspace.windowRemoved.connect(refresh);
    timer.timeout.connect(poll);
    timer.start();
    poll();
}
