use crate::queue_gate::GatedQueue;
use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use std::num::NonZeroU64;

const SLOT_SIZE: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    World,
    Sky,
    Boxes,
    Entities,
    Gui,
    Hand,
    Cracks,
    Outline,
    Screen,
    Clouds,
    Tiles,
    Shadows,
    Particles,
    Cull,
    EntitiesV774,
    HandV774,
}

const SLOTS: usize = 16;

pub struct FrameUniforms {
    buffer: wgpu::Buffer,
    bytes: Vec<u8>,
    origin: IVec3,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ViewUniform {
    pub view_proj: [[f32; 4]; 4],
    pub origin: [f32; 4],
}

pub const VIEW_UNIFORM_SIZE: u64 = std::mem::size_of::<ViewUniform>() as u64;

impl ViewUniform {
    pub fn new(view_proj: &Mat4, origin: Vec3) -> Self {
        Self {
            view_proj: view_proj.to_cols_array_2d(),
            origin: origin.extend(0.0).to_array(),
        }
    }
}

impl FrameUniforms {
    pub fn new(device: &wgpu::Device) -> Self {
        let size = SLOT_SIZE * SLOTS;
        Self {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame uniforms"),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            bytes: vec![0; size],
            origin: IVec3::ZERO,
        }
    }

    /// Sets this frame's render origin: the integer block the camera is in.
    /// World passes see positions relative to it.
    pub fn set_origin(&mut self, origin: IVec3) {
        self.origin = origin;
    }

    pub fn origin(&self) -> Vec3 {
        self.origin.as_vec3()
    }

    pub fn render_origin(&self) -> IVec3 {
        self.origin
    }

    /// What a pass whose vertices are relative to `anchor` still subtracts in
    /// its shader. Integer maths, so a mesh built relative to this frame's
    /// render origin gets exactly zero and keeps full precision far from 0,0;
    /// a mesh of absolute positions (anchor zero) gets the render origin.
    pub fn offset(&self, anchor: IVec3) -> Vec3 {
        (self.origin - anchor).as_vec3()
    }

    pub fn set_view(&mut self, slot: Slot, view_proj: &Mat4, origin: Vec3) {
        self.set(
            slot,
            bytemuck::bytes_of(&ViewUniform::new(view_proj, origin)),
        );
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub fn binding(&self, slot: Slot, size: u64) -> wgpu::BindingResource<'_> {
        slot_binding(&self.buffer, slot, size)
    }

    pub fn set(&mut self, slot: Slot, data: &[u8]) {
        debug_assert!(data.len() <= SLOT_SIZE);
        let start = slot as usize * SLOT_SIZE;
        self.bytes[start..start + data.len()].copy_from_slice(data);
    }

    pub fn flush(&self, queue: &GatedQueue) {
        queue.write_buffer(&self.buffer, 0, &self.bytes);
    }
}

pub fn slot_binding(buffer: &wgpu::Buffer, slot: Slot, size: u64) -> wgpu::BindingResource<'_> {
    debug_assert!(size as usize <= SLOT_SIZE);
    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer,
        offset: (slot as usize * SLOT_SIZE) as u64,
        size: NonZeroU64::new(size),
    })
}
