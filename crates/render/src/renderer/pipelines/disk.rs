use super::{build_mesh_shaders, MeshShaderInputs, MeshShaders, Program};
use crate::shader_disk::{digest, record_gpu, Entry};
use std::time::Instant;

fn build(
    input: &MeshShaderInputs,
    source: &str,
    terrain: bool,
    blend: wgpu::BlendState,
    cache: Option<&wgpu::PipelineCache>,
) -> Option<MeshShaders> {
    let validation = input.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let internal = input.device.push_error_scope(wgpu::ErrorFilter::Internal);
    let pipelines = build_mesh_shaders(input, source, terrain, blend, cache);
    let error = pollster::block_on(internal.pop()).or(pollster::block_on(validation.pop()));
    if let Some(error) = error {
        tracing::warn!("GSL-Programm abgelehnt: {error}");
        return None;
    }
    Some(pipelines)
}

pub(super) fn compile(
    inputs: &MeshShaderInputs,
    program: &Program,
    terrain: bool,
) -> Option<MeshShaders> {
    let start = Instant::now();
    let source = crate::gsl::mesh_source(inputs.bindless, std::slice::from_ref(program), terrain);
    // Die allgemeine Übersetzung liefert wie die Engine vormultipliziertes Alpha.
    let blend = if program.is_generic() { wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING } else { wgpu::BlendState::ALPHA_BLENDING };
    let run = |cache: Option<&wgpu::PipelineCache>| build(inputs, &source, terrain, blend, cache);
    let Some(key) = program.disk_key else {
        return run(None);
    };
    let device = &inputs.device;
    let info = device.adapter_info();
    let source_key = digest(source.as_bytes());
    let id = digest(
        format!(
            "{key:?}/{info:?}/{:?}/{terrain}/{}/{:?}",
            inputs.config, inputs.wire, source_key
        )
        .as_bytes(),
    );
    let Some(entry) = Entry::new("gpu", id) else {
        return run(None);
    };
    let t = Instant::now();
    match info.backend {
        #[cfg(windows)]
        wgpu::Backend::Dx12 => {
            use wgpu::hal::dx12::bytecode_cache;
            let stages = entry
                .read()
                .and_then(|b| dx::decode(&b))
                .unwrap_or_default();
            let loaded = !stages.is_empty();
            let lookup = t.elapsed();
            // SAFETY: private per-user archive, checksum-bound to build, adapter, sources
            // and layout. The scope creates one module from this exact WGSL. HAL matches
            // compiler, entry points and all options used for HLSL generation.
            let (mut result, mut archive) =
                unsafe { bytecode_cache::scoped(source_key, stages, || run(None)) };
            if result.is_none() && loaded {
                // SAFETY: empty archive, no foreign bytecode.
                (result, archive) =
                    unsafe { bytecode_cache::scoped(source_key, Default::default(), || run(None)) };
            }
            let hit = loaded && archive.added == 0 && archive.reused > 0;
            if result.is_some() && archive.added != 0 {
                entry.write(&dx::encode(&archive.stages));
            }
            record_gpu(hit, start, lookup);
            result
        }
        wgpu::Backend::Vulkan if device.features().contains(wgpu::Features::PIPELINE_CACHE) => {
            let bytes = entry.read();
            let lookup = t.elapsed();
            let attempt = |data: Option<&[u8]>| {
                // SAFETY: only get_data output from our local, checksummed archive;
                // wgpu validates the adapter and driver's cache UUID as well.
                let cache = unsafe {
                    device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                        label: Some("Basegame GSL"),
                        data,
                        fallback: true,
                    })
                };
                (run(Some(&cache)), cache)
            };
            let (mut result, mut cache) = attempt(bytes.as_deref());
            let hit = bytes.is_some() && result.is_some();
            if result.is_none() && bytes.is_some() {
                (result, cache) = attempt(None);
            }
            if result.is_some() {
                if let Some(new) = cache.get_data() {
                    if Some(&new) != bytes.as_ref() {
                        entry.write(&new);
                    }
                }
            }
            record_gpu(hit, start, lookup);
            result
        }
        _ => run(None),
    }
}

#[cfg(any(windows, test))]
mod dx {
    use std::collections::BTreeMap;
    type Stages = BTreeMap<[u8; 32], Vec<u8>>;
    pub(super) fn encode(stages: &Stages) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (key, code) in stages {
            bytes.extend_from_slice(key);
            bytes.extend_from_slice(&(code.len() as u32).to_le_bytes());
            bytes.extend_from_slice(code);
        }
        bytes
    }
    pub(super) fn decode(mut bytes: &[u8]) -> Option<Stages> {
        let mut stages = Stages::new();
        while !bytes.is_empty() {
            let key: [u8; 32] = bytes.split_off(..32)?.try_into().ok()?;
            let len = u32::from_le_bytes(bytes.split_off(..4)?.try_into().ok()?) as usize;
            let code = bytes.split_off(..len)?;
            if stages.len() >= 64
                || !code.starts_with(b"DXBC")
                || stages.insert(key, code.to_vec()).is_some()
            {
                return None;
            }
        }
        Some(stages)
    }
    #[test]
    fn rejects_truncated_and_duplicate_stages() {
        let stages = Stages::from([([3; 32], b"DXBC1234".to_vec())]);
        let bytes = encode(&stages);
        assert_eq!(decode(&bytes), Some(stages));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode(&[bytes.clone(), bytes].concat()), None);
    }
}
