# Clouds

A WebAssembly and WebGPU browser port of the **Horizon** voxel client written in Rust. Clouds runs directly in modern WebGPU-enabled browsers using static client-side files with no backend server required.

## Requirements & Browser Support

- **WebGPU-enabled browser:** Brave, Google Chrome, or Microsoft Edge (desktop).
- **Local storage:** Browser support for **OPFS** (Origin Private File System) or **IndexedDB** for caching game assets and persisting worlds.
- **Game assets (`resources.zip`):** Clouds does not bundle copyrighted assets. On first launch, provide a `resources.zip` containing your prepared `assets/`, `data/`, `worldgen/`, `biome-parameters/`, `horizon-data.bin`, and optional `sounds/` files. It is streamed directly into browser storage and cached for future sessions.

## Running Locally

Start the local HTTP server (which serves the required Cross-Origin Isolation headers) from the repository root:

```bash
python3 serve.py 8080
```

Then open [http://127.0.0.1:8080/](http://127.0.0.1:8080/) in a WebGPU-enabled browser, drop or select your `resources.zip`, and click **Play Clouds**.

## Controls & UX

- **Loading Screen:** Displays progress while the WebAssembly module downloads, cached assets hydrate, and the WebGPU renderer initializes.
- **Mouse Capture & Pause (`ESC`):** Left-click inside the 3D viewport to lock the pointer for camera look. Pressing `ESC` releases pointer lock and opens the in-game pause menu; pressing `ESC` inside inventories or menus closes the active UI screen.
- **Options & Worlds:** Open **Options & Worlds** from the top bar (or after quitting) to configure player name, render distance, Creative mode, and browser storage, or to select, create, delete, import, and export world saves as `.zip` archives.
- **Quit Menu:** Exiting the game displays a **Game Closed** overlay with **Relaunch Game** and **Options & Worlds** actions.

## Building from Source

### Prerequisites

- Rust toolchain with `rust-src` and the `wasm32-unknown-unknown` target
- `wasm-bindgen-cli` (`cargo install -f wasm-bindgen-cli`)

### Build

Run the `xtask` builder from the repository root to compile `clouds-wasm` and regenerate `clouds.js` and `clouds_bg.wasm`:

```bash
cargo run -p xtask -- clouds-wasm
```

## Automated Test Harness

An end-to-end headless browser test harness is included at `scripts/test_wasm.mjs`. It starts `serve.py`, launches headless Brave with WebGPU enabled, ingests `~/Downloads/resources.zip`, boots a world, verifies frame rendering and `AudioContext` initialization, triggers a save + VFS sync, and checks for clean logs:

```bash
node scripts/test_wasm.mjs
```

## License

Licensed under the **MIT License**. See `LICENSE` and `THIRD_PARTY_NOTICES.md` for details.
