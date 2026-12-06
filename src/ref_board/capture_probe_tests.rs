//! TEMPORARY diagnostic (black capture investigation). Prints only frame info
//! and pixel statistics; never stores pixels. Run with --run-ignored only.
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::Interface,
};

fn stats(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
) -> String {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        ..desc
    };
    let mut staging = None;
    unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }.unwrap();
    let staging = staging.unwrap();
    unsafe { context.CopyResource(&staging, texture) };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.unwrap();
    let pitch = mapped.RowPitch as usize;
    let data = unsafe {
        std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * desc.Height as usize)
    };
    let mut nonzero = 0u64;
    let mut sum = 0u64;
    let mut alpha_zero = 0u64;
    for y in 0..desc.Height as usize {
        for x in 0..desc.Width as usize {
            let p = &data[y * pitch + x * 4..y * pitch + x * 4 + 4];
            let s = p[0] as u64 + p[1] as u64 + p[2] as u64;
            if s != 0 {
                nonzero += 1;
            }
            if p[3] == 0 {
                alpha_zero += 1;
            }
            sum += s;
        }
    }
    unsafe { context.Unmap(&staging, 0) };
    let total = desc.Width as u64 * desc.Height as u64;
    format!(
        "{}x{} fmt={:?} nonzero_rgb={}/{} mean_rgb={:.1} alpha0={}",
        desc.Width,
        desc.Height,
        desc.Format,
        nonzero,
        total,
        sum as f64 / (total * 3) as f64,
        alpha_zero
    )
}

#[test]
#[ignore = "diagnostic: reads the real desktop"]
fn probe_desktop_duplication_first_frames() {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.unwrap();
    let mut ai = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(ai) } {
        ai += 1;
        let adesc = unsafe { adapter.GetDesc1() }.unwrap();
        let name = String::from_utf16_lossy(&adesc.Description);
        println!("adapter {ai}: {}", name.trim_end_matches('\0'));
        let base: IDXGIAdapter = adapter.cast().unwrap();
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                &base,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .unwrap();
        let (device, context) = (device.unwrap(), context.unwrap());
        let mut oi = 0;
        while let Ok(output) = unsafe { adapter.EnumOutputs(oi) } {
            oi += 1;
            let desc = unsafe { output.GetDesc() }.unwrap();
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            println!(
                "  output {oi}: {:?} rot={:?}",
                desc.DesktopCoordinates, desc.Rotation
            );
            let o1: IDXGIOutput1 = output.cast().unwrap();
            let t_dup = std::time::Instant::now();
            let dup = match unsafe { o1.DuplicateOutput(&device) } {
                Ok(d) => d,
                Err(e) => {
                    println!("    DuplicateOutput failed: {e:?}");
                    continue;
                }
            };
            println!("    DuplicateOutput took {:?}", t_dup.elapsed());
            for attempt in 1..=4 {
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut res = None;
                let t0 = std::time::Instant::now();
                let r = unsafe { dup.AcquireNextFrame(250, &mut info, &mut res) };
                println!("    acquire#{attempt} took {:?}", t0.elapsed());
                match r {
                    Ok(()) => {
                        let tex: ID3D11Texture2D = res.unwrap().cast().unwrap();
                        println!(
                            "    acquire#{attempt}: LastPresentTime={} Accumulated={} {}",
                            info.LastPresentTime,
                            info.AccumulatedFrames,
                            stats(&device, &context, &tex)
                        );
                        unsafe { dup.ReleaseFrame() }.unwrap();
                    }
                    Err(e) => println!("    acquire#{attempt}: error {:?}", e.code()),
                }
            }
        }
    }
}
