//! The HDR picture goes through NR in gamma-encoded, tone-mapped RGB.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{Interface, s};

use crate::barriers::{ACCESS_SHADER_RESOURCE, LAYOUT_UNORDERED_ACCESS, around, record_textures};

const FIRST: [u32; 6] = [0; 6];
const GROUP_SIZE: u32 = 8;
const SOURCE: &str = include_str!("color.hlsl");

pub(super) struct ColorPass {
    original: ID3D12Resource,
    pub(super) encoded: ID3D12Resource,
    result: ID3D12Resource,
    heap: ID3D12DescriptorHeap,
    step: u32,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded. The descriptor heap is immutable
// after creation, and each command list retains the pass until it settles.
unsafe impl Send for ColorPass {}
unsafe impl Sync for ColorPass {}

impl ColorPass {
    pub(super) fn matches(&self, original: &ID3D12Resource, result: &ID3D12Resource) -> bool {
        self.original.as_raw() == original.as_raw() && self.result.as_raw() == result.as_raw()
    }

    pub(super) fn new(
        device: &ID3D12Device,
        original: &ID3D12Resource,
        result: &ID3D12Resource,
        format: DXGI_FORMAT,
        previous: Option<&Self>,
    ) -> windows::core::Result<Self> {
        let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
            Format: format,
            ..Default::default()
        };
        // SAFETY: live objects and a correctly sized feature-support query.
        unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_FORMAT_SUPPORT,
                (&raw mut support).cast(),
                size_of_val(&support) as u32,
            )?;
        }
        if (support.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD.0) == 0 {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_NOTIMPL,
            ));
        }
        let encoded =
            if let Some(previous) = previous.filter(|p| p.result.as_raw() == result.as_raw()) {
                previous.encoded.clone()
            } else {
                let mut encoded = None;
                // SAFETY: valid texture and heap descriptions for the already verified format.
                unsafe {
                    let desc = D3D12_RESOURCE_DESC {
                        Format: format,
                        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                        ..result.GetDesc()
                    };
                    device.CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_DEFAULT,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        None,
                        &mut encoded,
                    )?;
                }
                encoded.ok_or_else(windows::core::Error::empty)?
            };
        let (root, pipeline) = if let Some(previous) = previous {
            (previous.root.clone(), previous.pipeline.clone())
        } else {
            Self::make_pipeline(device)?
        };
        // SAFETY: the descriptors refer to live resources retained by the pass.
        unsafe {
            let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            let heap: ID3D12DescriptorHeap =
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: 4,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })?;
            let step = device.GetDescriptorHandleIncrementSize(kind);
            let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            let cpu = |slot: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: start + (slot * step) as usize,
            };
            let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MipLevels: 1,
                        ..Default::default()
                    },
                },
            };
            let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV::default(),
                },
            };
            device.CreateShaderResourceView(original, Some(&read), cpu(0));
            device.CreateUnorderedAccessView(
                &encoded,
                None::<&ID3D12Resource>,
                Some(&write),
                cpu(1),
            );
            device.CreateShaderResourceView(result, Some(&read), cpu(2));
            device.CreateUnorderedAccessView(
                original,
                None::<&ID3D12Resource>,
                Some(&write),
                cpu(3),
            );
            Ok(Self {
                original: original.clone(),
                encoded,
                result: result.clone(),
                heap,
                step,
                root,
                pipeline,
            })
        }
    }

    fn make_pipeline(
        device: &ID3D12Device,
    ) -> windows::core::Result<(ID3D12RootSignature, ID3D12PipelineState)> {
        let ranges = [
            D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
        ]
        .map(|kind| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 1,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
            ..Default::default()
        });
        let params = [
            crate::host::root_param_constants(0, 4),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 2,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let code = crate::host::compile(SOURCE, s!("main"), s!("cs_5_1"))?;
        // SAFETY: all description data and shader bytecode remain live throughout creation.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(
                &D3D12_ROOT_SIGNATURE_DESC {
                    NumParameters: 2,
                    pParameters: params.as_ptr(),
                    ..Default::default()
                },
                D3D_ROOT_SIGNATURE_VERSION_1,
                &mut blob,
                None,
            )?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let pipeline =
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })?;
            Ok((root, pipeline))
        }
    }

    pub(super) fn dispatch(
        &self,
        list: &ID3D12GraphicsCommandList,
        size: [u32; 2],
        exposure: f32,
        resolve: bool,
    ) {
        let input = if resolve {
            &self.result
        } else {
            &self.original
        };
        let [read, restore] = around(
            input,
            FIRST,
            LAYOUT_UNORDERED_ACCESS,
            ACCESS_SHADER_RESOURCE,
        );
        record_textures(list, &[read]);
        let constants = [size[0], size[1], exposure.to_bits(), u32::from(resolve)];
        // SAFETY: the list owns a share of this pass, including the immutable descriptor heap.
        unsafe {
            let start = self.heap.GetGPUDescriptorHandleForHeapStart().ptr;
            let slot = if resolve { 2 } else { 0 };
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRoot32BitConstants(0, 4, constants.as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(
                1,
                D3D12_GPU_DESCRIPTOR_HANDLE {
                    ptr: start + u64::from(slot * self.step),
                },
            );
            list.Dispatch(
                size[0].div_ceil(GROUP_SIZE),
                size[1].div_ceil(GROUP_SIZE),
                1,
            );
        }
        record_textures(list, &[restore]);
        if resolve {
            // Order the resolve's UAV write before later title work.
            let [sync, restore] = around(
                &self.original,
                FIRST,
                LAYOUT_UNORDERED_ACCESS,
                ACCESS_SHADER_RESOURCE,
            );
            record_textures(list, &[sync]);
            record_textures(list, &[restore]);
        }
    }
}
