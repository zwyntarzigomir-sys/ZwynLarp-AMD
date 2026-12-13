// Mesh fallback adapted and modified for ZwynLarp from VIctory-GTX1080Ti
// https://github.com/Mikulovefirefly/VIctory-GTX1080Ti/tree/41dfb986d07f08f1e8daf89259f2183059d24fa4
// GPL-3.0, see LICENSE and docs/older-gpus.md. Changes 2026-12-13.
//! Software mesh-shader emulation runtime for GPUs without hardware
//! `DispatchMesh` (e.g. NVIDIA Pascal / GTX 1080 Ti).
//!
//! Each emulated mesh pipeline consists of:
//! - a compute shader (`cs_6_6`) lowered from the console mesh shader, writing
//!   vertex attributes to `verts` (`u<SLOT_MESH_VERTS>`) and triangle vertex
//!   indices (`0xFFFF_FFFF` when culled) to `prims` (`u<SLOT_MESH_PRIMS>`),
//! - a synthesized vertex shader (`vs_6_6`) that reads `verts` and `prims` as
//!   raw SRVs and outputs the exact attributes (plus synthetic `LARP_BARY`
//!   barycentrics if needed) expected by the paired pixel shader.
//!
//! To maximize GPU 3D utilization and avoid serializing consecutive mesh draws:
//! - Four independent `(verts, prims)` scratch slots plus a shared indirect
//!   argument array form a ring buffer so consecutive mesh draws do not depend
//!   on each other's scratch resources and multi-record indirect calls run in
//!   batched compute -> graphics chunks of up to 4 records.
//! - Each `HostList` tracks the current D3D12 resource state of every slot via
//!   [`ListSlots`]: slots transition directly between `UNORDERED_ACCESS` and
//!   `NON_PIXEL_SHADER_RESOURCE` / `INDIRECT_ARGUMENT` within a command list
//!   (no mid-list `COMMON` round-trips), and return to `COMMON` once in a
//!   single batched barrier when the command list closes.

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::core::s;

use crate::host::{host, transition};

pub(crate) const SLOTS: usize = 4;
/// Maximum indirect mesh records translated per `ExecuteIndirect` call.
pub(crate) const MAX_RECORDS: u32 = 64;
const DEFAULT_VERTS_MB: u64 = 32;
const DEFAULT_PRIMS_MB: u64 = 6;
/// Byte stride per indirect record in [`Scratch::args`] (Dispatch 12 B + pad 4 B + Draw 16 B).
pub(crate) const ARGS_STRIDE: u64 = 32;
/// Total indirect argument buffer size holding up to [`MAX_RECORDS`] records.
const ARGS_BYTES: u64 = MAX_RECORDS as u64 * ARGS_STRIDE;
/// Shared work budget. The indirect shader always admits small draws (up to 32 groups).
const DEFAULT_LIST_BUDGET_GROUPS: u32 = 262_144;

const ARGS_HLSL: &str = r#"
cbuffer Params : register(b0) {
    uint src_offset;
    uint stride;
    uint records;
    uint max_groups;
    uint max_primitives;
    uint has_count;
    uint count_offset;
    uint cost_per_group;
};
ByteAddressBuffer src_args : register(t0);
ByteAddressBuffer count_buf : register(t1);
RWStructuredBuffer<uint> dst_args : register(u0);
RWStructuredBuffer<uint> budget : register(u1);
static const uint BUDGET = 1u << 27;

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint rec = id.x;
    if (rec >= records) {
        return;
    }
    uint gx = 0u;
    bool active = true;
    if (has_count != 0u) {
        active = rec < count_buf.Load(count_offset);
    }
    if (active) {
        uint3 g = src_args.Load3(src_offset + rec * stride);
        // Console mesh dispatches are 1D; reject unwritten/corrupt slots whose
        // y/z counts look like garbage bit patterns or whose x exceeds 65,535.
        if (g.x > 0u && g.x <= 65535u && g.y > 0u && g.y <= 64u && g.z > 0u && g.z <= 64u) {
            gx = min(g.x, max_groups);
        }
    }
    if (gx > 32u && cost_per_group > 0u) {
        // Charge larger draws against the list's shared GPU TDR budget (`budget[0]`),
        // clamping `gx` to whatever remains while always letting tiny passes
        // (<= 32 groups, e.g. sky dome) run so dense geometry never drops the skybox.
        uint cur;
        InterlockedOr(budget[0], 0u, cur);
        uint granted = 0u;
        while (cur < BUDGET) {
            uint rem_groups = (BUDGET - cur) / cost_per_group;
            if (rem_groups == 0u) {
                break;
            }
            uint take = min(gx, rem_groups);
            uint next = cur + take * cost_per_group;
            uint prev;
            InterlockedCompareExchange(budget[0], cur, next, prev);
            if (prev == cur) {
                granted = take;
                break;
            }
            cur = prev;
        }
        gx = granted;
    }
    uint base = rec * 8u;
    // Dispatch indirect args at byte offset `rec * 32` (12 bytes).
    dst_args[base + 0u] = gx;
    dst_args[base + 1u] = gx > 0u ? 1u : 0u;
    dst_args[base + 2u] = gx > 0u ? 1u : 0u;
    dst_args[base + 3u] = 0u;
    // DrawInstanced indirect args at byte offset `rec * 32 + 16` (16 bytes).
    dst_args[base + 4u] = gx * max_primitives * 3u;
    dst_args[base + 5u] = gx > 0u ? 1u : 0u;
    dst_args[base + 6u] = 0u;
    dst_args[base + 7u] = 0u;
}
"#;

/// One independent ring-buffer slot of GPU geometry scratch buffers.
pub(crate) struct Slot {
    pub(crate) verts: ID3D12Resource,
    pub(crate) verts_gpu: u64,
    pub(crate) prims: ID3D12Resource,
    pub(crate) prims_gpu: u64,
}

/// Process-lifetime GPU scratch ring and indirect helpers for emulated mesh
/// draws.
pub(crate) struct Scratch {
    pub(crate) slots: [Slot; SLOTS],
    pub(crate) args: ID3D12Resource,
    pub(crate) args_gpu: u64,
    args_root: ID3D12RootSignature,
    args_pso: ID3D12PipelineState,
    pub(crate) dispatch_sig: ID3D12CommandSignature,
    pub(crate) draw_sig: ID3D12CommandSignature,
}

// SAFETY: D3D12 resources, pipelines, root signatures and command signatures
// are free-threaded; all fields are immutable after initialization.
unsafe impl Send for Scratch {}
// SAFETY: as above.
unsafe impl Sync for Scratch {}

/// Per-`HostList` tracked resource states for the emulated mesh scratch ring.
///
/// Every command list starts and ends with all slots and the shared indirect
/// argument array in `COMMON`, while keeping them in
/// `NON_PIXEL_SHADER_RESOURCE` / `INDIRECT_ARGUMENT` between draws inside the
/// list.
pub(crate) struct ListSlots {
    next: usize,
    used: bool,
    geom: [D3D12_RESOURCE_STATES; SLOTS],
    args: D3D12_RESOURCE_STATES,
}

impl Default for ListSlots {
    fn default() -> Self {
        Self {
            next: 0,
            used: false,
            geom: [D3D12_RESOURCE_STATE_COMMON; SLOTS],
            args: D3D12_RESOURCE_STATE_COMMON,
        }
    }
}

/// Fixed-capacity stack barrier buffer (zero heap allocations on hot mesh paths).
struct BarrierBuf<const N: usize> {
    buf: [std::mem::MaybeUninit<D3D12_RESOURCE_BARRIER>; N],
    len: usize,
}

impl<const N: usize> BarrierBuf<N> {
    fn new() -> Self {
        Self {
            buf: [const { std::mem::MaybeUninit::uninit() }; N],
            len: 0,
        }
    }

    fn push(&mut self, barrier: D3D12_RESOURCE_BARRIER) {
        debug_assert!(self.len < N);
        if self.len < N {
            self.buf[self.len].write(barrier);
            self.len += 1;
        }
    }

    fn as_slice(&self) -> &[D3D12_RESOURCE_BARRIER] {
        // SAFETY: `buf[..len]` elements were initialized via `MaybeUninit::write`.
        unsafe { std::slice::from_raw_parts(self.buf.as_ptr().cast(), self.len) }
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<const N: usize> Drop for BarrierBuf<N> {
    fn drop(&mut self) {
        for slot in &mut self.buf[..self.len] {
            // SAFETY: initialized via `MaybeUninit::write`.
            unsafe { slot.assume_init_drop() };
        }
    }
}

impl ListSlots {
    /// Resets tracked slot states when a `HostList` is reset.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Returns the next scratch slot index in round-robin order.
    pub(crate) fn next_slot(&mut self) -> usize {
        let s = self.next;
        self.next = (self.next + 1) % SLOTS;
        s
    }

    /// Transitions `verts`/`prims` for every slot in `slots` into
    /// `UNORDERED_ACCESS` in a single batched barrier.
    pub(crate) fn begin_geom_chunk(
        &mut self,
        l: &ID3D12GraphicsCommandList,
        s: &Scratch,
        slots: &[usize],
    ) {
        self.used = true;
        let mut barriers = BarrierBuf::<{ SLOTS * 2 }>::new();
        for &slot in slots {
            let before = self.geom[slot];
            if before != D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
                let target = &s.slots[slot];
                barriers.push(transition(
                    &target.verts,
                    before,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                ));
                barriers.push(transition(
                    &target.prims,
                    before,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                ));
                self.geom[slot] = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
            }
        }
        if !barriers.is_empty() {
            // SAFETY: an open command list and process-lifetime scratch resources.
            unsafe { l.ResourceBarrier(barriers.as_slice()) };
        }
    }

    /// Transitions [`Scratch::args`] into `UNORDERED_ACCESS` (optionally
    /// preceded by one global UAV barrier when earlier compute work may have
    /// written the title's indirect argument or count buffer).
    pub(crate) fn begin_args(
        &mut self,
        l: &ID3D12GraphicsCommandList,
        s: &Scratch,
        uav_wait: bool,
    ) {
        self.used = true;
        let mut barriers = BarrierBuf::<2>::new();
        if uav_wait {
            barriers.push(uav_barrier());
        }
        if self.args != D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
            barriers.push(transition(
                &s.args,
                self.args,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            ));
            self.args = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        }
        if !barriers.is_empty() {
            // SAFETY: an open command list and process-lifetime scratch resources.
            unsafe { l.ResourceBarrier(barriers.as_slice()) };
        }
    }

    /// Transitions [`Scratch::args`] from `UNORDERED_ACCESS` to
    /// `INDIRECT_ARGUMENT`. The state transition synchronizes `args_pso` writes.
    pub(crate) fn args_to_indirect(&mut self, l: &ID3D12GraphicsCommandList, s: &Scratch) {
        if self.args != D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT {
            let b = [transition(
                &s.args,
                self.args,
                D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
            )];
            self.args = D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT;
            // SAFETY: an open command list and process-lifetime scratch resources.
            unsafe { l.ResourceBarrier(&b) };
        }
    }

    /// Transitions `verts`/`prims` for every slot in `slots` from
    /// `UNORDERED_ACCESS` to `NON_PIXEL_SHADER_RESOURCE`.
    pub(crate) fn cs_to_vs_chunk(
        &mut self,
        l: &ID3D12GraphicsCommandList,
        s: &Scratch,
        slots: &[usize],
    ) {
        let mut barriers = BarrierBuf::<{ SLOTS * 2 }>::new();
        for &slot in slots {
            let before = self.geom[slot];
            if before != D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE {
                let target = &s.slots[slot];
                barriers.push(transition(
                    &target.verts,
                    before,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                ));
                barriers.push(transition(
                    &target.prims,
                    before,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                ));
                self.geom[slot] = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
            }
        }
        if !barriers.is_empty() {
            // SAFETY: an open command list and process-lifetime scratch resources.
            unsafe { l.ResourceBarrier(barriers.as_slice()) };
        }
    }

    /// Transitions every scratch buffer touched by this list back to `COMMON`
    /// right before `ID3D12GraphicsCommandList::Close()`.
    pub(crate) fn close_slots(&mut self, l: &ID3D12GraphicsCommandList, s: &Scratch) {
        if !self.used {
            return;
        }
        let mut barriers = BarrierBuf::<{ SLOTS * 2 + 1 }>::new();
        for slot in 0..SLOTS {
            let target = &s.slots[slot];
            let g = self.geom[slot];
            if g != D3D12_RESOURCE_STATE_COMMON {
                barriers.push(transition(&target.verts, g, D3D12_RESOURCE_STATE_COMMON));
                barriers.push(transition(&target.prims, g, D3D12_RESOURCE_STATE_COMMON));
                self.geom[slot] = D3D12_RESOURCE_STATE_COMMON;
            }
        }
        if self.args != D3D12_RESOURCE_STATE_COMMON {
            barriers.push(transition(&s.args, self.args, D3D12_RESOURCE_STATE_COMMON));
            self.args = D3D12_RESOURCE_STATE_COMMON;
        }
        self.used = false;
        if !barriers.is_empty() {
            // SAFETY: an open command list and process-lifetime scratch resources.
            unsafe { l.ResourceBarrier(barriers.as_slice()) };
        }
    }

    /// Whether any emulated mesh scratch buffer was transitioned in this list.
    pub(crate) fn any_used(&self) -> bool {
        self.used
    }
}

/// Maximum emulated meshlet groups allowed per command list (`0`: unlimited).
/// Defaults to `262_144` (`LARP_MESH_LIST_BUDGET_GROUPS`) so object-dense
/// lists stay comfortably inside Windows' 2-second TDR limit on Pascal GPUs.
pub(crate) fn list_budget_groups() -> u32 {
    static LIMIT: OnceLock<u32> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("LARP_MESH_LIST_BUDGET_GROUPS")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(DEFAULT_LIST_BUDGET_GROUPS)
    })
}

fn scratch_sizes() -> (u64, u64) {
    static SIZES: OnceLock<(u64, u64)> = OnceLock::new();
    *SIZES.get_or_init(|| {
        let parse = |var: &str, default: u64, min: u64, max: u64| {
            std::env::var(var)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(default)
                .clamp(min, max)
                << 20
        };
        (
            parse("LARP_MESH_VERTS_MB", DEFAULT_VERTS_MB, 8, 128),
            parse("LARP_MESH_PRIMS_MB", DEFAULT_PRIMS_MB, 2, 32),
        )
    })
}

/// Maximum number of meshlet threadgroups that fit in one scratch slot for a
/// mesh shader with the given vertex/primitive maxima and stride.
pub(crate) fn max_groups(max_vertices: u32, max_primitives: u32, vertex_dwords: u32) -> u32 {
    let (verts_bytes, prims_bytes) = scratch_sizes();
    let v_per_group = u64::from(max_vertices.max(1)) * u64::from(vertex_dwords.max(1)) * 4;
    let p_per_group = u64::from(max_primitives.max(1)) * 12;
    let by_v = verts_bytes / v_per_group;
    let by_p = prims_bytes / p_per_group;
    // Keep `groups * max_primitives * 3` within `u32::MAX`.
    let by_draw = u64::from(u32::MAX / 3) / u64::from(max_primitives.max(1));
    by_v.min(by_p).min(by_draw).min(65_535).max(1) as u32
}

/// Returns the shared mesh-emulation scratch ring for the host device.
pub(crate) fn scratch() -> Option<&'static Scratch> {
    static SCRATCH: OnceLock<Option<Scratch>> = OnceLock::new();
    SCRATCH
        .get_or_init(|| {
            let device = &host()?.device;
            match Scratch::new(device) {
                Ok(s) => {
                    let (vb, pb) = scratch_sizes();
                    tracing::info!(
                        slots = SLOTS,
                        verts_mb_per_slot = vb >> 20,
                        prims_mb_per_slot = pb >> 20,
                        total_mb = ((vb + pb) * SLOTS as u64) >> 20,
                        "mesh-shader software emulation scratch ring ready"
                    );
                    Some(s)
                }
                Err(e) => {
                    tracing::warn!(error = %e, "failed to create mesh-emulation scratch ring");
                    None
                }
            }
        })
        .as_ref()
}

fn default_uav_buffer(device: &ID3D12Device, bytes: u64) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: plain default-heap buffer allocation in initial state COMMON.
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut resource,
        )?;
    }
    resource.ok_or_else(windows::core::Error::empty)
}

fn build_args_root(device: &ID3D12Device) -> windows::core::Result<ID3D12RootSignature> {
    let view = |kind: D3D12_ROOT_PARAMETER_TYPE, register: u32| D3D12_ROOT_PARAMETER1 {
        ParameterType: kind,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: register,
                RegisterSpace: 0,
                Flags: if kind == D3D12_ROOT_PARAMETER_TYPE_UAV {
                    D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE
                } else {
                    D3D12_ROOT_DESCRIPTOR_FLAG_DATA_STATIC_WHILE_SET_AT_EXECUTE
                },
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let constants = D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Constants: D3D12_ROOT_CONSTANTS {
                ShaderRegister: 0,
                RegisterSpace: 0,
                Num32BitValues: 8,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let params = [
        constants,
        view(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
        view(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
        view(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
        view(D3D12_ROOT_PARAMETER_TYPE_UAV, 1),
    ];
    let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                NumParameters: params.len() as u32,
                pParameters: params.as_ptr(),
                NumStaticSamplers: 0,
                pStaticSamplers: std::ptr::null(),
                Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
            },
        },
    };
    let mut blob: Option<ID3DBlob> = None;
    let mut error: Option<ID3DBlob> = None;
    // SAFETY: `desc` points at live `params`; blobs are read before release.
    unsafe {
        if let Err(e) = D3D12SerializeVersionedRootSignature(&desc, &mut blob, Some(&mut error)) {
            if let Some(error) = error {
                let text = std::slice::from_raw_parts(
                    error.GetBufferPointer().cast::<u8>(),
                    error.GetBufferSize(),
                );
                tracing::warn!("mesh_emul args root signature: {}", String::from_utf8_lossy(text));
            }
            return Err(e);
        }
        let blob = blob.ok_or_else(windows::core::Error::empty)?;
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        device.CreateRootSignature(0, bytes)
    }
}

fn build_args_pso_from(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    source: &str,
    label: &str,
) -> windows::core::Result<ID3D12PipelineState> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: source and entry names live through the call.
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("mesh_emul_args"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        if let Some(errors) = errors {
            // SAFETY: blob's own bytes.
            let text = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            tracing::warn!("{label}: {}", String::from_utf8_lossy(text));
        }
        return Err(e);
    }
    let code = code.ok_or_else(windows::core::Error::empty)?;
    // SAFETY: bytecode blob and root signature live through PSO creation.
    unsafe {
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytes.as_ptr().cast(),
                BytecodeLength: bytes.len(),
            },
            ..Default::default()
        })
    }
}

fn build_args_pso(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
) -> windows::core::Result<ID3D12PipelineState> {
    build_args_pso_from(device, root, ARGS_HLSL, "mesh_emul args shader")
}

fn command_signature(
    device: &ID3D12Device,
    kind: D3D12_INDIRECT_ARGUMENT_TYPE,
    stride: u32,
) -> windows::core::Result<ID3D12CommandSignature> {
    let arg = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: kind,
        ..Default::default()
    };
    let desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: stride,
        NumArgumentDescs: 1,
        pArgumentDescs: &arg,
        NodeMask: 0,
    };
    let mut sig: Option<ID3D12CommandSignature> = None;
    // SAFETY: `desc` points at live `arg`.
    unsafe { device.CreateCommandSignature(&desc, None, &mut sig)? };
    sig.ok_or_else(windows::core::Error::empty)
}

impl Scratch {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        let (verts_bytes, prims_bytes) = scratch_sizes();
        let mut slots_vec = Vec::with_capacity(SLOTS);
        for i in 0..SLOTS {
            let verts = default_uav_buffer(device, verts_bytes)?;
            let prims = default_uav_buffer(device, prims_bytes)?;
            // SAFETY: live default-heap buffer resources.
            let (verts_gpu, prims_gpu) = unsafe {
                (
                    verts.GetGPUVirtualAddress(),
                    prims.GetGPUVirtualAddress(),
                )
            };
            crate::host::name(&verts, || format!("larp mesh_emul verts[{i}]"));
            crate::host::name(&prims, || format!("larp mesh_emul prims[{i}]"));
            slots_vec.push(Slot {
                verts,
                verts_gpu,
                prims,
                prims_gpu,
            });
        }
        let args = default_uav_buffer(device, ARGS_BYTES)?;
        // SAFETY: live default-heap buffer resource.
        let args_gpu = unsafe { args.GetGPUVirtualAddress() };
        crate::host::name(&args, || "larp mesh_emul args".to_owned());
        let slots: [Slot; SLOTS] = slots_vec
            .try_into()
            .unwrap_or_else(|_| unreachable!("exactly SLOTS elements pushed"));
        let args_root = build_args_root(device)?;
        let args_pso = build_args_pso(device, &args_root)?;
        let dispatch_sig =
            command_signature(device, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, 12)?;
        let draw_sig = command_signature(device, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, 16)?;
        Ok(Self {
            slots,
            args,
            args_gpu,
            args_root,
            args_pso,
            dispatch_sig,
            draw_sig,
        })
    }
}

fn uav_barrier() -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: std::mem::ManuallyDrop::new(None),
            }),
        },
    }
}

/// Validates alignment for an indirect mesh record before recording barriers.
pub(crate) fn valid_indirect_layout(
    stride: u32,
    src_offset: u64,
    count_offset: Option<u64>,
) -> bool {
    stride >= 12
        && stride.is_multiple_of(4)
        && src_offset.is_multiple_of(4)
        && count_offset.is_none_or(|off| off.is_multiple_of(4))
}

/// Translates `records` (`1..=MAX_RECORDS`) indirect mesh dispatch records into
/// paired `Dispatch` (offset `rec * 32`) and `DrawInstanced` (offset
/// `rec * 32 + 16`) indirect arguments inside [`Scratch::args`] in a single
/// 64-thread compute dispatch, charging against `budget_gpu` to keep every
/// command list inside Windows' 2-second TDR limit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn dispatch_indirect_args_batch(
    l: &ID3D12GraphicsCommandList,
    s: &Scratch,
    (src, base_offset): (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
    records: u32,
    stride: u32,
    max_groups: u32,
    max_primitives: u32,
    budget_gpu: Option<u64>,
) -> bool {
    if records == 0 || records > MAX_RECORDS {
        return false;
    }
    let Some(span) = u64::from(records - 1)
        .checked_mul(u64::from(stride))
        .and_then(|d| d.checked_add(12))
    else {
        return false;
    };
    // SAFETY: live D3D12 buffer resource.
    let src_base = unsafe { src.GetGPUVirtualAddress() };
    if !src_base.is_multiple_of(4) {
        return false;
    }
    let (src_gpu, src_off32) = match base_offset
        .checked_add(span)
        .filter(|&end| end <= u64::from(u32::MAX))
    {
        Some(_) => (src_base, base_offset as u32),
        None => {
            if span > u64::from(u32::MAX) {
                return false;
            }
            let Some(rebased) = src_base.checked_add(base_offset) else {
                return false;
            };
            (rebased, 0)
        }
    };
    let (count_gpu, has_count, count_off32) = match count {
        Some((buf, off)) => {
            // SAFETY: live D3D12 buffer resource.
            let base = unsafe { buf.GetGPUVirtualAddress() };
            if !base.is_multiple_of(4) {
                return false;
            }
            match off.checked_add(4).filter(|&end| end <= u64::from(u32::MAX)) {
                Some(_) => (base, 1u32, off as u32),
                None => {
                    let Some(rebased) = base.checked_add(off) else {
                        return false;
                    };
                    (rebased, 1u32, 0u32)
                }
            }
        }
        None => (src_gpu, 0u32, 0u32),
    };
    let limit = list_budget_groups();
    let (budget_addr, cost_per_group) = match (budget_gpu, limit) {
        (Some(addr), n) if n > 0 => (addr, (1u32 << 27).div_ceil(n).max(1)),
        _ => (s.args_gpu, 0u32),
    };
    let constants = [
        src_off32,
        stride,
        records,
        max_groups,
        max_primitives,
        has_count,
        count_off32,
        cost_per_group,
    ];
    // SAFETY: open command list, live compute PSO, valid aligned buffers.
    unsafe {
        l.SetComputeRootSignature(&s.args_root);
        l.SetPipelineState(&s.args_pso);
        l.SetComputeRoot32BitConstants(0, 8, constants.as_ptr().cast(), 0);
        l.SetComputeRootShaderResourceView(1, src_gpu);
        l.SetComputeRootShaderResourceView(2, count_gpu);
        l.SetComputeRootUnorderedAccessView(3, s.args_gpu);
        l.SetComputeRootUnorderedAccessView(4, budget_addr);
        l.Dispatch(1, 1, 1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_mesh_bounds() {
        for (v, p, stride) in [(64, 126, 71), (256, 256, 4), (3, 1, 4)] {
            let limit = max_groups(v, p, stride);
            let (vertices, primitives) = scratch_sizes();
            assert!((1..=65535).contains(&limit));
            assert!(u64::from(limit) * u64::from(v * stride) * 4 <= vertices);
            assert!(u64::from(limit) * u64::from(p) * 12 <= primitives);
        }
        assert!(valid_indirect_layout(12, 4, Some(8)));
        assert!(!valid_indirect_layout(8, 0, None));
        assert!(!valid_indirect_layout(12, 1, None));
        assert!(!valid_indirect_layout(16, 0, Some(3)));
    }

    #[test]
    #[ignore = "requires a D3D12 GPU"]
    fn legacy_mesh_d3d12_recording() {
        let host = host().expect("D3D12 host");
        let list = host.new_list().unwrap();
        let s = scratch().expect("create legacy mesh ring, compute PSO and indirect signatures");
        let mut indices = [0; SLOTS];
        for (expected, slot) in indices.iter_mut().enumerate() {
            *slot = list.mesh_emul_next_slot();
            assert_eq!(*slot, expected);
        }
        assert_eq!(list.mesh_emul_next_slot(), 0);
        list.mesh_emul_begin_geom_chunk(s, &indices);
        list.mesh_emul_cs_to_vs(s, &indices);
        list.mesh_emul_begin_args(s, false);
        assert!(dispatch_indirect_args_batch(&list.list, s, (&s.slots[0].verts, 0), None,
            MAX_RECORDS, 12, 64, 126, None));
        list.mesh_emul_args_ready(s);
        list.mesh_emul_begin_geom_chunk(s, &indices);
        list.close();
        list.release();
    }
}
