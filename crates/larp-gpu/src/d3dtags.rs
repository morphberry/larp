//! Names for the card API's big allocations, in the log, at creation only.
//!
//! Every committed resource, heap, placed resource and descriptor heap of
//! [`MIN`] bytes or more is noted once, when it is made ([`resource`],
//! [`heap`], [`descriptors`]): its purpose (the maker's, as a static name),
//! heap type and CPU page property, size, heap flags and, where the memory is
//! CPU-visible, its address range. A minimal COM object in the object's
//! private data takes the note out again when the host destroys the object, so
//! no release path has to know of it. Nothing runs per frame or per
//! submission; the table is read once a minute by `crate::memtags`, whose
//! sweep names the private blocks holding the CPU-visible ranges
//! `d3d12-<purpose>-<heap type>` and whose lines add the totals per purpose.
//!
//! A CPU-visible resource is mapped here once and left mapped (the layer maps
//! such buffers for its life anyway; a map is reference counted) so its
//! address is known. An allocation of [`HUGE`] bytes or more says its purpose
//! and size in one line.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// An allocation of this many bytes or more is noted.
pub(crate) const MIN: u64 = 1 << 20;
/// An allocation of this many bytes or more is said, once, when made.
pub(crate) const HUGE: u64 = 512 << 20;

/// What was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Committed,
    Heap,
    Placed,
    Descriptors,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Committed => "committed",
            Kind::Heap => "heap",
            Kind::Placed => "placed",
            Kind::Descriptors => "descriptor-heap",
        }
    }
}

#[derive(Debug, Clone)]
struct Entry {
    purpose: &'static str,
    kind: Kind,
    heap_type: &'static str,
    bytes: u64,
    cpu: Option<(usize, usize)>,
}

static LIVE: Mutex<BTreeMap<u64, Entry>> = Mutex::new(BTreeMap::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The heap type and CPU page property in a word.
pub(crate) fn heap_name(p: &D3D12_HEAP_PROPERTIES) -> &'static str {
    match p.Type {
        D3D12_HEAP_TYPE_DEFAULT => "default",
        D3D12_HEAP_TYPE_UPLOAD => "upload",
        D3D12_HEAP_TYPE_READBACK => "readback",
        D3D12_HEAP_TYPE_GPU_UPLOAD => "gpu-upload",
        _ => match (p.CPUPageProperty, p.MemoryPoolPreference) {
            (D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, D3D12_MEMORY_POOL_L1) => "custom-wc-l1",
            (D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, _) => "custom-wc-l0",
            (D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_MEMORY_POOL_L1) => "custom-wb-l1",
            (D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, _) => "custom-wb-l0",
            (_, D3D12_MEMORY_POOL_L1) => "custom-na-l1",
            _ => "custom-na-l0",
        },
    }
}

/// Whether the CPU can map memory of these properties.
fn cpu_visible(p: &D3D12_HEAP_PROPERTIES) -> bool {
    match p.Type {
        D3D12_HEAP_TYPE_UPLOAD | D3D12_HEAP_TYPE_READBACK | D3D12_HEAP_TYPE_GPU_UPLOAD => true,
        D3D12_HEAP_TYPE_CUSTOM => p.CPUPageProperty != D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
        _ => false,
    }
}

/// The label a CPU-visible block is named by in the sweep.
pub(crate) fn label(purpose: &str, heap_type: &str) -> String {
    format!("d3d12-{purpose}-{heap_type}")
}

/// A committed or placed resource `resource` of `bytes` made for `purpose`.
pub(crate) fn resource(purpose: &'static str, kind: Kind, resource: &ID3D12Resource, bytes: u64) {
    if !crate::diag::tags() {
        return;
    }
    if bytes < MIN {
        return;
    }
    let mut props = D3D12_HEAP_PROPERTIES::default();
    let mut flags = D3D12_HEAP_FLAG_NONE;
    // SAFETY: a plain query of a live resource (a reserved one has no heap: a default one is said).
    if unsafe { resource.GetHeapProperties(Some(&mut props), Some(&mut flags)) }.is_err() {
        props.Type = D3D12_HEAP_TYPE_DEFAULT;
    }
    let cpu = cpu_visible(&props).then(|| {
        let mut at: *mut c_void = std::ptr::null_mut();
        let none = D3D12_RANGE { Begin: 0, End: 0 };
        // SAFETY: maps a live buffer, no read; left mapped (reference counted).
        unsafe { resource.Map(0, Some(&none), Some(&mut at)) }.ok().filter(|_| !at.is_null()).map(|_| at as usize)
    });
    let cpu = cpu.flatten().map(|a| (a, a + bytes as usize));
    note(purpose, kind, &props, flags, bytes, resource, cpu);
}

/// A heap `heap` of its own size made for `purpose`.
pub(crate) fn heap(purpose: &'static str, heap: &ID3D12Heap) {
    if !crate::diag::tags() {
        return;
    }
    // SAFETY: a plain query of a live heap.
    let desc = unsafe { heap.GetDesc() };
    if desc.SizeInBytes < MIN {
        return;
    }
    note(purpose, Kind::Heap, &desc.Properties, desc.Flags, desc.SizeInBytes, heap, None);
}

/// A descriptor heap of `bytes` made for `purpose`.
pub(crate) fn descriptors(purpose: &'static str, heap: &ID3D12DescriptorHeap, bytes: u64) {
    if !crate::diag::tags() {
        return;
    }
    if bytes < MIN {
        return;
    }
    let props = D3D12_HEAP_PROPERTIES::default();
    note(purpose, Kind::Descriptors, &props, D3D12_HEAP_FLAG_NONE, bytes, heap, None);
}

fn note(
    purpose: &'static str,
    kind: Kind,
    props: &D3D12_HEAP_PROPERTIES,
    flags: D3D12_HEAP_FLAGS,
    bytes: u64,
    object: &impl Interface,
    cpu: Option<(usize, usize)>,
) {
    let heap_type = heap_name(props);
    if bytes >= HUGE {
        tracing::info!(
            purpose,
            kind = kind.name(),
            heap_type,
            size_mb = bytes >> 20,
            flags = flags.0,
            "memtags: d3d12 allocation of 512 MiB or more"
        );
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).insert(id, Entry { purpose, kind, heap_type, bytes, cpu });
    let tag = Box::into_raw(Box::new(Tag { methods: &METHODS, refs: AtomicU32::new(1), id }));
    // SAFETY: a COM object of ours, its first field its method table; the `IUnknown` owns the reference it was made with.
    let unknown = unsafe { IUnknown::from_raw(tag.cast()) };
    // SAFETY: a plain call on a live object; the host releases its reference when it destroys the object.
    // (On a refusal `unknown` goes here and takes the note out again.)
    if let Ok(object) = object.cast::<ID3D12Object>() {
        let _ = unsafe { object.SetPrivateDataInterface(&KEY, &unknown) };
    }
}

/// Totals by (purpose, kind, heap type): count, bytes, CPU-visible count.
pub(crate) fn totals() -> Vec<(&'static str, &'static str, &'static str, u64, u64, u64)> {
    aggregate(LIVE.lock().unwrap_or_else(|e| e.into_inner()).values())
}

fn aggregate<'a>(
    entries: impl Iterator<Item = &'a Entry>,
) -> Vec<(&'static str, &'static str, &'static str, u64, u64, u64)> {
    let mut by: BTreeMap<(&'static str, Kind, &'static str), (u64, u64, u64)> = BTreeMap::new();
    for e in entries {
        let t = by.entry((e.purpose, e.kind, e.heap_type)).or_default();
        t.0 += 1;
        t.1 += e.bytes;
        t.2 += u64::from(e.cpu.is_some());
    }
    let mut out: Vec<_> = by.into_iter().map(|((p, k, h), (n, b, c))| (p, k.name(), h, n, b, c)).collect();
    out.sort_by_key(|o| std::cmp::Reverse(o.4));
    out
}

/// The CPU-visible ranges now, with their sweep label.
pub(crate) fn cpu_ranges() -> Vec<(usize, usize, String)> {
    LIVE.lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter_map(|e| e.cpu.map(|(a, b)| (a, b, label(e.purpose, e.heap_type))))
        .collect()
}

#[repr(C)]
struct Tag {
    methods: &'static Methods,
    refs: AtomicU32,
    id: u64,
}

#[repr(C)]
struct Methods {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

static METHODS: Methods = Methods { query: Tag::query, add_ref: Tag::add_ref, release: Tag::release };

/// The key of a [`Tag`] in an object's private data.
const KEY: GUID = GUID::from_u128(0x6d1a_93f0_5c27_4e18_a3b4_08d2_77c9_e5f1);

impl Tag {
    unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() {
            return windows::Win32::Foundation::E_POINTER;
        }
        // SAFETY: the caller's pointers; `this` is a live `Tag`.
        unsafe {
            if !iid.is_null() && *iid == IUnknown::IID {
                Tag::add_ref(this);
                *out = this;
                return windows::Win32::Foundation::S_OK;
            }
            *out = std::ptr::null_mut();
        }
        windows::Win32::Foundation::E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        // SAFETY: a live `Tag`.
        unsafe { &*this.cast::<Tag>() }.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: a live `Tag`.
        let left = unsafe { &*this.cast::<Tag>() }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            // SAFETY: the last reference: made by `Box::into_raw` in `note`.
            let tag = unsafe { Box::from_raw(this.cast::<Tag>()) };
            LIVE.lock().unwrap_or_else(|e| e.into_inner()).remove(&tag.id);
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(purpose: &'static str, kind: Kind, heap_type: &'static str, mb: u64, cpu: bool) -> Entry {
        Entry { purpose, kind, heap_type, bytes: mb << 20, cpu: cpu.then_some((0x1000, 0x2000)) }
    }

    #[test]
    fn totals_group_by_purpose_kind_and_heap_type_largest_first() {
        let all = [
            e("upload", Kind::Committed, "upload", 4, true),
            e("upload", Kind::Committed, "upload", 8, true),
            e("textures", Kind::Committed, "default", 64, false),
            e("textures", Kind::Placed, "default", 2, false),
        ];
        let t = aggregate(all.iter());
        assert_eq!(t[0], ("textures", "committed", "default", 1, 64 << 20, 0));
        assert_eq!(t[1], ("upload", "committed", "upload", 2, 12 << 20, 2));
        assert_eq!(t.len(), 3);
    }

    #[test]
    fn heap_names_and_labels_say_type_and_page_property() {
        let mut p = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
        assert_eq!(heap_name(&p), "upload");
        p.Type = D3D12_HEAP_TYPE_CUSTOM;
        p.CPUPageProperty = D3D12_CPU_PAGE_PROPERTY_WRITE_BACK;
        p.MemoryPoolPreference = D3D12_MEMORY_POOL_L0;
        assert_eq!(heap_name(&p), "custom-wb-l0");
        assert!(cpu_visible(&p));
        assert_eq!(label("bind", "upload"), "d3d12-bind-upload");
    }
}
