// This script runs only inside KWin, not in the embedded website. The
// controller supplies an exact XWayland window ID; the helper grants a
// short-lived lease only while its own interactive overlay requests focus.
function createFullscreenFocusGuard(workspace, helperPid) {
    let xid = 0, bound = null, held = null, deniedEpoch = null;
    let lastOwnerAt = -Infinity;
    let approvedEpoch = null, pointerHandover = null;
    let lastActive = workspace.activeWindow, activeSince = Date.now();
    const pointerHandoverMs = 450;

    function observeActivation() {
        const active = workspace.activeWindow;
        if (active === lastActive) return;
        lastActive = active;
        activeSince = Date.now();
    }

    function restore() {
        lastOwnerAt = -Infinity;
        const previous = held;
        held = null;
        if (!previous || !previous.changed ||
            workspace.windowList().indexOf(previous.window) === -1 ||
            String(previous.window.internalId) !== previous.identity) return;
        previous.window.keepAbove = previous.above;
        previous.window.keepBelow = previous.below;
    }

    function deny(lease) {
        deniedEpoch = lease.epoch;
        pointerHandover = null;
        restore();
        return 'denied';
    }

    function overlaps(a, b) {
        return a && b && a.x < b.x + b.width && b.x < a.x + a.width &&
            a.y < b.y + b.height && b.y < a.y + a.height;
    }

    function update(lease) {
        observeActivation();
        if (xid !== lease.target_id) {
            restore();
            bound = null;
            xid = lease.target_id;
            deniedEpoch = null;
            approvedEpoch = null;
            pointerHandover = null;
        }
        if (!lease.interactive || !xid) {
            // A cancellation cannot be reopened by a delayed copy of the
            // same lease. A new explicit opening receives a new epoch.
            deniedEpoch = lease.epoch;
            pointerHandover = null;
            restore();
            return 'idle';
        }
        if (typeof workspace.getClient !== 'function' || typeof workspace.raiseWindow !== 'function') {
            restore();
            return 'unavailable';
        }
        if (deniedEpoch === lease.epoch) return deny(lease);

        const target = workspace.getClient(xid);
        const windows = workspace.windowList();
        if (!target || windows.indexOf(target) === -1 || target.deleted) return deny(lease);
        // captionNormal excludes KWin's own duplicate-window suffix.
        const title = String(target.captionNormal || target.caption || '').trim();
        if (title !== 'Path of Exile 2' && title.indexOf('Path of Exile 2 (') !== 0) return deny(lease);
        const identity = String(target.internalId);
        if (!identity || identity === 'undefined' || identity === 'null') return deny(lease);
        if (!bound) bound = {window: target, identity};
        // A recycled X11 ID must never authorize a different window.
        if (bound.window !== target || bound.identity !== identity) return deny(lease);

        const desktop = target.onAllDesktops || (target.desktops || []).indexOf(workspace.currentDesktop) !== -1;
        const activity = !(target.activities || []).length || target.activities.indexOf(workspace.currentActivity) !== -1;
        const output = target.output;
        const active = workspace.activeWindow;
        const owner = active && windows.indexOf(active) !== -1 &&
            (active === target || (active.pid === helperPid && active.output === output));
        const now = Date.now();
        const handover = !active && held && held.window === target && now - lastOwnerAt <= 250;
        if (!desktop || !activity || !output || (lease.output && String(output.name) !== lease.output) ||
            target.minimized || target.hidden) return deny(lease);

        if (pointerHandover && pointerHandover.epoch !== lease.epoch) pointerHandover = null;
        if (pointerHandover) {
            if (now > pointerHandover.until) return deny(lease);
            if (owner && active !== target) pointerHandover = null;
            else if (!active || (active === pointerHandover.source && activeSince === pointerHandover.since))
                return 'ready'; // no game promotion before the helper owns focus
            else return deny(lease);
        }
        if (!owner && !handover) {
            // The overlay remains visible while the user copies a build in
            // another app. Its own native click may acquire keyboard focus
            // from that app (or an ownerless seat after a native dialog).
            // A shortcut, stale click, or a window that became active after
            // the request must never do so. In either case, wait for the
            // helper to actually own focus before promoting the game.
            const click = lease.pointer_at;
            if (approvedEpoch === lease.epoch || (active && windows.indexOf(active) === -1) ||
                !Number.isSafeInteger(click) || click <= 0 || click <= activeSince || click > now ||
                now - click > pointerHandoverMs) return deny(lease);
            approvedEpoch = lease.epoch;
            pointerHandover = {epoch: lease.epoch, source: active, since: activeSince, until: click + pointerHandoverMs};
            restore();
            return 'ready';
        }
        approvedEpoch = lease.epoch;

        if (!target.fullScreen) {
            restore();
            return 'ready';
        }
        if (owner) lastOwnerAt = now;
        if (!held) {
            held = {window: target, identity, above: !!target.keepAbove, below: !!target.keepBelow,
                changed: !target.keepAbove || !!target.keepBelow};
            if (held.changed) target.keepAbove = true;
            workspace.raiseWindow(target);
        }
        // A user window rule can prevent the temporary promotion. Do not
        // modify that rule or any desktop panel to work around it.
        if (!target.keepAbove || target.keepBelow) {
            restore();
            return 'unavailable';
        }
        const stack = workspace.stackingOrder;
        const index = stack.indexOf(target);
        if (index < 0) return deny(lease);
        if (stack.some((w, i) => i > index && w.dock && w.output === output &&
            overlaps(w.frameGeometry, target.frameGeometry))) workspace.raiseWindow(target);
        return 'ready';
    }

    return {update, restore, observeActivation, target: () => bound && bound.window};
}

function startFullscreenFocusGuard(workspace, helperPid, service, token, plugin) {
    const policy = createFullscreenFocusGuard(workspace, helperPid);
    const timer = new QTimer();
    timer.interval = 75;
    let stopped = false, applying = false, snapshot = null, watched = null;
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

    function refresh() {
        if (stopped || applying || !snapshot) return;
        if (Date.now() - renewedAt > 1500 || missedPulses > 20) { stop(); return; }
        applying = true;
        try {
            let status;
            try { status = policy.update(snapshot); }
            catch (_) { policy.restore(); status = 'unavailable'; }
            const target = policy.target();
            if (target !== watched) {
                if (watched && watched.stackingOrderChanged) watched.stackingOrderChanged.disconnect(refresh);
                watched = target;
                if (watched && watched.stackingOrderChanged) watched.stackingOrderChanged.connect(refresh);
            }
            if (snapshot.interactive) helperCall('acknowledge', JSON.stringify({epoch: snapshot.epoch, status}));
        } finally { applying = false; }
    }

    function poll() {
        if (stopped) return;
        if (++missedPulses > 20 || Date.now() - renewedAt > 1500) { stop(); return; }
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
    workspace.windowRemoved.connect(refresh);
    timer.timeout.connect(poll);
    timer.start();
    poll();
}
