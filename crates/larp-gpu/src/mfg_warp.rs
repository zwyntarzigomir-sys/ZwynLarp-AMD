//! ZwynMFG: D3D12 bidirectional depth-dilated motion-compensated sub-frame synthesizer.
//!
//! Anchors onto AMD FSR 3.1.6's optical-flow midpoint frame `M` (`t = 0.5`) and synthesizes
//! arbitrary intermediate sub-frames (`3x`, `4x`, `6x`, `8x`) across the half-intervals
//! `[Prev (0.0) -> M (0.5)]` and `[M (0.5) -> Curr (1.0)]` using the title's per-pixel
//! motion vectors, inverted depth buffer, and HUD-less masking.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SOURCE: &str = r#"
Texture2D<float4> TexA        : register(t0);
Texture2D<float4> TexB        : register(t1);
Texture2D<float2> MotionVecs  : register(t2);
Texture2D<float>  DepthTex    : register(t3);
Texture2D<float4> CurrUI      : register(t4);
Texture2D<float4> CurrHudless : register(t5);
RWTexture2D<float4> OutTex    : register(u0);
SamplerState LinearClamp      : register(s0);

cbuffer Params : register(b0) {
    uint2  out_size;
    float2 inv_out_size;
    float2 mv_uv_scale;
    float2 depth_uv_scale;
    float2 mv_to_uv;
    float2 depth_texel;
    float  u_interp;
    uint   flags;
};

float luma(float3 c) {
    return dot(c, float3(0.299, 0.587, 0.114));
}

float hud_mask_at(float2 uv) {
    float3 ui = CurrUI.SampleLevel(LinearClamp, uv, 0).rgb;
    float3 hl = CurrHudless.SampleLevel(LinearClamp, uv, 0).rgb;
    float diff = max(abs(ui.r - hl.r), max(abs(ui.g - hl.g), abs(ui.b - hl.b)));
    return saturate((diff - 0.018) * 18.0);
}

[numthreads(8, 8, 1)]
void main(uint3 dtid : SV_DispatchThreadID) {
    if (dtid.x >= out_size.x || dtid.y >= out_size.y) {
        return;
    }

    float2 uv = (float2(dtid.xy) + 0.5) * inv_out_size;
    bool depth_inv = (flags & 1u) != 0u;
    bool has_hudless = (flags & 2u) != 0u;
    bool second_half = (flags & 4u) != 0u;

    // 1. 5-tap closest-depth dilation so foreground silhouettes carry crisp motion vectors.
    float2 d_uv = uv * depth_uv_scale;
    float best_d = DepthTex.SampleLevel(LinearClamp, d_uv, 0);
    float2 best_off = float2(0.0, 0.0);

    const float2 offsets[4] = {
        float2(-2.0,  0.0),
        float2( 2.0,  0.0),
        float2( 0.0, -2.0),
        float2( 0.0,  2.0)
    };
    [unroll]
    for (uint i = 0u; i < 4u; ++i) {
        float2 off = offsets[i] * depth_texel;
        float2 sample_duv = clamp(d_uv + off * depth_uv_scale, float2(0.0, 0.0), depth_uv_scale);
        float d = DepthTex.SampleLevel(LinearClamp, sample_duv, 0);
        bool closer = depth_inv ? (d > best_d) : (d < best_d);
        if (closer) {
            best_d = d;
            best_off = off;
        }
    }

    // 2. Sample motion vector (points from Curr t=1 -> Prev t=0 in UV space).
    float2 mv_uv = clamp((uv + best_off) * mv_uv_scale, float2(0.0, 0.0), mv_uv_scale);
    float2 raw_mv = MotionVecs.SampleLevel(LinearClamp, mv_uv, 0);
    float2 full_mv = raw_mv * mv_to_uv;
    if (any(isnan(full_mv)) || any(isinf(full_mv))) {
        full_mv = float2(0.0, 0.0);
    }

    // Half-frame motion vector across [0.0 -> 0.5] or [0.5 -> 1.0].
    float2 half_mv = full_mv * 0.5;
    float mv_len = length(half_mv);

    // Guard extreme camera cuts (> 20% screen jump in half a frame): snap cleanly toward later frame.
    if (mv_len > 0.20) {
        float4 cut_col = TexB.SampleLevel(LinearClamp, uv, 0);
        if (has_hudless) {
            float hm = hud_mask_at(uv);
            float4 ui_now = CurrUI.SampleLevel(LinearClamp, uv, 0);
            cut_col = lerp(cut_col, ui_now, hm);
        }
        OutTex[dtid.xy] = cut_col;
        return;
    }

    float2 uv_a = uv + u_interp * half_mv;
    float2 uv_b = uv - (1.0 - u_interp) * half_mv;

    bool valid_a = all(uv_a >= 0.0) && all(uv_a <= 1.0);
    bool valid_b = all(uv_b >= 0.0) && all(uv_b <= 1.0);

    float4 col_a = TexA.SampleLevel(LinearClamp, saturate(uv_a), 0);
    float4 col_b = TexB.SampleLevel(LinearClamp, saturate(uv_b), 0);

    // If FSR's t=0.5 anchor had 1-plane HUD stamped into it, replace warped HUD pixels with clean scene.
    if (has_hudless) {
        if (second_half) {
            // TexA is fsr_mid (has HUD at uv_a), TexB is CurrHudless (clean).
            float hm_a = hud_mask_at(saturate(uv_a));
            if (hm_a > 0.15) {
                col_a = col_b;
            }
        } else {
            // TexA is PrevHudless (clean), TexB is fsr_mid (has HUD at uv_b).
            float hm_b = hud_mask_at(saturate(uv_b));
            if (hm_b > 0.15) {
                col_b = col_a;
            }
        }
    }

    // 3. Depth-aware disocclusion weighting at warped coordinates.
    float d_a = DepthTex.SampleLevel(LinearClamp, saturate(uv_a) * depth_uv_scale, 0);
    float d_b = DepthTex.SampleLevel(LinearClamp, saturate(uv_b) * depth_uv_scale, 0);

    float w = u_interp;
    if (!valid_a && valid_b) {
        w = 1.0;
    } else if (valid_a && !valid_b) {
        w = 0.0;
    } else if (mv_len > 0.0015) {
        // When colors disagree strongly across a silhouette edge, bias toward the foreground depth sample.
        float diff = abs(luma(col_a.rgb) - luma(col_b.rgb));
        float edge = saturate((diff - 0.08) * 4.0);
        if (edge > 0.01) {
            float depth_bias = depth_inv ? saturate((d_b - d_a) * 250.0 + 0.5) : saturate((d_a - d_b) * 250.0 + 0.5);
            w = lerp(w, depth_bias, edge * 0.55);
        }
    }

    float4 result = lerp(col_a, col_b, w);

    // 4. Re-stamp crisp un-warped HUD in 1-plane mode (2-plane mode blends `pictures.over` later).
    if (has_hudless) {
        float hm_here = hud_mask_at(uv);
        if (hm_here > 0.001) {
            float4 ui_here = CurrUI.SampleLevel(LinearClamp, uv, 0);
            result = lerp(result, ui_here, hm_here);
        }
    }

    OutTex[dtid.xy] = result;
}
"#;

/// Ring of descriptor tables (7 descriptors per dispatch: 6 SRVs + 1 UAV).
const TABLES: u32 = 256;
const TABLE_STRIDE: u32 = 7;

struct WarpPass {
    heap: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for WarpPass {}
unsafe impl Sync for WarpPass {}

fn pass(device: &ID3D12Device) -> Option<&'static WarpPass> {
    static PASS: OnceLock<Option<WarpPass>> = OnceLock::new();
    PASS.get_or_init(|| match WarpPass::new(device) {
        Ok(p) => {
            tracing::info!("ZwynMFG: D3D12 multi-frame warp compute pipeline ready (up to 8x)");
            Some(p)
        }
        Err(e) => {
            tracing::warn!(error = %e, "ZwynMFG: failed to build multi-frame warp pipeline");
            None
        }
    })
    .as_ref()
}

impl WarpPass {
    fn new(device: &ID3D12Device) -> windows::core::Result<WarpPass> {
        use windows::core::s;

        let ranges = [
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                NumDescriptors: 6,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 0,
            },
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
                NumDescriptors: 1,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 6,
            },
        ];
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 14,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let root_desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let cs = crate::host::compile(SOURCE, s!("main"), s!("cs_5_1"))?;
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let pso_desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: cs.as_ptr().cast(),
                    BytecodeLength: cs.len(),
                },
                NodeMask: 0,
                CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
                Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
            };
            let pso: ID3D12PipelineState = device.CreateComputePipelineState(&pso_desc)?;
            let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            let heap: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: TABLES * TABLE_STRIDE,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(WarpPass {
                cpu: heap.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: heap.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                heap,
                next: AtomicU32::new(0),
                root,
                pso,
            })
        }
    }
}

fn srv_format_depth(fmt: DXGI_FORMAT) -> DXGI_FORMAT {
    match fmt {
        DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS => DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_D32_FLOAT_S8X24_UINT | DXGI_FORMAT_R32G8X24_TYPELESS => DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        DXGI_FORMAT_D24_UNORM_S8_UINT | DXGI_FORMAT_R24G8_TYPELESS => DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_TYPELESS => DXGI_FORMAT_R16_UNORM,
        other => other,
    }
}

fn srv_format_mv(fmt: DXGI_FORMAT) -> DXGI_FORMAT {
    match fmt {
        DXGI_FORMAT_R16G16_TYPELESS => DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R32G32_TYPELESS => DXGI_FORMAT_R32G32_FLOAT,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        other => other,
    }
}

pub(crate) struct WarpArgs<'a> {
    pub tex_a: &'a ID3D12Resource,
    pub tex_b: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    pub depth: &'a ID3D12Resource,
    pub curr_ui: &'a ID3D12Resource,
    pub curr_hudless: Option<&'a ID3D12Resource>,
    pub output: &'a ID3D12Resource,
    pub out_size: [u32; 2],
    pub out_format: DXGI_FORMAT,
    pub render_size: [u32; 2],
    pub vectors_size: [u32; 2],
    pub vectors_scale: [f32; 2],
    pub vectors_at_output: bool,
    pub depth_inverted: bool,
    pub u_interp: f32,
    pub second_half: bool,
}

pub(crate) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    args: &WarpArgs,
) -> bool {
    let Some(pass) = pass(&host.device) else {
        return false;
    };
    if args.out_size[0] == 0 || args.out_size[1] == 0 {
        return false;
    }

    let mv_desc = unsafe { args.vectors.GetDesc() };
    let depth_desc = unsafe { args.depth.GetDesc() };
    let mv_tex_w = (mv_desc.Width as f32).max(1.0);
    let mv_tex_h = (mv_desc.Height as f32).max(1.0);
    let depth_tex_w = (depth_desc.Width as f32).max(1.0);
    let depth_tex_h = (depth_desc.Height as f32).max(1.0);

    let mv_uv_scale = [
        (args.vectors_size[0] as f32 / mv_tex_w).clamp(0.0, 1.0),
        (args.vectors_size[1] as f32 / mv_tex_h).clamp(0.0, 1.0),
    ];
    let depth_uv_scale = [
        (args.render_size[0] as f32 / depth_tex_w).clamp(0.0, 1.0),
        (args.render_size[1] as f32 / depth_tex_h).clamp(0.0, 1.0),
    ];

    let domain_w = (if args.vectors_at_output { args.out_size[0] } else { args.render_size[0] }).max(1) as f32;
    let domain_h = (if args.vectors_at_output { args.out_size[1] } else { args.render_size[1] }).max(1) as f32;
    let sx = if args.vectors_scale[0] == 0.0 { 1.0 } else { args.vectors_scale[0] };
    let sy = if args.vectors_scale[1] == 0.0 { 1.0 } else { args.vectors_scale[1] };
    let mv_to_uv = [sx / domain_w, sy / domain_h];
    let depth_texel = [
        1.0 / (args.render_size[0].max(1) as f32),
        1.0 / (args.render_size[1].max(1) as f32),
    ];

    let mut flags = 0u32;
    if args.depth_inverted {
        flags |= 1;
    }
    if args.curr_hudless.is_some() {
        flags |= 2;
    }
    if args.second_half {
        flags |= 4;
    }

    let table_idx = pass.next.fetch_add(1, Ordering::Relaxed) % TABLES;
    let base_slot = table_idx * TABLE_STRIDE;
    let cpu_at = |offset: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
        ptr: pass.cpu + ((base_slot + offset) * pass.step) as usize,
    };
    let gpu_base = D3D12_GPU_DESCRIPTOR_HANDLE {
        ptr: pass.gpu + u64::from(base_slot * pass.step),
    };

    let make_srv = |fmt: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: fmt,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                ..Default::default()
            },
        },
    };
    let uav_desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: args.out_format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_UAV {
                MipSlice: 0,
                PlaneSlice: 0,
            },
        },
    };

    let hudless_res = args.curr_hudless.unwrap_or(args.curr_ui);

    unsafe {
        let color_srv = make_srv(args.out_format);
        let mv_srv = make_srv(srv_format_mv(mv_desc.Format));
        let depth_srv = make_srv(srv_format_depth(depth_desc.Format));

        host.device.CreateShaderResourceView(args.tex_a, Some(&color_srv), cpu_at(0));
        host.device.CreateShaderResourceView(args.tex_b, Some(&color_srv), cpu_at(1));
        host.device.CreateShaderResourceView(args.vectors, Some(&mv_srv), cpu_at(2));
        host.device.CreateShaderResourceView(args.depth, Some(&depth_srv), cpu_at(3));
        host.device.CreateShaderResourceView(args.curr_ui, Some(&color_srv), cpu_at(4));
        host.device.CreateShaderResourceView(hudless_res, Some(&color_srv), cpu_at(5));
        host.device.CreateUnorderedAccessView(args.output, None, Some(&uav_desc), cpu_at(6));

        list.SetDescriptorHeaps(&[Some(pass.heap.clone())]);
        list.SetComputeRootSignature(&pass.root);
        list.SetPipelineState(&pass.pso);
        list.SetComputeRootDescriptorTable(0, gpu_base);

        let constants: [u32; 14] = [
            args.out_size[0],
            args.out_size[1],
            (1.0f32 / args.out_size[0] as f32).to_bits(),
            (1.0f32 / args.out_size[1] as f32).to_bits(),
            mv_uv_scale[0].to_bits(),
            mv_uv_scale[1].to_bits(),
            depth_uv_scale[0].to_bits(),
            depth_uv_scale[1].to_bits(),
            mv_to_uv[0].to_bits(),
            mv_to_uv[1].to_bits(),
            depth_texel[0].to_bits(),
            depth_texel[1].to_bits(),
            args.u_interp.to_bits(),
            flags,
        ];
        list.SetComputeRoot32BitConstants(1, constants.len() as u32, constants.as_ptr().cast(), 0);
        list.Dispatch(args.out_size[0].div_ceil(8), args.out_size[1].div_ceil(8), 1);
    }
    true
}
