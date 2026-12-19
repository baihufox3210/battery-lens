import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import Quickshell.Io
import qs.Common
import qs.DCommon.Widgets
import qs.Modules.Plugins

PluginComponent {
    id: root

    property var devices: []
    property var warnings: []
    property string errorMessage: ""
    property bool loaded: false
    readonly property int lowest: devices.reduce((minimum, device) =>
        device.percentage === null ? minimum : Math.min(minimum, device.percentage), 101)

    function refresh() {
        if (!reader.running) {
            timeout.restart();
            reader.running = true;
        }
    }

    Component.onCompleted: refresh()
    onInteractionActiveChanged: {
        if (interactionActive)
            refresh();
    }

    Timer {
        interval: root.interactionActive ? 5000 : 30000
        repeat: true
        running: true
        onTriggered: root.refresh()
    }

    Process {
        id: reader
        command: [Qt.resolvedUrl("./battery-lens").toString().replace(/^file:\/\//, "").split("/").map(decodeURIComponent).join("/")]
        stdout: StdioCollector { id: output }
        stderr: StdioCollector { id: errors }
        onExited: function(code) {
            if (!timeout.running)
                return;
            timeout.stop();
            try {
                if (code !== 0)
                    throw new Error(errors.text.trim() || "無法讀取電池資訊");
                const snapshot = JSON.parse(output.text);
                if (snapshot.devices.length === undefined || snapshot.warnings.length === undefined)
                    throw new Error("無法解析電池資訊");
                root.devices = snapshot.devices;
                root.warnings = snapshot.warnings;
                root.errorMessage = "";
            } catch (error) {
                root.devices = [];
                root.warnings = [];
                root.errorMessage = error.message;
            }
            root.loaded = true;
        }
    }

    Timer {
        id: timeout
        interval: 10000
        onTriggered: {
            reader.running = false;
            root.devices = [];
            root.warnings = [];
            root.loaded = true;
            root.errorMessage = "無法啟動 Battery Lens，或讀取電池資訊逾時";
        }
    }

    horizontalBarPill: Component {
        Row {
            spacing: 4
            DIcon {
                name: root.lowest <= 20 ? "battery_alert" : "battery_full"
                size: root.iconSize
                color: root.lowest <= 20 ? Theme.error : Theme.surfaceText
                anchors.verticalCenter: parent.verticalCenter
            }
            StyledText {
                visible: root.lowest <= 100
                text: root.lowest + "%"
                font.pixelSize: root.textSize
                anchors.verticalCenter: parent.verticalCenter
            }
        }
    }

    verticalBarPill: Component {
        DIcon {
            name: root.lowest <= 20 ? "battery_alert" : "battery_full"
            size: root.iconSize
            color: root.lowest <= 20 ? Theme.error : Theme.surfaceText
        }
    }

    popoutWidth: 396
    popoutContent: Component {
        PopoutComponent {
            headerText: "Battery Lens"

            Flickable {
                width: parent.width
                implicitHeight: Math.min(440, contentHeight)
                contentHeight: cards.implicitHeight
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                Controls.ScrollBar.vertical: Controls.ScrollBar {}

                ColumnLayout {
                    id: cards
                    width: parent.width
                    spacing: 8

                    StyledText {
                        Layout.fillWidth: true
                        Layout.margins: 8
                        visible: text.length > 0
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                        color: root.errorMessage ? Theme.error : Theme.surfaceVariantText
                        text: root.errorMessage || (!root.loaded ? "正在讀取電池資訊…"
                            : root.devices.length === 0 && root.warnings.length === 0
                            ? "目前沒有可顯示電量的裝置" : "")
                    }

                    Repeater {
                        model: root.devices
                        delegate: Rectangle {
                            id: card
                            required property var modelData
                            readonly property var device: modelData
                            readonly property color levelColor: device.percentage !== null && device.percentage <= 20
                                ? Theme.error : Theme.primary
                            Layout.fillWidth: true
                            implicitHeight: details.implicitHeight + 24
                            radius: 12
                            color: Theme.surfaceContainer

                            ColumnLayout {
                                id: details
                                anchors.fill: parent
                                anchors.margins: 12
                                spacing: 7

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 10

                                    DIcon {
                                        name: ({
                                            mouse: "mouse", keyboard: "keyboard", headset: "headphones",
                                            controller: "sports_esports", computer: "laptop"
                                        })[card.device.kind] || "devices"
                                        size: 20
                                        color: Theme.primary
                                    }
                                    StyledText {
                                        Layout.fillWidth: true
                                        text: card.device.name
                                        elide: Text.ElideRight
                                        textFormat: Text.PlainText
                                        font.weight: Font.DemiBold
                                    }
                                    StyledText {
                                        text: card.device.percentage === null ? "—" : card.device.percentage + "%"
                                        color: card.levelColor
                                        font.weight: Font.DemiBold
                                    }
                                }

                                Rectangle {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: 5
                                    visible: card.device.percentage !== null
                                    radius: 3
                                    color: Theme.surfaceVariant
                                    Rectangle {
                                        width: parent.width * (card.device.percentage ?? 0) / 100
                                        height: parent.height
                                        radius: parent.radius
                                        color: card.levelColor
                                    }
                                }

                                StyledText {
                                    Layout.fillWidth: true
                                    color: Theme.surfaceVariantText
                                    font.pixelSize: Theme.fontSizeSmall
                                    text: (({
                                        charging: "充電中", discharging: "使用電池", empty: "電量耗盡", full: "已充滿",
                                        xinput: "XInput 模式，請切到 DInput 讀取電量"
                                    })[card.device.state] || (card.device.percentage === null ? "裝置未回報電量" : ""))
                                        .concat(" · ", card.device.source).replace(/^ · /, "")
                                }
                            }
                        }
                    }

                    Repeater {
                        model: root.warnings
                        delegate: StyledText {
                            required property string modelData
                            Layout.fillWidth: true
                            Layout.margins: 8
                            color: Theme.surfaceVariantText
                            wrapMode: Text.Wrap
                            textFormat: Text.PlainText
                            text: modelData
                        }
                    }
                }
            }
        }
    }
}
