<div align="center">

<img src="src-tauri/icons/128x128.png" alt="StellarLight icon" width="96">

# StellarLight

Ambient lighting for WLED strips, driven by your Windows monitors.

![Platform](https://img.shields.io/badge/platform-Windows-blue)
![Built with](https://img.shields.io/badge/built%20with-Rust%20%2B%20Tauri-orange)

</div>

StellarLight lives in the system tray, reads the colours along the edges of your screens and sends them to a WLED controller over your network.

![Live preview of the strip around three monitors, with colour settings](docs/images/lighting.png)

## Features

- **Multiple monitors** in any arrangement, each one switchable on or off.
- **Editable capture areas:** drag and resize them with snapping, undo and redo.
- **Three colour methods:** average, vivid and dominant, with a saturation control.
- **Tuning:** brightness, smoothing, update rate and edge depth.
- **Strip setup:** LED count, start position, direction and a custom strip path.
- **Tray menu** for lighting, test pattern, brightness presets, the WLED dashboard and start with Windows. Middle-click the icon to pause.
- **Light and dark themes.**

<img src="docs/images/tray-menu.png" alt="StellarLight tray menu" width="264">

## What you need

- Windows 10 or 11 with the WebView2 runtime
- A controller running [WLED](https://kno.wled.ge/) on the same network, with realtime UDP enabled (the WLED default)
- An addressable LED strip of up to 490 LEDs

## Usage

1. Install and run StellarLight. It starts in the tray.
2. Left-click the tray icon and open **Settings**. Enter your controller's address (default `wled.local`).
3. Open **Areas & layout**, then **Strip setup**. Set the LED count and the strip path to match how the strip runs around your screens.
4. Turn on **Test pattern** from the tray menu to check the direction and start point.

## Build from source

Needs [Rust](https://rustup.rs) and [Node.js](https://nodejs.org).

```powershell
npm ci
```

```powershell
npx tauri build
```

The installer is written to `src-tauri\target\release\bundle\nsis\`.
