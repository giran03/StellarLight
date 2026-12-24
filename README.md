<div align="center">

<img src="src-tauri/icons/128x128.png" alt="StellarLight icon" width="96">

# StellarLight

Ambient lighting for WLED strips, driven by your Windows monitors.

![Platform](https://img.shields.io/badge/platform-Windows-blue)
![Built with](https://img.shields.io/badge/built%20with-Rust%20%2B%20Tauri-orange)

</div>

StellarLight lives in the system tray, reads the colours along the edges of your screens and sends them to a WLED controller over your network.

![Live preview of the strip around the screen, with colour settings](docs/images/lighting.png)

## Features

- **Guided setup** that connects to your WLED and fits the strip to your monitors.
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

Rotated (portrait) monitors are not captured yet.

## Getting started

1. Download the installer from the [latest release](https://github.com/giran03/StellarLight/releases/latest), then install and run StellarLight. On first launch it opens a short setup.
2. Enter your WLED controller's IP address or name and select **Connect**. The LED count is read from the controller.
3. Choose where the strip runs: **All sides** or **No bottom** of your screens.
4. Select **Test**, move LED 1 until the white dot matches your strip, and use **Reverse** if the direction is wrong.

After that StellarLight stays in the tray. Fine-tune capture areas and the strip path under **Areas & layout**.

**Nothing lights up?** In WLED, open **Sync Interfaces** and enable **Receive UDP realtime**.

## Build from source

Needs [Rust](https://rustup.rs) and [Node.js](https://nodejs.org).

```powershell
npm ci
```

```powershell
npx tauri build
```

The installer is written to `src-tauri\target\release\bundle\nsis\`.
