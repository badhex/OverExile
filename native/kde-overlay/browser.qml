import QtQuick
import QtQuick.Window
import QtQuick.Controls
import QtWebEngine
import QtWebChannel

Item {
    id: root
    property var messages: ({})
    function translated(source) { return messages[source] || source }
    property alias pageUrl: web.url
    property var visualRects: []
    property var guideFrameCrops: []
    property rect guideFrameRect: Qt.rect(0, 0, 0, 0)
    property var guideColors: []
    function guideColor(index, fallback) {
        const rgb = guideColors[index] || fallback
        return Qt.rgba(rgb[0]/255, rgb[1]/255, rgb[2]/255, 1)
    }

    property bool reloadRequested: false
    property string reloadUpdateToken: ""
    function nativeRequestReload(updateToken) {
        if (reloadRequested || authenticationActive) return
        reloadUpdateToken = updateToken
        reloadRequested = true
        web.triggerWebAction(WebEngineView.RequestClose)
    }
    function nativeLoad(url) { web.url = url }
    function nativeRun(code) { web.runJavaScript(code, WebEngineScript.MainWorld) }
    // A busy renderer can receive many panel changes before it can measure
    // one. Keep only the latest waiting layout so it can catch up to the game.
    property bool applyingGamePanel: false
    property string pendingGamePanel: ""
    property int panelDocument: 0
    function nativeSetGamePanel(code) {
        if (applyingGamePanel) {
            pendingGamePanel = code
            return
        }
        applyingGamePanel = true
        const documentId = panelDocument
        web.runJavaScript(code, WebEngineScript.MainWorld, applied => {
            if (documentId !== panelDocument) return
            applyingGamePanel = false
            const next = pendingGamePanel
            pendingGamePanel = ""
            if (next && (next !== code || applied !== true))
                nativeSetGamePanel(next)
        })
    }
    function nativeResetGamePanel() {
        ++panelDocument
        applyingGamePanel = false
        pendingGamePanel = ""
    }
    function nativeEval(code, id) {
        web.runJavaScript(code, WebEngineScript.MainWorld, result => nativeControl.evaluated(id, result))
    }
    function nativeRegions(layout) {
        visualRects = layout.crops
        guideFrameRect = layout.frame
        guideFrameCrops = layout.frameCrops
        guideColors = layout.guideColors || []
    }
    function nativeFocus() { web.forceActiveFocus() }
    function nativeKeepActive() { web.lifecycleState = WebEngineView.LifecycleState.Active }

    // Provider navigation must not replace the game overlay or its trusted
    // bridge. Use a normal, explicitly labeled browser window with the same
    // isolated site profile. It has no native web channel or injected script.
    property bool authenticationActive: false
    readonly property string authOrigin: authLoader.item ? nativeControl.authenticationOrigin(authLoader.item.url) : ""
    property string authNoticeKey: "Sign in directly with the provider. OverExile never reads your credentials."
    function beginAuthentication(url, loadPage = true) {
        if (authenticationActive) {
            authWindow.requestActivate()
            return false
        }
        authLoader.active = true
        authenticationActive = true
        nativeControl.authenticationVisibility(true)
        authNoticeKey = "Sign in directly with the provider. OverExile never reads your credentials."
        if (loadPage) authLoader.item.url = url
        authWindow.show()
        authWindow.requestActivate()
        return true
    }
    function finishAuthentication(refreshPlanner = false) {
        if (!authenticationActive) return
        authenticationActive = false
        authReturn.stop()
        authWindow.hide()
        // The provider view is single-use. Navigating a hidden view to a blank
        // document can leave its beforeunload prompt blocking the shared UI.
        authLoader.active = false
        nativeControl.authenticationVisibility(false)
        // A completed sign-in updates the shared profile. Let the original
        // document ask about unsaved changes if it needs to reload.
        if (refreshPlanner)
            web.reload()
    }

    WebEngineProfile {
        id: isolatedProfile
        storageName: "OverExile"
        offTheRecord: false
        persistentStoragePath: nativeStorage
        cachePath: nativeCache
        httpCacheType: WebEngineProfile.DiskHttpCache
        onDownloadRequested: download => {
            if (download.view === web)
                nativeControl.downloadRequested(download)
            else
                download.cancel()
        }
    }

    WebChannel { id: channel }

    WebEngineView {
        id: web
        anchors.fill: parent
        profile: isolatedProfile
        backgroundColor: plannerOnly ? "#0c0f15" : "transparent"
        webChannel: channel
        activeFocusOnPress: true
        settings.localContentCanAccessRemoteUrls: false
        settings.localContentCanAccessFileUrls: false
        settings.screenCaptureEnabled: false
        settings.javascriptCanAccessClipboard: true
        settings.javascriptCanPaste: false
        settings.focusOnNavigationEnabled: false

        onNavigationRequested: request => {
            const destination = request.url
            if (request.isMainFrame && nativeControl.openAuthentication(destination, false, web.url)) {
                request.reject()
                root.beginAuthentication(destination)
            } else if (nativeControl.allowNavigation(destination, request.navigationType, request.isMainFrame, web.url)) {
                // A rejected redirect may still produce LoadStarted/Stopped.
                // Only accepted main-document navigation invalidates crops.
                if (request.isMainFrame)
                    nativeControl.navigationStarted(destination, web.url)
                request.accept()
            } else {
                request.reject()
            }
        }
        onNewWindowRequested: request => {
            const destination = request.requestedUrl
            if (nativeControl.openAuthentication(destination, request.userInitiated, web.url)) {
                if (root.beginAuthentication(destination, false))
                    request.openIn(authLoader.item)
            } else {
                nativeControl.newWindowRequested(destination, request.userInitiated, web.url)
            }
        }
        onPermissionRequested: request => request.deny()
        onJavaScriptDialogRequested: request => {
            if (request.type === JavaScriptDialogRequest.DialogTypeBeforeUnload)
                leaveWindow.ask(request)
        }
        onContextMenuRequested: request => { request.accepted = true }
        onLoadingChanged: info => {
            if (info.status === WebEngineView.LoadSucceededStatus)
                nativeControl.loadFinished(true, info.url)
            else if (info.status === WebEngineView.LoadFailedStatus || info.status === WebEngineView.LoadStoppedStatus)
                nativeControl.loadFinished(false, info.url)
        }
        onWindowCloseRequested: {
            if (root.reloadRequested) {
                root.reloadRequested = false
                nativeControl.reloadAccepted(root.reloadUpdateToken)
                root.reloadUpdateToken = ""
            }
        }
        onRenderProcessTerminated: (status, code) => nativeControl.rendererTerminated()

        Component.onCompleted: {
            channel.registerObjects({"bridge": nativeBridge})
            userScripts.insert(nativeStartup)
        }
    }

    Window {
        id: authWindow
        visible: false
        title: root.translated("OverExile sign-in — {origin}").replace("{origin}", root.translated(root.authOrigin))
        width: 920
        height: 760
        minimumWidth: 560
        minimumHeight: 440
        color: "#171b23"
        flags: Qt.Window
        transientParent: null
        onClosing: root.finishAuthentication()

        Rectangle {
            id: authHeader
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            height: Math.max(68, authNotice.y + authNotice.implicitHeight + 8)
            color: "#171b23"
            Text {
                y: 8
                anchors.left: parent.left
                anchors.leftMargin: 16
                anchors.right: cancelButton.left
                anchors.rightMargin: 12
                text: root.translated(root.authOrigin)
                color: "#dce7f1"
                font.pixelSize: 15
                font.bold: true
                elide: Text.ElideRight
            }
            Text {
                id: authNotice
                y: 35
                anchors.left: parent.left
                anchors.leftMargin: 16
                anchors.right: cancelButton.left
                anchors.rightMargin: 12
                text: root.translated(root.authNoticeKey)
                color: "#aebbc8"
                font.pixelSize: 12
                wrapMode: Text.WordWrap
            }
            Rectangle {
                id: cancelButton
                anchors.right: parent.right
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                width: Math.max(168, returnLabel.implicitWidth + 24); height: 40; radius: 5
                color: cancelMouse.containsMouse ? "#465466" : "#2f3b4a"
                Text {
                    anchors.centerIn: parent
                    color: "white"
                    id: returnLabel
                    text: root.translated(root.authOrigin === "https://app.solvedexile.com" ? "Return to OverExile" : "Cancel sign-in")
                }
                Accessible.role: Accessible.Button
                Accessible.name: returnLabel.text
                MouseArea {
                    id: cancelMouse
                    anchors.fill: parent
                    hoverEnabled: true
                    onClicked: root.finishAuthentication(root.authOrigin === "https://app.solvedexile.com")
                }
            }
        }
        Loader {
            id: authLoader
            active: false
            anchors.top: authHeader.bottom
            anchors.bottom: parent.bottom
            anchors.left: parent.left
            anchors.right: parent.right
            sourceComponent: WebEngineView {
                id: authWeb
                profile: isolatedProfile
                backgroundColor: "white"
                settings.localContentCanAccessFileUrls: false
                settings.localContentCanAccessRemoteUrls: false
                settings.screenCaptureEnabled: false
                settings.javascriptCanAccessClipboard: false
                settings.javascriptCanPaste: false
                onPermissionRequested: request => request.deny()
                onNavigationRequested: request => {
                    if (nativeControl.allowAuthenticationNavigation(request.url, request.isMainFrame)) {
                        request.accept()
                    } else {
                        request.reject()
                        root.authNoticeKey = "An unexpected sign-in destination was blocked. You can cancel and return to the planner."
                    }
                }
                onNewWindowRequested: request => {
                    if (request.userInitiated && nativeControl.allowAuthenticationNavigation(request.requestedUrl, true))
                        authWeb.url = request.requestedUrl
                }
                onUrlChanged: {
                    if (root.authenticationActive && nativeControl.authenticationReturned(url) && !loading)
                        authReturn.restart()
                }
                onLoadingChanged: info => {
                    if (root.authenticationActive && info.status === WebEngineView.LoadSucceededStatus && nativeControl.authenticationReturned(info.url))
                        authReturn.restart()
                    else if (root.authenticationActive && info.status === WebEngineView.LoadFailedStatus)
                        root.authNoticeKey = "The provider could not finish loading. Cancel to return to the planner."
                }
                onRenderProcessTerminated: (status, code) => root.finishAuthentication()
            }
        }
        Timer {
            id: authReturn
            interval: 1600
            repeat: false
            onTriggered: {
                if (root.authenticationActive && !authLoader.item.loading && nativeControl.authenticationReturned(authLoader.item.url))
                    root.finishAuthentication(true)
            }
        }
    }

    // A browser-item popup is clipped by the planner's measured rectangles
    // and input mask. Use a regular window for a genuine navigation decision.
    Window {
        id: leaveWindow
        title: root.translated("Leave the planner?")
        flags: Qt.Dialog
        modality: Qt.ApplicationModal
        transientParent: root.Window.window
        width: 430
        height: 145
        minimumWidth: 340
        minimumHeight: 135
        color: palette.window
        property var pending: null

        function ask(request) {
            request.accepted = true
            if (pending) {
                request.dialogReject()
                return
            }
            pending = request
            show()
            requestActivate()
            stay.forceActiveFocus()
        }
        function decide(leave) {
            if (!pending) return
            const request = pending
            pending = null
            hide()
            if (leave) request.dialogAccept()
            else {
                root.reloadRequested = false
                root.reloadUpdateToken = ""
                request.dialogReject()
            }
        }
        onClosing: event => {
            event.accepted = false
            decide(false)
        }
        Shortcut {
            sequence: "Escape"
            enabled: leaveWindow.visible
            onActivated: leaveWindow.decide(false)
        }
        Item {
            anchors.fill: parent
            anchors.margins: 18
            Label {
                anchors.top: parent.top
                anchors.bottom: actions.top
                anchors.left: parent.left
                anchors.right: parent.right
                text: root.translated("Leaving this page may discard unsaved planner changes.")
                verticalAlignment: Text.AlignVCenter
                wrapMode: Text.WordWrap
            }
            Row {
                id: actions
                anchors.bottom: parent.bottom
                anchors.right: parent.right
                spacing: 8
                Button { id: stay; width: Math.max(80, implicitWidth); text: root.translated("Stay"); onClicked: leaveWindow.decide(false) }
                Button { width: Math.max(80, implicitWidth); text: root.translated("Leave"); onClicked: leaveWindow.decide(true) }
            }
        }
    }

    // Qt WebEngine can preserve old opaque texels when web content changes
    // to transparent (for example, hiding a large canvas or a modal). Keep
    // the original browser item interactive, but never composite its full
    // texture directly. Only the controller's measured visual rectangles
    // may supply pixels. The independently measured native input mask also
    // includes transparent planning targets when appropriate.
    //
    // The hidden sentinel retains hideSource even when no crop is visible.
    // hideSource affects rendering, not the source item's pointer/key input.
    ShaderEffectSource {
        sourceItem: web
        hideSource: true
        live: false
        visible: false
        enabled: false
        width: 1
        height: 1
    }

    // Empty guide space blends directly with the game, independently of
    // WebEngine's retained texture and the window's pointer-input region.
    Repeater {
        model: root.guideFrameCrops
        delegate: Item {
            required property var modelData
            opacity: modelData.opacity
            x: modelData.x
            y: modelData.y
            width: modelData.width
            height: modelData.height
            clip: true
            enabled: false
            Rectangle {
                x: root.guideFrameRect.x - parent.x
                y: root.guideFrameRect.y - parent.y
                width: root.guideFrameRect.width
                height: root.guideFrameRect.height
                opacity: 0.55
                color: root.guideColor(0, [18, 22, 30])
                border.width: 1
                border.color: root.guideColor(1, [176, 160, 123])
            }
        }
    }
    Repeater {
        model: root.visualRects
        delegate: ShaderEffectSource {
            required property var modelData
            opacity: modelData.opacity
            sourceItem: web
            hideSource: true
            live: true
            enabled: false
            x: modelData.x
            y: modelData.y
            width: modelData.width
            height: modelData.height
            sourceRect: Qt.rect(modelData.x, modelData.y, modelData.width, modelData.height)
            textureSize: Qt.size(Math.max(1, Math.round(width * Screen.devicePixelRatio)),
                                 Math.max(1, Math.round(height * Screen.devicePixelRatio)))
            smooth: false
        }
    }
}
