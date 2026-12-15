# PerfLab: title-frame pacing

These source-only tools compare title-present intervals, not the additional frames produced by frame generation. They accept local captures as inputs and do not fetch anything. Keep those captures, generated files, and local game or runner profile data outside the checkout.

## Measure two variants

1. Build each variant with the same toolchain, flags and shaders. Use separate output directories, the same supported runtime dependencies, and byte-identical graphics settings for a controlled comparison. Do not run two games concurrently.
2. Enable the opt-in title-interval trace documented in the source under LARP_TRACE_TITLE_INTERVALS for each runner process and direct its ordinary text log to a fresh file. A build without the trace cannot produce raw intervals. Do not substitute generated FPS, an FPS overlay, or a threshold-filtered hitch log.
3. Use the same authorized starting save, scene, camera and warmed-cache procedure. Mark the start and end of the same route with UTC or an explicit offset. Let another interval batch flush after the end. Repeat in both orders; a single pair is provisional.
4. Measure one route with:

       python tools/perflab/compare_title_intervals.py measure LOG --from START --to END

   Compare two routes with:

       python tools/perflab/compare_title_intervals.py compare --a-log CONTROL_LOG --a-from START_A --a-to END_A --a-settings CONTROL_INI_SHA256 --b-log CANDIDATE_LOG --b-from START_B --b-to END_B --b-settings CANDIDATE_INI_SHA256

   The hashes must be of the settings actually used. This does not prove that the scene, cache or other running applications were identical.

P95 and p99 are nearest-rank percentiles over individual measured intervals. The 1% low is the reciprocal of the average time of the slowest ceil(1%) of those intervals. Screen scan-out timing, generated frames and end-to-end input latency are separate measurements. Lost or duplicate batches, incomplete routes and mismatched settings are validation failures, not numbers to estimate.

## Examine an existing diagnostic log

       python tools/perflab/summarize_hitches.py --help
       python tools/perflab/audit_stream_episode.py --help

The hitch tool separates overlapping CPU-side timings and treats system page reads as machine-wide context. The stream audit separates the title's pool budget from the operating system's local GPU budget. Pressure level, submitted work and missing visible objects are not interchangeable evidence. The optional counter records must be from the same window and are never required.

## Test without a game

       python -B -m unittest discover -s tools/perflab -v
       python -B -m unittest discover -s tools/gtx16-perf-fixture -v
       cargo test --manifest-path tools/gtx16-perf-fixture/Cargo.toml --locked --offline -j1

All included tests use synthetic inputs. The CPU-only allocation tests cover only the staging buffers; they are not a finding about game FPS. No binaries, captured logs, game files, runtime libraries, user settings, or mods are distributed here.

## Source and attribution

The renderer changes are based on the public Vodka v0.7.5 source and retain the repository's GPL license and existing in-file notices. The indirect-light implementation retains its original Victory GTX 1660 and Belobug attribution in ambient.rs. See the public GPL-licensed GTX 1660 fork at https://github.com/firmware33/larp-gtx1660 for the related lighting work and upstream credits. Those credits do not imply endorsement or authorship of this performance experiment.

## Optional Windows profile helper

Use PowerShell 7 on Windows. The helper's default mode is Check; it does not
run the file it validates. For Prepare, supply a fresh absolute profile path
outside the checkout, with an existing parent. Optionally supply a local
settings template and its title key. Only a new settings file is seeded;
saves, old profiles and graphics options are not touched. On later checks and
launches the user's profile settings are never copied back over their edits.

    pwsh -File tools/perflab/Invoke-PerfProfile.ps1 -Mode Prepare -ProfileRoot PROFILE
    pwsh -File tools/perflab/Invoke-PerfProfile.ps1 -Mode Check -ProfileRoot PROFILE -RunnerPath RUNNER -RunnerSha256 TRUSTED_SHA256

For a separately authorized run, explicitly select Launch and pass the
normal runner arguments using the RunnerArguments array in PowerShell. The
helper never downloads a runner, guesses its arguments, or joins a server.
TraceTitleIntervals enables text logging of frame measurements for that
child only. IsolateNativeState optionally points the child's LOCALAPPDATA at
the fresh profile; this is not a system setting and is not a sandbox.

Mods are disabled by default for a clean capture. For an intentionally
modded profile, supply a trusted existing local ModsDirectory and a local
ModsManifest JSON object mapping each top-level DLL or ASI basename to a
verified SHA-256. The helper verifies the exact list and passes only that
directory to the runner; it does not install, copy, or modify any module.
A checksum proves file identity, not behavior or license. Use only mods you
trust and authorization you have for that mode; a check cannot establish
runtime compatibility or prevent network activity initiated by a chosen app.
Keep per-mod settings, update controls and provenance notes local to that
specific installation.

Run the inert synthetic smoke test with:

    pwsh -NoProfile -File tools/perflab/Test-ProfileTooling.ps1
