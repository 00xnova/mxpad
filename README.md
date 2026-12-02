# MX Creative Keypad for Omarchy

`mxpad` is a Rust / Ratatui editor for the USB Logitech MX Creative Keypad (046d:c354). A systemd user service reads the keypad, draws its nine LCD faces and runs the command assigned to each press. The editor can be closed while the service is running.

![The mxpad TUI on Omarchy using the Ethereal theme, with the nine Desktop keys and the selected Terminal binding.](assets/mxpad-tui.png)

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
| p on a selected key, or F3 in the editor or icon search | Choose a recent image or browse files |
| a on a selected key, or F5 while editing | Search Omarchy actions and installed apps |
| F4 while previewing a selected file | Switch between Keep copy and Link original |
| c / s, then select a destination and press Enter | Copy / swap a key on this or another page |
| u or Ctrl+Z on the grid | Undo a saved edit, copy, or swap |
| Tab / Shift+Tab | Move between label, shell command and icon |
| Ctrl+U | Clear the current field |
| Enter or Ctrl+S | Save and apply the binding |
| Esc | Cancel the edit |
| [ / ] | Browse pages in the editor |
| q | Close the editor |
| Physical left / right buttons | Change the page on the keypad |

In the icon picker, type a name such as `folder open`, paste a glyph, or enter a code point such as `U+EA99`. An empty search lists all 10,995 names, including aliases. Use ↑/↓ or Page Up/Page Down to browse the previews. Press **Enter** to copy the highlighted glyph into the icon field, then **Enter** again to save the key. **Esc** returns to the editor with your previous icon. You can also type text or an image path directly in the editor’s icon field. The search works offline using the catalog for the bundled font. [Nerd Fonts v3.5.1 glyph catalog](https://github.com/ryanoasis/nerd-fonts/blob/v3.5.1/glyphnames.json)

Press **a** and type an action such as `mute`, `workspace 3`, or the name of an installed desktop app. **Enter** fills the label, command, and suggested icon in the draft. Edit any of the three fields and press **Enter** to save.

Press **p** to choose a PNG or JPEG. After you select a file, **Keep copy** saves the original image bytes under `artwork/` beside your profile, so you can move or delete the source. For artwork you edit in another app, press **F4** to select **Link original** before saving. Existing image bindings and manually entered paths keep their link behavior. Each picker shows up to 12 recently saved icons or images, newest first. **Browse files…** opens the desktop chooser from the recent images list.

To rearrange keys, select the source and press **c** to copy or **s** to swap. Choose the destination with the grid controls, using **[** or **]** to change pages if needed. **Enter** applies the change and **Esc** cancels. From the grid, **u** or **Ctrl+Z** undoes up to 32 changes from this editor session. A swap and its undo each update both keys together.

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

## License

The original mxpad code is available under the [MIT License](LICENSE). The bundled OpenMono Nerd fonts, icon sets, and third-party components carry their own [license notices](notices/).
