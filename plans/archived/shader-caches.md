---
summary: "Keep compiled GPU shaders between launches: the Linux test harness keeps the driver's cache. A Windows disk cache for DXC output was measured and declined."
status: archived
---

# Shader caches between launches

The owner approved two changes on 2026-12-04, after an investigation of where launch-time pipeline cost goes, and kept only the first after seeing the second. A wgpu `PipelineCache` was not adopted: wgpu 30 supports it only on Vulkan, where the NVIDIA driver already caches the same results. Sharing shader modules between kernels was not approved.

- [x] Test harness: keep the host user's GPU driver shader caches across acceptance launches. `recording_environment` gives every launch a new home, which on Linux also gave the NVIDIA and Mesa drivers an empty cache. It now points `__GL_SHADER_DISK_CACHE_PATH` and `MESA_SHADER_CACHE_DIR` at the host user's own cache folders, unless they are set explicitly. macOS and Windows already keep their caches outside home. The `clean_start` reasons and [acceptance coverage](../../docs/testing-coverage.md) now say what a clean start is: a new process with empty app caches, and OS and driver shader caches as the host left them.
- Windows app: keep DXC's compiled shaders on disk. A 325-line patch to the vendored wgpu-hal did this and was measured below. The owner declined it on 2026-12-04: it helps only Windows, and every wgpu upgrade would have to carry it. It is kept on the local branch `shader-caches-with-dx12`.

## Measurements

Pipeline building was timed with a headless tool that creates the device as the app does and builds all 310 startup pipelines through `Engine::from_device_with_progress`, one process per launch, at `d953c2c` (2026-12-04).

| Host | Before | After, cache kept |
|---|---|---|
| media-box, RTX 3050, Vulkan, new home per launch | 1.10–1.11 s wall, about 12.8 s CPU | 0.052–0.053 s wall, about 0.71 s CPU |
| windows-box, UHD 630 and i5-9500T, DX12 (declined patch) | 3.28–3.55 s | 0.26 s |

- **Linux.** With a new home, the NVIDIA driver compiled every pipeline on every launch. The shared cache holds about 4.5 MB for this shader set. In the app, through the coordinator on media-box, `startup.ready` came 1.57–1.67 s after launch before the change and 0.35 s after it, once the cache held the app's shaders. The NVIDIA cache is kept per executable, so the first launch of a newly built app is still cold (1.6 s).
- **Windows.** gaming-box-win (RTX 3090) was offline, so the slower windows-box was timed instead. DXC runs on the CPU, so the saving there is larger than the roughly 1 s expected on the 3090. A launch that fills an empty cache took 3.9 s, about 0.4 s more than before, for 311 files and 2.3 MB. Every later launch reads them.
- **macOS** is unchanged. Its Metal compiler cache is per user and keyed by content.

