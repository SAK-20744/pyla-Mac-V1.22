# Pyla 1.2.2 compatibility on Apple Silicon

This fork still builds Alyp, a Rust engine and Tauri desktop app. The download links for upstream Alyp in the README predate these changes. Build this checkout to get the new commands.

## Install the packaged build

Download the [latest Apple Silicon ZIP](https://github.com/SAK-20744/pyla-Mac-V1.22/releases/latest/download/Alyp-macos-arm64.zip) on macOS 15 or newer. Extract the archive and move Alyp.app to Applications. Quit any running copy of Alyp before launching the new build. Keep the original app separately for comparison. You can skip the source build below. In MuMu enable ADB, launch the game in landscape, then open Alyp and select your instance. Check the live preview and use Debug → Run benchmark.

### Check a native build in MuMu

Keep the working a78f8c3 app separately. Use the versioned ZIP from the same release as SHA256SUMS. With both files in a clean Downloads folder, run `cd ~/Downloads && shasum -a 256 -c SHA256SUMS` before extracting. Continue only if it prints `Alyp-macos-arm64.zip: OK`. If macOS blocks the first launch and you trust the verified build, use System Settings → Privacy & Security → Open Anyway.

Use a friendly match. In Debug expand Frame details and record Delivery, Before processing, Vision and Decision alongside the preview. Preview frame age can include display delay. It does not measure the time until MuMu applies a touch.

- With Spike, enable Super and Super ignores walls, set Super range to 0.4537 and compare targets near one quarter and three quarters of range. The farther target should produce a longer drag. Check a wall between you and the target separately.
- With Eve, then Spike, select the same destination across water. Eve should take an open water route and Spike should go around. Neither should cross walls. The same water rule applies to Alli, Angelo, Juju, Shade and Wendy.
- With smooth movement enabled, approach the edge of a wall using a direct attack. Look for Peeking around cover followed by a shot once the lane clears. Compare with a lob attack. Imported scripts control their own movement.
- In Duo or Trio Showdown, use Balanced or Support. Compare one exposed cube with a sheltered pickup. The planner considers up to four nearby destinations and twelve visible enemies. It discounts groups of reachable cubes and adds costs where enemies can see the route. Cover is approximate and can fail against throwers. No opponent level, exact HP or damage estimate is used.
- In Brawl Ball, compare an open goal to a blocked center with a clear side. Watch for Shooting at goal and Walking into goal. Test a teammate behind the carrier under pressure. Passes require forward progress. Goal recognition is experimental and depends on the centered red goal with a light chevron seen in the sample arena. Other themes and camera positions need verification.

### Verify motion and session diagnostics

The initial approach prediction and log diagnostics shipped in a78f8c3d66fd. The tracking controls below require a newer build. In Playstyles choose Support. Select Duo or Trio Showdown explicitly, set a positive retreat range on the brawler and use a friendly match. For Spike, try 0.33 retreat, 0.4537 attack range and 0.48 projectile speed. Test a clear lane with one opponent approaching, then moving away. Look for earlier retreat with continued attacks when a clear shot exists. A missing detection should break the motion track.

The Rust engine estimates relative velocity from two observations 25–200 ms apart. It predicts the closest approach over the next 180 ms, using the configured retreat range as the safety radius. The calculation uses the same constant-velocity model as tools/motion_simulation.py. It evaluates the minimum directly to avoid allocating a list of samples each frame. Nearby enemies changing places can confuse association. This estimates enemy proximity and does not track incoming projectiles.

Open Logs → Session diagnostics to inspect all retained events in the latest run regardless of the search filter. Expand Recognition and frequent transitions for eight state counts and the five most frequent changes. A busy second contains at least four messages. Result messages count ranks, wins, losses and draws. Repeated messages are not reliable evidence of detection failures or distinct matches. Confirm actual match totals in History.

For offline inspection, Export logs produces newest-first JSON. The optional command below also accepts copied timestamp/message pairs. It aggregates all exported runs and skips transitions across runs. Keep exports local because they can contain device and account information.

```sh
python3 tools/analyze_session_log.py "$HOME/Downloads/session-events.json"
```

With **Play again after a win** enabled, Alyp taps Play Again after a recognized win while the same queue entry is active, including entries with a trophy target. It checks trophies on returning to the lobby, so a winning streak can pass the target. Turn the setting off to check trophies between matches.

## Build from main

Use macOS 15 or newer, an Apple Silicon Mac, a native Terminal and Homebrew. If Xcode Command Line Tools are missing, run `xcode-select --install` and finish the installer first. Run the commands below in one shell. The first build needs internet access for dependencies, Android platform tools, ONNX Runtime, OCR and FFmpeg.

```sh
uname -m    # expect arm64
brew install cmake nasm node@24 rustup
export PATH="$(brew --prefix node@24)/bin:$HOME/.cargo/bin:$(brew --prefix rustup)/bin:$PATH"
git clone --branch main https://github.com/SAK-20744/pyla-Mac-V1.22.git
cd pyla-Mac-V1.22
rustup toolchain install 1.98.0 --profile minimal --component rustfmt,clippy
rustc -vV   # expect host aarch64-apple-darwin
node -v     # expect v24
npm ci --prefix desktop
cargo xtask test
cargo xtask package
```

Check each command for errors before continuing. With an existing rustup installation, omit rustup from the brew command and keep the existing rustup directory on PATH. For an existing clean clone, use `git switch main && git pull --ff-only` in place of cloning. The package command verifies the archive. Extract to a fresh directory to avoid replacing an installed copy.

```sh
RUN="$(mktemp -d "$HOME/Alyp-test.XXXXXX")"
ditto -x -k dist/Alyp-macos-arm64.zip "$RUN"
APP="$RUN/Alyp.app/Contents/MacOS/Alyp"
export ALYP_DATA="$RUN/Alyp-data"
file "$APP"
"$APP" doctor
```

Expect a native arm64 binary, Rust engine and a provider in the doctor report. Keep the entire app bundle together. To install permanently, drag the tested bundle into Applications under a unique name. The test workspace is separate from your regular data. Unset ALYP_DATA after testing. To run without packaging, use `cargo xtask dev` from the checkout.

## Optional settings import

Point CFG at the cfg folder inside cfgs_and_internal. Adjust the example below to match your download location. The original folder stays outside the checkout and start.bat is unnecessary. Use the full, unsuffixed files. The two shorter override fragments are ignored. The following command refuses to replace an existing file.

```sh
CFG="$HOME/Downloads/Pyla/cfgs_and_internal/cfg"
"$APP" import-pyla "$CFG" --output "$RUN/imported.toml"
PROFILE="$RUN/imported.toml"
```

For scripts that read movement speed, optionally set `export ALYP_PYLA_ROSTER="$CFG/brawlers_info.json"` before launching, adjusting the path to the actual JSON file. The worker receives only the selected brawler's numeric speed from that file. It is read at style startup, never per frame. Use `unset ALYP_PYLA_ROSTER` to disable this. The worker also receives capture time on the session clock, including simulated time during replay. A restricted legacy globals lookup exposes only walls_list.

Without an import, set `PROFILE="$PWD/profile.toml"`. A converted profile is a new profile with Alyp defaults for unsupported settings. Review the controls in particular. To open it use `"$APP" --config "$PROFILE" desktop`.

| Source file | Imported values |
| --- | --- |
| general_config.toml | Numeric max FPS and threads, duration, package. Auto retains Alyp defaults. |
| bot_config.toml | Entity and gamemode confidence, play again on win, minimum attack delay, read_badges and explicit projectile detection off |
| buttons_config.toml | Five gameplay buttons normalized from 1920 × 1080 |
| time_thresholds.toml | Frozen screen and no-detection restart intervals in whole seconds |
| debug_settings.toml | Mbps converted to bits/s, Showdown exit, auto/CPU/Core ML provider names in lowercase |

The supplied thresholds were 0.7 for entities and 0.5 for objectives. Existing profiles without `objective_confidence` follow `confidence`. Change them in **Settings → Device & performance → Advanced performance**. Remove the optional key from TOML to link the thresholds again. Restart the session after changing settings.

## Offline acceptance tests

Run from the repository root with APP, RUN and PROFILE set as above. No emulator is required.

```sh
IMG="$PWD/desktop/tests/fixtures/training-controls.png"
"$APP" --config "$PROFILE" replay "$IMG" --output "$RUN/overlay.png" > "$RUN/frame.jsonl"
"$APP" --config "$PROFILE" replay "$IMG" --summary
open "$RUN/overlay.png"
for provider in cpu coreml; do
  "$APP" --config "$PROFILE" benchmark "$IMG" --provider "$provider" --pan --warmup 5 --frames 120 > "$RUN/$provider.json"
  cat "$RUN/$provider.json"
done
"$APP" --config "$PROFILE" benchmark "$IMG" --provider cpu --pan --verify-terrain --frames 30
```

The fixture should show a player. Compare the actual reported provider, median, p95, p99, over-budget frames and terrain reuse. Check provider fallback before attributing results to Core ML. The pan is synthetic. Repeat with an actual recording, using the same file and settings on both providers. The verification run compares cached terrain with full recomputation. Review any changed controls.

```sh
VIDEO="$HOME/Movies/match.mp4"   # substitute your own video or Alyp recording ZIP
"$APP" --config "$PROFILE" replay "$VIDEO" --summary --output "$RUN/annotated.mp4" > "$RUN/summary.json"
cat "$RUN/summary.json"
```

Omit --config to replay an Alyp ZIP with its embedded settings. Summary mode avoids materializing per-frame JSON reports, counts detections across frames rather than unique players, and keeps one timing value per frame. Its nearest-rank percentiles include the first frame, menu frames and decision time, excluding decoding, initial model construction and overlay encoding. Compare warmed benchmark runs for sustained speed. Playback simulates controls. Default JSONL can contain private recording data.

## MuMu checks on your Mac

1. Start MuMuPlayer or MuMuPlayer Pro from Applications. Enable ADB in the emulator settings if disabled. Start one instance, open Brawl Stars in landscape, and leave visible motion on screen. Accept the debugging prompt on your own instance.
2. Run `"$APP" devices`. The Mac detector checks for mumu-cli or mumutool in the app bundle, queries instance information and has a 16384 fallback. If missing, use the ADB port displayed for your instance. For example, run `"$APP" connect 127.0.0.1:16384` only if that is the correct port, then repeat devices. Do not assume the Windows configuration's 5555 port.
3. Replace the example serial with the exact first column for the connected device.

```sh
SERIAL="127.0.0.1:16384"
"$APP" --config "$PROFILE" doctor --device "$SERIAL"
"$APP" --config "$PROFILE" device-benchmark --device "$SERIAL" | tee "$RUN/mumu.json"
"$APP" --config "$PROFILE" desktop
```

Check that the game is visible, capture dimensions match your instance and the provider is the one you intended. In **Debug → Run benchmark**, compare capture FPS, longest frame gap, median and p95 inference against the target. At 20 FPS the budget is 50 ms. A still screen can suppress frames. ADB round trip measures a shell echo, not touch-to-display delay. Inference is repeated on the last frame. Neither diagnostic sends gameplay touches.

Before a live test, verify the selected device and queue. For a custom layout run `"$APP" calibrate --device "$SERIAL" --output "$RUN/calibrated.toml"` and follow the prompts. Review the resulting controls and viewport against your profile. Verify start, pause, resume and stop in a practice session with a built-in style first. Confirm that stopping releases controls. Keep recordings, account data and reports private.

## Reference comparison and remaining gaps

All three supplied ONNX graphs have identical SHA-256 hashes to the pre-existing FP32 files listed in [model provenance](../assets/models/SOURCES.md). No replacement weights or runtime conversion are needed. Entity and terrain metadata match. The objective metadata uses a different keypoint name and description, but the class order, dimensions and underlying graph match. All three inputs use normalized RGB, planar float32 and centered letterboxing with 114 padding.

| Reference | Bundled equivalent | Validated CPU output |
| --- | --- | --- |
| mainInGameModel | entities | 640 × 384 input, 13 × 5040 output, six classes and one ground keypoint |
| gamemode_elements_640x384 | objectives | 640 × 384 input, 11 × 5040 output, four classes and one keypoint |
| terrain_deploy_832x480 | terrain | 832 × 480 class IDs and confidence, 15 classes including gas |

The objective threshold is applied during the existing decoding pass, including paired CPU inference. There is no extra model call. Alyp retains its own preprocessing, terrain reuse policy, optimized graphs and Core ML path. Equal weights do not establish identical postprocessing or behavior.

| Reference group | Coverage and limits |
| --- | --- |
| Desktop JS, HTML, CSS and translations | Native Alyp settings and benchmark views expose separate thresholds, frame budget misses and longest capture gap. The Windows UI, localization catalog and live touch-delay test are not ported. |
| Lobby, button, time and debug files | Only the table above is converted. Alyp retains its own templates, HUD crops, terrain cadence, capture backend and controls. A Windows MuMu switch does not enable a macOS plugin. |
| History, roster, instance, usage and webhook files | The CSV contains a header without sample matches. Alyp retains its own history, catalog, queue import and storage. Account identifiers, service settings, webhook values and telemetry are excluded. |
| Playstyles and skeleton | The isolated worker exposes objective ground points, indicator tips and bush membership using Alyp's existing geometry. Point lists are nearest first. Script options can be overridden in the profile. There is no option editor or automatic import of a selected script. |
| Windows executables, Python extensions, DLLs, launcher and opaque binaries | Inventory only. These are not Mac dependencies. The supplied material does not provide the full backend source, documented binary mapping, projectile model contract or proprietary service implementation. No payloads were unpacked into this project. |

Keep the original distribution outside the repository. Use the ignored pyla-local directory only for temporary local work. Never stage private profiles, logs, screenshots, models, scripts or tokens. The checked-in helpers.pyla is Alyp's existing worker code, separate from imported user scripts.

## Validation scope

The Linux checks used a supplied settings directory, the repository training image, a six-frame MP4 generated from that image, ONNX Runtime CPU, and a simulated ADB device. The two replay modes agreed on six player detections and 24 enemy spawnables. The overlay retained six frames. This checks the data path, not accuracy on a moving match. Debug builds on a virtual CPU exceeded the 20 FPS processing budget. These measurements do not predict Apple Silicon throughput.

A separate 12-frame CPU pan test reused terrain nine times. On those nine frames the cached masks differed from full recomputation by up to 6.21% of pixels. Simulated controls agreed on all twelve frames. Keep the existing cache settings until evaluated on moving gameplay.

The local script checks use the seven privately supplied styles. An encounter test passes 15 simulated updates to each script with a moving enemy, an ally, a power cube, a box and an empty frame. It checks that the worker can run those paths. It cannot establish tactical equivalence, win rate or coverage of every script branch. Private styles and profiles are excluded from releases.

Real MuMu capture, input timing, sustained FPS and end-to-end gameplay remain local acceptance checks. A short real recording with visible objectives and an anonymized history sample would allow more representative regression tests.

## Why two bots can see the same scene and play differently

The supplied bot settings selected Universal Smart v5. Tactical is a separate experimental style. The distinctions below come from static comparison with the supplied scripts and skeleton. The Windows backend and per-instance option overrides were unavailable. These are decision rules, not a measured ranking of win rates or shot accuracy.

| Situation | Native Alyp | Universal Smart v5 | Tactical |
| --- | --- | --- | --- |
| Two opponents in reach | Prioritize clear shots by class, then distance. Enemy brawlers precede summons and boxes. | Starts with proximity and whether the target can be hit. | With health reads, prioritize opponents that can be finished, then weigh remaining HP and distance. |
| Enemy runs sideways | Prediction is on by default. A positive projectile speed enables a constant-velocity intercept for a plausible match to the previous target, 10–250 ms apart. Reject blocked or out-of-range leads. | Predictive aim defaults off. When enabled, estimate both positions at launch, lead the target, check walls and choose manual aim or auto-aim. | Predictive aim defaults on. Recalculate after an ability and favor a tap during a dodge because the planned movement has changed. |
| Enemy closes in | Retreat range is configurable. Without an override, ordinary styles use 45% of reach and Survive uses 70%. The planner accounts for nearby threats. | Uses separate distance bands for assassins, tanks, snipers, throwers and other ranged brawlers. The sniper band is 35–75% of range. | Adjust spacing based on the opponent's reach and the health balance of the fight. |
| Low health | Duo and Trio Support use estimated player health in addition to proximity and terrain. | Archetype and spacing rules remain central. | With reliable badge data, default retreat at 40% HP and recovery at 80%. Can stop shooting to regenerate and seek cover. |
| Wall or gas ahead | Terrain grid, path search, gas clearance and a color fallback for Showdown. A safe route can override script movement. | Ask the backend for a gas escape path before normal movement. Try alternate directions when blocked. | Can override even a planned gas escape briefly to avoid an immediate hit. |
| Incoming shot | Optional red-highlight tracking checks for collision and clear side steps. | Timed lateral movement is available as a fallback. | With projectile tracks, evaluate the planned move, standing still and 16 directions over 0.8 seconds at 25 ms intervals. Account for wall stops and uncertain trajectories. Retain a dodge to avoid rapid switches. |

The supplied configuration sets projectile detection to off. The three ONNX class lists contain no incoming-shot class. A brawler's outgoing projectile speed alone cannot provide an incoming track. The supplied configuration also requests a 0.5-second minimum attack delay. Alyp defaults to a 0.28-second ordinary attack gate and separate hold and ability handling. These timings do not establish actual shots per second.

The worker accepts absolute and relative aim coordinates and sends normalized per-action directions to native combat. Alyp measures many distances relative to the viewport or in reference pixels. The supplied API also describes perspective-aware ground tiles and persistent map coordinates. Directly copying constants between these units would change spacing.

See the native [selector](../crates/engine/src/strategy/targets.rs), [movement planner](../crates/engine/src/strategy/mod.rs), [combat dispatcher](../crates/engine/src/combat.rs) and [worker helpers](../crates/playstyle/src/helpers.pyla).

## Tracking and playstyle compatibility

Use Settings → Device & performance → Advanced performance. Save and restart the session. Begin with a friendly match and keep the same map and brawler when comparing settings.

- With Support and explicit Duo or Trio Showdown, test a strafing opponent while the camera scrolls. The tracker matches up to 32 enemies and uses sparse image translation to estimate the camera shift. A textureless field, abrupt cut or overlapping targets can cause wrong matches. Tracking resets after gaps over 250 ms.
- Native lead defaults to the catalog attack speed divided by 6000 in screen heights per second. Missing speeds and unnamed entries use 0.6. These are estimates, especially for melee, variable-speed and fixed-flight attacks. Explicit speeds override defaults, including zero for direct aim. In Brawlers → Combat settings, use Restore default speed to remove only the speed override. Aim delay adds 0–250 ms to the capture age estimate (age capped at 150 ms). Start at zero. Increasing delay can cause overshoot. This is not automatic touch latency calibration.
- A narrow green strip with a dark remainder above the player supplies an estimated health fraction. Support enters recovery below 40% after at least 40 ms of sustained readings, backs away from nearby threats and can hold fire when clear. It exits at 90% or after the reading expires. Check for false positives near green effects. Disable Read health bars to compare.
- Red projectile tracking defaults on for new profiles. Check the saved switch for a controlled test with straight red shots in an open lane and then behind a wall. A compact red highlight must persist for three observations, move consistently and approach within the next half second for a native dodge. The planner checks the two perpendicular directions against walls, water and gas. The detector can confuse red effects with enemies and miss other colors or arcs. The supplied models have no projectile class. This heuristic cannot establish team or shooter identity. Imported styles decide how to use tracks.
- The advanced tracker runs for Showdown Support, imported styles, or when projectile dodge or extra delay is enabled. Native gas escape takes precedence.

Import a trusted local .pyla file from Playstyles. To supply overrides, add a table for the exact imported name to your private profile. Example for an imported style named Example:

```toml
[pyla_options."Example"]
aimbot = true
tile_units = true
```

Only scalar overrides are supported. The worker infers tile-based scripts from their navigation calls unless overridden. It uses the existing 1080-high coordinate system and an approximate 54-pixel tile. Movement speed defaults to 720 game units per second if the optional roster is absent. The existing Rust route planner answers movement and gas queries. The optional gas margin is approximate and uses the native clearance field. World coordinates integrate visible translation. Absolute map origin, perspective calibration, exact corner localization, full badge OCR, enemy health and identity, ammo and the Windows detector remain unverified or unavailable. Scripts using those features may behave differently or exceed the sandbox time limit.

## Spike Duo movement test

After the install steps, start one MuMu instance and select Spike and Duo Showdown manually. Copy the profile into the temporary test directory so edits stay separate from the checkout.

```sh
PROFILE="$RUN/spike.toml"
cp profiles/spike-duo-1000.toml "$PROFILE"
"$APP" devices
"$APP" --config "$PROFILE" desktop
```

Verify the connected instance, Support style, Duo Showdown mode, 30-minute limit and absolute 1,000 trophy target. Test in a friendly match first. The 0.48 projectile speed is a starting estimate. The profile does not measure speed or select the map.

- Follow a teammate diagonally across an open lane. Under Advanced performance, switch Smooth movement off between runs to compare with the original eight directions. The setting defaults to on. The planner still uses grid steps during emergency gas escapes and when no safe shortcut exists. Touch resolution limits the angles MuMu receives.
- Watch an enemy cross the edge of attack range. With explicit Duo or Trio Showdown and Support selected, check for a direct shot when prediction runs out of range and a clear shot is available. Watch for unnecessary pursuit beyond reach.
- Have a teammate open a crate and walk away. Check whether a detected nearby cube stays the destination during a brief detection gap. Memory lasts at most 250 ms and uses the last screen position. A cube missed entirely cannot be recovered this way.

For comparisons use the same map, teammates and loadout. Record the number of opportunities, stalls, missed shots and placements for each setting. Switching steering off isolates movement only. Use the prior build for a full comparison. Automated tests cover simulated decisions. Win rate and MuMu touch behavior require live evaluation.

### Showdown field checks on Apple Silicon

Use an Apple Silicon release that includes reserve.rs and portal.rs. Keep your previous app as a backup. Quit Alyp, extract the new ZIP and move Alyp.app into Applications. Start the same MuMu instance and open Brawl Stars. In Alyp, select the existing MuMu device, Pam, Trio Showdown and Balanced or Support. Enable badge reading, smooth movement and Play again after a win. Select the same mode and brawler in the game.

- On a clear approach, Pam should close to 0.24 screen heights before firing at a box. Her configured range still applies to enemies.
- After two low health readings below 40%, look for retreat without ordinary attacks. At 90% HP the health hold clears. An empty three-slot meter while hurt can hold fire for up to five seconds or until all slots refill. A selected enemy at or below 25% HP or two nearby allies below 40% HP can override the hold in Trio. Teammate ammo is unavailable. Damage flashes and overlapping indicators can prevent readings.
- Watch a long route with two matching visible blue or green pads and no enemies. Compare the approach and onward path with walking. The portal delay is an estimate. No off-screen pairing or cooldown recognition is available. Speed and slow tiles affect route costs, without estimating exact joystick speed.
- With a trophy target and Play again enabled, check a win, another win, then a loss. Verify the lobby count before expecting another match below the target or a queue advance at or above it. Check both a single Play Again label and two separate OCR words.

These are local validation steps. A packaged application passing startup tests does not establish in-game recognition accuracy or win rates.

### Persistent damage

Check the status after a fight near a damaging area. “Leaving damage zone” should take priority over standing still to heal or collecting a cube. With smooth movement enabled, “Waiting outside damage zone” means the next steps would enter marked damage. Gas escape still takes priority.

The terrain model marks generic damage. Alyp samples the ground around the player as well as underfoot, so a partly hidden zone can still trigger an exit. It continues moving for 450 ms through brief gaps, including when a foe is visible. If the nearest open landing is unreachable, the planner also checks corridors and more distant exits. A custom style keeps its actions while escape takes over movement.

With badge reading enabled, two small HP drops 0.2 to 1.35 seconds apart can also trigger a short escape. A drop of six percentage points in 650 ms triggers a move when stationary or when no foe is visible. HP alone cannot distinguish a floor effect from poison or incoming attacks, so this fallback runs for at most 950 ms before a pause. Try a stationary zone after a fight, a moving enemy aura and an icy floor. Check the direction and the HP bar when a zone disappears under the character. Effects with no readable HP change and no terrain marking can still be missed.

### Thunder Frogs main attack

Compare a nearby target with a distant one across a wall. Triangle Trick uses a 72 ms drag scaled to the predicted landing point and the queue entry’s attack range. At the range limit, an enemy takes priority over a nearby box if the predicted intercept is out of reach. An explicit script point uses its own distance. A direction alone requests full range. Without a target or explicit aim the throw is skipped. Check actual landing positions in MuMu with the attack button aligned to the game's joystick.

### Bush memory

With a named brawler and a native playstyle, watch a nearby opponent enter a bush after at least two tracked frames. Look for “Avoiding last known bush position” when there is a clear lane to the hiding spot. The engine treats the spot as a nearby threat for up to 1.5 seconds. It uses camera tracking when enabled and clears the memory when cover disappears, a nearby opponent reappears, or tracking resets. The stored position cannot trigger a shot. Check a disappearance in open ground as a control. Ball carriers and custom Pyla scripts retain their own movement logic.

### Team support and Hockey checks on Apple Silicon

Quit Alyp and back up the current app and profile. Extract the release ZIP on macOS 15 or newer, move Alyp.app into Applications, and launch MuMu with ADB enabled. Use the same landscape resolution and controls as before. Choose the MuMu device in Alyp. Test in a friendly match with Balanced or Support and badge reading on. Imported scripts keep their own attack decisions. Explicit profile overrides, including a saved false for projectile_dodge, still apply.

1. As Byron or Poco, put a wounded ally and a healthy one on opposite sides. Check that the wounded one receives the attack. Put a wall between you and the wounded ally. Direct support shots should stop. Test with the ally crossing the screen, then moving off screen. An indicator alone cannot be targeted. Allow 480 ms between support shots. A clear finishing shot can still interrupt.
2. Test Wendy under enemy pressure. Her support shot grants a shield. Try Pam with two hurt teammates near cover. The deployment search samples the area around each ally and the player, scores injured teammates in reach, and discounts exposed sites. Check placement near walls and water. The coverage and drag distances need live calibration.
3. In Duo or Trio, test with low health and one round. Look for the player to conserve ammo when a healthy, nearby ally under pressure has at least two visible rounds. The reader checks matching slot colors on two adjacent rows under a confirmed teammate bar. Hidden, empty or unfamiliar ally meters remain unknown. No roster identity is inferred.
4. In an isolated Showdown fight, check a single shot with visible player ammo and enemy HP. The engine estimates damage from the fraction of the bar lost near the expected arrival time. Ambiguous tracks and missing readings reset the estimate. Other damage can still bias it. This does not resolve numeric enemy health, levels, power cubes or shields.
5. Select Brawl Hockey (preview) for a standard match. Look for a release on a clear lane even near the goal line. The preview depends on the existing ball, possession and goal markings. It has no dedicated puck model, ice calibration, bank shots or charged Super Hockey logic. Record failures with both teams, the puck, controls and goal in frame.
6. Test a blocked approach to a cube near marked damage. Expect a safe detour or a wait. Retreat and gas handling have priority. Unmarked effects still depend on health changes.

For repeatable comparisons, keep the same profile, frame rate, emulator resolution and recording. Record support attempts, successful heals or shields, wasted shots, and delays separately from general match outcomes. Keep recordings and personal profiles outside the repository.

### Additional match checks for the support update

Use the same controls, capture size and profile for both builds. Record the action and the observed outcome separately. The automated fixtures exercise decisions on constructed frames. They cannot establish hit rates, real health bar colors, or input timing in MuMu.

- Cross two allies vertically. During overlapping bars, check for a withheld heal and reacquisition once separated. For Pam, test a wall and damaging ground immediately beside a valid placement. Check the actual turret center after the drag.
- In an isolated duel, compare a large incoming hit with a small one, then switch opponents. An estimate should expire on a track change. Check that a confirmed empty magazine stops normal attacks, and that a recovered player can use a partial reload.
- Check both colors of portal together. The route compares terrain costs with an estimated activation delay. Only visible matched pairs are eligible. Unknown exits, ambiguous colors and enemies near an exit can prevent a shortcut. Floor weights and the delay are estimates.
- Compare a narrow goal lane, a keeper blocking the middle and a damage zone between the carrier and the goal. Check for a shot instead of a walk through marked damage. Test with a free lane on each side.
- Check a crossing volley, a corner with two opponents and a retreat beside marked ground. Red highlight tracking can miss effects or confuse team colors. Avoidance relies on the terrain mask, motion history and readable health bars.

### Checks for movement and support under pressure

In a friendly match with the native Balanced or Support controller, use badge reading and smooth movement. For dodge checks, enable projectile dodge on older profiles. Record the mode, brawler, frame age and whether the commanded movement or shot occurred.

- Let two allies overlap, then separate. A single ambiguous bar should not trigger a targeted heal. In automatic mode, check that emergency fire follows the detected team size. With two hurt teammates standing apart, check whether Pam can cover both from a safe midpoint.
- Watch an enemy heal between hits. The previous damage estimate expires on a health increase above four percentage points, a track break, or two seconds without a sample. Nearby allies, overlapping enemies and marked damage can invalidate attribution. The estimate is a bar fraction, not exact damage by level.
- Compare a side dodge in open space with a diagonal exit at a corner. Confirm that the new position clears the wall before shooting. Compare portal decisions on fast and slow tiles. Camera motion and tile labels affect the estimated travel time.
- In Brawl Ball, have a defender cross a previously clear goal lane. After three observations the controller considers the defender's predicted path. Shot speed and the half-second prediction horizon are estimates. Check the chosen side and whether the pass or shot actually registered.

### Aiming gadgets in MuMu

In Brawlers, edit a queue entry, open Combat settings, enable Gadget and select Gadget aiming. Save the profile. The mode is per entry. Check it when you change the equipped gadget. Alyp does not read your loadout. Original preserves the existing native tap and any explicit script aim.

| Mode | TOML gadget_mode | Behavior |
| --- | --- | --- |
| Tap only | tap | Activate without dragging, including scripted casts. |
| Directional | direction | Drag in the attack lead direction when the lane is clear. Uses the attack speed estimate. |
| Deploy at target | place | Scale the drag by distance up to gadget range. |
| Cover | cover | Try to intercept a tracked incoming shot, otherwise place toward the selected enemy at close range. Try this for Spike's Life Plant. |
| Block approach | deny | Try a placement 70% of the way toward the predicted enemy direction. Try this for Gale's Twister. |
| Original | legacy | Preserve old profiles. |

Enable projectile dodge for incoming shot tracking. Native casts still need an active enemy engagement and a charged gadget. Placement modes require visible clear ground. Cover and Block approach can try shorter placements. Explicit script coordinates take precedence and are capped at gadget range. If an aimed cast cannot be planned, the controller saves the gadget.

For a friendly match, start with the bot stopped and drag the equipped gadget manually. If the game does not display a movable indicator, use Tap only. Estimate gadget_range as the maximum placement distance in pixels divided by the game image height. The initial 0.24 is a calibration estimate. Start Alyp, compare close and distant placements, then repeat beside a wall. Watch for a 72 ms drag and confirm where the object actually appears. Button position, gesture radius and game mechanics can affect results.
