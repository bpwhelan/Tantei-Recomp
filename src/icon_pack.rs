use image::{ImageFormat, Rgba, RgbaImage, imageops::FilterType};
use std::io::Cursor;

pub const RT_ICON: u16 = 3;
pub const RT_GROUP_ICON: u16 = 14;
pub const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

pub struct IconResources {
    pub group_dir: Vec<u8>,
    pub images: Vec<(u16, Vec<u8>)>,
}

pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .map(|img| img.into_rgba8())
        .map_err(|e| format!("Failed to decode PNG icon: {e}"))
}

/// Premultiplied-alpha Lanczos downscale to avoid dark edge fringes on transparent icons.
pub fn resize_premul(src: &RgbaImage, size: u32) -> RgbaImage {
    if src.width() == size && src.height() == size {
        return src.clone();
    }
    let mut premul = RgbaImage::new(src.width(), src.height());
    for (x, y, p) in src.enumerate_pixels() {
        let a = p[3] as f32 / 255.0;
        premul.put_pixel(
            x,
            y,
            Rgba([
                (p[0] as f32 * a).round() as u8,
                (p[1] as f32 * a).round() as u8,
                (p[2] as f32 * a).round() as u8,
                p[3],
            ]),
        );
    }
    let resized = image::imageops::resize(&premul, size, size, FilterType::Lanczos3);
    let mut out = RgbaImage::new(size, size);
    for (x, y, p) in resized.enumerate_pixels() {
        let a = p[3];
        if a == 0 {
            out.put_pixel(x, y, Rgba([0, 0, 0, 0]));
        } else {
            let inv = 255.0 / a as f32;
            out.put_pixel(
                x,
                y,
                Rgba([
                    (p[0] as f32 * inv).round().min(255.0) as u8,
                    (p[1] as f32 * inv).round().min(255.0) as u8,
                    (p[2] as f32 * inv).round().min(255.0) as u8,
                    a,
                ]),
            );
        }
    }
    out
}

fn encode_dib_32(img: &RgbaImage) -> Vec<u8> {
    let w = img.width();
    let h = img.height();
    let xor_size = (w * h * 4) as usize;
    let and_stride = (w.div_ceil(32) * 4) as usize;
    let and_size = and_stride * h as usize;
    let mut buf = Vec::with_capacity(40 + xor_size + and_size);

    // BITMAPINFOHEADER (40 bytes); biHeight is doubled to account for XOR + AND masks.
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(w as i32).to_le_bytes());
    buf.extend_from_slice(&((h * 2) as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    buf.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    buf.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    buf.extend_from_slice(&((xor_size + and_size) as u32).to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA XOR bitmap
    for y in (0..h).rev() {
        for x in 0..w {
            let Rgba([r, g, b, a]) = *img.get_pixel(x, y);
            if a == 0 {
                buf.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                buf.extend_from_slice(&[b, g, r, a]);
            }
        }
    }

    // Bottom-up 1bpp AND mask (1 = transparent, 0 = opaque)
    for y in (0..h).rev() {
        let mut row = vec![0u8; and_stride];
        for x in 0..w {
            if img.get_pixel(x, y)[3] < 16 {
                row[(x / 8) as usize] |= 0x80 >> (x & 7);
            }
        }
        buf.extend_from_slice(&row);
    }
    buf
}

fn encode_png_frame(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .map_err(|e| format!("Failed to encode PNG icon frame: {e}"))?;
    Ok(cursor.into_inner())
}

pub fn build_icon_resources(png_bytes: &[u8]) -> Result<IconResources, String> {
    let master = decode_png(png_bytes)?;
    let mut group_dir = Vec::with_capacity(6 + ICON_SIZES.len() * 14);
    group_dir.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    group_dir.extend_from_slice(&1u16.to_le_bytes()); // idType = ICON
    group_dir.extend_from_slice(&(ICON_SIZES.len() as u16).to_le_bytes());

    let mut images = Vec::with_capacity(ICON_SIZES.len());
    for (idx, &size) in ICON_SIZES.iter().enumerate() {
        let id = (idx + 1) as u16;
        let frame = resize_premul(&master, size);
        let payload = if size >= 128 {
            encode_png_frame(&frame)?
        } else {
            encode_dib_32(&frame)
        };
        let dim = if size >= 256 { 0u8 } else { size as u8 };
        group_dir.push(dim); // bWidth
        group_dir.push(dim); // bHeight
        group_dir.push(0); // bColorCount
        group_dir.push(0); // bReserved
        group_dir.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        group_dir.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        group_dir.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        group_dir.extend_from_slice(&id.to_le_bytes()); // nID
        images.push((id, payload));
    }

    Ok(IconResources { group_dir, images })
}

#[allow(dead_code)]
pub fn build_win32_res(res: &IconResources) -> Vec<u8> {
    let mut out = Vec::new();
    // 32-bit Windows .res header sentinel
    out.extend_from_slice(&0u32.to_le_bytes()); // DataSize = 0
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize = 32
    out.extend_from_slice(&[0xFF, 0xFF, 0x00, 0x00]); // Type = 0
    out.extend_from_slice(&[0xFF, 0xFF, 0x00, 0x00]); // Name = 0
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&0u16.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&0u16.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics

    let push_entry = |buf: &mut Vec<u8>, type_id: u16, name_id: u16, data: &[u8]| {
        buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        buf.extend_from_slice(&32u32.to_le_bytes());
        buf.extend_from_slice(&[0xFF, 0xFF]);
        buf.extend_from_slice(&type_id.to_le_bytes());
        buf.extend_from_slice(&[0xFF, 0xFF]);
        buf.extend_from_slice(&name_id.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
        buf.extend_from_slice(&0x1030u16.to_le_bytes()); // MOVEABLE | PURE | DISCARDABLE
        buf.extend_from_slice(&0u16.to_le_bytes()); // LanguageId (neutral)
        buf.extend_from_slice(&0u32.to_le_bytes()); // Version
        buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
        buf.extend_from_slice(data);
        while !buf.len().is_multiple_of(4) {
            buf.push(0);
        }
    };

    for (id, payload) in &res.images {
        push_entry(&mut out, RT_ICON, *id, payload);
    }
    push_entry(&mut out, RT_GROUP_ICON, 1, &res.group_dir);
    out
}
