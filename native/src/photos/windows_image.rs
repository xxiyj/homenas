//! Optional Windows HEIF codecs; pixels stay local and within the image budget.
use anyhow::{Context, Result, bail};
use std::{os::windows::ffi::OsStrExt, path::Path};
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    },
    core::PCWSTR,
};
struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}
pub fn decode(path: &Path) -> Result<image::DynamicImage> {
    // Each worker may already have a COM apartment. Only uninitialize our own.
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if initialized.is_err() && initialized.0 != 0x80010106u32 as i32 {
        initialized.ok()?;
    }
    let _apartment = Apartment(initialized.is_ok());
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // Interface lifetimes and output buffers remain on this thread. WIC checks
    // the requested pixel layout; we bound dimensions before allocating pixels.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .context(
                "主机无法解码此图片，请安装 Windows HEIF 图像扩展及所需视频编解码器；仍可下载原图",
            )?;
        let frame = decoder.GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        let bytes = u64::from(width) * u64::from(height) * 4;
        if width == 0 || height == 0 || bytes > 256 * 1024 * 1024 {
            bail!("图片尺寸超过解码内存限制，仍可下载原图");
        }
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0u8; bytes as usize];
        converter.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
        Ok(image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(width, height, pixels).context("图片像素无效")?,
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_decoder_reads_unicode_path_pixels_and_rejects_invalid_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("测试 图片.png");
        image::RgbaImage::from_pixel(8, 6, image::Rgba([30, 60, 90, 255])).save(&file)?;
        let img = decode(&file)?.into_rgba8();
        assert_eq!(img.dimensions(), (8, 6));
        assert_eq!(img.get_pixel(0, 0).0, [30, 60, 90, 255]);
        std::fs::write(&file, b"invalid")?;
        assert!(decode(&file).is_err());
        Ok(())
    }
}
