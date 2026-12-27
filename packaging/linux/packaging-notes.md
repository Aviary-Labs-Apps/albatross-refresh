# Albatross Linux packaging notes

This file documents the minimal Linux packaging definitions for
Albatross (task 07). It intentionally avoids Flatpak: the initial
release relies on compositor D-Bus / socket access that a Flatpak
sandbox would block.

## Icon installation

The generated icons live in `assets/packaging/icons/hicolor/` in the
standard XDG hicolor theme layout:

```text
assets/packaging/icons/hicolor/16x16/apps/albatross.png
assets/packaging/icons/hicolor/32x32/apps/albatross.png
assets/packaging/icons/hicolor/48x48/apps/albatross.png
assets/packaging/icons/hicolor/64x64/apps/albatross.png
assets/packaging/icons/hicolor/128x128/apps/albatross.png
assets/packaging/icons/hicolor/256x256/apps/albatross.png
assets/packaging/icons/hicolor/512x512/apps/albatross.png
```

Install them to `/usr/share/icons/hicolor/<size>x<size>/apps/`
(e.g. `cp assets/packaging/icons/hicolor/16x16/apps/albatross.png
/usr/share/icons/hicolor/16x16/apps/`). The `.desktop` file
(`albatross.desktop`) references the icon by name: `Icon=albatross`.

## .deb

Minimal control file and file list (the `albatross` package):

```text
/usr/share/applications/albatross.desktop
/usr/share/icons/hicolor/16x16/apps/albatross.png
/usr/share/icons/hicolor/32x32/apps/albatross.png
/usr/share/icons/hicolor/48x48/apps/albatross.png
/usr/share/icons/hicolor/64x64/apps/albatross.png
/usr/share/icons/hicolor/128x128/apps/albatross.png
/usr/share/icons/hicolor/256x256/apps/albatross.png
/usr/share/icons/hicolor/512x512/apps/albatross.png
```

Control fields: `Package: albatross`, `Version: 0.1.0`,
`Section: utils`, `Priority: optional`, `Architecture: any`,
`Depends: libc6 libglib2.0-0 libgdk-pixbuf-2.0-0 libdbus-1-3`
(the runtime desktop environment packages needed by Slint and the
tray integration).

## .rpm

Minimal spec sketch:

```text
Name: albatross
Version: 0.1.0
Release: 1%{?dist}
Summary: Event-driven laptop refresh rate switching
License: MIT
%description
Albatross automatically adjusts display refresh rates from power state.
%files
/usr/share/applications/albatross.desktop
/usr/share/icons/hicolor/*/apps/albatross.png
```

## AUR PKGBUILD

Minimal PKGBUILD skeleton (the release binary is taken from the
release artifact; the source layout follows the file list above):

```bash
pkgname=albatross
pkgver=0.1.0
pkgrel=1
pkgdesc='Event-driven laptop refresh rate switching'
arch=('any')
depends=('libc6' 'libglib2.0-0' 'libgdk-pixbuf-2.0-0' 'libdbus-1-3')
makedepends=('desktop-file-validate' 'pkgbuild-fmt')
source=("$startdir/albatross.desktop" "$startdir"/albatross/release/albatross-app.exe)
# The install() function copies albatross.desktop to
# /usr/share/applications/ and the hicolor PNGs (from
# assets/packaging/icons/hicolor/) to
# /usr/share/icons/hicolor/<size>x<size>/apps/.
```

## Manual install (no packaging tool)

```bash
for d in 16x16 32x32 48x48 64x64 128x128 256x256 512x512; do
  mkdir -p ~/.local/share/icons/hicolor/$d/apps
  cp assets/packaging/icons/hicolor/$d/apps/albatross.png ~/.local/share/icons/hicolor/$d/apps/
done
cp packaging/linux/albatross.desktop ~/.local/share/applications/
# update the icon cache: update-desktop-database ~/.local/share/icons/hicolor
```
