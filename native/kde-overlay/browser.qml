import QtQuick
import QtWebEngine
import QtWebChannel

Item {
    id: root
    property alias pageUrl: web.url
    property var visualRects: []

    function nativeLoad(url) { web.url = url }
    function nativeRun(code) { web.runJavaScript(code, WebEngineScript.MainWorld) }
    function nativeEval(code, id) {
        web.runJavaScript(code, WebEngineScript.MainWorld, result => nativeControl.evaluated(id, result))
    }
    function nativeRegions(rects) { visualRects = rects }
    function nativeFocus() { web.forceActiveFocus() }
    function nativeKeepActive() { web.lifecycleState = WebEngineView.LifecycleState.Active }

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
            if (nativeControl.allowNavigation(request.url, request.navigationType, request.isMainFrame, web.url))
                request.accept()
            else
                request.reject()
        }
        onNewWindowRequested: request =>
            nativeControl.newWindowRequested(request.requestedUrl, request.userInitiated, web.url)
        onPermissionRequested: request => request.deny()
        onContextMenuRequested: request => { request.accepted = true }
        onLoadingChanged: info => {
            if (info.status === WebEngineView.LoadStartedStatus)
                nativeControl.navigationStarted()
            else if (info.status === WebEngineView.LoadSucceededStatus)
                nativeControl.loadFinished(true, info.url)
            else if (info.status === WebEngineView.LoadFailedStatus)
                nativeControl.loadFinished(false, info.url)
        }
        onRenderProcessTerminated: (status, code) => nativeControl.rendererTerminated()

        Component.onCompleted: {
            channel.registerObjects({"bridge": nativeBridge})
            userScripts.insert(nativeStartup)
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

    Repeater {
        model: root.visualRects
        delegate: ShaderEffectSource {
            required property var modelData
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
