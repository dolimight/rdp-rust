//! Compares two ways to turn an H.264 stream into a presentable GPU texture:
//!
//! * `cpu`: what `ironrdp-client` 0.2 does. Software decode, CPU colour conversion, then the
//!   CPU passes between the surface canvas and the embedder, then a texture upload.
//! * `gpu`: Direct3D 11 decode into an NV12 texture, then one video-processor blit.
//!
//! usage: decode-path <annexb.h264> <width> <height> <cpu|gpu>
//!
//! Set `DUMP=<file>` to save the last frame as raw BGRA. The stream needs access unit delimiters:
//! `ffmpeg -f lavfi -i testsrc2=s=1920x1080:r=60 -frames:v 330 -bf 0 -aud 1 out.h264`
use std::{hint::black_box, mem::ManuallyDrop, time::{Duration, Instant}};

use ironrdp_egfx::decode::{H264Decoder, Yuv420Frame};
use ironrdp_egfx_native::{MediaFoundationH264Decoder, YuvMatrix};
use ironrdp_pdu::geometry::ExclusiveRectangle;
use windows::{
    Win32::{
        Foundation::{FILETIME, HMODULE},
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*},
        Media::MediaFoundation::*,
        System::{Com::*, Threading::*},
    },
    core::{Interface, Result},
};

/// Splits an Annex B stream into access units at access unit delimiters.
fn access_units(stream: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..stream.len().saturating_sub(4))
        .filter(|&i| stream[i..i + 4] == [0, 0, 0, 1] && stream[i + 4] & 0x1f == 9)
        .collect();
    starts.iter().enumerate().map(|(n, &s)| &stream[s..starts.get(n + 1).copied().unwrap_or(stream.len())]).collect()
}

fn cpu_time() -> Duration {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }.unwrap();
    let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) * 100;
    Duration::from_nanos(t(k) + t(u))
}

struct Gpu { device: ID3D11Device, context: ID3D11DeviceContext, pixel: ID3D11Texture2D }

impl Gpu {
    fn new() -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
        }
        let device: ID3D11Device = device.unwrap();
        unsafe { let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true); }
        let mut pixel = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 1, Height: 1, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
        };
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut pixel))? };
        Ok(Self { device, context: context.unwrap(), pixel: pixel.unwrap() })
    }

    fn target(&self, width: u32, height: u32) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width, Height: height, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, ..Default::default()
        };
        let mut texture = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        Ok(texture.unwrap())
    }

    fn staging(&self, width: u32, height: u32) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width, Height: height, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
        };
        let mut texture = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        Ok(texture.unwrap())
    }

    /// Reads back one pixel of `target`. `Map` cannot return before every GPU command that
    /// `target` depends on has finished, the video engine's included, so this ends the timing.
    fn finish(&self, target: &ID3D11Texture2D) {
        let one = D3D11_BOX { left: 0, top: 0, front: 0, right: 1, bottom: 1, back: 1 };
        unsafe {
            self.context.CopySubresourceRegion(&self.pixel, 0, 0, 0, 0, target, 0, Some(&one));
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&self.pixel, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
            black_box(map.pData.cast::<u32>().read());
            self.context.Unmap(&self.pixel, 0);
        }
    }

    /// Saves `target` as raw BGRA so the two paths can be compared.
    fn dump(&self, target: &ID3D11Texture2D, width: u32, height: u32, path: &str) -> Result<()> {
        let staging = self.staging(width, height)?;
        let mut out = Vec::new();
        unsafe {
            self.context.CopyResource(&staging, target);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for y in 0..height as usize {
                out.extend_from_slice(std::slice::from_raw_parts(map.pData.cast::<u8>().add(y * map.RowPitch as usize), width as usize * 4));
            }
            self.context.Unmap(&staging, 0);
        }
        std::fs::write(path, out).expect("write dump");
        Ok(())
    }
}

fn report(name: &str, mut wall: Vec<Duration>, cpu: Duration) {
    let frames = wall.len();
    wall.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    println!("{name}: frames={frames} median={:.2}ms p95={:.2}ms p99={:.2}ms cpu/frame={:.2}ms",
        ms(wall[frames / 2]), ms(wall[frames * 95 / 100]), ms(wall[frames * 99 / 100]), ms(cpu) / frames as f64);
}

const WARMUP: usize = 30;

fn cpu_path(units: &[&[u8]], width: u32, height: u32) -> Result<()> {
    let gpu = Gpu::new()?;
    let target = gpu.target(width, height)?;
    let mut decoder = MediaFoundationH264Decoder::new(YuvMatrix::Bt709Full).unwrap();
    let bytes = (width * height * 4) as usize;
    let (mut canvas, mut image) = (vec![0u8; bytes], vec![0u8; bytes]);
    let region = ExclusiveRectangle { left: 0, top: 0, right: width as u16, bottom: height as u16 };
    let (mut wall, mut stages, mut cpu0) = (vec![], [Duration::ZERO; 4], Duration::ZERO);
    for (n, unit) in units.iter().enumerate() {
        if n == WARMUP { cpu0 = cpu_time(); stages = Default::default(); wall.clear(); }
        let t0 = Instant::now();
        let picture: Yuv420Frame = decoder.decode_yuv420(unit).unwrap();
        let t1 = Instant::now();
        let rgba = picture.region_to_rgba(&region);
        let t2 = Instant::now();
        canvas.copy_from_slice(&rgba); // surface canvas
        let ready = canvas.clone(); // Compositor::materialize
        image.copy_from_slice(&ready); // DecodedImage::apply_rgba32
        let packed: Vec<u32> = image.chunks_exact(4).map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]])).collect(); // pack_desktop_update
        let t3 = Instant::now();
        unsafe { gpu.context.UpdateSubresource(&target, 0, None, black_box(&packed).as_ptr().cast(), width * 4, 0) };
        gpu.finish(&target);
        let t4 = Instant::now();
        wall.push(t4 - t0);
        for (s, d) in stages.iter_mut().zip([t1 - t0, t2 - t1, t3 - t2, t4 - t3]) { *s += d; }
    }
    if let Ok(path) = std::env::var("DUMP") { gpu.dump(&target, width, height, &path)?; }
    let frames = wall.len();
    report("cpu", wall, cpu_time() - cpu0);
    let ms = |i: usize| stages[i].as_secs_f64() * 1e3 / frames as f64;
    println!("  mean stages: decode={:.2}ms yuv->rgba={:.2}ms copies={:.2}ms upload={:.2}ms", ms(0), ms(1), ms(2), ms(3));
    Ok(())
}

fn gpu_path(units: &[&[u8]], width: u32, height: u32) -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let gpu = Gpu::new()?;
        let target = gpu.target(width, height)?;
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.unwrap();
        manager.ResetDevice(&gpu.device, token)?;

        let mft: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
        let attributes = mft.GetAttributes()?;
        assert_eq!(attributes.GetUINT32(&MF_SA_D3D11_AWARE)?, 1, "decoder is not D3D11 aware");
        attributes.SetUINT32(&MF_LOW_LATENCY, 1)?;
        mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
        let input = MFCreateMediaType()?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        input.SetUINT64(&MF_MT_FRAME_SIZE, u64::from(width) << 32 | u64::from(height))?;
        mft.SetInputType(0, &input, 0)?;
        let select = || -> Result<()> {
            for i in 0.. {
                let ty = mft.GetOutputAvailableType(0, i)?;
                if ty.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 { return mft.SetOutputType(0, &ty, 0); }
            }
            unreachable!()
        };
        select()?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;

        let video: ID3D11VideoDevice = gpu.device.cast()?;
        let vctx: ID3D11VideoContext = gpu.context.cast()?;
        let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
        let enumerator = video.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, InputFrameRate: rate, InputWidth: width, InputHeight: height,
            OutputFrameRate: rate, OutputWidth: width, OutputHeight: height, Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        })?;
        let processor = video.CreateVideoProcessor(&enumerator, 0)?;
        let mut out_view = None;
        video.CreateVideoProcessorOutputView(&target, &enumerator, &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() }, Some(&mut out_view))?;
        let out_view = out_view.unwrap();
        // The coded height is a multiple of 16, so crop to the visible picture.
        let rect = windows::Win32::Foundation::RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        vctx.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&rect));
        // RDP sends BT.709 full-range video. Without this the driver guesses.
        let color: ID3D11VideoContext1 = vctx.cast()?;
        color.VideoProcessorSetStreamColorSpace1(&processor, 0, DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709);
        color.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);

        let (mut wall, mut cpu0, mut decode) = (vec![], Duration::ZERO, Duration::ZERO);
        for (n, unit) in units.iter().enumerate() {
            if n == WARMUP { cpu0 = cpu_time(); wall.clear(); decode = Duration::ZERO; }
            let t0 = Instant::now();
            let buffer = MFCreateMemoryBuffer(unit.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buffer.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(unit.as_ptr(), p, unit.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(unit.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(n as i64 * 166_667)?;
            sample.SetSampleDuration(166_667)?;
            mft.ProcessInput(0, &sample, 0)?;
            let mut pictures = 0;
            loop {
                let mut out = [MFT_OUTPUT_DATA_BUFFER::default()];
                let mut status = 0;
                let result = mft.ProcessOutput(0, &mut out, &mut status);
                let [out] = out;
                let picture = ManuallyDrop::into_inner(out.pSample);
                drop(ManuallyDrop::into_inner(out.pEvents));
                match result {
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => { select()?; continue; }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                    r => r?,
                }
                let dxgi: IMFDXGIBuffer = picture.unwrap().GetBufferByIndex(0)?.cast()?;
                let mut texture: Option<ID3D11Texture2D> = None;
                dxgi.GetResource(&ID3D11Texture2D::IID, (&raw mut texture).cast())?;
                let mut desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
                desc.Anonymous.Texture2D.ArraySlice = dxgi.GetSubresourceIndex()?;
                let mut view = None;
                video.CreateVideoProcessorInputView(&texture.unwrap(), &enumerator, &desc, Some(&mut view))?;
                let mut stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(view), ..Default::default() };
                vctx.VideoProcessorBlt(&processor, &out_view, 0, std::slice::from_ref(&stream))?;
                ManuallyDrop::drop(&mut stream.pInputSurface);
                pictures += 1;
            }
            assert!(n < 2 || pictures == 1, "frame {n} gave {pictures} pictures");
            decode += t0.elapsed();
            gpu.finish(&target);
            wall.push(t0.elapsed());
        }
        if let Ok(path) = std::env::var("DUMP") { gpu.dump(&target, width, height, &path)?; }
        let frames = wall.len() as f64;
        report("gpu", wall, cpu_time() - cpu0);
        println!("  mean: submit={:.2}ms, rest is waiting for the GPU", decode.as_secs_f64() * 1e3 / frames);
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let stream = std::fs::read(&args[1]).expect("read stream");
    let (width, height) = (args[2].parse().unwrap(), args[3].parse().unwrap());
    let units = access_units(&stream);
    match args.get(4).map(String::as_str) {
        Some("cpu") => cpu_path(&units, width, height),
        Some("gpu") => gpu_path(&units, width, height),
        _ => panic!("pass cpu or gpu"),
    }
}
