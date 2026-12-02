#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
package=target/arch/mxpad-0.4.0-1-x86_64.pkg.tar.zst
if [[ ! -f $package ]]; then ./package.sh; fi
sudo pacman -U -- "$package"
sudo udevadm control --reload-rules
for node in /sys/class/hidraw/hidraw*; do
  if grep -qx 'HID_ID=0003:0000046D:0000C354' "$node/device/uevent" 2>/dev/null; then
    sudo udevadm trigger --action=add "$node"
  fi
done
sudo udevadm settle
systemctl --user daemon-reload
systemctl --user enable mxpad.service
systemctl --user restart mxpad.service
