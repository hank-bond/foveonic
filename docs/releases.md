---
summary: "Configure signing, review the macOS, Windows and Linux packages, and manually publish a draft GitHub Release."
kind: how-to
---

# Prepare an application release

[Requirements](specs/releases.md) define the signed Apple Silicon release scope. The [signed-release plan](../plans/archived/signed-releases.md) tracks validation. Release CI signs the app, submits it to Apple for notarization and staples the ticket. Ordinary local builds need no Apple credentials.

## Configure Apple credentials

An active paid Apple Developer Program membership is required. In Keychain Access, create a certificate signing request with your email and a recognizable Common Name. In [Apple Developer Certificates](https://developer.apple.com/account/resources/certificates/list), issue a **Developer ID Application** certificate using **G2 Sub-CA** and that request. Import the downloaded `.cer` into the same Mac's login keychain. Under **My Certificates**, confirm its matching private key appears beneath it, then export the identity as a password-protected `.p12`. A `.cer` alone does not contain the private key. Keep the export and its password securely backed up outside Git.

In the GitHub repository's **Settings → Secrets and variables → Actions**, configure these repository secrets:

| Secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE_P12_BASE64` | Base64-encoded `.p12` containing the certificate and private key. |
| `APPLE_CERTIFICATE_PASSWORD` | The `.p12` export password. |
| `APPLE_ID` | The Apple Account email used for notarization. |
| `APPLE_APP_SPECIFIC_PASSWORD` | An [app-specific password](https://support.apple.com/102654) for that account. |

Copy the encoded export directly to the clipboard on macOS, then paste it into the secret field:

```sh
base64 -i "/path/to/DeveloperID.p12" | pbcopy
```

Under the **Variables** tab, add `APPLE_TEAM_ID` using the ten-character Team ID from Apple Developer membership details. The export must contain exactly one valid Developer ID Application identity for that team.

CI imports the identity into a temporary keychain and removes it and temporary certificate files even on failure or cancellation. It temporarily adds the signing keychain to the runner's search list, preserves the original entries and restores them during cleanup. The default keychain stays unchanged. Keep credentials out of source files and release assets. Replace the secrets when renewing the certificate or changing its export password. Replace the app-specific password if it is revoked; a rejected credential fails the notarization step.

## Review locally

`[workspace.package] version` in `Cargo.toml` is the one source of the version. Every application crate, the macOS bundle, the Linux packages and the Nix build read it. The release tag only starts CI and labels the GitHub release, and CI requires it to equal `v` followed by that version. The examples below use `0.3.0`.

1. Write the release notes for the version:
   - Review the `## 0.3.0` section in [CHANGELOG.md](../CHANGELOG.md). The changelog holds an optional one-line summary and the change list. Write the release introduction in the GitHub draft. Group entries under Performance improvements, New functionality, Behavior changes and Bug fixes. Mark a behavior change that alters saved work, output or scripts with **Breaking:**. Start an entry about one camera architecture's processing with its name, such as `Merrill:`; scheduling and application changes that serve every camera carry no label. State times in milliseconds.
   - Add a `<release version="0.3.0" date="YYYY-MM-DD">` entry, with a `details` URL for the GitHub release, first in the [Linux AppStream metadata](../crates/foveonic-gui/assets/linux/app.foveonic.Foveonic.metainfo.xml).
2. Set the version. The command fails, naming what is missing, unless both notes exist. It updates `Cargo.toml` and the workspace entries in `Cargo.lock` and commits only those files, which must have no other uncommitted changes:

   ```sh
   cargo xtask bump 0.3.0
   ```

3. Run the [workspace checks](contributing.md#run-checks), then validate the notes and build the bundle:

   ```sh
   cargo xtask release-notes --tag v0.3.0
   cargo xtask bundle --tag v0.3.0
   ```

   If a saved file's format version went up since the last release, its migration step must ship a file in the outgoing format, as [saved-file migrations](specs/saved-file-migrations.md) requires. The workspace checks then test it.

   Packaging does not install or launch the app. `cargo xtask run -- path/to/photo.x3f` builds and launches it for interactive review. Both build commands accept `--offline` after dependencies are cached. Local debug builds use `--debug` instead of `--tag`.

4. Confirm the command line still matches the app for every change since the last release: controls offered, their defaults and ranges, and export behaviour. Flags, ranges and help are generated from the engine's control table, but which controls it lists, per-family ranges and help sentences are kept by hand ([one export path](../plans/one-export-path.md#command-line-from-control-descriptions)).
5. Review and commit any remaining changes before creating a tag. Push the reviewed commit to GitHub.

Builds show the first seven characters of their source commit beside the version in support logs, so test builds can be told apart. Builds without a known revision, such as source snapshots, show only the version.

## Build the draft

When ready to start CI, create and push the matching tag:

```sh
git tag -a v0.3.0 -m "Foveonic v0.3.0"
git push origin v0.3.0
```

The [release workflow](../.github/workflows/release.yml) runs checks on an Apple Silicon `macos-26` runner and builds with Xcode. It also builds Windows x64 on a Windows runner using a pinned DirectX shader compiler, and Linux x64 on Ubuntu 22.04 through the [Linux test workflow](../.github/workflows/linux-test.yml). It signs the app with Developer ID, hardened runtime and a secure timestamp, then verifies the signature before creating the ZIP and checksum and uploading them to a draft GitHub Release:

- `Foveonic-v0.3.0-macos-arm64.zip`, containing `Foveonic.app`.
- `Foveonic-v0.3.0-windows-x64.zip`, containing the unsigned app and its DirectX compiler DLLs and license notices.
- `Foveonic-v0.3.0-linux-x64.tar.gz`, containing the app, its desktop entry, AppStream metadata, icon and license in an install-prefix layout.
- `Foveonic-0.3.0-x86_64.AppImage`, the same files as one executable, built with a pinned `appimagetool` and runtime. It also carries the X11 keyboard libraries that not every desktop installs. Its name follows the AppImage catalog's `App-1.0-x86_64.AppImage` form. 0.10.0's was `Foveonic-v0.10.0-linux-x64.AppImage`.
- `Foveonic-0.3.0-x86_64.AppImage.zsync`, the update file AppImageUpdate reads. Each AppImage names the latest release's update file, so it updates to the latest published release. AppImages before 0.11.1 carry no update information.
- `SHA256SUMS`, containing the hashes of the four application packages and the AppImage's update file. Verify each package using its corresponding checksum.

Signing or signature-verification failures stop uploads, without an unsigned fallback. After signing, CI submits the app to Apple's notary service, waits up to 30 minutes, staples the ticket and requires Gatekeeper acceptance. A rejected or timed-out submission stops the upload.

Matching dSYM and PDB archives remain developer CI artifacts. Public application downloads exclude these archives and the Windows PDB. Keep each symbol archive with the exact application build it describes, and preserve a developer copy before CI retention expires. The macOS packaging step compares the executable and dSYM UUIDs. The Windows symbol archive records hashes of the executable and PDB. Verify these identities before publication. User support reports retain structured errors and best-effort stacks, but production packages do not guarantee resolved function names or source lines. Native crash investigation may require a crash dump and matching retained symbols.

When replacing an unpublished draft that contains symbol downloads, validate the rebuilt application archives and retain matching developer symbols before deleting the standalone symbol assets. Regenerate the public checksums for the application archives only. Published historical releases remain unchanged.

The Windows archive is unsigned and must be tested on Windows before publication. The Windows and Linux builds run independently, and their draft upload waits for the macOS draft. A new draft receives only the tagged changelog section. An existing draft keeps its title and notes, including your prose. Rerunning the workflow replaces its build assets. An already published release rejects uploads. Tags unrelated to application versions, such as `example-photographs`, do not trigger this workflow.

Publishing the release also runs the [site workflow](../.github/workflows/site.yml), which rebuilds the browser app at `foveonic.app/try/` from the latest published release (a prerelease keeps the previous one), while `foveonic.app/canary/` follows `main`. The release run itself only starts a manual run of the workflow on `main`, because a deployment from a release run reports success without changing the site. A release run uses the workflow file as of its tag, so republishing a release tagged before this change deploys from the release run and leaves `/try/` unchanged; start the workflow by hand on `main` instead. See [the web build](./specs/web-build.md#build).

Start independent host lanes against one frozen candidate as soon as their inputs and builds are ready. Full local correctness can run before CI packages arrive. Preserve the local source identity, executable hashes, toolchain and build flags with that evidence. A quiet Mac can run the required Rust checks while another Mac runs native correctness, and Windows checks can run alongside both. On each host, finish compilation and correctness before its exclusive performance measurements. Keep host reports separate when their contracts or executable hashes differ.

On two quiet Macs, one useful partition gives the 32 GiB host the slider matrix, then its exact packaged smoke and exclusive performance work. The other host can finish required Rust checks and run the remaining native jobs, including the numerical matrix. Use the [existing job selection and exact-union report merger](testing-coverage.md) with identical frozen tools and executable hashes. Performance may begin after its own host is clear while the other host continues correctness. Join all required results before publication. This partition needs measurement on the prepared hosts before claiming a total release duration.

The final evidence combines these local candidate checks with native startup/rendering smoke and matched latency/memory checks of the exact packaged executables. Verify their source revision, build configuration and package hashes. Do not describe a local test executable as the signed package or relabel its results with the package hash. A source or relevant build-configuration change invalidates affected evidence and needs the corresponding checks again.

To overlap local checks with CI validation, download the early Actions artifact for that exact workflow run and commit: `Foveonic-macos-arm64-COMMIT`, `Foveonic-windows-x64-COMMIT` or `Foveonic-linux-x64-COMMIT`. Verify its package identity before running native checks. These artifacts appear before the remaining tests finish and are unapproved candidates. A later CI failure still blocks the release. Keep Mac, Windows and Linux host lanes independent, and begin each package's smoke checks as soon as that package is available. Run performance comparisons exclusively on their host after its builds and correctness work stop. Reconcile all host reports, all CI checks and the final draft executable hashes before publication.

The workflows cache compatible dependency compilation, preferring matching compiler/native tools, runner image, target flags and dependency manifests. A final [restore prefix](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching) permits an older dependency manifest only within the same toolchain fingerprint. Cargo still [validates dependency fingerprints](https://doc.rust-lang.org/stable/nightly-rustc/cargo/compiler/fingerprint/index.html) and runs the build and checks. Workspace products and assembled packages are rebuilt. Both observed Cargo output layouts are excluded from the workspace cache. Cache effectiveness is unmeasured until a hosted run exercises it. GitHub cache visibility is scoped by ref. A tag can restore an eligible default-branch cache, but one release tag cannot warm another tag directly. The manual build workflows on `main` can seed compatible caches without adding test jobs to every push.

## Compare performance before publication

Every release needs a matched latency and memory comparison against the previous published app before publication, in addition to correctness checks. Use the exact packaged executables on the same quiet test host, with the same pinned photographs, fixed recipes, display geometry, processing policies and cache budgets. Record executable hashes and actual delivered resolution. A workload label such as Full or Fast does not establish the working grid. Keep enabled ColorField, nonneutral HDR, native-detail and representative multi-photo work in the declared coverage, alongside camera defaults.

Record a render run from the previous release tag and from the candidate on the same host, and compare them. The comparison lists every case whose pixels changed, with the size of the change, and every timing and peak-memory change. Review it against the changelog, which says what was meant to change. Keep `comparison.json` and the candidate's run report with the release's local evidence. They are not release downloads, since the same runs can be recorded again from the two tags. Follow [render runs](./profiling.md#render-runs-from-any-revision).

```sh
python3 scripts/profiling/pipeline_benchmark.py record --revision PREVIOUS_TAG \
  --cases RENDER_CASES.json --directory .local/runs/before
python3 scripts/profiling/pipeline_benchmark.py record --revision CANDIDATE_COMMIT \
  --cases RENDER_CASES.json --directory .local/runs/after
python3 scripts/profiling/pipeline_benchmark.py compare .local/runs/before .local/runs/after \
  --output .local/runs/comparison.json
```

Compare the two apps' latency and peak memory with every latency workflow, on the test host itself. This is the same comparison the coordinator's [`compare`](./testing-coverage.md#compare-two-builds) runs during work, with the full workflow set and the packaged apps. Its memory trials are separate from its timing trials:

```sh
python3 scripts/profiling/perf_compare.py --full --memory \
  --before PATH_TO_PREVIOUS_APP --after PATH_TO_CANDIDATE_APP \
  --cases CASES.json --directory .local/release-performance
```

Record interaction smoothness for both versions the same way, and compare them:

```sh
python3 scripts/profiling/smoothness.py record --suite all --trials 3 \
  --gui-binary PATH_TO_PREVIOUS_APP --editing-binary PATH_TO_PREVIOUS_PROFILE_EDITING \
  --source-dir PHOTOGRAPHS --directory .local/release-smoothness-before
python3 scripts/profiling/smoothness.py record --suite all --trials 3 \
  --gui-binary PATH_TO_CANDIDATE_APP --editing-binary PATH_TO_CANDIDATE_PROFILE_EDITING \
  --source-dir PHOTOGRAPHS --directory .local/release-smoothness-after
python3 scripts/profiling/smoothness.py compare .local/release-smoothness-before \
  .local/release-smoothness-after
```

The headless edit cases run the `profile_editing` example, which packages do not include, so build it at each version's source revision with `cargo build --release -p foveonic --example profile_editing`. The recorder drives pans, zooms and loupe sweeps while the app is idle and while it renders, and records each interaction's median, p95, p99, p99.9 and maximum frame gap and its frames over budget. Review the tail and the maximum for each interaction, since a single long frame is the fault a user sees and the median hides it. These timings are compared between versions and are never a pass or fail threshold in the test plan. The [structural tests](./specs/render-scheduling.md#what-tests-prove-and-what-is-measured) are what fail when the app could make a frame wait.

Use fresh output directories. The comparator requires complete behavior, checked uncontended timing and matching workload identities. Review each workflow's verdict and per-action median and p95 changes, first-photo and complete-group delivery, and UI-update gaps. A verdict needs a change past fixed floors and trials separated by an exact rank test, as [profiling](profiling.md#compare-two-builds) describes. The command exits with status 1 on a regression; review it before publication. These scenarios begin after the app and one active photograph have loaded. They do not measure cold process startup. Repeated exposure edits may reuse upstream recovery, so they do not establish ColorField or denoiser recomputation costs. Add the maintained [fresh-processing, checkpoint and native-detail measurements](profiling.md) needed by the declared coverage. The latency catalog alone does not cover every enabled feature or native-detail workflow.

Differences consistent with ordinary run-to-run variation are not regressions. Investigate meaningful, repeatable slowdowns or memory growth. Repeat suspicious comparisons in reversed order and inspect the raw trials before attributing them to the release. A small isolated p95 change does not require a fix merely because its percentage is nonzero.

Run memory measurements separately from timing, using the same recipes and workflows. Compare each trial's [exact whole-process peak](profiling.md#exact-peak-memory), which names what the host measures, and preserve any settled usage, stage boundaries and separately available GPU-memory observations. On macOS, the peak is the lifetime-maximum physical footprint, so do not treat RSS or graph-owned bytes as total application memory. Keep loading peaks, retained multi-photo state and post-edit settlement distinct. The [profiling guide](profiling.md#resource-overlap) describes the existing resource measurements. A memory guard limit is an operational stop threshold, not an approved regression budget.

Use matched Wall/Perfetto captures to explain changes after ordinary Off comparisons. Trace durations, screenshots, image verification and reused correctness sessions must not substitute for uninstrumented latency measurements. Keep compact versioned reports and raw timing/memory records. Bound diagnostic captures and discard disposable successful image captures after their checks complete rather than accumulating every run indefinitely.

Do not publish with missing comparisons or unexplained regressions without an explicit release-specific owner decision. Record unavailable platforms, failed workloads, unmatched settings and known measurement gaps. A prior app that cannot start does not provide a valid native baseline. Do not modify it silently or weaken workload matching to obtain a comparison. Without an approved regression budget, results are observations that require review, not an automatic performance pass.

## Publish manually

Run all maintained correctness checks in the [test inventory](testing-coverage.md), including native GUI acceptance on available supported platforms. List unavailable inputs and unperformed checks for owner review. The hosted workflow's workspace tests include GUI unit tests, while its packaged `--help` checks only load the executable. The 0.8.1 Windows main-thread stack overflow escaped those checks because `--help` returns before graphics and the application handoff. Native smoke on an interactive Windows desktop reproduces the failure in the original archive and passes after heap-owning the prepared application.

Run those checks in parallel across the test hosts, as one [coordinator](testing-coverage.md#test-coordinator) run of the release revision, so each platform runs only what needs it:

- Name each [shardable job](testing-coverage.md#sharded-jobs) alone (`--job slider-matrix`), so its shards are shared between every eligible host.
- Name each other job once for every platform it supports, on one free host of that platform (`--job smoke-workspace@media-box`). Named alone, a job runs on every eligible host, so two hosts of one platform would repeat it.
- Leave out the `-change-gate` jobs, which repeat part of a job already named.

`run --list` prints each job's platforms, and `run --plan-only` shows where each job will go before anything runs. A host another run is using refuses the run, so name a free host of the same platform instead.

Before publishing, download the exact draft packages, extract the archives, verify `SHA256SUMS`, and run the [packaged GUI verifier](../scripts/verify_gui_release.py) on macOS, an interactive Windows desktop and a Linux desktop. Start the three platforms' checks at the same time, one on each host. On a Mac, run the Finder preview check below after its packaged check, not beside it: it needs the app closed and the screen to itself. On a slower host, pass that host's [startup limit](testing-coverage.md#host-registry) from its registry entry, such as `--startup-limit 30`, so the first launch of the new package can finish preparing its graphics programs:

```sh
python3 scripts/verify_gui_release.py --binary path/to/Foveonic.app/Contents/MacOS/foveonic-gui --directory .local/release-smoke-macos
```

On Windows, use `--binary path/to/foveonic-gui.exe` from a desktop terminal or a task running with the logged-on user's interactive token. A noninteractive SSH session may fail surface creation even for working releases. On Linux, use `--binary path/to/Foveonic-X.Y.Z-x86_64.AppImage`, adding `--launcher appimage-run` on NixOS, which cannot run AppImages directly. Over SSH, set `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR` to the Wayland desktop session's values. Supply `--source path/to/blue-parking-sign.x3f` if the pinned [example photograph](testing-coverage.md) is elsewhere. The verifier copies it into an owned folder, isolates smoke settings, requires successful exit and all ten workspace checkpoints, and saves stdout, stderr, captures and `result.json`. It rejects an existing output directory. Confirm the report's executable hash matches the extracted release executable, or the AppImage's `SHA256SUMS` entry. Do not enlarge the application's stack for this check. This startup/rendering smoke supplements the complete acceptance suites and does not establish native file-dialog or every editing workflow's coverage.

Then check the Finder preview. Install the extracted macOS app in `/Applications`, remove other Foveonic copies there and elsewhere (`pluginkit -m -v -A -i org.foveonic.foveonic.preview` lists every registered preview), launch it once and quit it. Then run the [Finder preview check](../scripts/verify_finder_preview.py) from the release's checkout:

```sh
python3 scripts/verify_finder_preview.py --directory .local/release-finder-preview-X.Y.Z
```

It previews one Merrill original twice through Quick Look, with no settings file (camera defaults) and then with a [settings file](../crates/foveonic-quicklook/tests/fixtures/finder-preview-without-color.json) that chooses a preset without color, and passes only when the second preview loses its color and the extension that ran is the installed one. It writes the settings file the checkout's source names, so a new settings version is checked without changing the script. Your own settings file is put back afterwards. The screen must stay unlocked while it runs, and an unsigned build first asks to be opened. It closes any Quick Look window already open.

Review the draft notes and download the archive through a browser so macOS applies its normal download checks. Releases target macOS 15 Sequoia or later. Sequoia runtime testing remains pending user feedback. Verify the executable and bundle both target 15.0, and test the app on available supported systems before publishing. Downloads are Developer ID signed and notarized, so the first launch shows only the ordinary confirmation for a downloaded app.

Releases before 0.9.0 are not notarized and need **System Settings → Privacy & Security → Open Anyway** on first launch. Do not disable Gatekeeper globally.

Previously published unsigned releases remain unchanged. The first signing-only release, [v0.2.0](https://github.com/hank-bond/foveonic/releases/tag/v0.2.0), passed hosted checks, checksum/signature verification and an isolated native GUI smoke test before owner-approved publication. The [plan](../plans/archived/signed-releases.md) records the evidence and testing limits.

Write your introduction above the change list in the draft. Publish only after review. CI never publishes the release automatically.

Keep release notes focused on changes in that version. Platform support, signing and first-launch guidance live in this guide and need not be repeated in each release. Mention them in version notes only when that behavior changes.

## Manage Latest

Version tags such as `v0.3.0` identify fixed release commits. GitHub's **Latest** designation is separate from Git tags. Drafts do not replace the published Latest release, and no moving Git tag named `latest` is needed.

After reviewing the draft and app, publishing with an explicit Latest selection is available in GitHub's release editor or through:

```sh
gh release edit v0.3.0 --draft=false --latest
```

Run this only with owner publication approval. The stable [latest application release link](https://github.com/hank-bond/foveonic/releases/latest) follows that designation. Photograph collections are not application releases and should not be marked Latest.
