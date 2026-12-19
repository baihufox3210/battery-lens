#!/bin/sh
set -eu

project_dir=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
target_dir="$project_dir/target/dms-install"
plugin_dir="${XDG_CONFIG_HOME:-$HOME/.config}/dms/plugins/BatteryLens"

cargo build --locked --release --manifest-path "$project_dir/Cargo.toml" --target-dir "$target_dir"
mkdir -p -- "$plugin_dir"
staging=$(mktemp -d "$plugin_dir/.install.XXXXXX")
trap 'rm -rf -- "$staging"' EXIT
install -m 755 -- "$target_dir/release/battery-lens" "$staging/battery-lens"
install -m 644 -- "$project_dir/dms/BatteryLens/BatteryLens.qml" "$project_dir/dms/BatteryLens/plugin.json" "$staging"
mv -f -- "$staging/battery-lens" "$staging/BatteryLens.qml" "$plugin_dir/"
mv -f -- "$staging/plugin.json" "$plugin_dir/"
printf 'Battery Lens installed at %s\n' "$plugin_dir"
