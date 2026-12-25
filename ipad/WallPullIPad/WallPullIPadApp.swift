import SwiftUI

@main
struct WallPullIPadApp: App {
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var systemColorScheme
    @StateObject private var vault: LocalVaultStore
    @StateObject private var localSend: LocalSendService
    @StateObject private var musicPlayer: MusicPlayerManager
    @StateObject private var i18n = WallPullI18n()

    init() {
        let store = LocalVaultStore()
        _vault = StateObject(wrappedValue: store)
        _localSend = StateObject(wrappedValue: LocalSendService(vault: store))
        _musicPlayer = StateObject(wrappedValue: MusicPlayerManager())
    }

    var body: some Scene {
        WindowGroup {
            VaultGalleryView(vault: vault, localSend: localSend, musicPlayer: musicPlayer)
                .environmentObject(i18n)
                .environment(\.colorScheme, vault.appearanceMode.colorScheme ?? systemColorScheme)
                .tint(vault.accentColor)
                .preferredColorScheme(vault.statusBarAppearanceMode.colorScheme)
                .onAppear {
                    let mp = musicPlayer
                    vault.onItemsDeleted = { mp.handleDeletedItems($0) }
                    ThemeRippleController.shared.applyWindowStyle(vault.appearanceMode, vault: vault)
                    localSend.start()
                }
                .onChange(of: scenePhase) { phase in
                    GalleryVideoPreviewCoordinator.shared.setPaused(phase != .active, reason: "sceneInactive")
                    if phase == .active {
                        ThemeRippleController.shared.applyWindowStyle(vault.appearanceMode, vault: vault)
                        localSend.handleAppDidBecomeActive()
                    } else {
                        ThemeRippleController.shared.cancelAllImmediately()
                        SpringCardDragController.shared.cancelAllImmediately()
                        vault.flushCatalogSaveNow()
                    }
                }
        }
    }
}
