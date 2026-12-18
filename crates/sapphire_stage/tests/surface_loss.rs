//! Acquired swapchain images across device loss, in a separate process with SDL's main thread.
//! Run on a Vulkan desktop with a display (including lavapipe under Xvfb):
//! `SAPPHIRE_GPU_BACKEND=vulkan cargo test -p sapphire_stage --test surface_loss -- --ignored`.
//! Other backends can run the same sequence as a control.

use std::process::ExitCode;
use std::sync::atomic::Ordering;

use sapphire_platform::{App, AppControl, AppInitError, AppMetadata, Event, Platform, Window, WindowDesc};
use sapphire_rhi::{
    GpuContext, GpuContextDesc, PresentPolicy, RenderSurface, SurfaceAcquire, SurfaceTarget, wgpu,
};

struct SurfaceLoss;

impl App for SurfaceLoss {
    const METADATA: AppMetadata = AppMetadata {
        name: "Surface Loss Test",
        organization: "Sapphire",
        identifier: "dev.sapphire.surface_loss",
        version: "0.0.0",
    };

    fn init(platform: &mut Platform) -> Result<Self, AppInitError> {
        let window = platform.create_window(&WindowDesc::default())?;
        for present in [false, true] {
            for notified in [false, true] {
                let (gpu, mut surface) = configure(&window)?;
                let SurfaceAcquire::Frame(frame) = surface.acquire() else { panic!("no image") };
                let retained = frame.view().clone();
                gpu.device().destroy();
                if notified {
                    gpu.lost_flag().store(true, Ordering::Release);
                }
                if present {
                    frame.present();
                } else {
                    drop(frame);
                }
                // Polling before unconfigure could release the texture and hide the bug.
                drop(surface);
                drop(retained);
                let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
                assert!(gpu.is_lost());
                drop(gpu);
                present_on_replacement(&window)?;
            }
        }
        Ok(Self)
    }

    fn event(&mut self, _: &mut Platform, _: &Event) -> AppControl {
        AppControl::Continue
    }

    fn iterate(&mut self, _: &mut Platform) -> AppControl {
        AppControl::Exit
    }
}

fn configure(window: &Window) -> Result<(GpuContext, RenderSurface), AppInitError> {
    let instance = sapphire_stage::gpu_instance()?;
    let handle = window.surface_handle()?;
    let target = match handle.metal_layer() {
        Some(layer) => SurfaceTarget::CoreAnimationLayer(layer),
        None => {
            SurfaceTarget::Raw { window: handle.raw_window_handle()?, display: handle.raw_display_handle()? }
        }
    };
    // SAFETY: the handle retains the window and every surface drops within the SDL run.
    let mut surface = unsafe { RenderSurface::new(&instance, target, handle)? };
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), Some(&surface))?;
    let size = window.pixel_size();
    surface.configure(&gpu, size.width, size.height, PresentPolicy::Fifo)?;
    Ok((gpu, surface))
}

fn present_on_replacement(window: &Window) -> Result<(), AppInitError> {
    let (gpu, mut surface) = configure(window)?;
    let SurfaceAcquire::Frame(frame) = surface.acquire() else { panic!("no replacement image") };
    let mut encoder = gpu.device().create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: frame.view(),
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::GREEN),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    gpu.queue().submit([encoder.finish()]);
    frame.present();
    gpu.device().poll(wgpu::PollType::wait_indefinitely())?;
    assert!(!gpu.is_lost());
    assert_eq!(gpu.errors(), 0);
    // Normal abandonment on a healthy swapchain must also allow teardown.
    let SurfaceAcquire::Frame(frame) = surface.acquire() else { panic!("no second image") };
    drop(frame);
    drop(surface);
    assert_eq!(gpu.errors(), 0);
    Ok(())
}

fn main() -> ExitCode {
    if !std::env::args().any(|argument| argument == "--ignored") {
        eprintln!("surface_loss needs a display and GPU. Run with --ignored.");
        return ExitCode::SUCCESS;
    }
    sapphire_platform::run::<SurfaceLoss>()
}
