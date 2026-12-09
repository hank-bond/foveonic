---
summary: "Release tags build signed macOS and unsigned Windows archives into draft GitHub Releases without publishing them."
kind: reference
status: accepted
implementation: incomplete
---

# Application releases

## Requirements

- Local macOS packaging and launching **must** use a Rust workspace task exposed through Cargo. Normal builds **must not** require Python or regenerate checked-in artwork.
- Packaging **must** preserve native icon appearances where supported, compiler-provided icon metadata, the fallback ICNS for earlier systems, executable permissions, stable application identity, and macOS 15.0 minimum. Executable deployment target, icon compilation and bundle minimum must agree. It **must** use Cargo's reported executable path, including custom target directories.
- `[workspace.package] version` in `Cargo.toml` **must** be the one source of the version for application crates, bundle metadata and packages. Release tags **must** use `v` followed by that version. A mismatched tag **must** fail before release assets are uploaded.
- `cargo xtask bump` **must** set the version only when the changelog section and the newest AppStream release entry for it exist. It does not write release notes. `cargo xtask release-notes --tag` **must** apply the same check, and release CI uses it for both.
- Builds **must** show their short source commit beside the version in support logs when the revision is known.
- Pushing a release tag **must** trigger GitHub Actions checks and an Apple Silicon macOS app build with Xcode 26 or later. GPU/original-file fixtures **must** remain opt-in.
- Release CI **must** sign the app with a valid Developer ID Application identity for the configured team, enable hardened runtime and obtain a secure timestamp. Local packaging **must not** require signing credentials.
- Release CI **must** verify the app's signature before creating the archive and checksum. The archive **must** preserve the app bundle and executable permissions. Release CI **must** then submit the signed app to Apple for notarization, staple the ticket and require Gatekeeper acceptance before creating the archive.
- A macOS 15 Apple Silicon job must download the signed draft, verify its checksum, signature, stapled ticket and Gatekeeper acceptance, and run the executable's help command. This checks binary loading on Sequoia. Interactive GUI, Metal rendering and browser-quarantine acceptance remain separate runtime checks.
- Before publication, the actual packaged macOS and Windows executables must pass native GUI smoke checks on a desktop with working graphics. Require successful process exit and every expected workspace checkpoint. A help-command check or headless unit test must not substitute for native startup and rendering. Record the tested executable hash and unavailable checks.
- Before publication, each release must compare latency and memory against the previous published app on matched hardware and reproducible workloads, following the [profiling requirements](./profiling.md#release-performance-baselines). Correctness checks and instrumented trace durations do not substitute for these comparisons. Missing comparisons and unresolved regressions require an explicit release-specific owner decision.
- Missing credentials, ambiguous signing identities, or signing, signature-verification and notarization failures or timeouts **must** block release uploads. There **must not** be an unsigned or unnotarized fallback.
- Release guidance **must not** recommend disabling Gatekeeper. Notarized downloads open through the ordinary first-launch confirmation.
- Signing credentials **must** come from GitHub Actions secrets. The Team ID **may** be a repository variable. Certificate exports and imported private keys **must** remain in temporary runner storage and be cleaned up on success, failure or cancellation.
- Release tags **must** also build an unsigned Windows x64 archive containing the GUI executable, pinned DirectX shader compiler DLLs and their license notices. Its app **must** use DirectX 12 with DXC. CI **must** verify the downloaded compiler archive before packaging.
- Successful release builds **must** attach both platform archives and their SHA-256 checksums to a draft GitHub Release. Automation **must not** publish releases or change an existing release's prose. Uploads to an already published release **must** fail.
- Public application archives **must** exclude developer PDB/dSYM files. Matching symbols **must** be retained as developer artifacts with verifiable build identities, separately from public release downloads. Public checksums cover application archives only.
- The checked-in changelog **must** supply the initial draft notes for the tagged version: an optional one-line summary and the change list, with no introduction. The owner writes the introduction in the GitHub draft, reviews prose and publishes the release.

## Release scope

Builds and validation may run concurrently against one frozen candidate source identity. Each platform's verified package may be exposed as an Actions artifact before its job finishes so local package checks can start early. Artifact availability does not establish validation success. Draft release uploads must retain their existing check gates. Before publication, reconcile all required job results and the exact tested package hashes. Performance requires an exclusive test host, while independent work on another host may continue. Report total wall time from dependencies and overlapping host lanes rather than summing every task duration.

Release assets include Apple Silicon ZIP archives targeting macOS 15 Sequoia or later and unsigned Windows x64 ZIP archives. Building uses Xcode 26 or later, independently of the application's deployment target. The owner approved including Sequoia-targeted builds in 0.3.0 for a user trial. Interactive GUI, Metal rendering and icon checks on macOS 15 remain outstanding and must not be described as completed by the CI process-startup check. Intel builds and installers are outside the current scope. Creating or pushing a tag and publishing its release remain separate owner-approved actions. Previously published releases remain unchanged.

## Validation

Local packaging, archive round-trip checks, task/workspace tests, and mocked draft-release handling pass as recorded in the [preparation plan](../../plans/archived/cargo-releases.md). The first [hosted release run](https://github.com/hank-bond/foveonic/actions/runs/38832699996) passed checks, built and archived the app, and uploaded assets to a draft. The [v0.1.0 release](https://github.com/hank-bond/foveonic/releases/tag/v0.1.0) is now published with the Apple Silicon archive and checksums. That initial release was unsigned and unnotarized.

The [signed-release plan](../../plans/archived/signed-releases.md) tracks the signing migration. The [0.2.0 hosted run](https://github.com/hank-bond/foveonic/actions/runs/39973024540) passed signing-only draft creation and credential cleanup. The downloaded archive checksum, Developer ID signature, hardened runtime, secure timestamp, bundle version and architecture verify. Its isolated native GUI smoke test passes without changing local photographs or sidecars. The owner approved publishing [v0.2.0](https://github.com/hank-bond/foveonic/releases/tag/v0.2.0) as Latest. Browser-quarantine override testing was not automated.
