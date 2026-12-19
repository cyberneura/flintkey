# Icon sources

- `icon.svg`: the app icon (a flint stone with a spark in front).
- `icon-small.svg`: the app icon for the 16pt and 32pt (@1x) slots on macOS. The plate reaches the edge and the
  artwork is larger. Small lists (System Settings, Open With) draw these on a non-Retina display.
- `tray.svg`: the menu bar icon, a macOS template image (only its alpha is used).

Regenerate the files in `icons/` (needs `rsvg-convert`, from librsvg):

```shell
rsvg-convert -w 1024 -h 1024 icon.svg -o /tmp/flintkey-icon.png
pnpm -C apps/desktop tauri icon /tmp/flintkey-icon.png -o /tmp/flintkey-icons
cp /tmp/flintkey-icons/{32x32.png,128x128.png,128x128@2x.png} apps/desktop/src-tauri/icons/
rsvg-convert -w 44 -h 44 tray.svg -o apps/desktop/src-tauri/icons/tray-template.png
```

`tray-windows.png` (the system tray outside macOS) is `icon.svg` without its background plate, cropped to the star,
so the shape fills the 16px the tray gives it:

```shell
sed -e 's/viewBox="0 0 1024 1024"/viewBox="144 152 736 736"/' -e '/<rect /d' icon.svg | rsvg-convert -w 32 -h 32 -o apps/desktop/src-tauri/icons/tray-windows.png
```

`icon.ico` (Windows: the exe and the taskbar) has no transparent border, because Windows does
not add one and a border makes the icon look small there. Render only the background plate of `icon.svg`:

```shell
sed 's/viewBox="0 0 1024 1024"/viewBox="64 64 896 896"/' icon.svg | rsvg-convert -w 1024 -h 1024 -o /tmp/flintkey-icon-windows.png
pnpm -C apps/desktop tauri icon /tmp/flintkey-icon-windows.png -o /tmp/flintkey-icons-windows
cp /tmp/flintkey-icons-windows/icon.ico apps/desktop/src-tauri/icons/
```

The macOS files (`icon.icns`, `Assets.car`, `IconInfo.plist`) come from `macos-icon.swift` of the app-icon-sizing
skill (needs Xcode and `rsvg-convert`), not from `tauri icon`. Without `Assets.car` in the bundle, macOS 27 drew
the icon shrunk inside a light plate in small lists (seen in System Settings):

```shell
ICON_SKILL=~/.claude/skills/app-icon-sizing apps/desktop/scripts/build-macos-icon.sh
```
