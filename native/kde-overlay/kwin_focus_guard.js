// This script runs only inside KWin, not in the embedded website. The
// controller supplies an exact XWayland window ID; the helper grants a
// short-lived lease only while its own interactive overlay requests focus.
function createFullscreenFocusGuard(workspace, helperPid) {
    let xid = 0, bound = null, held = null, deniedEpoch = null;
    let lastOwnerAt = -Infinity;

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
        restore();
        return 'denied';
    }

    function overlaps(a, b) {
        return a && b && a.x < b.x + b.width && b.x < a.x + a.width &&
            a.y < b.y + b.height && b.y < a.y + a.height;
    }

    function update(lease) {
        if (xid !== lease.target_id) {
            restore();
            bound = null;
            xid = lease.target_id;
            deniedEpoch = null;
        }
        if (!lease.interactive || !xid) {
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
            target.minimized || target.hidden || (!owner && !handover)) return deny(lease);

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

    return {update, restore, target: () => bound && bound.window};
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
                typeof value.interactive !== 'boolean') { stop(); return; }
            renewedAt = Date.now();
            missedPulses = 0;
            snapshot = value;
            refresh();
        });
    }

    workspace.windowActivated.connect(refresh);
    workspace.currentDesktopChanged.connect(refresh);
    workspace.currentActivityChanged.connect(refresh);
    workspace.windowRemoved.connect(refresh);
    timer.timeout.connect(poll);
    timer.start();
    poll();
}
