# WallPull 待办事项

## 下一小版本（iPadOS）

- [ ] **空画廊主按钮多语言接入**：[VaultGalleryView.swift](ipad/WallPullIPad/Views/VaultGalleryView.swift#L47) 中 `EmptyStatePeerConnectButton` 仍硬编码了 `"从「\($0.alias)」挑壁纸入库"` 与 `"连接电脑 / 跨端传输"`，导致在 `English` / `日本語` 模式下仍显示中文。改为接入 [WallPullI18n.swift](ipad/WallPullIPad/Services/WallPullI18n.swift#L170) 中已定义的 `i18n.t.pickFromPC($0.alias)` 及对应的未连接多语言文案（记录于 `86-ipad-language-switcher-panoramas.webp` 核验）。
