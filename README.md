# Battery Lens

以 Rust 原生讀取 Linux 無線周邊與系統電池，在 DMS（Dux Modular Shell，原 DankMaterialShell）的 DankBar 右側用圖示查看。點圖示會展開採用 DMS 主題色的圓角卡片，顯示裝置名稱、電量和充電狀態。頂欄顯示目前讀到的最低電量，電量低於或等於 20% 時會變色。

## 安裝 DMS 外掛

需要 Linux、Rust/Cargo 和 DMS 2.0 以上。電量資料由系統的 UPower 與 BlueZ 提供，可依硬體安裝相應服務。

```sh
git clone https://github.com/baihufox3210/battery-lens.git
cd battery-lens
./scripts/install-dms.sh
dms ipc call plugin-scan scan
dms ipc call plugins enable batteryLens
```

在 DMS Settings → DankBar → Widgets 裡，將 **Battery Lens** 加到右側。點電池圖示即可展開面板。關閉時每 30 秒更新，開啟時立即更新並改為每 5 秒更新。

安裝器將 Rust 執行檔、QML 與 manifest 放進 `${XDG_CONFIG_HOME:-$HOME/.config}/dms/plugins/BatteryLens`，可用同一支安裝器更新。移除時先從頂欄移除並停用外掛，再刪除該目錄。

## Rust 命令列

也可獨立使用，無需 DMS。輸出一份 JSON 快照，其中 `percentage: null` 代表裝置目前沒有可用的數值。

```sh
cargo run --locked --release
```

UPower 提供系統電池及 Linux 驅動已支援的滑鼠、鍵盤、耳機與控制器。BlueZ 補充已連線且提供 Battery1 的藍牙裝置。USB 接收器只有在 Linux 驅動將電量公開給 UPower 時才會顯示。若硬體需要廠商私有協議，目前沒有內建 HID 探測。此版本提供即時電量與頂欄低電量提示，歷史圖表、剩餘時間估算及通知尚未實作。

概念參考 [Battery Hub](https://github.com/battery-hub/battery-hub)。
