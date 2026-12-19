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

## 周邊裝置相容性

UPower 提供系統電池和 Linux 驅動已支援的周邊。BlueZ 提供藍牙裝置的連線狀態與 Battery1 電量。若藍牙 HID 裝置只在 Linux 核心公開電池，Battery Lens 也會讀取該來源。Battery1 和核心皆缺少電量數值時，程式會嘗試讀取已連線裝置公開的標準 Bluetooth LE Battery Level（GATT `0x180F/0x2A19`）。裝置尚未回報數值時，面板會顯示「裝置未回報電量」。以下原生 HID 支援依 USB ID、介面與回報格式選擇驅動。測試涵蓋回報解析。實機支援仍取決於裝置韌體、連線模式和 Linux 權限。

| 裝置 | USB ID | 顯示方式 |
| --- | --- | --- |
| ASUS ROG OMNI Receiver | `0b05:1ace` | 滑鼠和鍵盤分別查詢，有回報電量才顯示 |
| ASUS ROG Claymore II、Azoth 系列、相容的 Strix Scope 無線鍵盤 | `0b05:196b/1a83/1a85/1c24/1c25/1b3f/1cef/1aae/1b78/1a07` | 百分比 |
| Flydigi Vader 4/5 Pro、Apex 4/5/6 | `37d7:2401/2501/2502` | 按硬體回報以 10% 或 20% 為級距 |
| Flydigi Charging Dock 2 Pro | `37d7:6001` | 被動讀取 20% 級距。充電時若底座只回報狀態，顯示「充電中」 |
| ASUS ROG / TUF 滑鼠、Falchion 鍵盤 | [原生 HID ID 表](src/hid/catalog.rs) | 涵蓋特定無線接收器與 USB 模式 |
| SteelSeries Arctis Nova 3P／5、Nova 7、Nova Pro Wireless | [原生 HID ID 表](src/hid/catalog.rs) | 百分比或由硬體級距換算 |
| HyperX Cloud III Wireless、Cloud III S Wireless | [原生 HID ID 表](src/hid/catalog.rs) | 百分比 |
| Corsair Void／Virtuoso | [原生 HID ID 表](src/hid/catalog.rs) | 百分比與充電狀態 |
| Logitech G325 | `046d:0b21` | 百分比與充電狀態 |
| 8BitDo Ultimate 2 Wireless／Ultimate 3 | `2dc8:6011/6012/202f` | 被動讀取含電池欄位的 D-input 回報 |

ASUS ROG Strix Scope II RX（`0b05:1ab5`）是有線款，沒有電池讀數。清單以外的型號或控制器模式可能使用其他 USB ID，仍可經由 UPower 或 BlueZ 提供電量。

飛智以 2.4 GHz 連線時，接收器需要暴露對應的 Flydigi HID 電量介面。Battery Lens 只查詢電量，不會切換手把模式或控制權。可在手把開啟並連上接收器時查看 Linux 目前辨識到的 USB HID ID 與介面。

```sh
cargo run --locked -- --usb-hid
```

### 藍牙手把顯示 Xbox Wireless Controller

部分 Flydigi 手把以 Xbox 相容模式連線時會向系統宣告 `045e:02e0`。名稱代表目前的連線模式，單憑 USB/HID ID 無法辨識實際的 Flydigi 型號。部分韌體雖在 HID 描述符列出電量報告，實際查詢時卻沒有提供數值。若這個模式也沒有公開 BLE Battery Service，就只能顯示連線中的手把與未知電量。有 2.4 GHz 接收器的型號可改以支援清單中的 USB 電量介面讀取。[Flydigi Vader 藍牙實測](https://github.com/FilipVajgand/openvader/blob/main/docs/BLUETOOTH.md)

### Direwolf 4 專用接收器

Direwolf 4 在 2.4 GHz XInput 模式下使用共用的 `045e:028e` ID。Battery Lens 透過 USB 廠商和產品名稱辨識接收器。安裝新版 udev 規則後，可在 DMS 卡片上按 **讀取電量**。查詢會短暫釋放遊戲輸入的 `xpad` 通道，查完會恢復驅動，因此請在遊戲暫停時操作。背景輪詢只偵測連線狀態，面板會標示上次手動讀取時間。

也可直接查詢。先執行 `battery-lens`，找出以 `flydigi-xinput:` 開頭的 `id`，再將完整 ID 傳給命令。

```sh
battery-lens --read-flydigi-xinput '<device-id>'
```

Battery Hub 的 Flydigi 驅動使用較新的 `37d7` HID 協議。Direwolf 4 的 XInput 查詢改用 classic USB 的 device-info 指令。接收器辨識已在 Linux 實機驗證，查詢封包及回報解碼已通過測試。成功讀到實機電量仍需本機 USB 權限。[Battery Hub Flydigi 驅動](https://github.com/battery-hub/battery-hub/blob/458c3bf/src/main/hid/drivers/controllers.js) · [Classic USB 協議](https://github.com/uiltonlopes/flydigi-space-station-mac/blob/main/docs/protocol.md)

### 選用 Linux 資料來源

- [OpenRazer](https://openrazer.github.io/) daemon 執行時，Battery Lens 會讀取它公開的電量 API，涵蓋其支援的 Razer 滑鼠與鍵盤。
- 已安裝 [HeadsetControl](https://github.com/Sapd/HeadsetControl) 且 DMS 能從 PATH 找到它時，Battery Lens 會讀取其 JSON 電量資料，補充 Logitech、SteelSeries、HyperX、Corsair、Razer 等品牌的相容耳機。該工具使用自身的 udev 規則，請依其文件安裝。
- Sony、Microsoft、Nintendo、Logitech HID++ 等裝置可透過 UPower 或 BlueZ 顯示，前提是目前的 Linux 驅動或連線模式有公開電量。

若面板提示無法存取 HID，安裝 udev 規則後重新插入接收器或 USB 線。規則透過 `uaccess` 授權目前登入的本機使用者，DMS 與 Battery Lens 仍以一般使用者身分執行。

```sh
sudo install -m 644 udev/70-battery-lens.rules /etc/udev/rules.d/70-battery-lens.rules
sudo udevadm control --reload-rules
```

如果接收器無法插拔，安裝規則後可用 `sudo udevadm trigger --action=add /sys/class/hidraw/hidrawN` 重新套用。將 `hidrawN` 換成該接收器的電量介面。

此版本提供即時電量與頂欄低電量提示，歷史圖表、剩餘時間估算及通知尚未實作。

概念參考 [Battery Hub](https://github.com/battery-hub/battery-hub)。
