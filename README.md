# MX Creative Keypad for Omarchy

`mxpad` is a Rust / Ratatui editor for the USB Logitech MX Creative Keypad (046d:c354). A systemd user service reads the keypad, draws its nine LCD faces and runs the command assigned to each press. The editor can be closed while the service is running.

## Install

From this project directory on Omarchy, run:

```sh
./install.sh
```

The installer uses the local Arch package in `target/arch/`. If the package has not been built, it builds it first with Cargo and makepkg. Arch base-devel and a current Rust toolchain are required to build from source. To rebuild after changing the source, run `./package.sh` before installing.

Installation adds the **MX Creative Keypad** launcher, a graphical-session user service, and a udev rule granting the active desktop user access to this keypad. Run the installer as your desktop user. It invokes sudo for pacman and udev, and enables the service under your account.

## Edit the keypad

Open **MX Creative Keypad** from the Omarchy launcher for a dedicated Foot window using OpenMono Nerd. Running `mxpad` inside an existing terminal uses that terminal’s font. For a workspace-only preview, run `cargo run --locked`.

| Control | Action |
| --- | --- |
| Arrows, hjkl or 1–9 | Select a key in the displayed page |
| Enter | Edit the selected key |
| i on a selected key, or F2 while editing | Open the Nerd Fonts search bar |
| p on a selected key, or F3 in the editor or icon search | Open the image file browser |
| Tab / Shift+Tab | Move between label, shell command and icon |
| Ctrl+U | Clear the current field |
| Enter or Ctrl+S | Save and apply the binding |
| Esc | Cancel the edit |
| [ / ] | Browse pages in the editor |
| q | Close the editor |
| Physical left / right buttons | Change the page on the keypad |

In the icon picker, type a name such as `folder open`, paste a glyph, or enter a code point such as `U+EA99`. An empty search lists all 10,995 names, including aliases. Use ↑/↓ or Page Up/Page Down to browse the previews. Press **Enter** to copy the highlighted glyph into the icon field, then **Enter** again to save the key. **Esc** returns to the editor with your previous icon. You can also type text or an image path directly in the editor’s icon field. The search works offline using the catalog for the bundled font. [Nerd Fonts v3.5.1 glyph catalog](https://github.com/ryanoasis/nerd-fonts/blob/v3.5.1/glyphnames.json)

To use a picture, press **p** on a key or **F3** while editing it. Choose a PNG or JPEG in the desktop file browser and confirm your selection. The editor shows a thumbnail. Press **Enter** to save it to the key or **Esc** to discard the edit. Cancelling the file dialog preserves the draft. The keypad uses the original file, so keep it at the selected path.

The starter Desktop page includes terminal, browser, files, region capture, workspace 2, night light and audio controls. The Workspaces page selects slots 1–9 on the focused monitor. The service starts on Desktop. Browsing pages in the editor leaves the physical page under the keypad's own navigation buttons.

Commands run through `/bin/sh -c` in your graphical user session. A blank command disables the key. An icon can be a short text symbol or a PNG/JPEG path. Relative image paths resolve alongside the configuration file, and `~/` paths resolve against your home. Saving a key updates `~/.config/mxpad/keypad.toml` (or XDG_CONFIG_HOME). To add a page, duplicate a page with all nine key entries in that file and change its name and bindings.

## Omarchy theme

The TUI and LCD faces pick up the active background, foreground, accent, selection and muted colors. Both refresh after an Omarchy theme change. Current Omarchy releases store the merged palette in `~/.local/state/omarchy/current/theme/colors.toml`. The editor also checks the older config location. The LCD labels and starter icons use the bundled OpenMono Nerd Regular. The launcher uses the same family with its bold weight. [OpenMono Nerd v1.001](https://github.com/anomalyco/openmono/releases/tag/v1.001)

The service sleeps until the keypad, a watched settings file, or a child action needs attention. It watches for USB hotplug while disconnected and reloads changed key artwork, including PNG/JPEG file replacements.

## Check the hardware

```sh
mxpad doctor
systemctl --user status mxpad.service
journalctl --user -u mxpad.service -f
```

For the first physical test, select the Desktop page with a page button, then press the top-left key labeled **Terminal**. It should open your default Omarchy terminal. If USB detection succeeds but access is denied, reconnect the keypad after installation. The service retries automatically.

To remove the installation, run `systemctl --user disable --now mxpad.service`, then `sudo pacman -R mxpad`. The user profile stays in your configuration directory.

The HID implementation follows the report layouts in [LogiLinux](https://github.com/logilinux/logilinux) and [node-logitech-mx-creative-console](https://github.com/Julusian/node-logitech-mx-creative-console). License notices are in `notices/`.
