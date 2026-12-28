//! Arke: draws panes of glass (`gpui::Glass`), each in up to four passes: the part of the frame it
//! shows is copied, shrunk, blurred across and down, and drawn back over the frame (`glass.hlsl`).

use super::*;

/// The shaders and states of the four passes, for one device (see [`PipelineShaders`]).
#[derive(Clone)]
pub(super) struct GlassShaders {
    downsample: PipelineShader,
    blur_x: PipelineShader,
    blur_y: PipelineShader,
    pane: PipelineShader,
}

impl GlassShaders {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        // Every pass writes the color it means to leave, so none of them blends.
        let shader = |module| {
            PipelineShader::depth_tested(device, module, create_opaque_blend_state(device)?)
        };
        Ok(Self {
            downsample: shader(ShaderModule::GlassDownsample)?,
            blur_x: shader(ShaderModule::GlassBlurX)?,
            blur_y: shader(ShaderModule::GlassBlurY)?,
            pane: shader(ShaderModule::Glass)?,
        })
    }
}

/// What a window draws its glass with. The textures take up to 6 bytes per window pixel, so they
/// are there only while frames have glass.
pub(super) struct GlassPipeline {
    shaders: GlassShaders,
    textures: Option<GlassTextures>,
}

struct GlassTextures {
    frame_size: Size<u32>,
    params: Option<ID3D11Buffer>,
    /// The frame as it was before the pane.
    copy: ID3D11Texture2D,
    copy_view: Option<ID3D11ShaderResourceView>,
    scratch: [ScratchTexture; 2],
}

struct ScratchTexture {
    view: Option<ID3D11ShaderResourceView>,
    target: Option<ID3D11RenderTargetView>,
}

impl GlassPipeline {
    pub(super) fn new(shaders: &GlassShaders) -> Self {
        Self {
            shaders: shaders.clone(),
            textures: None,
        }
    }

    /// Makes the textures for a frame of `frame_size` if it has glass, or lets them go.
    pub(super) fn prepare(
        &mut self,
        device: &ID3D11Device,
        frame_size: Size<u32>,
        needed: bool,
    ) -> Result<()> {
        if !needed {
            self.textures = None;
        } else if self
            .textures
            .as_ref()
            .is_none_or(|textures| textures.frame_size != frame_size)
        {
            self.textures = None;
            self.textures = Some(GlassTextures::new(device, frame_size)?);
        }
        Ok(())
    }

    /// Draws one pane over `render_target`. Leaves `frame_target` and `depth` bound; the caller sets the
    /// viewport again.
    pub(super) fn draw(
        &self,
        device_context: &ID3D11DeviceContext,
        render_target: &ID3D11Texture2D,
        frame_target: &Option<ID3D11RenderTargetView>,
        depth: Option<&ID3D11DepthStencilView>,
        frame_viewport: D3D11_VIEWPORT,
        sampler: &Option<ID3D11SamplerState>,
        plan: &GlassPlan,
    ) -> Result<()> {
        let textures = self.textures.as_ref().context("glass textures missing")?;
        let params = textures.params.as_ref().context("glass params missing")?;
        update_buffer(device_context, params, slice::from_ref(&plan.params))?;

        let copied = D3D11_BOX {
            left: plan.copy.left,
            top: plan.copy.top,
            front: 0,
            right: plan.copy.right,
            bottom: plan.copy.bottom,
            back: 1,
        };
        unsafe {
            device_context.CopySubresourceRegion(
                &textures.copy,
                0,
                plan.copy.left,
                plan.copy.top,
                0,
                render_target,
                0,
                Some(&copied),
            );
            device_context.VSSetConstantBuffers(2, Some(slice::from_ref(&textures.params)));
            device_context.PSSetConstantBuffers(2, Some(slice::from_ref(&textures.params)));
            device_context.PSSetSamplers(0, Some(slice::from_ref(sampler)));
        }

        let [first, second] = &textures.scratch;
        if plan.blurred {
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: plan.params.scratch_size[0],
                Height: plan.params.scratch_size[1],
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            unsafe { device_context.RSSetViewports(Some(slice::from_ref(&viewport))) };
            for (shader, source, target) in [
                (&self.shaders.downsample, &textures.copy_view, first),
                (&self.shaders.blur_x, &first.view, second),
                (&self.shaders.blur_y, &second.view, first),
            ] {
                unsafe {
                    device_context.OMSetRenderTargets(Some(slice::from_ref(&target.target)), None);
                }
                draw_pass(device_context, shader, source, &None);
            }
        }

        unsafe {
            // Without the depth buffer: only what is under the pane has been drawn so far, and at
            // the depth of the pass, 0, no pixel would pass the test.
            device_context.OMSetRenderTargets(Some(slice::from_ref(frame_target)), None);
            device_context.RSSetViewports(Some(slice::from_ref(&frame_viewport)));
        }
        draw_pass(
            device_context,
            &self.shaders.pane,
            &textures.copy_view,
            &first.view,
        );
        unsafe { device_context.OMSetRenderTargets(Some(slice::from_ref(frame_target)), depth) };
        Ok(())
    }
}

/// Draws one rectangle that reads `source` and `blurred`, and unbinds them so that a later pass can
/// draw to them.
fn draw_pass(
    device_context: &ID3D11DeviceContext,
    shader: &PipelineShader,
    source: &Option<ID3D11ShaderResourceView>,
    blurred: &Option<ID3D11ShaderResourceView>,
) {
    set_pipeline_state(
        device_context,
        &[None],
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
        &shader.vertex,
        &shader.fragment,
        &shader.blend_state,
        &shader.depth_stencil_state,
    );
    unsafe {
        device_context.PSSetShaderResources(0, Some(slice::from_ref(source)));
        device_context.PSSetShaderResources(4, Some(slice::from_ref(blurred)));
        device_context.Draw(4, 0);
        device_context.PSSetShaderResources(0, Some(&[None]));
        device_context.PSSetShaderResources(4, Some(&[None]));
    }
}

impl GlassTextures {
    fn new(device: &ID3D11Device, frame_size: Size<u32>) -> Result<Self> {
        let (copy, copy_view) = create_texture(device, frame_size, D3D11_BIND_SHADER_RESOURCE.0)?;
        let scratch = || -> Result<ScratchTexture> {
            let (texture, view) = create_texture(
                device,
                scratch_size(frame_size),
                D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0,
            )?;
            let mut target = None;
            unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut target)) }?;
            Ok(ScratchTexture { view, target })
        };
        Ok(Self {
            frame_size,
            params: create_constant_buffer::<GlassParams>(device)?,
            copy,
            copy_view,
            scratch: [scratch()?, scratch()?],
        })
    }
}

fn create_texture(
    device: &ID3D11Device,
    size: Size<u32>,
    bind_flags: i32,
) -> Result<(ID3D11Texture2D, Option<ID3D11ShaderResourceView>)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.width,
        Height: size.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: RENDER_TARGET_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind_flags as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }?;
    let texture = texture.context("creating a glass texture")?;
    let mut view = None;
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view)) }?;
    Ok((texture, view))
}

#[cfg(test)]
mod tests {
    // Named, since gpui's own `test` comes with the glob.
    use core::prelude::v1::test;

    use super::*;

    const SIZE: Size<u32> = Size {
        width: 64,
        height: 64,
    };

    /// Draws a pane over a frame that is red on the left half and blue on the right, and returns
    /// the frame's pixels (BGRA).
    fn pane_over_two_colors(style: GlassStyle) -> Result<Option<Vec<[u8; 4]>>> {
        let Some(device) = super::super::tests::warp_device() else {
            return Ok(None);
        };
        let context = unsafe { device.GetImmediateContext() }?;
        let (frame, _) = create_texture(
            &device,
            SIZE,
            D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0,
        )?;
        let mut target = None;
        unsafe { device.CreateRenderTargetView(&frame, None, Some(&mut target)) }?;
        let view = target.clone().context("no render target view")?;
        let context1: ID3D11DeviceContext1 = context.cast()?;
        let left = RECT {
            left: 0,
            top: 0,
            right: 32,
            bottom: 64,
        };
        unsafe {
            context.ClearRenderTargetView(&view, &[0.0, 0.0, 1.0, 1.0]);
            context1.ClearView(&view, &[1.0, 0.0, 0.0, 1.0], Some(&[left]));
        }
        set_rasterizer_state(&device, &context)?;
        let viewport = set_viewport(&context, 64.0, 64.0);
        // As in a frame with opaque rectangles, whose depth buffer starts at 0.
        let (_, depth) = create_depth_stencil_texture_and_view(&device, SIZE.width, SIZE.height)?;
        let depth = depth.context("no depth stencil view")?;
        unsafe { context.ClearDepthStencilView(&depth, D3D11_CLEAR_DEPTH.0, 0.0, 0) };
        let globals = DirectXGlobalElements::new(&device)?;

        let bounds = Bounds {
            origin: point(ScaledPixels::from(16.0), ScaledPixels::from(16.0)),
            size: size(ScaledPixels::from(32.0), ScaledPixels::from(32.0)),
        };
        let mask = Bounds {
            origin: point(ScaledPixels::from(0.0), ScaledPixels::from(0.0)),
            size: size(ScaledPixels::from(64.0), ScaledPixels::from(64.0)),
        };
        let pane = Glass::new(
            bounds,
            Corners::all(ScaledPixels::from(8.0)),
            ContentMask { bounds: mask },
            &style,
            1.0,
            1.0,
        );
        let plan = GlassPlan::new(&pane, SIZE).context("the pane doesn't show")?;
        let mut pipeline = GlassPipeline::new(&GlassShaders::new(&device)?);
        pipeline.prepare(&device, SIZE, true)?;
        pipeline.draw(
            &context,
            &frame,
            &target,
            Some(&depth),
            viewport,
            &globals.sampler,
            &plan,
        )?;

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.GetDesc(&mut desc) };
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging)) }?;
        let staging = staging.context("creating staging texture")?;
        let mut pixels = Vec::new();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context.CopyResource(&staging, &frame);
            context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for row in 0..64usize {
                let start = (mapped.pData as *const u8).add(row * mapped.RowPitch as usize);
                let row = slice::from_raw_parts(start.cast::<[u8; 4]>(), 64);
                pixels.extend_from_slice(row);
            }
            context.Unmap(&staging, 0);
        }
        Ok(Some(pixels))
    }

    fn clear_glass() -> GlassStyle {
        GlassStyle {
            blur: px(0.0),
            refraction: px(0.0),
            lens: px(8.0),
            saturation: 1.0,
            tint: Hsla::default(),
            backing: 0.,
            rim: Hsla::default(),
            rim_width: px(0.0),
            shadow: Hsla::default(),
            shadow_blur: px(0.0),
            shadow_offset: px(0.0),
        }
    }

    #[test]
    fn clear_glass_leaves_the_frame_as_it_was() -> Result<()> {
        let Some(pixels) = pane_over_two_colors(clear_glass())? else {
            return Ok(());
        };
        for (index, pixel) in pixels.iter().enumerate() {
            let expected = if index % 64 < 32 {
                [0, 0, 255, 255]
            } else {
                [255, 0, 0, 255]
            };
            assert_eq!(*pixel, expected, "pixel {}, {}", index % 64, index / 64);
        }
        Ok(())
    }

    #[test]
    fn blurred_glass_mixes_colors_inside_the_pane_only() -> Result<()> {
        let Some(pixels) = pane_over_two_colors(GlassStyle {
            blur: px(6.0),
            ..clear_glass()
        })?
        else {
            return Ok(());
        };
        let [blue, _, red, alpha] = pixels[32 * 64 + 30];
        assert!(blue > 60 && red > 60, "inside: red {red}, blue {blue}");
        assert_eq!(alpha, 255);
        assert_eq!(pixels[8 * 64 + 30], [0, 0, 255, 255], "above the pane");
        Ok(())
    }
}
