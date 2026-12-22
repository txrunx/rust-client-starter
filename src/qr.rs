//! QR codes as pictures: SVG for print, PNG for everything else.

use crate::error::{AppError, Result};
use qrcodegen::{QrCode, QrCodeEcc};

/// Empty squares around the code. Scanners need them.
const EDGE: i32 = 4;
const PNG_SQUARE: usize = 24;

/// Medium correction: the code still works with some dirt or a scratch.
fn code(text: &str) -> Result<QrCode> {
    QrCode::encode_text(text, QrCodeEcc::Medium).map_err(AppError::internal)
}

pub fn svg(text: &str) -> Result<String> {
    let code = code(text)?;
    let size = code.size() + 2 * EDGE;
    let mut dark = String::new();
    for y in 0..code.size() {
        for x in (0..code.size()).filter(|x| code.get_module(*x, y)) {
            dark += &format!("M{},{}h1v1h-1z", x + EDGE, y + EDGE);
        }
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\">\
         <path fill=\"#fff\" d=\"M0,0h{size}v{size}H0z\"/><path d=\"{dark}\"/></svg>"
    ))
}

pub fn png(text: &str) -> Result<Vec<u8>> {
    let code = code(text)?;
    let side = (code.size() + 2 * EDGE) as usize * PNG_SQUARE;
    let at = |pixel: usize| (pixel / PNG_SQUARE) as i32 - EDGE;
    // One bit per pixel, 1 is white. Rows start on a full byte.
    let mut rows = vec![0xff_u8; side.div_ceil(8) * side];
    for y in 0..side {
        for x in (0..side).filter(|x| code.get_module(at(*x), at(y))) {
            rows[y * side.div_ceil(8) + x / 8] &= !(0x80 >> (x % 8));
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, side as u32, side as u32);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::One);
    encoder.write_header().and_then(|mut w| w.write_image_data(&rows)).map_err(AppError::internal)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scanner_reads_the_picture() {
        let link = "https://go.example.com/go/summer-menu?qr";
        let picture = png(link).unwrap();
        let mut decoder = png::Decoder::new(std::io::Cursor::new(picture));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let side = reader.next_frame(&mut pixels).unwrap().width as usize;
        let mut image = rqrr::PreparedImage::prepare_from_greyscale(side, side, |x, y| pixels[y * side + x]);
        let found = image.detect_grids();
        assert_eq!(found[0].decode().unwrap().1, link);
    }
}
