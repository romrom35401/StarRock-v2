# StarRock

StarRock is a compatibility layer that runs an Xbox Series X game build
natively on a Windows PC. It loads the console executable, answers its calls
to the console's system libraries, turns its D3D12.X graphics work into
ordinary Direct3D 12 and translates its shaders for the PC's graphics card.
You supply the game files yourself.

This repository contains no game files, no game code and no game assets. It is
not affiliated with, endorsed by or connected to the game's developer or
publisher.

## What works

- Runs the game through Direct3D 12 on 64-bit Windows 10 and 11.
- Optional upscaling with NVIDIA DLSS or AMD FSR, in place of the game's own.
- Hardware ray tracing, with a setting to turn it off.
- A frame rate limit from 30 up to unlimited.
- Mouse and keyboard, as `bindings.ini` binds them.
- Pads: XInput pads, and the DualShock 4 and DualSense when `SDL3.dll` is
  present (see [Optional files](#optional-files)).

## Layout

| Path | What it is |
| --- | --- |
| `apps/engine` | The program, `starrock-engine.exe` |
| `crates/starrock-gpu` | D3D12.X to host Direct3D 12; the on-screen cards in `src/ui*` |
| `crates/starrock-shader` | The shader translator |
| `crates/starrock-hle` | The console's system libraries; the settings file and menu in `src/settings*` |
| `crates/starrock-game` | Per-game hooks and the settings table (`src/settings.rs`) |
| `crates/starrock-loader`, `-pe`, `-formats`, `-pipeline`, `-core`, `-tracy` | Loading, executable parsing, data formats, pipelines, shared code, profiling |
| `shaders/replace` | Replacement shaders, compiled at build time |

## Requirements

- Windows 10 or 11, 64-bit, and a Direct3D 12 graphics card.
- **Below 32 GB of installed system RAM, StarRock is unlikely to run reliably, even with Memory Saver.** We recommend 48 GB or more. For 1440p with ray tracing, 64 GB gives Windows and other apps more room. We have yet to validate a minimum on a physical 32 GB PC.
- Memory Saver releases idle graphics buffers in system RAM sooner. It turns on automatically with 32 GB of installed RAM or less. Toggle it beside Launch or choose Auto under Settings > Display.
- Rust 1.98.1 for `x86_64-pc-windows-msvc`. `rust-toolchain.toml` pins it, so
  [rustup](https://rustup.rs) installs it by itself on the first build.
- A C++ compiler: the Visual Studio Build Tools with the C++ workload. The
  bundled D3D12 Memory Allocator (`crates/starrock-gpu/d3d12ma`) is compiled
  as C++17 during the build.
- `dxc`, the DirectX shader compiler, for the replacement shaders in
  `shaders/replace`. The build uses the one the `DXC` environment variable
  names, else the newest one in the Windows SDK
  (`C:\Program Files (x86)\Windows Kits\10\bin\<version>\x64\dxc.exe`), else
  `dxc` on the `PATH`. A shader that fails to compile fails the build.
- Microsoft's Direct3D 12 Agility SDK runtime in a `D3D12` folder beside
  `starrock-engine.exe` (see below).

## Building

```
cargo build --release --locked -p starrock-engine
```

This makes `target\release\starrock-engine.exe` and compiles the replacement shaders
into `target\shader-replace`.

### The D3D12 folder

`starrock-engine.exe` asks Windows for Agility SDK version 620 from the folder
`.\D3D12\` beside itself (`apps/engine/src/agility.rs`). Without that folder
no Direct3D 12 device is made. Put these two files from Microsoft's NuGet
package `Microsoft.Direct3D.D3D12` version 1.620.2 (folder
`build/native/bin/x64` inside the package) into `target\release\D3D12`:

- `D3D12Core.dll`
- `d3d12SDKLayers.dll`

They are Microsoft's files under Microsoft's licence; this repository does not
contain them.

### Optional files

In **Settings > Frames**, MFG Unlocker enables dashdogy's optional plug-in on the next launch. Select DLSS as the frame generator and choose a multiplier. The game reports the levels supported by the active runtime, up to 6x. For a source build, place the upstream `MFGUnlocker.dll` in `plugins/mfg-unlocker/` beside the engine. [MFG Unlocker v1.7.3](https://github.com/dashdogy/MFG-Unlocker/releases/tag/v1.7.3)

The Windows release ZIP includes NVIDIA's DLSS upscaling, frame generation and Reflex runtimes in `bin/streamline`. For source builds, use the paths below. These files are loaded at run time when present. The game runs without them.

| For | Files | Where the program looks |
| --- | --- | --- |
| DLSS upscaling | `nvngx_dlss.dll` | Beside `starrock-engine.exe`, then the folder `STARROCK_DLSS_PATH` names. The NVIDIA driver supplies the rest. |
| DLSS frame generation and Reflex through Streamline | `sl.interposer.dll`, `sl.common.dll`, `sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll`, `nvngx_dlssg.dll` | The folder `STARROCK_STREAMLINE_DIR` names, else `streamline` beside `starrock-engine.exe`. `sl.interposer.dll`'s signature is checked before it is loaded. |
| FSR upscaling and FSR frame generation | `amd_fidelityfx_loader_dx12.dll` and, beside it, `amd_fidelityfx_upscaler_dx12.dll` and `amd_fidelityfx_framegeneration_dx12.dll` | The folder `STARROCK_FSR_PATH` names. |
| DualShock 4 and DualSense | `SDL3.dll` | The folder `STARROCK_SDL_PATH` names, else beside `starrock-engine.exe`. Without it, pads come from XInput. |

NVIDIA's files come from NVIDIA's Streamline SDK, AMD's from AMD's FidelityFX
SDK and `SDL3.dll` from the SDL project. None of them are in this repository.

## Running

```
set STARROCK_SHADER_REPLACE=%CD%\target\shader-replace
set STARROCK_MNK_BINDINGS=%CD%\bindings.ini
target\release\starrock-engine.exe run "<game folder>\<the game's exe>" --execute
```

Without `--execute` the program loads and binds the executable and stops
there.

The first start prepares the game's shaders once. A "PREPARING SHADERS" card
shows at the top of the picture and the game waits at its menu until it is
done. This can take several minutes. Later starts use the cache.

StarRock ships a list of slow states found during play and a GPU scan of
title build 1.0.2.1. The game preloads matching states by default.
For optional extra tuning after playing, you can scan the pipelines recorded on your PC. With
the game closed, open StarRock.exe and select **Scan pipelines**. It times each cached
pipeline on your GPU, including known variants. When the scan finishes,
the next game launch preloads states that took at least 50 ms to load.
The timing report is in `cache\pipelines\pipeline-scan.tsv`. You can rerun
the scan after a GPU or driver change to update your local timings.

### Environment variables

| Variable | What it does |
| --- | --- |
| `STARROCK_CACHE_DIR` | Cache folder (translated shaders, images). Default `%LOCALAPPDATA%\StarRock\cache`. Must be outside this repository. |
| `STARROCK_DATA_DIR` | Data folder (saves, storage, settings). Default `%LOCALAPPDATA%\StarRock\data`. Must be outside this repository. |
| `STARROCK_GAME_DIR` | The game folder, for `starrock-engine config` and `starrock-engine census`. `run` takes the executable's path instead. |
| `STARROCK_SHADER_REPLACE` | The folder of compiled replacement shaders, normally `target\shader-replace`. Without it the program looks in `shader-replace` beside `starrock-engine.exe` and two folders up, and does not start if neither exists. |
| `STARROCK_MNK_BINDINGS` | Path of `bindings.ini`. Unset: no mouse and keyboard binding. |
| `STARROCK_RESOLUTION` | Output size: `3840x2160`, `2560x1440`, `1920x1080`, `1664x936` or `1280x720`. |
| `STARROCK_FRAME_RATE` | Frame rate limit, 1 to 1000; 1000 means unlimited. |
| `STARROCK_RT` | Ray tracing: `on`/`1` or `off`/`0`. |
| `STARROCK_FPS_COUNTER` | `0` starts with the frame-rate counter hidden. |
| `STARROCK_UI_PCT` | Scale of the on-screen cards in percent (50 or more). Default: 117 at 1080 lines, in step with the output height. |

A variable that sets a setting wins over the settings file, and the menu shows
that row as FIXED. Run `starrock-engine config` to see the cache, data and game
folders in use.

### Mouse and keyboard

`bindings.ini` at the top of this repository binds keys and mouse buttons to
the pad's buttons, triggers and left stick; the mouse moves the right stick.
Its comments explain the format. Point `STARROCK_MNK_BINDINGS` at it, or at
your own copy.

While driving, W accelerates, S brakes or reverses, and A/D steer. Hold the
right mouse button to aim and click the left mouse button to fire, including
while accelerating. On foot and in passenger seats, aim and fire keep their
usual bindings.

## In-game keys

| Key | What it does |
| --- | --- |
| F1 | Opens and closes the settings menu. |
| F3 | Shows or hides the frame-rate counter. |

In the menu:

| Keyboard | Pad | Action |
| --- | --- | --- |
| Up, Down | D-pad or left stick up, down | Choose a row |
| Left, Right, Enter | D-pad or left stick left, right; A | Change its value |
| Q, E (also Tab, Page Up, Page Down) | LB, RB | Previous or next tab |
| Esc, F1 | B | Close |

While the menu is open the game gets no pad or keyboard input.

The frame-rate counter, in the top left corner, shows frames per second (as a
large figure coloured by how near it is to 60), the time a frame takes, the
rate of the slowest frames of the last seconds, the processor's and the
card's share of a frame, and a graph of frame times with a line at 60. A row
under the graph shows the scene's and the output's height, the upscaler,
frame generation and ray tracing.

## Settings

Settings are saved to `settings.ini` in the data folder, one per title:
`<data folder>\<title id>\settings.ini`, by default
`%LOCALAPPDATA%\StarRock\data\<title id>\settings.ini`. The file is written
with its defaults on the first start. Each change in the menu is saved at
once. Every row also offers DEFAULT, the game's own value. Rows tagged
RESTART apply at the next start; the others apply while the game runs.

### DISPLAY

- **Resolution** (RESTART): the size the game draws at, its window and back buffers.
- **Frame rate limit**: 30, 40, 60, 90, 120, 144 or unlimited; the game clock follows it.
- **Sync interval**: screen refreshes per frame; used only when the frame rate limit is 0.
- **Gamma**: the picture's gamma, 0 to 30; 15 is the game's own.

### PICTURE

- **Upscaler**: off (the game's own), DLSS or FSR (FSR 4 where the card has it, else FSR 3.1).
- **Upscaler mode**: how large DLSS or FSR draws: quality, balanced, performance or ultra performance.
- **Sharpening**: sharpens the upscaled picture, off to 1; FSR's own under FSR, NVIDIA Image Scaling under DLSS.
- **Render scale**: the size the game's own upscaler draws at, 1/1 by default; not used with DLSS or FSR.
- **Anti-aliasing (TAA)**: the game's temporal anti-aliasing: 0 off, 1 or 2 on.
- **Motion blur**: the game's motion blur, on or off.
- **Motion blur limit**: the longest the motion blur gets.
- **Motion blur strength**: how long the motion blur is, as a factor.
- **Texture detail**: streamed textures one or two levels coarser, for a card whose memory fills.

### FRAMES

- **Frame generation**: off, 2x, 3x or 4x pictures per game frame (FSR makes one); needs DLSS or FSR upscaling.
- **Frame generator**: DLSS frame generation (RTX 40 and 50 cards) or FSR's (any card).
- **NVIDIA Reflex**: off, on or boost; lowers input delay on NVIDIA cards.

### RAY TRACING

- **Ray tracing** (RESTART): off removes ray-traced shadows, light and reflections; faster, but rooms get darker.
- **Ray-traced sun shadows**: quality of the sun's ray-traced shadows.
- **Ray-traced local shadows**: quality of local lights' ray-traced shadows.
- **Ray-traced distant lights**: ray-traced shadows of distant lights, on or off.
- **Ray-traced moving shadows**: ray-traced shadows of moving objects, on or off.
- **Ray tracing structures**: quality of the structures the rays are traced through.

### GAME QUALITY

The game's own quality settings (shadows, lighting, water, textures, detail
distances and more); not all of them have been tested on PC.

## Credits

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors: the base of everything here. GPL-3.0-or-later.
- **CNF**: the engine this project was built from, a private modified version
  of VIctory.
- **[XCL](https://github.com/ivall/xcl)** by ivall and its contributors
  (GPL-2.0-only): a reference for how the same game behaves under another
  layer.
- **[Darner](https://git.gtahub.st/TrustNo1/Darner)** by TrustNo1 and its
  contributors (GPL-3.0): the source of the mouse and keyboard support
  (`crates/starrock-hle/src/modules/gameinput/mnk.rs`).
- The earlier forks this project grew through, whose work shaped the settings
  menu and the frame-rate counter:
  **[foxhound](https://github.com/readmet3xt-lab/foxhound)** by readmet3xt-lab,
  **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**,
  **[avatarmanz/VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX)**,
  **[codec-d/cool_fox](https://github.com/codec-d/cool_fox)**,
  **[DexNom/VIctory](https://github.com/DexNom/VIctory)**,
  **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**
  and **[trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)**.
- Third-party code in this tree, under its own licence:
  - [D3D12 Memory Allocator](https://github.com/GPUOpen-LibrariesAndSDKs/D3D12MemoryAllocator),
    Advanced Micro Devices, Inc., MIT (`crates/starrock-gpu/d3d12ma`, with
    `LICENSE.txt` and `NOTICES.txt`).
  - NVIDIA Image Scaling, NVIDIA Corporation, MIT
    (`crates/starrock-gpu/src/nis`, with `LICENSE.txt`).
  - AMD's address library (addrlib) as shipped in Mesa, Advanced Micro
    Devices, Inc., MIT: the texture layout tables in
    `crates/starrock-formats/src/texture.rs`.
  - Mesa's ACO opcode table, Valve Corporation, MIT: the GFX10 opcode names in
    `crates/starrock-shader/src/gfx10/opcodes.rs`.
- NVIDIA DLSS, Streamline and Reflex are NVIDIA's, and AMD FidelityFX is
  AMD's. They are loaded at run time from files you supply.
- Much of this code was written with
  [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
