//! Direct3D 12 compute shader acceleration for GF(2^16) slice accumulation.
//!
//! PAR2 recovery is a matrix multiply `R = M * D` over GF(2^16) (mod 0x1100B).
//! The compute shader avoids a 64 KB log/antilog table: each coefficient is
//! expanded into four 16-entry 4-bit split tables (128 bytes) that live in
//! shared memory, and each thread group tiles input words while accumulating
//! 16 output rows per thread in registers. Chunks are ping-ponged across two
//! GPU slots so CPU reads/uploads overlap with queue execution.

use super::WinResult;
use std::mem::ManuallyDrop;
use std::ptr;
use std::time::{Duration, Instant};

trait ResultCtx<T> {
    fn ctx(self, m: &str) -> WinResult<T>;
}
impl<T, E: std::fmt::Display> ResultCtx<T> for Result<T, E> {
    fn ctx(self, m: &str) -> WinResult<T> {
        self.map_err(|e| super::WinError::Api(format!("{m}: {e}")))
    }
}
use windows::core::{Interface, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, ID3DInclude};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

const SHADER_HLSL: &str = r#"
cbuffer Params : register(b0) {
    uint g_out_rows;
    uint g_slice_words;
    uint g_chunk_slices;
    uint g_first;
    uint g_grid_x;
    uint g_unused;
};
ByteAddressBuffer g_src : register(t0);
ByteAddressBuffer g_tbl : register(t1);
RWByteAddressBuffer g_out : register(u0);

#define BLOCK_ROWS 16
#define GROUP_THREADS 256

groupshared uint s_tbl[BLOCK_ROWS * 64u];

[numthreads(GROUP_THREADS, 1, 1)]
void main(uint3 gid : SV_GroupID, uint3 gtid : SV_GroupThreadID) {
    uint pairs = g_slice_words >> 1;
    uint row_base = gid.y * BLOCK_ROWS;
    if (row_base >= g_out_rows) {
        return;
    }
    uint rows_here = min(BLOCK_ROWS, g_out_rows - row_base);
    for (uint tile = gid.x; tile * GROUP_THREADS < pairs; tile += g_grid_x) {
        uint p = tile * GROUP_THREADS + gtid.x;
        bool active = p < pairs;
        uint acc[BLOCK_ROWS];
        [unroll]
        for (uint r = 0; r < BLOCK_ROWS; r++) {
            if (r < rows_here && active) {
                acc[r] = (g_first != 0u) ? 0u : g_out.Load((row_base + r) * pairs * 4u + p * 4u);
            } else {
                acc[r] = 0u;
            }
        }
        for (uint s = 0; s < g_chunk_slices; s++) {
            uint tbl_base = (s * g_out_rows + row_base) * 64u;
            uint tbl_count = rows_here * 64u;
            for (uint i = gtid.x; i < tbl_count; i += GROUP_THREADS) {
                s_tbl[i] = g_tbl.Load((tbl_base + i) * 4u);
            }
            GroupMemoryBarrierWithGroupSync();
            uint pair = 0u;
            if (active) {
                pair = g_src.Load((s * pairs + p) * 4u);
            }
            uint lo = pair & 0xFFFFu;
            uint hi = pair >> 16;
            uint lo0 = lo & 15u;
            uint lo1 = (lo >> 4) & 15u;
            uint lo2 = (lo >> 8) & 15u;
            uint lo3 = lo >> 12;
            uint hi0 = hi & 15u;
            uint hi1 = (hi >> 4) & 15u;
            uint hi2 = (hi >> 8) & 15u;
            uint hi3 = hi >> 12;
            [unroll]
            for (uint r = 0; r < BLOCK_ROWS; r++) {
                if (r < rows_here) {
                    uint tb = r * 64u;
                    uint mlo = s_tbl[tb + lo0] ^ s_tbl[tb + 16u + lo1] ^ s_tbl[tb + 32u + lo2] ^ s_tbl[tb + 48u + lo3];
                    uint mhi = s_tbl[tb + hi0] ^ s_tbl[tb + 16u + hi1] ^ s_tbl[tb + 32u + hi2] ^ s_tbl[tb + 48u + hi3];
                    acc[r] ^= mlo | (mhi << 16);
                }
            }
            GroupMemoryBarrierWithGroupSync();
        }
        [unroll]
        for (uint r = 0; r < BLOCK_ROWS; r++) {
            if (r < rows_here && active) {
                g_out.Store((row_base + r) * pairs * 4u + p * 4u, acc[r]);
            }
        }
    }
}
"#;

const SRC_CHUNK_BUDGET: usize = 16 * 1024 * 1024;
const FACTOR_CHUNK_BUDGET: usize = 16 * 1024 * 1024;
const FACTOR_TABLE_U32S: usize = 64;
const WAIT_TIMEOUT: Duration = Duration::from_secs(120);
const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(40);
const SLOT_COUNT: usize = 2;

/// Maximum source slices per GPU batch for the given output rows and slice size.
pub fn max_chunk_slices(out_rows: usize, slice_size: usize) -> usize {
    let by_src = (SRC_CHUNK_BUDGET / slice_size.max(4)).max(1);
    let by_factor = (FACTOR_CHUNK_BUDGET / (out_rows.max(1) * FACTOR_TABLE_U32S * 4)).max(1);
    by_src.min(by_factor).clamp(1, 65535)
}

fn align256(v: usize) -> usize {
    (v + 255) & !255
}

fn heap_properties(ty: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: ty,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: 0,
        VisibleNodeMask: 0,
    }
}

fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
    }
}

unsafe fn create_buffer(
    device: &ID3D12Device,
    size: usize,
    heap: D3D12_HEAP_TYPE,
    state: D3D12_RESOURCE_STATES,
    uav: bool,
) -> WinResult<ID3D12Resource> {
    let size = align256(size.max(4));
    let flags = if uav {
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
    } else {
        D3D12_RESOURCE_FLAG_NONE
    };
    let props = heap_properties(heap);
    let desc = buffer_desc(size as u64, flags);
    let mut res: Option<ID3D12Resource> = None;
    device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut res)?;
    res.ok_or_else(|| super::WinError::Api("D3D12 CreateCommittedResource returned null".into()))
}

unsafe fn write_staging(res: &ID3D12Resource, data: &[u8]) -> WinResult<()> {
    let mut ptr: *mut core::ffi::c_void = ptr::null_mut();
    res.Map(0, None, Some(&mut ptr))?;
    if !data.is_empty() {
        ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
    }
    res.Unmap(0, None);
    Ok(())
}

fn compile_shader(source: &str, entry: &str) -> WinResult<Vec<u8>> {
    let source = source.as_bytes();
    let entry = std::ffi::CString::new(entry).unwrap();
    let target = std::ffi::CString::new("cs_5_0").unwrap();
    let mut blob: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let flags = 0x8000u32 | 0x800u32;
    let result = unsafe {
        D3DCompile(
            source.as_ptr() as *const core::ffi::c_void,
            source.len(),
            PCSTR(ptr::null()),
            None,
            None::<&ID3DInclude>,
            PCSTR(entry.as_ptr() as *const u8),
            PCSTR(target.as_ptr() as *const u8),
            flags,
            0,
            &mut blob,
            Some(&mut errors),
        )
    };
    if let Err(e) = result {
        let detail = errors
            .map(|b| unsafe {
                let p = b.GetBufferPointer() as *const u8;
                let len = b.GetBufferSize();
                String::from_utf8_lossy(std::slice::from_raw_parts(p, len)).to_string()
            })
            .unwrap_or_default();
        return Err(super::WinError::Api(format!(
            "D3DCompile failed: {e}: {detail}"
        )));
    }
    let blob = blob.ok_or_else(|| super::WinError::Api("empty shader blob".into()))?;
    Ok(unsafe {
        let p = blob.GetBufferPointer() as *const u8;
        let len = blob.GetBufferSize();
        std::slice::from_raw_parts(p, len).to_vec()
    })
}

fn build_root_signature(device: &ID3D12Device) -> WinResult<ID3D12RootSignature> {
    let constants = D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Constants: D3D12_ROOT_CONSTANTS {
                ShaderRegister: 0,
                RegisterSpace: 0,
                Num32BitValues: 6,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let srv = |reg: u32| D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: reg,
                RegisterSpace: 0,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let uav = D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: 0,
                RegisterSpace: 0,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let params = [constants, srv(0), srv(1), uav];
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: params.len() as u32,
        pParameters: params.as_ptr(),
        NumStaticSamplers: 0,
        pStaticSamplers: ptr::null(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    let mut blob: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    unsafe {
        D3D12SerializeRootSignature(
            &desc,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            Some(&mut errors),
        )?;
    }
    let blob = blob.ok_or_else(|| super::WinError::Api("empty root signature blob".into()))?;
    let bytes = unsafe {
        let p = blob.GetBufferPointer() as *const u8;
        let len = blob.GetBufferSize();
        std::slice::from_raw_parts(p, len)
    };
    Ok(unsafe { device.CreateRootSignature(0, bytes)? })
}

fn build_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    bytecode: &[u8],
) -> WinResult<ID3D12PipelineState> {
    let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytecode.as_ptr() as *const core::ffi::c_void,
            BytecodeLength: bytecode.len(),
        },
        NodeMask: 0,
        Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
        ..Default::default()
    };
    Ok(unsafe { device.CreateComputePipelineState(&desc)? })
}

unsafe fn transition(
    list: &ID3D12GraphicsCommandList,
    res: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(res.clone())),
                Subresource: 0,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    list.ResourceBarrier(&[barrier]);
}

unsafe fn uav_barrier(list: &ID3D12GraphicsCommandList, res: &ID3D12Resource) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: ManuallyDrop::new(Some(res.clone())),
            }),
        },
    };
    list.ResourceBarrier(&[barrier]);
}

struct Slot {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    src_buf: ID3D12Resource,
    tbl_buf: ID3D12Resource,
    src_stage: ID3D12Resource,
    tbl_stage: ID3D12Resource,
    pending: Option<u64>,
}

/// Shared D3D12 device and compute pipeline.
pub struct Gf16Gpu {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    fence_value: u64,
    root_sig: ID3D12RootSignature,
    pso_main: ID3D12PipelineState,
}

impl Gf16Gpu {
    pub fn new() -> WinResult<Self> {
        let bytecode = compile_shader(SHADER_HLSL, "main")?;
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(
                None::<&windows::core::IUnknown>,
                windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0,
                &mut device,
            )?;
            let device = device
                .ok_or_else(|| super::WinError::Api("D3D12CreateDevice returned null".into()))?;
            let queue_desc = D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                Priority: 0,
                Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
                NodeMask: 0,
            };
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&queue_desc)?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let root_sig = build_root_signature(&device)?;
            let pso_main = build_pipeline(&device, &root_sig, &bytecode)?;
            Ok(Self {
                device,
                queue,
                fence,
                fence_value: 0,
                root_sig,
                pso_main,
            })
        }
    }

    fn wait_barrier(&self, target: u64, tick: &mut dyn FnMut()) -> WinResult<()> {
        let start = Instant::now();
        let mut last_tick = start;
        loop {
            if unsafe { self.fence.GetCompletedValue() } >= target {
                return Ok(());
            }
            if start.elapsed() > WAIT_TIMEOUT {
                return Err(super::WinError::Api("D3D12 fence wait timed out".into()));
            }
            let now = Instant::now();
            if now.duration_since(last_tick) >= HEARTBEAT_INTERVAL {
                last_tick = now;
                tick();
            }
            std::thread::sleep(Duration::from_micros(150));
        }
    }

    /// Begin an output surface of `out_rows` slices, each `slice_size` bytes.
    ///
    /// When `init` is `Some`, the output starts from those bytes; otherwise it
    /// starts from zero on the first [`Gf16Accumulator::submit`] call.
    pub fn begin(
        &mut self,
        out_rows: usize,
        slice_size: usize,
        init: Option<&[u8]>,
    ) -> WinResult<Gf16Accumulator<'_>> {
        if out_rows == 0 || slice_size < 4 || !slice_size.is_multiple_of(4) {
            return Err(super::WinError::Api(
                "invalid PAR2 GPU surface shape".into(),
            ));
        }
        let out_bytes = out_rows
            .checked_mul(slice_size)
            .ok_or_else(|| super::WinError::Api("PAR2 GPU surface too large".into()))?;
        if let Some(data) = init {
            if data.len() != out_bytes {
                return Err(super::WinError::Api("PAR2 GPU init size mismatch".into()));
            }
        }
        let max_chunk = max_chunk_slices(out_rows, slice_size);
        let src_bytes = max_chunk * slice_size;
        let tbl_bytes = max_chunk * out_rows * FACTOR_TABLE_U32S * 4;
        unsafe {
            let out_buf = create_buffer(
                &self.device,
                out_bytes,
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_STATE_COMMON,
                true,
            )?;
            let mut slots = Vec::with_capacity(SLOT_COUNT);
            for _ in 0..SLOT_COUNT {
                let allocator: ID3D12CommandAllocator = self
                    .device
                    .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList = self.device.CreateCommandList(
                    0,
                    D3D12_COMMAND_LIST_TYPE_DIRECT,
                    &allocator,
                    None::<&ID3D12PipelineState>,
                )?;
                list.Close()?;
                let src_buf = create_buffer(
                    &self.device,
                    src_bytes,
                    D3D12_HEAP_TYPE_DEFAULT,
                    D3D12_RESOURCE_STATE_COMMON,
                    false,
                )?;
                let tbl_buf = create_buffer(
                    &self.device,
                    tbl_bytes,
                    D3D12_HEAP_TYPE_DEFAULT,
                    D3D12_RESOURCE_STATE_COMMON,
                    false,
                )?;
                let src_stage = create_buffer(
                    &self.device,
                    src_bytes,
                    D3D12_HEAP_TYPE_UPLOAD,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    false,
                )?;
                let tbl_stage = create_buffer(
                    &self.device,
                    tbl_bytes,
                    D3D12_HEAP_TYPE_UPLOAD,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    false,
                )?;
                slots.push(Slot {
                    allocator,
                    list,
                    src_buf,
                    tbl_buf,
                    src_stage,
                    tbl_stage,
                    pending: None,
                });
            }

            let mut initialized = false;
            if let Some(init) = init {
                let stage = create_buffer(
                    &self.device,
                    out_bytes,
                    D3D12_HEAP_TYPE_UPLOAD,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    false,
                )?;
                write_staging(&stage, init)?;
                let slot = &mut slots[0];
                slot.allocator.Reset()?;
                slot.list
                    .Reset(&slot.allocator, None::<&ID3D12PipelineState>)?;
                transition(
                    &slot.list,
                    &out_buf,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                );
                slot.list
                    .CopyBufferRegion(&out_buf, 0, &stage, 0, out_bytes as u64);
                transition(
                    &slot.list,
                    &out_buf,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                );
                slot.list.Close()?;
                let list: ID3D12CommandList = slot.list.cast()?;
                self.queue.ExecuteCommandLists(&[Some(list)]);
                self.fence_value += 1;
                let target = self.fence_value;
                self.queue.Signal(&self.fence, target)?;
                let mut noop = || {};
                self.wait_barrier(target, &mut noop)?;
                initialized = true;
            }

            Ok(Gf16Accumulator {
                gpu: self,
                out_rows,
                slice_size,
                slice_words: slice_size / 2,
                pairs: slice_size / 4,
                max_chunk,
                out_buf,
                slots,
                next_slot: 0,
                initialized,
            })
        }
    }
}

/// GPU-resident accumulation surface for one PAR2 matrix operation.
pub struct Gf16Accumulator<'a> {
    gpu: &'a mut Gf16Gpu,
    out_rows: usize,
    slice_size: usize,
    slice_words: usize,
    pairs: usize,
    max_chunk: usize,
    out_buf: ID3D12Resource,
    slots: Vec<Slot>,
    next_slot: usize,
    initialized: bool,
}

impl<'a> Gf16Accumulator<'a> {
    pub fn max_chunk_slices(&self) -> usize {
        self.max_chunk
    }

    /// Queue one chunk without blocking on its completion (double-buffered).
    ///
    /// `src` holds `chunk_slices * slice_size` bytes; `factor_tables` has
    /// `chunk_slices * out_rows * 64` u32 entries laid out `[s][row][64]`
    /// (four 16-entry 4-bit split tables per coefficient). `tick` fires while
    /// waiting for a previously queued slot to free up.
    pub fn submit(
        &mut self,
        src: &[u8],
        chunk_slices: usize,
        factor_tables: &[u32],
        tick: &mut dyn FnMut(),
    ) -> WinResult<()> {
        if chunk_slices == 0 {
            return Ok(());
        }
        if chunk_slices > self.max_chunk {
            return Err(super::WinError::Api(
                "PAR2 GPU chunk exceeds capacity".into(),
            ));
        }
        let src_len = chunk_slices
            .checked_mul(self.slice_size)
            .ok_or_else(|| super::WinError::Api("PAR2 GPU chunk too large".into()))?;
        let tbl_u32_len = chunk_slices * self.out_rows * FACTOR_TABLE_U32S;
        if src.len() < src_len || factor_tables.len() < tbl_u32_len {
            return Err(super::WinError::Api(
                "PAR2 GPU chunk input too short".into(),
            ));
        }
        let first = !self.initialized;
        let slot_idx = self.next_slot;
        self.next_slot = (self.next_slot + 1) % self.slots.len();

        // Wait until this slot's previous submission is done before reusing it.
        if let Some(pending) = self.slots[slot_idx].pending.take() {
            self.gpu.wait_barrier(pending, tick)?;
        }

        let src_bytes: &[u8] = &src[..src_len];
        let tbl_bytes: Vec<u8> = factor_tables[..tbl_u32_len]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        self.initialized = true;
        unsafe {
            let slot = &mut self.slots[slot_idx];
            write_staging(&slot.src_stage, src_bytes)?;
            write_staging(&slot.tbl_stage, &tbl_bytes)?;
            slot.allocator.Reset()?;
            slot.list
                .Reset(&slot.allocator, None::<&ID3D12PipelineState>)?;

            transition(
                &slot.list,
                &slot.src_buf,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            transition(
                &slot.list,
                &slot.tbl_buf,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            if first {
                transition(
                    &slot.list,
                    &self.out_buf,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                );
            }
            slot.list
                .CopyBufferRegion(&slot.src_buf, 0, &slot.src_stage, 0, src_len as u64);
            slot.list.CopyBufferRegion(
                &slot.tbl_buf,
                0,
                &slot.tbl_stage,
                0,
                tbl_bytes.len() as u64,
            );
            transition(
                &slot.list,
                &slot.src_buf,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
            transition(
                &slot.list,
                &slot.tbl_buf,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
            uav_barrier(&slot.list, &self.out_buf);

            let groups_x = self.pairs.div_ceil(256).min(65535) as u32;
            let row_groups = self.out_rows.div_ceil(16) as u32;
            let consts: [u32; 6] = [
                self.out_rows as u32,
                self.slice_words as u32,
                chunk_slices as u32,
                first as u32,
                groups_x,
                0,
            ];
            slot.list.SetPipelineState(&self.gpu.pso_main);
            slot.list.SetComputeRootSignature(&self.gpu.root_sig);
            slot.list
                .SetComputeRoot32BitConstants(0, 6, consts.as_ptr() as *const _, 0);
            slot.list
                .SetComputeRootShaderResourceView(1, slot.src_buf.GetGPUVirtualAddress());
            slot.list
                .SetComputeRootShaderResourceView(2, slot.tbl_buf.GetGPUVirtualAddress());
            slot.list
                .SetComputeRootUnorderedAccessView(3, self.out_buf.GetGPUVirtualAddress());
            slot.list.Dispatch(groups_x, row_groups, 1);

            transition(
                &slot.list,
                &slot.src_buf,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            );
            transition(
                &slot.list,
                &slot.tbl_buf,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            );
            slot.list.Close()?;
            let list: ID3D12CommandList = slot.list.cast()?;
            self.gpu.queue.ExecuteCommandLists(&[Some(list)]);
            self.gpu.fence_value += 1;
            let target = self.gpu.fence_value;
            self.gpu.queue.Signal(&self.gpu.fence, target)?;
            slot.pending = Some(target);
        }
        Ok(())
    }

    /// Download the final `out_rows * slice_size` result bytes.
    pub fn finish(&mut self, tick: &mut dyn FnMut()) -> WinResult<Vec<u8>> {
        let out_bytes = self.out_rows * self.slice_size;
        if !self.initialized {
            return Ok(vec![0u8; out_bytes]);
        }
        let pending: Vec<u64> = self.slots.iter().filter_map(|s| s.pending).collect();
        if let Some(&max) = pending.iter().max() {
            self.gpu.wait_barrier(max, tick)?;
        }
        unsafe {
            let readback = create_buffer(
                &self.gpu.device,
                out_bytes,
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_STATE_COPY_DEST,
                false,
            )
            .ctx("readback create")?;
            let slot = &mut self.slots[self.next_slot];
            slot.pending = None;
            slot.allocator.Reset().ctx("finish allocator reset")?;
            slot.list
                .Reset(&slot.allocator, None::<&ID3D12PipelineState>)
                .ctx("finish list reset")?;
            transition(
                &slot.list,
                &self.out_buf,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            slot.list
                .CopyBufferRegion(&readback, 0, &self.out_buf, 0, out_bytes as u64);
            slot.list.Close().ctx("finish list close")?;
            let list: ID3D12CommandList = slot.list.cast().ctx("finish cast")?;
            self.gpu.queue.ExecuteCommandLists(&[Some(list)]);
            self.gpu.fence_value += 1;
            let target = self.gpu.fence_value;
            self.gpu
                .queue
                .Signal(&self.gpu.fence, target)
                .ctx("finish signal")?;
            self.gpu.wait_barrier(target, tick).ctx("finish wait")?;

            let mut ptr: *mut core::ffi::c_void = ptr::null_mut();
            let range = D3D12_RANGE {
                Begin: 0,
                End: out_bytes,
            };
            readback
                .Map(0, Some(&range), Some(&mut ptr))
                .ctx("readback map")?;
            let mut out = vec![0u8; out_bytes];
            ptr::copy_nonoverlapping(ptr as *const u8, out.as_mut_ptr(), out_bytes);
            let empty = D3D12_RANGE { Begin: 0, End: 0 };
            readback.Unmap(0, Some(&empty));
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ref_mul(mut a: u32, mut b: u32) -> u16 {
        let mut r = 0u32;
        while b != 0 {
            if b & 1 != 0 {
                r ^= a;
            }
            b >>= 1;
            a <<= 1;
            if a & 0x10000 != 0 {
                a ^= 0x1100B;
            }
        }
        r as u16
    }

    fn fill_table(factor: u16, out: &mut [u32; 64]) {
        for k in 0..4 {
            for n in 0..16 {
                let x = ((n << (4 * k)) & 0xFFFF) as u16;
                out[k * 16 + n] = ref_mul(x as u32, factor as u32) as u32;
            }
        }
    }

    #[test]
    fn gpu_accumulation_matches_reference() {
        let mut gpu = match Gf16Gpu::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
        };
        let out_rows = 18usize;
        let slice_size = 4096usize;
        let words = slice_size / 2;
        let slices: Vec<Vec<u8>> = (0..5)
            .map(|s| {
                (0..slice_size)
                    .map(|i| ((s * 131 + i * 17 + (i >> 3) * 29 + 7) & 0xFF) as u8)
                    .collect()
            })
            .collect();
        let factors: Vec<Vec<u16>> = (0..5)
            .map(|s| {
                (0..out_rows)
                    .map(|r| (((s + 2) * 37 + (r + 3) * 101 + s * r * 13 + 1) & 0xFFFF) as u16)
                    .collect()
            })
            .collect();

        let mut expected = vec![0u16; out_rows * words];
        for (s, slice) in slices.iter().enumerate() {
            for r in 0..out_rows {
                let f = factors[s][r];
                for w in 0..words {
                    let v = u16::from_le_bytes([slice[w * 2], slice[w * 2 + 1]]);
                    expected[r * words + w] ^= ref_mul(v as u32, f as u32);
                }
            }
        }

        let mut acc = gpu.begin(out_rows, slice_size, None).unwrap();
        let mut tbl = [0u32; 64];
        for (idx, count) in [(0usize, 2usize), (2, 2), (4, 1)] {
            let chunk_src: Vec<u8> = slices[idx..idx + count].concat();
            let mut tables = Vec::new();
            for row in factors.iter().skip(idx).take(count) {
                for &f in row.iter().take(out_rows) {
                    fill_table(f, &mut tbl);
                    tables.extend_from_slice(&tbl);
                }
            }
            let mut tick = || {};
            acc.submit(&chunk_src, count, &tables, &mut tick).unwrap();
        }
        let mut tick = || {};
        let out = acc.finish(&mut tick).unwrap();
        for r in 0..out_rows {
            for w in 0..words {
                let p = (r * words + w) * 2;
                let got = u16::from_le_bytes([out[p], out[p + 1]]);
                assert_eq!(got, expected[r * words + w], "row {r} word {w}");
            }
        }
    }

    #[test]
    fn gpu_init_is_preserved() {
        let mut gpu = match Gf16Gpu::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
        };
        let out_rows = 2usize;
        let slice_size = 1024usize;
        let init: Vec<u8> = (0..out_rows * slice_size)
            .map(|i| ((i * 7 + 3) & 0xFF) as u8)
            .collect();
        let mut acc = gpu.begin(out_rows, slice_size, Some(&init)).unwrap();
        let mut tick = || {};
        let out = acc.finish(&mut tick).unwrap();
        assert_eq!(out, init);
    }
}
