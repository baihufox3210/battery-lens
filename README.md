# Battery Lens

以 Rust 原生讀取 Linux 無線周邊與系統電池，在 DMS（Dux Modular Shell，原 DankMaterialShell）的 DankBar 右側用圖示查看。點圖示會展開採用 DMS 主題色的圓角卡片，顯示裝置名稱、電量和充電狀態。頂欄顯示目前讀到的最低電量，電量低於或等於 20% 時會變色。

## 安裝 DMS 外掛

需要 Linux、Rust/Cargo、C 編譯器、pkg-config、libudev 開發檔和 DMS 2.0 以上。電量資料由系統的 UPower 與 BlueZ 提供，可依硬體安裝相應服務。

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

## ASUS 與 Flydigi USB HID

UPower 提供系統電池和 Linux 驅動已支援的周邊。BlueZ 補充已連線且提供 Battery1 的藍牙裝置。以下 USB 裝置可以直接查詢 HID，適用於裝置或接收器以這些 USB ID 出現時。

| 裝置 | USB ID | 顯示方式 |
| --- | --- | --- |
| ASUS ROG OMNI Receiver | `0b05:1ace` | 滑鼠和鍵盤分別查詢，有回報電量才顯示 |
| ASUS ROG Claymore II、Azoth 系列、相容的 Strix Scope 無線鍵盤 | `0b05:196b/1a83/1a85/1c24/1c25/1b3f/1cef/1aae/1b78/1a07` | 百分比 |
| Flydigi Vader 4/5 Pro、Apex 4/5/6 | `37d7:2401/2501/2502` | 按硬體回報以 10% 或 20% 為級距 |

ASUS ROG Strix Scope II RX（`0b05:1ab5`）是有線款，沒有電池讀數。清單以外的型號或控制器模式可能使用其他 USB ID，仍可經由 UPower 或 BlueZ 提供電量。

若面板提示無法存取 HID，安裝 udev 規則後重新插入接收器或 USB 線。規則透過 `uaccess` 授權目前登入的本機使用者，DMS 與 Battery Lens 仍以一般使用者身分執行。

```sh
sudo install -m 644 udev/70-battery-lens.rules /etc/udev/rules.d/70-battery-lens.rules
sudo udevadm control --reload-rules
```

此版本提供即時電量與頂欄低電量提示，歷史圖表、剩餘時間估算及通知尚未實作。

概念參考 [Battery Hub](https://github.com/battery-hub/battery-hub)。
