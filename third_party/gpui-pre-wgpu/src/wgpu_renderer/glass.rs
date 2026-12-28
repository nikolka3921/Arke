//! Arke: draws panes of glass (`gpui::Glass`), each in up to four passes: the part of the frame it
//! shows is copied, shrunk, blurred across and down, and drawn back over the frame
//! (`shaders_glass.wgsl`).

use super::*;
use gpui::{Glass, GlassParams, GlassPlan, scratch_size};

const GLASS_SHADERS: &str = include_str!("../shaders_glass.wgsl");
const PARAMS_SIZE: u64 = std::mem::size_of::<GlassParams>() as u64;

#[derive(Clone)]
pub(super) struct GlassPipelines {
    layout: wgpu::BindGroupLayout,
    downsample: wgpu::RenderPipeline,
    blur_x: wgpu::RenderPipeline,
    blur_y: wgpu::RenderPipeline,
    pane: wgpu::RenderPipeline,
    /// The pane without a copy of the frame, for surfaces that can't be copied.
    plain: wgpu::RenderPipeline,
}

impl GlassPipelines {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let texture = |binding| wgpu::BindGroupLayoutEntry {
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
            label: Some("glass_layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: NonZeroU64::new(PARAMS_SIZE),
                    },
                    count: None,
                },
                texture(1),
                texture(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glass_pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpui_glass_shaders"),
            source: wgpu::ShaderSource::Wgsl(GLASS_SHADERS.into()),
        });
        let pipeline = |vertex: &str, fragment: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        // Every pass that has the frame's copy writes the color it means to leave.
        Self {
            downsample: pipeline("vs_glass_blur", "fs_glass_downsample", None),
            blur_x: pipeline("vs_glass_blur", "fs_glass_blur_x", None),
            blur_y: pipeline("vs_glass_blur", "fs_glass_blur_y", None),
            pane: pipeline("vs_glass", "fs_glass", None),
            plain: pipeline(
                "vs_glass",
                "fs_glass_plain",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            layout,
        }
    }
}

/// What the panes of a frame are drawn with. There only while frames have glass.
pub(super) struct GlassTextures {
    copy: wgpu::Texture,
    copy_view: wgpu::TextureView,
    scratch: [wgpu::TextureView; 2],
    sampler: wgpu::Sampler,
    /// Whether the frame can be copied.
    copies: bool,
    params: wgpu::Buffer,
    params_stride: u64,
    bind_groups: Option<GlassBindGroups>,
    /// How each of the scene's panes is drawn (`None`: it doesn't show).
    plans: Vec<Option<GlassPlan>>,
}

struct GlassBindGroups {
    from_copy: wgpu::BindGroup,
    from_scratch: [wgpu::BindGroup; 2],
    pane: wgpu::BindGroup,
}

impl GlassTextures {
    pub(super) fn new(
        device: &wgpu::Device,
        pipelines: &GlassPipelines,
        frame: &wgpu::Texture,
    ) -> Self {
        let frame_size = frame_size(frame);
        let texture = |label, size: Size<u32>, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.width,
                    height: size.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: frame.format(),
                usage: wgpu::TextureUsages::TEXTURE_BINDING | usage,
                view_formats: &[],
            })
        };
        let copy = texture("glass_copy", frame_size, wgpu::TextureUsages::COPY_DST);
        let scratch = ["glass_scratch_a", "glass_scratch_b"].map(|label| {
            texture(
                label,
                scratch_size(frame_size),
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            )
            .create_view(&wgpu::TextureViewDescriptor::default())
        });
        let params_stride = PARAMS_SIZE.next_multiple_of(u64::from(
            device.limits().min_uniform_buffer_offset_alignment,
        ));
        let mut textures = Self {
            copy_view: copy.create_view(&wgpu::TextureViewDescriptor::default()),
            copy,
            scratch,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("glass_sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            copies: frame.usage().contains(wgpu::TextureUsages::COPY_SRC),
            params: params_buffer(device, params_stride),
            params_stride,
            bind_groups: None,
            plans: Vec::new(),
        };
        textures.bind(device, pipelines);
        textures
    }

    /// Whether these were made for frames like `frame`.
    pub(super) fn fits(&self, frame: &wgpu::Texture) -> bool {
        self.copy.size() == frame.size()
            && self.copy.format() == frame.format()
            && self.copies == frame.usage().contains(wgpu::TextureUsages::COPY_SRC)
    }

    fn bind(&mut self, device: &wgpu::Device, pipelines: &GlassPipelines) {
        let bind_group = |source: &wgpu::TextureView, blurred: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glass_bind_group"),
                layout: &pipelines.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.params,
                            offset: 0,
                            size: NonZeroU64::new(PARAMS_SIZE),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(blurred),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        };
        let [first, second] = &self.scratch;
        // A pass can't read the texture it draws to, so what it doesn't use is its source again.
        let bind_groups = GlassBindGroups {
            from_copy: bind_group(&self.copy_view, &self.copy_view),
            from_scratch: [bind_group(first, first), bind_group(second, second)],
            pane: bind_group(&self.copy_view, first),
        };
        self.bind_groups = Some(bind_groups);
    }

    /// Works out how to draw the frame's panes and uploads what their passes read.
    pub(super) fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipelines: &GlassPipelines,
        glasses: &[Glass],
    ) {
        let frame_size = frame_size(&self.copy);
        self.plans.clear();
        self.plans.extend(
            glasses
                .iter()
                .map(|glass| GlassPlan::new(glass, frame_size)),
        );

        let needed = self.params_stride * glasses.len() as u64;
        if self.params.size() < needed {
            self.params = params_buffer(device, needed.next_power_of_two());
            self.bind(device, pipelines);
        }
        let mut data = vec![0; needed as usize];
        for (at, plan) in self.plans.iter().enumerate() {
            if let Some(plan) = plan {
                let start = at * self.params_stride as usize;
                // SAFETY: `GlassParams` is `repr(C)` and holds nothing but `f32`s, with no
                // padding, so all of its bytes are initialized.
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        std::ptr::from_ref(&plan.params).cast::<u8>(),
                        PARAMS_SIZE as usize,
                    )
                };
                data[start..start + bytes.len()].copy_from_slice(bytes);
            }
        }
        queue.write_buffer(&self.params, 0, &data);
    }

    /// Draws pane `index` of the scene over `frame`.
    pub(super) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &GlassPipelines,
        frame: &wgpu::Texture,
        frame_view: &wgpu::TextureView,
        index: usize,
    ) {
        let (Some(Some(plan)), Some(bind_groups)) = (self.plans.get(index), &self.bind_groups)
        else {
            return;
        };
        let offset = (index as u64 * self.params_stride) as u32;
        if !self.copies {
            draw_pass(
                encoder,
                &pipelines.plain,
                &bind_groups.pane,
                offset,
                frame_view,
            );
            return;
        }

        let origin = wgpu::Origin3d {
            x: plan.copy.left,
            y: plan.copy.top,
            z: 0,
        };
        let place = |texture| wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin,
            aspect: wgpu::TextureAspect::All,
        };
        encoder.copy_texture_to_texture(
            place(frame),
            place(&self.copy),
            wgpu::Extent3d {
                width: plan.copy.right - plan.copy.left,
                height: plan.copy.bottom - plan.copy.top,
                depth_or_array_layers: 1,
            },
        );
        let mut pass = |pipeline, bind_group, target| {
            draw_pass(encoder, pipeline, bind_group, offset, target);
        };
        if plan.blurred {
            let [first, second] = &self.scratch;
            let [from_first, from_second] = &bind_groups.from_scratch;
            pass(&pipelines.downsample, &bind_groups.from_copy, first);
            pass(&pipelines.blur_x, from_first, second);
            pass(&pipelines.blur_y, from_second, first);
        }
        pass(&pipelines.pane, &bind_groups.pane, frame_view);
    }
}

/// Draws one rectangle to `target`, over what it holds.
fn draw_pass(
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    bind_group: &wgpu::BindGroup,
    offset: u32,
    target: &wgpu::TextureView,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("glass_pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
            depth_slice: None,
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[offset]);
    pass.draw(0..4, 0..1);
}

fn frame_size(frame: &wgpu::Texture) -> Size<u32> {
    Size {
        width: frame.width(),
        height: frame.height(),
    }
}

fn params_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("glass_params"),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    // Named, since gpui's own `test` may come with a glob.
    use core::prelude::v1::test;

    use super::*;
    use gpui::{ContentMask, Corners, GlassStyle, Hsla, point, px, size};

    #[test]
    fn glass_shader_is_valid_wgsl() {
        let module = wgpu::naga::front::wgsl::parse_str(GLASS_SHADERS).expect("valid WGSL");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("valid module");
    }

    /// Glass from 16 to 48 over a frame that is red on the left half and blue on the right, with a
    /// green rectangle over the glass.
    #[cfg(target_os = "linux")]
    fn pane_over_two_colors(style: &GlassStyle) -> anyhow::Result<image::RgbaImage> {
        use gpui::PlatformHeadlessRenderer as _;

        let rect = |x: f32, y: f32, width: f32, height: f32| Bounds {
            origin: point(ScaledPixels::from(x), ScaledPixels::from(y)),
            size: size(ScaledPixels::from(width), ScaledPixels::from(height)),
        };
        let quad = |bounds, color: Hsla| gpui::Quad {
            bounds,
            content_mask: ContentMask { bounds },
            background: color.into(),
            ..Default::default()
        };
        let mut scene = Scene::default();
        scene.insert_primitive(quad(rect(0., 0., 32., 64.), gpui::red()));
        scene.insert_primitive(quad(rect(32., 0., 32., 64.), gpui::blue()));
        scene.insert_primitive(Glass::new(
            rect(16., 16., 32., 32.),
            Corners::all(ScaledPixels::from(8.)),
            ContentMask {
                bounds: rect(0., 0., 64., 64.),
            },
            style,
            1.,
            1.,
        ));
        scene.insert_primitive(quad(rect(28., 40., 8., 8.), gpui::green()));
        scene.finish();
        WgpuHeadlessRenderer::new()?
            .render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64)))
    }

    fn clear_glass() -> GlassStyle {
        GlassStyle {
            blur: px(0.),
            refraction: px(0.),
            lens: px(8.),
            saturation: 1.,
            tint: Hsla::default(),
            backing: 0.,
            rim: Hsla::default(),
            rim_width: px(0.),
            shadow: Hsla::default(),
            shadow_blur: px(0.),
            shadow_offset: px(0.),
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn clear_glass_leaves_the_frame_as_it_was() -> anyhow::Result<()> {
        let image = pane_over_two_colors(&clear_glass())?;
        for (x, y, pixel) in image.enumerate_pixels() {
            let expected = match (x, y) {
                (28..36, 40..48) => [0, 128, 0, 255],
                (..32, _) => [255, 0, 0, 255],
                _ => [0, 0, 255, 255],
            };
            assert!(
                pixel
                    .0
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| a.abs_diff(b) <= 2),
                "pixel {x}, {y}: {pixel:?}, expected {expected:?}"
            );
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn blurred_glass_mixes_what_is_under_it_and_not_what_is_over_it() -> anyhow::Result<()> {
        let image = pane_over_two_colors(&GlassStyle {
            blur: px(6.),
            ..clear_glass()
        })?;
        let [red, green, blue, alpha] = image.get_pixel(30, 32).0;
        assert!(red > 60 && blue > 60, "inside: red {red}, blue {blue}");
        // The rectangle over the glass, 8 px below, must not show through it.
        assert_eq!((green, alpha), (0, 255));
        assert_eq!(image.get_pixel(30, 8).0, [255, 0, 0, 255], "above the pane");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn refraction_bends_the_edge_inward() -> anyhow::Result<()> {
        // The pane's right edge shows what is up to 20 px inside it: red instead of blue.
        let image = pane_over_two_colors(&GlassStyle {
            refraction: px(24.),
            lens: px(16.),
            ..clear_glass()
        })?;
        let [red, _, blue, _] = image.get_pixel(47, 32).0;
        assert!(red > blue, "edge: red {red}, blue {blue}");
        assert_eq!(image.get_pixel(34, 32).0, [0, 0, 255, 255], "the middle");
        Ok(())
    }

    fn style(blur: f32) -> GlassStyle {
        GlassStyle {
            blur: px(blur),
            refraction: px(8.0),
            lens: px(12.0),
            saturation: 1.4,
            tint: gpui::white().opacity(0.4),
            backing: 0.,
            rim: gpui::white(),
            rim_width: px(1.0),
            shadow: Hsla::default(),
            shadow_blur: px(10.0),
            shadow_offset: px(4.0),
        }
    }

    fn pane_at(x: f32, y: f32, width: f32, height: f32, style: &GlassStyle) -> Glass {
        let bounds = Bounds {
            origin: point(ScaledPixels::from(x), ScaledPixels::from(y)),
            size: size(ScaledPixels::from(width), ScaledPixels::from(height)),
        };
        let everything = Bounds {
            origin: point(ScaledPixels::from(0.0), ScaledPixels::from(0.0)),
            size: size(ScaledPixels::from(400.0), ScaledPixels::from(300.0)),
        };
        Glass::new(
            bounds,
            Corners::all(ScaledPixels::from(100.0)),
            ContentMask { bounds: everything },
            style,
            1.0,
            1.0,
        )
    }

    const FRAME: Size<u32> = Size {
        width: 400,
        height: 300,
    };

    #[test]
    fn copies_what_the_blur_takes_in_and_no_more_than_the_frame() {
        let plan = GlassPlan::new(&pane_at(100.0, 20.0, 80.0, 40.0, &style(10.0)), FRAME)
            .expect("it shows");
        assert_eq!(
            plan.copy,
            gpui::PixelRect {
                left: 70,
                top: 0,
                right: 210,
                bottom: 90,
            }
        );
        assert_eq!(plan.params.target, [100.0, 20.0, 180.0, 60.0]);
    }

    #[test]
    fn corners_and_lens_fit_the_pane() {
        let plan = GlassPlan::new(&pane_at(10.0, 10.0, 80.0, 20.0, &style(10.0)), FRAME)
            .expect("it shows");
        assert_eq!(plan.params.corner_radii, [10.0; 4]);
        assert_eq!(plan.params.lens, 10.0);
    }

    #[test]
    fn wide_blurs_shrink_the_copy_more() {
        for (blur, downsample) in [(2.0, 2.0), (8.0, 2.0), (9.0, 4.0), (60.0, 16.0)] {
            let plan = GlassPlan::new(&pane_at(10.0, 10.0, 80.0, 40.0, &style(blur)), FRAME)
                .expect("it shows");
            assert_eq!(plan.params.downsample, downsample, "blur {blur}");
        }
    }

    #[test]
    fn clear_glass_skips_the_blur() {
        let plan =
            GlassPlan::new(&pane_at(10.0, 10.0, 80.0, 40.0, &style(0.0)), FRAME).expect("it shows");
        assert!(!plan.blurred);
        assert_eq!(plan.params.blur_mix, 0.0);
    }

    #[test]
    fn a_pane_outside_the_frame_is_not_drawn() {
        assert!(GlassPlan::new(&pane_at(500.0, 10.0, 80.0, 40.0, &style(10.0)), FRAME).is_none());
    }

    fn square(x: f32) -> gpui::Quad {
        let bounds = Bounds {
            origin: point(ScaledPixels::from(x), ScaledPixels::from(10.)),
            size: size(ScaledPixels::from(10.), ScaledPixels::from(10.)),
        };
        gpui::Quad {
            bounds,
            content_mask: ContentMask { bounds },
            ..Default::default()
        }
    }

    fn labels(scene: &mut Scene) -> Vec<String> {
        scene.finish();
        scene.batches().map(|batch| batch.label()).collect()
    }

    #[test]
    fn glass_in_a_layer_shows_what_the_layer_paints_before_it() {
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(square(10.));
        scene.insert_primitive(pane_at(10., 10., 10., 10., &style(1.)));
        scene.insert_primitive(square(10.));
        scene.pop_layer();
        assert_eq!(labels(&mut scene), ["quads (1)", "glass 0", "quads (1)"]);
    }

    #[test]
    fn what_the_blur_takes_in_keeps_its_place_and_so_does_the_opaque_pass() {
        let mut scene = Scene::default();
        // Beside the pane, 2 px from it, within the 3 px its blur takes in.
        scene.insert_primitive(square(22.));
        scene.insert_primitive(pane_at(10., 10., 10., 10., &style(1.)));
        scene.insert_primitive(square(22.));
        assert_eq!(labels(&mut scene), ["quads (1)", "glass 0", "quads (1)"]);
        assert_eq!(scene.opaque_pass(0, 0), 0..1);
        assert_eq!(scene.opaque_pass(1, 1), 1..2);
    }
}
