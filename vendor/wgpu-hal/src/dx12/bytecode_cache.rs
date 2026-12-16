//! Better GE extension. A scoped archive per compilation worker, never global to a device.
use super::{shader_compilation::CompilerContainer, CompiledShader, ShaderCacheKey};
use alloc::{collections::BTreeMap, vec::Vec};
use core::cell::RefCell;
use sha2::{Digest, Sha256};

type Key = [u8; 32];

#[derive(Default)]
pub struct Archive {
    pub stages: BTreeMap<Key, Vec<u8>>,
    pub reused: usize,
    pub added: usize,
}

std::thread_local! {
    static ACTIVE: RefCell<Option<Archive>> = const { RefCell::new(None) };
}

/// Only affects synchronous DX12 pipeline creation on the calling thread.
///
/// # Safety
/// All supplied entries must be unmodified outputs from this implementation on
/// the same device/compiler configuration. Do not load archives from untrusted input.
pub unsafe fn scoped<T>(stages: BTreeMap<Key, Vec<u8>>, f: impl FnOnce() -> T) -> (T, Archive) {
    struct Reset(Option<Archive>);
    impl Drop for Reset {
        fn drop(&mut self) {
            ACTIVE.set(self.0.take());
        }
    }
    let _reset = Reset(ACTIVE.replace(Some(Archive {
        stages,
        ..Default::default()
    })));
    let result = f();
    (result, ACTIVE.take().unwrap())
}

pub(super) fn key(
    key: &ShaderCacheKey,
    profile: &str,
    compiler: &CompilerContainer,
) -> Option<Key> {
    if !ACTIVE.with_borrow(Option::is_some) {
        return None;
    }
    let compiler = match compiler {
        CompilerContainer::Fxc(_) => 0,
        CompilerContainer::DynamicDxc(_) => 1,
        CompilerContainer::StaticDxc(_) => 2,
    };
    let mut hash = Sha256::new();
    hash.update([compiler]);
    for part in [profile, &key.entry_point, &key.source] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    Some(hash.finalize().into())
}

pub(super) fn lookup(key: Key) -> Option<Vec<u8>> {
    ACTIVE.with_borrow_mut(|state| {
        let archive = state.as_mut()?;
        let bytes = archive.stages.get(&key)?;
        archive.reused += 1;
        Some(bytes.clone())
    })
}

pub(super) fn record(key: Option<Key>, shader: &CompiledShader) {
    let Some(key) = key else { return };
    ACTIVE.with_borrow_mut(|state| {
        let archive = state.as_mut().unwrap();
        let native = shader.create_native_shader();
        // SAFETY: shader owns the compiler blob for the duration of this copy.
        let bytes = unsafe {
            core::slice::from_raw_parts(native.pShaderBytecode.cast::<u8>(), native.BytecodeLength)
        };
        archive.stages.insert(key, bytes.to_vec());
        archive.added += 1;
    });
}
