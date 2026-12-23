//! Pictures: one that grows when it is written anew, and one of a telephone.

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    let typed = [&kind[..], data].concat();
    let mut crc = flate2::Crc::new();
    crc.update(&typed);
    out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
    out.extend_from_slice(&typed);
    out.extend_from_slice(&crc.sum().to_be_bytes());
}

/// A picture of 256 colours at random, one byte each: written anew it has three.
pub fn palette_png(side: u32) -> Vec<u8> {
    use std::io::Write;
    let mut seed = 1_u32;
    let mut any = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        u8::try_from(seed >> 24).expect("a byte")
    };
    let colours: Vec<u8> = (0..768).map(|_| any()).collect();
    let mut rows = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    for _ in 0..side {
        let row: Vec<u8> = (0..side).map(|_| any()).collect();
        rows.write_all(&[0]).expect("written");
        rows.write_all(&row).expect("written");
    }
    let mut out = b"\x89PNG\r\n\x1A\n".to_vec();
    let mut header = [side.to_be_bytes(), side.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 3, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"PLTE", &colours);
    chunk(&mut out, b"IDAT", &rows.finish().expect("packed"));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// 8 × 4 pixels, held on its side, that say where, with what and what about: `phone_picture` of
/// `corlith-media`'s tests.
pub const PHONE: &[u8] = include_bytes!("../../../corlith-media/tests/fixtures/phone.jpg");

/// What it says beside the picture.
pub const SAID: [&str; 4] = ["PhoneCam", "XmpPlace", "IptcPlace", "SaidPlace"];
