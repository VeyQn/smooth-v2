//! Pictures in and out of memory: icons, files, bitmaps.
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Premultiplied BGRA.
#[derive(Clone, PartialEq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}
impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.w, self.h)
    }
}

impl Pixels {
    pub fn rgba(&self) -> Vec<u8> {
        self.bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
    }
    /// Shrink by averaging; used for colour extraction and blurring.
    pub fn shrink(&self, w: u32, h: u32) -> Pixels {
        let (w, h) = (w.clamp(1, self.w.max(1)), h.clamp(1, self.h.max(1)));
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let (y0, y1) = (y * self.h / h, ((y + 1) * self.h / h).max(y * self.h / h + 1));
            for x in 0..w {
                let (x0, x1) = (x * self.w / w, ((x + 1) * self.w / w).max(x * self.w / w + 1));
                let mut s = [0u32; 4];
                for yy in y0..y1 {
                    for p in self.bgra[((yy * self.w + x0) * 4) as usize..((yy * self.w + x1) * 4) as usize].as_chunks::<4>().0 {
                        for i in 0..4 {
                            s[i] += p[i] as u32;
                        }
                    }
                }
                let n = (y1 - y0) * (x1 - x0);
                out.extend(s.map(|v| (v / n) as u8));
            }
        }
        Pixels { w, h, bgra: out }
    }
    /// Three box passes: close to a Gaussian and fast.
    pub fn blur(&mut self, radius: usize) {
        let (w, h) = (self.w as usize, self.h as usize);
        if w == 0 || h == 0 || radius == 0 {
            return;
        }
        let mut tmp = vec![0u8; self.bgra.len()];
        let pass = |src: &[u8], dst: &mut [u8], n: usize, lines: usize, step: usize, line: usize| {
            for l in 0..lines {
                let at = |i: isize| l * line + (i.clamp(0, n as isize - 1) as usize) * step;
                for c in 0..4 {
                    let r = radius as isize;
                    let mut sum: u32 = (-r..=r).map(|i| src[at(i) + c] as u32).sum();
                    for i in 0..n as isize {
                        dst[at(i) + c] = (sum / (2 * r as u32 + 1)) as u8;
                        sum = sum + src[at(i + r + 1) + c] as u32 - src[at(i - r) + c] as u32;
                    }
                }
            }
        };
        for _ in 0..3 {
            pass(&self.bgra, &mut tmp, w, h, 4, w * 4);
            pass(&tmp, &mut self.bgra, h, w, w * 4, 4);
        }
    }
}

pub(crate) fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}
// A small, compressed clipboard image can describe a huge output surface.
// Apply the same byte limit as for GDI bitmaps before allocating any rows.
fn decoded_length(w: u32, h: u32) -> Option<usize> {
    if w.max(h) > u16::MAX as u32 {
        return None;
    }
    let n = w.checked_mul(h)?.checked_mul(4)?;
    (1..=512 << 20).contains(&n).then_some(n as usize)
}
fn copy_out(f: &IWICImagingFactory, src: &IWICBitmapSource, max: u32) -> Result<Pixels> {
    unsafe {
        let (mut w, mut h) = (0, 0);
        src.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            return Err(E_FAIL.into());
        }
        let mut src = src.clone();
        if max > 0 && w.max(h) > max {
            let k = max as f64 / w.max(h) as f64;
            (w, h) = (((w as f64 * k) as u32).max(1), ((h as f64 * k) as u32).max(1));
            let s = f.CreateBitmapScaler()?;
            s.Initialize(&src, w, h, WICBitmapInterpolationModeFant)?;
            src = s.cast()?;
        }
        let len = decoded_length(w, h).ok_or(Error::from(E_INVALIDARG))?;
        let c = f.CreateFormatConverter()?;
        c.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(len).map_err(|_| Error::from(E_OUTOFMEMORY))?;
        bgra.resize(len, 0);
        c.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        Ok(Pixels { w, h, bgra })
    }
}
/// Decode a picture file, scaled down so that its longer side is at most `max` (0: as it is).
pub fn load(path: &str, max: u32) -> Result<Pixels> {
    unsafe {
        let f = wic()?;
        let d = f.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        // Icon files hold several sizes; take the biggest.
        let mut best: Option<(u32, IWICBitmapFrameDecode)> = None;
        for i in 0..d.GetFrameCount()?.min(16) {
            let fr = d.GetFrame(i)?;
            let (mut w, mut h) = (0, 0);
            fr.GetSize(&mut w, &mut h)?;
            if best.as_ref().is_none_or(|b| w > b.0) {
                best = Some((w, fr));
            }
        }
        let (_, fr) = best.ok_or(Error::from(E_FAIL))?;
        copy_out(&f, &fr.cast()?, max)
    }
}
pub fn decode(bytes: &[u8], max: u32) -> Result<Pixels> {
    unsafe {
        let f = wic()?;
        let s = f.CreateStream()?;
        s.InitializeFromMemory(bytes)?;
        let d = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        copy_out(&f, &d.GetFrame(0)?.cast()?, max)
    }
}
pub fn save_png(path: &std::path::Path, p: &Pixels) -> Result<()> {
    unsafe {
        let f = wic()?;
        let s = f.CreateStream()?;
        s.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
        write_png(&f, &s, p)
    }
}

/// Encode directly into memory so clipboard images can be protected before any disk write.
pub fn png(p: &Pixels) -> Result<Vec<u8>> {
    unsafe {
        let s = StructuredStorage::CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        write_png(&wic()?, &s, p)?;
        let mut stat = STATSTG::default();
        s.Stat(&mut stat, STATFLAG_NONAME)?;
        let size = u32::try_from(stat.cbSize).map_err(|_| Error::from(E_OUTOFMEMORY))?;
        let mut bytes = Vec::<u8>::new();
        bytes.try_reserve_exact(size as usize).map_err(|_| Error::from(E_OUTOFMEMORY))?;
        bytes.resize(size as usize, 0);
        s.Seek(0, STREAM_SEEK_SET, None)?;
        let mut read = 0;
        s.Read(bytes.as_mut_ptr().cast(), size, Some(&mut read)).ok()?;
        if read != size || size == 0 {
            return Err(E_FAIL.into());
        }
        Ok(bytes)
    }
}

fn write_png(f: &IWICImagingFactory, s: &IStream, p: &Pixels) -> Result<()> {
    let stride = p.w.checked_mul(4).ok_or(Error::from(E_INVALIDARG))?;
    if stride == 0 || p.h == 0 || stride.checked_mul(p.h).map(|n| n as usize) != Some(p.bgra.len()) {
        return Err(E_INVALIDARG.into());
    }
    unsafe {
        let bmp = f.CreateBitmapFromMemory(p.w, p.h, &GUID_WICPixelFormat32bppPBGRA, stride, &p.bgra)?;
        let c = f.CreateFormatConverter()?;
        c.Initialize(&bmp, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let e = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        e.Initialize(s, WICBitmapEncoderNoCache)?;
        let mut fr = None;
        e.CreateNewFrame(&mut fr, std::ptr::null_mut())?;
        let fr = fr.ok_or(Error::from(E_FAIL))?;
        fr.Initialize(None)?;
        fr.SetSize(p.w, p.h)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        fr.SetPixelFormat(&mut fmt)?;
        fr.WriteSource(&c, std::ptr::null())?;
        fr.Commit()?;
        e.Commit()
    }
}

/// Pixels of a GDI bitmap. Frees nothing.
pub fn from_hbitmap(b: HBITMAP) -> Option<Pixels> {
    bitmap(b, 512 << 20)
}
fn bitmap(b: HBITMAP, limit: usize) -> Option<Pixels> {
    unsafe {
        let mut m = BITMAP::default();
        if GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut m as *mut _ as _)) == 0 || m.bmWidth <= 0 || m.bmHeight == 0 {
            return None;
        }
        let (w, h) = (m.bmWidth, m.bmHeight.checked_abs()?);
        let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if len > limit {
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(len).ok()?;
        bgra.resize(len, 0u8);
        let dc = GetDC(None);
        if dc.is_invalid() {
            return None;
        }
        let n = GetDIBits(dc, b, 0, h as u32, Some(bgra.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        (n == h).then_some(Pixels { w: w as u32, h: h as u32, bgra })
    }
}
fn color_icon(mut p: Pixels, mask: impl FnOnce() -> Option<Pixels>) -> Option<Pixels> {
    if p.bgra.as_chunks::<4>().0.iter().all(|q| q[3] == 0) {
        // A legacy colour icon uses the monochrome AND mask for transparency.
        let m = mask()?;
        if (m.w, m.h) != (p.w, p.h) {
            return None;
        }
        for (q, m) in p.bgra.as_chunks_mut::<4>().0.iter_mut().zip(m.bgra.as_chunks::<4>().0) {
            q[3] = if m[0] == 0 { 255 } else { 0 };
        }
    }
    // Windows may already return premultiplied pixels. Multiplying them again darkens edges.
    let straight = p.bgra.as_chunks::<4>().0.iter().any(|q| q[3] != 0 && q[..3].iter().any(|&c| c > q[3]));
    for q in p.bgra.as_chunks_mut::<4>().0 {
        if straight || q[3] == 0 {
            let a = q[3] as u32;
            for c in &mut q[..3] {
                *c = (*c as u32 * a / 255) as u8;
            }
        }
    }
    p.bgra.as_chunks::<4>().0.iter().any(|q| q[3] != 0).then_some(p)
}

fn monochrome_icon(mut m: Pixels) -> Option<Pixels> {
    // A monochrome icon stores its AND and XOR masks one above the other. An inverted pixel
    // has no background to invert in an icon cache, so represent it as white.
    if !m.h.is_multiple_of(2) {
        return None;
    }
    let n = m.bgra.len() / 2;
    let (and, xor) = m.bgra.split_at_mut(n);
    for (a, x) in and.as_chunks_mut::<4>().0.iter_mut().zip(xor.as_chunks::<4>().0) {
        *a = if x[0] != 0 {
            [255; 4]
        } else if a[0] == 0 {
            [0, 0, 0, 255]
        } else {
            [0; 4]
        };
    }
    m.h /= 2;
    m.bgra.truncate(n);
    m.bgra.as_chunks::<4>().0.iter().any(|q| q[3] != 0).then_some(m)
}
pub fn from_hicon(icon: HICON) -> Option<Pixels> {
    // Allow a 1024×1024 icon including a double-height mask. Handles can come from any window.
    const LIMIT: usize = 8 << 20;
    unsafe {
        let mut i = ICONINFO::default();
        GetIconInfo(icon, &mut i).ok()?;
        let pixels = if i.hbmColor.is_invalid() {
            bitmap(i.hbmMask, LIMIT).and_then(monochrome_icon)
        } else {
            let pixels = bitmap(i.hbmColor, LIMIT).and_then(|p| color_icon(p, || bitmap(i.hbmMask, LIMIT)));
            let _ = DeleteObject(i.hbmColor.into());
            pixels
        };
        if !i.hbmMask.is_invalid() {
            let _ = DeleteObject(i.hbmMask.into());
        }
        pixels
    }
}
/// Trim transparent margins, so icons from different sources end up the same size.
pub fn trim(p: Pixels) -> Pixels {
    let (w, h) = (p.w as usize, p.h as usize);
    let on = |x: usize, y: usize| p.bgra[(y * w + x) * 4 + 3] > 12;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if on(x, y) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 {
        return p;
    }
    // Keep it square and centred.
    let s = (x1 - x0).max(y1 - y0);
    if s * 100 >= w.max(h) * 92 {
        return p;
    }
    let (cx, cy) = (x0 + x1, y0 + y1);
    let mut out = vec![0u8; s * s * 4];
    for y in 0..s {
        for x in 0..s {
            let (sx, sy) = ((cx + 2 * x) as isize - s as isize, (cy + 2 * y) as isize - s as isize);
            let (sx, sy) = (sx / 2, sy / 2);
            if sx >= 0 && sy >= 0 && (sx as usize) < w && (sy as usize) < h {
                let i = (sy as usize * w + sx as usize) * 4;
                out[(y * s + x) * 4..][..4].copy_from_slice(&p.bgra[i..i + 4]);
            }
        }
    }
    Pixels { w: s as u32, h: s as u32, bgra: out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_size_rejects_overflow_and_excessive_output() {
        assert_eq!(decoded_length(7680, 4320), Some(7680 * 4320 * 4));
        assert_eq!(decoded_length(0, 50), None);
        assert_eq!(decoded_length(u32::MAX, 2), None);
        assert_eq!(decoded_length(65535, 65535), None);
        assert_eq!(decoded_length(16_384, 16_384), None);
    }

    #[test]
    fn in_memory_png_roundtrips_pixels_and_rejects_incomplete_rows() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let mut p = Pixels { w: 2, h: 2, bgra: vec![12, 50, 209, 255, 0, 0, 0, 0, 128, 0, 0, 128, 2, 1, 0, 255] };
        let encoded = png(&p).unwrap();
        assert!(encoded.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(decode(&encoded, 0).unwrap(), p);
        p.bgra.pop();
        assert_eq!(png(&p).unwrap_err().code(), E_INVALIDARG);
        unsafe { CoUninitialize() };
    }

    #[test]
    fn alpha_edges_are_premultiplied_once_and_empty_icons_fall_back() {
        let pixel = |channels: [u8; 4]| Pixels { w: 1, h: 1, bgra: channels.to_vec() };
        let red = pixel([0, 0, 128, 128]);
        assert_eq!(color_icon(pixel([0, 0, 255, 128]), || None), Some(red.clone()));
        assert_eq!(color_icon(red.clone(), || None), Some(red));
        assert_eq!(color_icon(pixel([46, 91, 57, 0]), || Some(pixel([0; 4]))), Some(pixel([46, 91, 57, 255])));
        assert_eq!(color_icon(pixel([0; 4]), || Some(pixel([255; 4]))), None);
    }

    #[test]
    fn a_monochrome_icon_has_an_and_mask_above_an_xor_mask() {
        let m = Pixels { w: 3, h: 2, bgra: [0u8, 0, 255, 0, 255, 0].into_iter().flat_map(|c| [c, c, c, 0]).collect() };
        let p = monochrome_icon(m).unwrap();
        assert_eq!((p.w, p.h), (3, 1));
        assert_eq!(p.bgra, [0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn trimming_keeps_the_drawing() {
        let mut p = Pixels { w: 32, h: 32, bgra: vec![0; 32 * 32 * 4] };
        for y in 12..20 {
            for x in 8..24 {
                p.bgra[(y * 32 + x) * 4 + 3] = 255;
            }
        }
        let t = trim(p);
        assert_eq!((t.w, t.h), (16, 16));
        assert_eq!(t.bgra.as_chunks::<4>().0.iter().filter(|q| q[3] == 255).count(), 8 * 16);
    }
    #[test]
    fn blur_keeps_brightness() {
        let mut p = Pixels { w: 40, h: 20, bgra: vec![100; 40 * 20 * 4] };
        p.blur(6);
        assert!(p.bgra.iter().all(|v| *v == 100));
        assert_eq!(p.shrink(4, 4).bgra, vec![100; 64]);
    }
}
