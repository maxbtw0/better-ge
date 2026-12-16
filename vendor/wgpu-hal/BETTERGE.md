# Better GE DX12 bytecode extension

Base version: wgpu-hal 29.0.4 from crates.io, upstream sources and licenses in
commit `6e5a556`. The workspace patch points to this directory. Keep the sources
in sync with the wgpu version selected by egui. Check `cargo tree -i wgpu-hal`
after upgrading.

The DX12 backend in this version keeps compiled stages in device memory. The
extension in `src/dx12/bytecode_cache.rs` adds a scoped archive for the duration
of synchronous pipeline creation on a single worker. `Device::load_shader` in
`src/dx12/device.rs` looks up the exact WGSL digest, compiler kind, Naga binding options
and paired entry points before compiling. It records both new blobs and those already
available in the device cache. The caller owns persistence and error recovery.
Outside the scope the normal compiler and device cache remain active.

Never supply third-party bytecode. The editor uses its own per-user cache
and binds entries to the build, GPU, driver, shader sources and render settings.
Vulkan uses the public wgpu pipeline cache. Other backends are unchanged.

When updating, reapply the DX12 module declaration, SHA-256 dependency and
`load_shader` changes only if still needed. Run both cold and warm vehicle GPU
tests, verify cache counters and compare rendered output after parameter changes.
