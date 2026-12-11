use crate::queue_gate::GatedQueue;

pub(crate) struct MotionBlur {
    pub scene: Option<wgpu::TextureView>,
    size: (u32, u32),
    history: [wgpu::TextureView; 2],
    inputs: [wgpu::BindGroup; 2],
    keep: wgpu::Buffer,
    pipeline: wgpu::RenderPipeline,
    latest: usize,
    primed: bool,
}

pub(crate) fn effective_weight(primed: bool, weight: f32) -> f32 {
    if primed && weight.is_finite() {
        weight.clamp(0.0, 0.95)
    } else {
        0.0
    }
}

impl MotionBlur {
    /// `source` is a smaller render-scale image to read directly (the linear sampler does the
    /// upscale), so the frame needs no separate upscale pass and no full-size scene texture.
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        source: Option<&wgpu::TextureView>,
    ) -> Self {
        let texture = |label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let scene = source.is_none().then(|| texture("motion blur scene"));
        let Some(input_scene) = source.or(scene.as_ref()) else {
            unreachable!("motion blur has either a source or its own scene");
        };
        let history = [
            texture("motion blur history"),
            texture("motion blur history"),
        ];
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let keep = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion blur weight"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion blur"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let input = |previous: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("motion blur input"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(input_scene),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(previous),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: keep.as_entire_binding(),
                    },
                ],
            })
        };
        let inputs = [input(&history[0]), input(&history[1])];
        let shader = device.create_shader_module(wgpu::include_wgsl!("motion_blur.wgsl"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion blur"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion blur"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("blend"),
                compilation_options: Default::default(),
                targets: &[Some(format.into()), Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            scene,
            size,
            history,
            inputs,
            keep,
            pipeline,
            latest: 0,
            primed: false,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn reads_source(&self) -> bool {
        self.scene.is_none()
    }

    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &GatedQueue,
        output: &wgpu::TextureView,
        weight: f32,
    ) {
        let keep = effective_weight(self.primed, weight);
        queue.write_buffer(&self.keep, 0, bytemuck::cast_slice(&[keep, 0.0, 0.0, 0.0]));
        let next = 1 - self.latest;
        let target = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("motion blur"),
            color_attachments: &[target(output), target(&self.history[next])],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.inputs[self.latest], &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.latest = next;
        self.primed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_frame_and_bad_weights_show_the_plain_scene() {
        assert_eq!(effective_weight(false, 0.7), 0.0);
        assert_eq!(effective_weight(true, f32::NAN), 0.0);
        assert_eq!(effective_weight(true, 0.5), 0.5);
        assert_eq!(effective_weight(true, 3.0), 0.95);
        assert_eq!(effective_weight(true, -1.0), 0.0);
    }

    #[test]
    fn the_shader_blends_two_outputs() {
        let wgsl = include_str!("motion_blur.wgsl");
        assert!(wgsl.contains("mix(now, before, keep.x)"));
        assert!(wgsl.contains("@location(1) stored"));
    }
}
