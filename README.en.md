[日本語](README.md) | **English**

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="crates/gsg-app/assets/brand/gse_lockup_dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="crates/gsg-app/assets/brand/gse_lockup_light.svg">
    <img alt="Grand Strategy Engine" src="crates/gsg-app/assets/brand/gse_lockup_light.svg" width="480">
  </picture>
</p>

# GrandStrategyEngine

A 2D grand strategy engine written in Rust, built around minimal dependencies, full determinism, and first-class AI agent integration (**M6 Technical Preview / win-rate balance under active tuning**).

![GrandStrategyEngine screenshot (Simple Mode)](docs/screenshot_prototype.png)

- **Web Demo (GitHub Pages)**: https://nyenuwai-2nd.github.io/GrandStrategyEngine/
  - Switch scenarios from the faction-select screen, the top-right `☰` menu, or URL hash flags: `#regions` (default — Japan 8 Regions), `#simple` (compat `#prototype` — Japan 4 Factions), `#fictional` (Fictional Continent), `#en` / `#ja` (auto-detected from browser language when omitted), `#dev`, and `#webgl` (WebGL2 fallback). Flags can be combined with commas (e.g. `#regions,en,webgl`).

## Overview

The engine separates a **UI/GPU-independent deterministic core** from data and thin clients in three layers. See [docs/architecture.md](docs/architecture.md) for the full design.

- **Data / Mod layer**: JSON definitions and PNG province maps under `assets/`.
  - **3 playable Web scenarios**:
    - `assets/japan_regions/` (`#regions`, Web default): **Japan 8 Regions** — 57 land provinces (Hokkaido split into 7 subprefectures + 50 unchanged prefectures), 8 states, 8 realms, 6 ocean sea lanes, diplomacy enabled (`rules.diplomacy`).
    - `assets/prototype/` (`#simple`, compat `#prototype`): **Simple Mode** — 53 land provinces, 8 states, 4 realms, 3 terrains (plains, mountains, islands).
    - `assets/examples/fictional_continent/` (`#fictional`): **Fictional Continent** — a data-driven second scenario showcasing multiple unit types, multiple resources, terrains, custom imagery, and localization tables.
  - **Regression baseline (not a Web menu scenario)**:
    - `assets/`: 3-realm M3 regression test baseline (`data_hash = 0x412409b7a4d549b9`, no resources or victory conditions).
- **Deterministic simulation core** (`crates/gsg-core`): Pure Rust with zero UI, GPU, or networking dependencies (only `serde`, `serde_json`, `image` [PNG only], and `thiserror`). Uses fixed-point arithmetic (`Fixed`, 1/1000 milli precision), deterministic ordering (`BTreeMap`, ascending IDs), seeded PRNG, and `data_hash` / `state_hash` verification so native GUI, CLI, MCP, and WebAssembly produce identical trajectories from the same inputs.
- **Thin clients / tools**:
  - Desktop & Web GUI (`crates/gsg-app`: eframe + wgpu + egui)
  - Headless CLI (`crates/gsg-cli`: validation, deterministic replay, long-run observer `observe`)
  - MCP server for AI agents (`crates/gsg-mcp`: stdio JSON-RPC 2.0; see [crates/gsg-mcp/README.md](crates/gsg-mcp/README.md) and [docs/agent_skills/gsg-balance/SKILL.md](docs/agent_skills/gsg-balance/SKILL.md))
  - Map generation utility (`crates/gsg-mapgen`)

## Large-Map Stress Test

Measured on a synthetic rectangular-grid map (**10,032** land provinces, **80** realms, **5632×2048** px, seed 1, Windows native; see [docs/stress_test_large_map.md](docs/stress_test_large_map.md)):

- **Headless 365 days (diplomacy ON, post-Wave 1 optimization)**: **4.63 s** (`12.69 ms/day`), **0 errors** (down from 25.04 s, **5.41×** faster; ON/OFF ratio `1.81× -> 0.97×`).
- **Peak RAM (pre-optimization baseline)**: **62 MB** headless (**398.7 MB** in real-GPU GUI with 5632×2048 map and 3,243 units).
- **Diplomacy panel open (paused, Day 10)**: **100×** faster (`53.95 ms -> 0.54 ms`, well within a 60 fps frame budget).
- **Country labels**: bit-exact layout acceleration (up to 4.7× total rebuild / 16.0× `compute_layout` on T4 day 0, 2.6× on `japan_regions`) plus 4 Hz (`0.25 s`) throttling while unpaused.

## Requirements

- **Rust 1.95+** (matches `rust-version = "1.95"` in `crates/gsg-app/Cargo.toml`).
- A GPU supporting a wgpu backend (DirectX 12 / Vulkan / Metal / WebGPU / WebGL2).
- On Linux, install the system packages required by eframe / wgpu / ALSA audio (exact match to `.github/workflows/ci.yml`):

  ```sh
  sudo apt-get install -y --no-install-recommends pkg-config libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libasound2-dev libssl-dev
  ```

## Quick Start

Run from the repository root:

```sh
# Launch GUI (auto-discovers assets/prototype/ = Simple Mode by default)
cargo run --release -p gsg-app

# Launch Japan 8 Regions (with diplomacy enabled)
cargo run --release -p gsg-app -- --assets assets/japan_regions

# Launch Fictional Continent (data-driven second scenario)
cargo run --release -p gsg-app -- --assets assets/examples/fictional_continent

# Launch M3 regression baseline
cargo run --release -p gsg-app -- --assets assets

# Developer mode + pre-select province 13
cargo run --release -p gsg-app -- --dev --select 13

# Headless CLI: validate, run, replay, and observe
cargo run --release -p gsg-cli -- validate --assets assets/japan_regions
cargo run --release -p gsg-cli -- run --assets assets/japan_regions --ticks 48 --cmd "war KAN KIN" --cmd "@24 peace KAN KIN" --checksum-every 24 --replay-out replay.json
cargo run --release -p gsg-cli -- replay --replay replay.json
cargo run --release -p gsg-cli -- observe --assets assets/prototype --seeds 1..30

# Build the stdio MCP server for AI agents (target/release/gsg-mcp)
cargo build --release -p gsg-mcp
```

When `--assets <dir>` is omitted, the app searches for a directory containing `data/realms.json` (or legacy `data/countries.json`), preferring `assets/prototype/` over `assets/` in the current directory, `../../`, and up to 4 ancestor directories of the executable.

## Basic GUI Controls

| Input | Action |
| :--- | :--- |
| Left click | Select a province. Clicking a unit marker selects all friendly units there (`Shift` / `Ctrl` to add). Clicking a battle badge selects the battle. |
| `Shift` + drag / long-press drag | Box-select friendly units. |
| Army panel row click | Select a single unit (`Ctrl` / `Shift` to toggle). Buttons for Select All / Half are also available. |
| `H` | Halve the current unit selection (when 2+ units are selected). |
| Right click | Order selected units to move to a destination province (or tap "Choose destination" on touch). |
| Drag / Wheel / Pinch | Pan / zoom the map centered on the cursor. |
| `Esc` | Close open card or menu → clear unit selection → close army panel → clear province selection. |
| `Space` / `+` / `-` | Pause/resume / adjust speed (`1..5`). |
| `1` / `2` / `3` / `4` | Switch map mode: Realm / State / Province / Diplomacy. The diplomacy map colors allies (green), enemies (red stripes), and truces (yellow), and links realms that are at war or allied. Click a realm to see its relations. |
| `Home` / `R` | Reset camera. |
| `F5` / `F9` | Quick save / quick load (on Web, use the `☰` menu to quick save since `F5` reloads the page). |
| `☰` → How to Play | Reopen the 3-card onboarding guide. |
| `F12` (or `--dev`) | Toggle developer mode. |
| `F1` (or `` ` ``) | Toggle developer console (**requires developer mode**). |

## Console Commands (Developer Mode + `F1`)

Commands and realm tags are case-insensitive. Type `help` to list everything. The table below matches `crates/gsg-core/src/console_parser.rs` (examples use tags from `assets/japan_regions/` such as `KIN`).

| Command | Example | Description |
| :--- | :--- | :--- |
| `war <TAG> <TAG>` | `war KAN KIN` | Declare war |
| `peace <TAG> <TAG> [cede\|white]` | `peace KAN KIN cede` | Make peace (`cede` / `cede_occupied` transfers occupied provinces, excluding original capitals) |
| `propose <FROM> <TO> [cede\|white]` | `propose KAN KIN cede` | Propose peace (AI decides immediately; pending for player; alias `propose_peace`) |
| `respond <FROM> <TO> <yes\|no>` | `respond KIN KAN yes` | Answer a peace proposal (alias `respond_peace`) |
| `ally <TAG> <TAG>` | `ally KAN KIN` | Form an alliance bypassing checks (debug; alias `form_alliance`) |
| `propose_ally <FROM> <TO>` | `propose_ally KAN KIN` | Propose an alliance (alias `propose_alliance`) |
| `respond_ally <FROM> <TO> <yes\|no>` | `respond_ally KIN KAN yes` | Answer an alliance proposal (alias `respond_alliance`) |
| `unally <TAG> <TAG>` | `unally KAN KIN` | Break an alliance and start a truce (alias `break_alliance`) |
| `coalition <TAG> <TARGET>` | `coalition KIN CHU` | Join a coalition against `TARGET` (alias `join_coalition`) |
| `leave_coalition <TAG> <TARGET>` | `leave_coalition KIN CHU` | Leave a coalition against `TARGET` |
| `spawn <TAG> <province_id> [type]` | `spawn KIN 1` | Spawn a unit (debug, free) |
| `recruit <TAG> <province_id> [type]` | `recruit KIN 1` | Recruit a unit (pays resources) |
| `move <unit_id> <province_id>` | `move 1 13` | Move a unit |
| `stop <unit_id>` / `disband <unit_id>` | `stop 1` | Stop / disband a unit |
| `setstrength <unit_id> <value>` | `setstrength 1 50` | Set unit strength (debug; alias `set_strength`) |
| `setowner <state_id> <TAG>` | `setowner 5 KIN` | Change state owner (alias `set_owner`) |
| `setcontroller <province_id> <TAG>` | `setcontroller 34 KIN` | Change province controller (alias `set_controller`) |
| `annex <TARGET_TAG> <BY_TAG>` | `annex CHU KIN` | Annex a realm |
| `setparent <TAG> <PARENT_TAG\|none>` | `setparent KIN KAN` | Set suzerain (`none` to become independent; alias `set_parent`) |
| `ai <TAG> <on\|off>` | `ai KIN on` | Toggle AI control (aliases `setai`, `set_ai`) |
| `eval [@TAG:] <expr>` | `eval @KIN: realm.strength` | Evaluate a script expression |
| `setvar <variable> <target\|-> <expr>` | `setvar realm.morale KIN 1.2` | Set a custom variable (alias `set_var`) |
| `decisions [TAG]` / `decide <TAG> <id>` / `choose <TAG> <pending> <opt>` | `decisions KIN` | Inspect / execute decisions and event options |
| `path <from_id> <to_id> [same_owner]` / `path clear` | `path 23 13` | Visualize a path overlay |
| `info [id]` / `adj [id]` / `units [TAG]` / `battles` / `realms` / `hash` | `hash` | Read-only inspection queries |
| `mapmode <country\|state\|province>` / `pause` / `speed <1..5>` / `tick <N>` / `reload` | `tick 24` | App-level view, clock, and asset reload controls |

## Tests & Clippy

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p gsg-app -p gsg-core --target wasm32-unknown-unknown -- -D warnings
```

CI (`.github/workflows/ci.yml`) runs these checks on Linux (`ubuntu-latest`) for every push to `main` and every pull request.

## WebAssembly Build

`gsg-app` builds for `wasm32-unknown-unknown`, preferring WebGPU and falling back to WebGL2 automatically (GitHub Pages deploys via `.github/workflows/pages.yml`).

```bash
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130   # match wasm-bindgen in Cargo.lock
python3 tools/subset_web_font.py --out web_font.otf
tools/build_web.sh web_out web_font.otf
python3 -m http.server -d web_out 8000                     # open http://localhost:8000/
```

Saves and replays persist in browser `localStorage` (~5 MB quota; warnings are shown when full).

## Create Your Own Scenario

You can create a minimal playable scenario from scratch in about 30 minutes using JSON files and an 8-bit RGB PNG map:

- Step-by-step tutorial (Japanese with English quick summary & checklist): [docs/scenario_quickstart.md](docs/scenario_quickstart.md)
- Data-driven generator example: `tools/make_example_scenario.py` (builds `assets/examples/fictional_continent/`)
- M5b peace & M6 diplomacy reference (Japanese with English quick summary): [docs/m6_reference.md](docs/m6_reference.md)

## Documentation

Most detailed technical documents are written in Japanese; newer references include an English quick summary at the top.

- [docs/scenario_quickstart.md](docs/scenario_quickstart.md): Build a minimal scenario in 30 minutes (Japanese, with English quick summary)
- [docs/m6_reference.md](docs/m6_reference.md): M5b peace & M6 diplomacy data reference (Japanese, with English quick summary)
- [docs/architecture.md](docs/architecture.md): Architecture, roadmap, and design principles (Japanese)
- [docs/handoff.md](docs/handoff.md): Current progress, pending items, and rules (Japanese)
- [docs/stress_test_large_map.md](docs/stress_test_large_map.md): 10,032-province stress test & Wave 1 optimization report (Japanese)
- [docs/balance_japan_regions.md](docs/balance_japan_regions.md): Balance notes for Japan 8 Regions (Japanese)
- [docs/release_notes_v0.2.md](docs/release_notes_v0.2.md): v0.2.0 release notes (Japanese)
- [docs/m4b1_reference.md](docs/m4b1_reference.md) / [docs/m4d_reference.md](docs/m4d_reference.md) / [docs/m4b2_reference.md](docs/m4b2_reference.md): Variables/expressions/AI profiles, unit types/terrains/resources/localization, and events/decisions references (Japanese)
- [crates/gsg-mcp/README.md](crates/gsg-mcp/README.md) / [docs/agent_skills/gsg-balance/SKILL.md](docs/agent_skills/gsg-balance/SKILL.md): MCP server and balance-tuning skill docs

## License

Source code is dual-licensed under **MIT OR Apache-2.0** ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)).

The bundled Japanese subset font for the Web demo (based on Noto Sans CJK JP) is licensed under the **SIL Open Font License 1.1** ([fonts/LICENSE-NotoSansCJK.txt](fonts/LICENSE-NotoSansCJK.txt)).
