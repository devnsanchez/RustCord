//! Scale the selected BGRA image on its own D3D11 device before CPU readback.
//! A scaler belongs to a single reader. Never retain a view of a capture frame.
use ::windows::{
  Graphics::SizeInt32,
  Win32::{
    Foundation::{E_INVALIDARG, E_POINTER},
    Graphics::{
      Direct3D::{
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
      },
      Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_COMPARISON_NEVER,
        D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
        D3D11_TEXTURE2D_DESC, D3D11_VIEWPORT, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
        ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
        ID3D11Texture2D, ID3D11VertexShader,
      },
      Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
    },
  },
  core::{Interface, PCSTR, Result},
};
use std::{ffi::CStr, sync::OnceLock};

// A single full-viewport triangle needs neither a vertex buffer nor an input layout.
// Linear interpolation averages an aligned 2x2 block in one fetch. For larger
// reductions, sample subregions of each output pixel to avoid dropping thin lines.
const SHADER: &str = r#"
struct Vertex { float4 position : SV_Position; float2 uv : TEXCOORD0; };
Vertex vs(uint id : SV_VertexID) {
    Vertex v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.position = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

Texture2D image : register(t0);
SamplerState bilinear : register(s0);

float4 ps(Vertex v) : SV_Target {
    uint w, h;
    image.GetDimensions(w, h);
    float2 stepUV = float2(ddx(v.uv.x), ddy(v.uv.y));
    float2 ratio = stepUV * float2(w, h);
    if (max(ratio.x, ratio.y) < 2.001)
        return image.SampleLevel(bilinear, v.uv, 0);

    // Divide the pixel footprint into an even grid of bilinear taps.
    // For 3:1 the centres at +/-2/3 texel give each source texel equal weight.
    uint n = min(8u, (uint)ceil(max(ratio.x, ratio.y) * 0.5 - 0.0005));
    float2 stride = stepUV / n;
    if (n == 2) stride = 2.0 * (ratio - 1.0) / (3.0 * float2(w, h));
    float4 colour = 0;
    for (uint y = 0; y < n; ++y)
        for (uint x = 0; x < n; ++x)
            colour += image.SampleLevel(bilinear, v.uv + (float2(x,y) - 0.5 * (n - 1)) * stride, 0);
    return colour / (n*n);
}
"#;

fn compile(entry: &CStr, profile: &CStr) -> Result<Vec<u8>> {
  let mut blob = None;
  // SAFETY: only static, in-memory HLSL and NUL-terminated literals are used.
  // D3DCompile cannot access files without an include handler.
  unsafe {
    D3DCompile(
      SHADER.as_ptr().cast(),
      SHADER.len(),
      PCSTR::null(),
      None,
      None,
      PCSTR(entry.as_ptr().cast()),
      PCSTR(profile.as_ptr().cast()),
      D3DCOMPILE_OPTIMIZATION_LEVEL3,
      0,
      &mut blob,
      None,
    )?;
    let blob = blob.ok_or(E_POINTER)?;
    Ok(std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()).to_vec())
  }
}

struct Pipeline {
  vertex: ID3D11VertexShader,
  pixel: ID3D11PixelShader,
  sampler: ID3D11SamplerState,
  lock: ID3D11Multithread,
}

impl Pipeline {
  fn new(device: &ID3D11Device, context: &ID3D11DeviceContext) -> Result<Self> {
    type Bytecode = (Vec<u8>, Vec<u8>);
    static CODE: OnceLock<Result<Bytecode>> = OnceLock::new();
    let (vs, ps) = CODE
      .get_or_init(|| Ok((compile(c"vs", c"vs_4_0")?, compile(c"ps", c"ps_4_0")?)))
      .as_ref()
      .map_err(Clone::clone)?;
    let desc = D3D11_SAMPLER_DESC {
      Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
      AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
      AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
      AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
      MaxAnisotropy: 1,
      ComparisonFunc: D3D11_COMPARISON_NEVER,
      ..Default::default()
    };
    let (mut vertex, mut pixel, mut sampler) = (None, None, None);
    // SAFETY: compiled shader bytecode and the descriptor outlive each creation call.
    unsafe {
      device.CreateVertexShader(vs, None, Some(&mut vertex))?;
      device.CreatePixelShader(ps, None, Some(&mut pixel))?;
      device.CreateSamplerState(&desc, Some(&mut sampler))?;
    }
    Ok(Self {
      vertex: vertex.ok_or(E_POINTER)?,
      pixel: pixel.ok_or(E_POINTER)?,
      sampler: sampler.ok_or(E_POINTER)?,
      lock: context.cast()?,
    })
  }
}

fn texture(device: &ID3D11Device, size: SizeInt32, bind: u32) -> Result<ID3D11Texture2D> {
  let desc = D3D11_TEXTURE2D_DESC {
    Width: size.Width as u32,
    Height: size.Height as u32,
    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
    MipLevels: 1,
    ArraySize: 1,
    SampleDesc: DXGI_SAMPLE_DESC {
      Count: 1,
      Quality: 0,
    },
    BindFlags: bind,
    ..Default::default()
  };
  let mut result = None;
  // SAFETY: descriptor and output live through the synchronous creation call.
  unsafe { device.CreateTexture2D(&desc, None, Some(&mut result))? };
  result.ok_or_else(|| E_POINTER.into())
}

fn input_view(
  device: &ID3D11Device,
  texture: &ID3D11Texture2D,
) -> Result<ID3D11ShaderResourceView> {
  let mut view = None;
  // SAFETY: this is a single-slice, BGRA8 texture on the reader's own device.
  unsafe { device.CreateShaderResourceView(texture, None, Some(&mut view))? };
  view.ok_or_else(|| E_POINTER.into())
}

struct Surface<V> {
  size: SizeInt32,
  texture: ID3D11Texture2D,
  view: V,
}

#[derive(Default)]
pub(super) struct Scaler {
  pipeline: Option<Pipeline>,
  scratch: Option<Surface<ID3D11ShaderResourceView>>,
  target: Option<Surface<ID3D11RenderTargetView>>,
}

impl Scaler {
  pub(super) fn scale(
    &mut self,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    input: SizeInt32,
    output: SizeInt32,
  ) -> Result<ID3D11Texture2D> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: the caller keeps the source frame alive through this draw.
    unsafe { source.GetDesc(&mut desc) };
    if output.Width <= 0
      || output.Height <= 0
      || output.Width > input.Width
      || output.Height > input.Height
      || input.Width as u32 > desc.Width
      || input.Height as u32 > desc.Height
      || desc.SampleDesc.Count != 1
      || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
    {
      return Err(E_INVALIDARG.into());
    }
    if self.pipeline.is_none() {
      self.pipeline = Some(Pipeline::new(device, context)?);
    }
    let pipeline = self.pipeline.as_ref().ok_or(E_POINTER)?;
    if self.target.as_ref().is_none_or(|t| t.size != output) {
      let texture = texture(device, output, D3D11_BIND_RENDER_TARGET.0 as u32)?;
      let mut view = None;
      // SAFETY: matching device and texture with render-target support.
      unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut view))? };
      self.target = Some(Surface {
        size: output,
        texture,
        view: view.ok_or(E_POINTER)?,
      });
    }
    let target = self.target.as_ref().ok_or(E_POINTER)?;
    // Bind directly only if every sampled pixel is inside the approved image.
    // A clipped WGC surface may include stale data outside ContentSize.
    let view = if desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0
      && desc.Width == input.Width as u32
      && desc.Height == input.Height as u32
      && desc.ArraySize == 1
      && desc.MipLevels == 1
    {
      self.scratch = None;
      input_view(device, source)?
    } else {
      if self.scratch.as_ref().is_none_or(|s| s.size != input) {
        let texture = texture(device, input, D3D11_BIND_SHADER_RESOURCE.0 as u32)?;
        let view = input_view(device, &texture)?;
        self.scratch = Some(Surface {
          size: input,
          texture,
          view,
        });
      }
      let scratch = self.scratch.as_ref().ok_or(E_POINTER)?;
      let region = D3D11_BOX {
        right: input.Width as u32,
        bottom: input.Height as u32,
        back: 1,
        ..Default::default()
      };
      // SAFETY: the rectangle fits both BGRA textures and covers the entire scratch buffer.
      unsafe {
        context.CopySubresourceRegion(&scratch.texture, 0, 0, 0, 0, source, 0, Some(&region));
      }
      scratch.view.clone()
    };
    let viewport = D3D11_VIEWPORT {
      Width: output.Width as f32,
      Height: output.Height as f32,
      MaxDepth: 1.,
      ..Default::default()
    };
    // SAFETY: the capture device has no other rendering clients. Keep the
    // state changes and draw together while WGC may also submit copies.
    // Unbind all frame views before returning the texture for readback.
    unsafe {
      pipeline.lock.Enter();
      context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
      context.VSSetShader(&pipeline.vertex, None);
      context.PSSetShader(&pipeline.pixel, None);
      context.PSSetShaderResources(0, Some(&[Some(view)]));
      context.PSSetSamplers(0, Some(&[Some(pipeline.sampler.clone())]));
      context.RSSetViewports(Some(&[viewport]));
      context.OMSetRenderTargets(Some(&[Some(target.view.clone())]), None);
      context.Draw(3, 0);
      context.PSSetShaderResources(0, Some(&[None]));
      context.OMSetRenderTargets(None, None);
      pipeline.lock.Leave();
      device.GetDeviceRemovedReason()?;
    }
    Ok(target.texture.clone())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use ::windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
      Direct3D::D3D_DRIVER_TYPE_WARP,
      Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_USAGE_STAGING, D3D11CreateDevice,
      },
    },
  };

  fn read(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    image: &ID3D11Texture2D,
  ) -> Result<Vec<u8>> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let mut staging = None;
    // SAFETY: use an identically sized staging texture for this private test.
    // Copy only active pixels, with no row padding, before the matching Unmap.
    unsafe {
      image.GetDesc(&mut desc);
      desc.Usage = D3D11_USAGE_STAGING;
      desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
      desc.BindFlags = 0;
      device.CreateTexture2D(&desc, None, Some(&mut staging))?;
      let staging = staging.ok_or(E_POINTER)?;
      context.CopyResource(&staging, image);
      let mut mapping = D3D11_MAPPED_SUBRESOURCE::default();
      context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapping))?;
      let mut pixels = Vec::new();
      for row in 0..desc.Height as usize {
        let start = mapping
          .pData
          .cast::<u8>()
          .add(row * mapping.RowPitch as usize);
        pixels.extend_from_slice(std::slice::from_raw_parts(start, desc.Width as usize * 4));
      }
      context.Unmap(&staging, 0);
      Ok(pixels)
    }
  }

  #[test]
  fn synthetic_bgra_preserves_orientation_averages_and_crop_without_a_display() -> Result<()> {
    let (mut device, mut context) = (None, None);
    // SAFETY: software-only device, no swap chain, window or capture source.
    unsafe {
      D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_WARP,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
      )?;
    }
    let (device, context) = (device.ok_or(E_POINTER)?, context.ok_or(E_POINTER)?);
    let mut scaler = Scaler::default();
    let square = |n| SizeInt32 {
      Width: n,
      Height: n,
    };
    for (side, active, bind) in [(4, 4, true), (6, 4, true), (6, 6, false), (6, 6, true)] {
      let flags = if bind {
        D3D11_BIND_SHADER_RESOURCE.0 as u32
      } else {
        0
      };
      let input = texture(&device, square(side), flags)?;
      let mut pixels = Vec::<u8>::new();
      for y in 0..side {
        for x in 0..side {
          let pixel = if x < active && y < active {
            // One bright blue stripe per block. Dropping pixels would change the average.
            let blue = if x % (active / 2) == 0 { 180 } else { 0 };
            [
              blue,
              if x >= active / 2 { 100 } else { 0 },
              if y >= active / 2 { 200 } else { 0 },
              255,
            ]
          } else {
            [255, 255, 255, 255]
          };
          pixels.extend_from_slice(&pixel);
        }
      }
      // SAFETY: side rows of tightly packed four-byte BGRA pixels.
      unsafe {
        context.UpdateSubresource(&input, 0, None, pixels.as_ptr().cast(), side as u32 * 4, 0)
      };
      let target = scaler.scale(&device, &context, &input, square(active), square(2))?;
      let blue = (360 / active) as u8;
      let expected = [
        blue, 0, 0, 255, blue, 100, 0, 255, blue, 0, 200, 255, blue, 100, 200, 255,
      ];
      let actual = read(&device, &context, &target)?;
      assert_eq!(actual.len(), expected.len());
      assert!(
        actual
          .iter()
          .zip(expected)
          .all(|(&a, b)| a.abs_diff(b) <= 1),
        "{actual:?}"
      );
      assert_eq!(scaler.scratch.is_some(), side != active || !bind);
      assert!(
        scaler
          .scale(&device, &context, &input, square(side + 1), square(1))
          .is_err()
      );
    }
    Ok(())
  }
}
