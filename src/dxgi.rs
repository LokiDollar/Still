//! FFmpeg numbers outputs within a D3D11 adapter. GDI display order is unrelated.
use anyhow::{Context, Result, ensure};
use std::process::Command;
use windows::Win32::Graphics::Dxgi::{Common::*, CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput};

const NVIDIA: u32 = 0x10de;
const AMD: u32 = 0x1002;

fn encoder_vendor(encoder: &str) -> Option<u32> {
    if encoder.ends_with("_nvenc") {
        Some(NVIDIA)
    } else if encoder.ends_with("_amf") {
        Some(AMD)
    } else {
        None
    }
}

fn bind(cmd: &mut Command, adapter: u32) {
    cmd.args([
        "-init_hw_device",
        &format!("d3d11va=still:{adapter}"),
        "-filter_hw_device",
        "still",
    ]);
}

// WGC can deliver a window or monitor to a device on another GPU. Create
// that device on the encoder GPU, even when Windows defaults to the iGPU.
pub fn bind_graphics_capture(cmd: &mut Command, encoder: &str) {
    let Some(vendor) = encoder_vendor(encoder) else {
        return;
    };
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return;
        };
        for index in 0.. {
            let Ok(adapter) = factory.EnumAdapters(index) else {
                break;
            };
            if adapter.GetDesc().is_ok_and(|desc| desc.VendorId == vendor) {
                bind(cmd, index);
                break;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Output {
    adapter: u32,
    index: u32,
    vendor: u32,
    monitor: usize,
    rotation: DXGI_MODE_ROTATION,
}

pub struct Duplication {
    factory: IDXGIFactory1,
    output: IDXGIOutput,
    selected: Output,
}

impl Duplication {
    pub fn open(monitor: usize) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().context("Cannot open DXGI.")?;
            for adapter_index in 0.. {
                let Ok(adapter) = factory.EnumAdapters(adapter_index) else {
                    break;
                };
                for index in 0.. {
                    let Ok(output) = adapter.EnumOutputs(index) else {
                        break;
                    };
                    let Ok(desc) = output.GetDesc() else { continue };
                    if desc.AttachedToDesktop.as_bool() && desc.Monitor.0 as usize == monitor {
                        let selected = Output {
                            adapter: adapter_index,
                            index,
                            vendor: adapter.GetDesc()?.VendorId,
                            monitor,
                            rotation: desc.Rotation,
                        };
                        return Ok(Self {
                            factory,
                            output,
                            selected,
                        });
                    }
                }
            }
        }
        anyhow::bail!("Desktop duplication is unavailable on the selected display.")
    }

    pub fn monitor(&self) -> usize {
        self.selected.monitor
    }

    pub fn validate(&self) -> Result<()> {
        // Stop before saving a fragment if Windows reassigned the output.
        unsafe {
            ensure!(
                self.factory.IsCurrent().as_bool()
                    && self.output.GetDesc().is_ok_and(|desc| {
                        desc.AttachedToDesktop.as_bool()
                            && desc.Monitor.0 as usize == self.monitor()
                            && desc.Rotation == self.selected.rotation
                    }),
                "Display configuration changed. Select the source again."
            );
        }
        Ok(())
    }

    pub fn graph(
        &self,
        cmd: &mut Command,
        fps: u32,
        cursor: bool,
        resize: Option<(u32, u32)>,
        encoder: &str,
    ) -> String {
        bind(cmd, self.selected.adapter);
        self.selected.graph(fps, cursor, resize, encoder)
    }
}

impl Output {
    fn graph(self, fps: u32, cursor: bool, resize: Option<(u32, u32)>, encoder: &str) -> String {
        let mut graph = format!(
            "ddagrab=output_idx={}:draw_mouse={}:framerate={fps}:output_fmt=bgra",
            self.index, cursor as u8
        );
        // DXGI returns the unrotated texture, even on portrait displays.
        let transform = match self.rotation {
            DXGI_MODE_ROTATION_ROTATE90 => ",transpose=clock",
            DXGI_MODE_ROTATION_ROTATE180 => ",hflip,vflip",
            DXGI_MODE_ROTATION_ROTATE270 => ",transpose=cclock",
            _ => "",
        };
        if transform.is_empty() && encoder_vendor(encoder) == Some(self.vendor) {
            if let Some((w, h)) = resize {
                graph.push_str(&format!(",scale_d3d11=width={w}:height={h}:format=nv12"));
            }
        } else {
            graph.push_str(",hwdownload,format=bgra");
            graph.push_str(transform);
            if let Some((w, h)) = resize {
                graph.push_str(&format!(",scale={w}:{h}"));
            }
            graph.push_str(pixel_format(encoder));
        }
        graph
    }
}

fn pixel_format(encoder: &str) -> &'static str {
    if encoder.ends_with("_qsv") {
        ",format=nv12"
    } else {
        ",format=yuv420p"
    }
}

pub fn graphics_capture(mut graph: String, encoder: &str) -> String {
    if encoder_vendor(encoder).is_none() {
        graph.push_str(",hwdownload,format=bgra");
        graph.push_str(pixel_format(encoder));
    }
    graph
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secondary() -> Output {
        Output {
            adapter: 1,
            index: 2,
            vendor: NVIDIA,
            monitor: 0x12345,
            rotation: DXGI_MODE_ROTATION_IDENTITY,
        }
    }

    #[test]
    fn duplication_selects_adapter_and_local_output_independently() {
        let output = secondary();
        let mut cmd = Command::new("ffmpeg");
        bind(&mut cmd, output.adapter);
        assert!(cmd.get_args().any(|arg| arg == "d3d11va=still:1"));
        let native = output.graph(60, true, None, "h264_nvenc");
        assert_eq!(
            native,
            "ddagrab=output_idx=2:draw_mouse=1:framerate=60:output_fmt=bgra"
        );
        let scaled = output.graph(60, false, Some((1280, 720)), "h264_nvenc");
        assert!(scaled.ends_with(",scale_d3d11=width=1280:height=720:format=nv12"));
        let cpu = output.graph(60, false, Some((1280, 720)), "libx264");
        assert!(cpu.ends_with(",hwdownload,format=bgra,scale=1280:720,format=yuv420p"));
        let intel = Output {
            vendor: 0x8086,
            ..output
        };
        assert!(
            intel
                .graph(60, false, None, "h264_nvenc")
                .contains("hwdownload")
        );
    }

    #[test]
    fn duplication_restores_orientation_before_scaling() {
        for (rotation, filter) in [
            (DXGI_MODE_ROTATION_ROTATE90, "transpose=clock"),
            (DXGI_MODE_ROTATION_ROTATE180, "hflip,vflip"),
            (DXGI_MODE_ROTATION_ROTATE270, "transpose=cclock"),
        ] {
            let output = Output {
                rotation,
                ..secondary()
            };
            let graph = output.graph(60, true, Some((720, 1280)), "h264_nvenc");
            assert!(graph.ends_with(&format!(
                ",hwdownload,format=bgra,{filter},scale=720:1280,format=yuv420p"
            )));
        }
    }
}
