//! Print do alerta (T25): a imagem de todos os monitores vira um JPEG dentro dos
//! limites do contrato de evidências (RNF-28): até 1920 px de largura e 2 MB.
//!
//! A captura em si é do Windows (`win_capture`); o que está aqui não depende dele,
//! para poder ser testado em qualquer máquina.

use image::{ImageBuffer, Rgb, codecs::jpeg::JpegEncoder, imageops::FilterType};

use crate::CollectError;

/// Largura máxima da imagem enviada (RNF-28).
pub const MAX_WIDTH: u32 = 1920;
/// Tamanho máximo do arquivo aceito pelo Serviço de Evidências (RNF-28).
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
/// Qualidade pedida pela issue; as seguintes só entram se o arquivo passar de 2 MB.
const QUALITIES: [u8; 5] = [80, 70, 60, 50, 40];

/// Tela capturada: pixels em BGRA, linha por linha, de cima para baixo, como o
/// Windows entrega. Sem `Debug`: é a tela do participante.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// JPEG da tela, reduzido para caber em 1920 px de largura, com a qualidade 80. Se
/// ainda passar de 2 MB, a qualidade cai até caber.
pub fn encode_jpeg(frame: &Frame) -> Result<Vec<u8>, CollectError> {
    let invalid = || CollectError("imagem da tela inválida".into());
    let pixels = usize::try_from(frame.width)
        .ok()
        .zip(usize::try_from(frame.height).ok())
        .and_then(|(width, height)| width.checked_mul(height))
        .filter(|pixels| *pixels > 0)
        .ok_or_else(invalid)?;
    if frame.bgra.len() != pixels.checked_mul(4).ok_or_else(invalid)? {
        return Err(invalid());
    }
    let rgb: Vec<u8> = frame
        .bgra
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0]])
        .collect();
    let mut image: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_raw(frame.width, frame.height, rgb).ok_or_else(invalid)?;
    if frame.width > MAX_WIDTH {
        let height = scaled_height(frame.width, frame.height);
        image = image::imageops::resize(&image, MAX_WIDTH, height, FilterType::Triangle);
    }
    for quality in QUALITIES {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(&image)
            .map_err(|_| CollectError("falha ao gerar o JPEG".into()))?;
        if jpeg.len() <= MAX_BYTES {
            return Ok(jpeg);
        }
    }
    Err(CollectError("o JPEG passou de 2 MB".into()))
}

/// Altura proporcional para a largura de 1920 px, com pelo menos 1 px.
fn scaled_height(width: u32, height: u32) -> u32 {
    let scaled = u64::from(height) * u64::from(MAX_WIDTH) / u64::from(width.max(1));
    u32::try_from(scaled).unwrap_or(u32::MAX).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tela sintética: um degradê com ruído, que comprime mal como uma tela real.
    fn frame(width: u32, height: u32) -> Frame {
        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
        let mut seed: u32 = 0x2545_f491;
        for y in 0..height {
            for x in 0..width {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let noise = (seed & 0x1f) as u8;
                bgra.extend_from_slice(&[
                    (x % 256) as u8 ^ noise,
                    (y % 256) as u8,
                    ((x + y) % 256) as u8,
                    255,
                ]);
            }
        }
        Frame {
            width,
            height,
            bgra,
        }
    }

    fn size(jpeg: &[u8]) -> (u32, u32) {
        let image = image::load_from_memory(jpeg).unwrap();
        (image.width(), image.height())
    }

    #[test]
    fn a_screen_up_to_1920_keeps_its_size_and_is_a_jpeg() {
        let jpeg = encode_jpeg(&frame(1280, 720)).unwrap();
        assert_eq!(&jpeg[..3], &[0xff, 0xd8, 0xff]);
        assert_eq!(size(&jpeg), (1280, 720));
        assert!(jpeg.len() <= MAX_BYTES);
    }

    #[test]
    fn two_monitors_side_by_side_are_reduced_to_1920_wide() {
        let jpeg = encode_jpeg(&frame(3840, 1080)).unwrap();
        assert_eq!(size(&jpeg), (1920, 540));
        assert!(jpeg.len() <= MAX_BYTES);
    }

    #[test]
    fn a_noisy_screen_still_fits_in_2_mb() {
        // Ruído em toda a imagem: na qualidade 80 passaria do limite.
        let mut noisy = frame(1920, 1080);
        let mut seed: u32 = 7;
        for byte in &mut noisy.bgra {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            *byte = (seed >> 16) as u8;
        }
        let jpeg = encode_jpeg(&noisy).unwrap();
        assert!(jpeg.len() <= MAX_BYTES, "{}", jpeg.len());
        assert_eq!(size(&jpeg), (1920, 1080));
    }

    #[test]
    fn a_frame_whose_size_does_not_match_its_pixels_is_refused() {
        let mut broken = frame(10, 10);
        broken.bgra.pop();
        assert!(encode_jpeg(&broken).is_err());
        let empty = Frame {
            width: 0,
            height: 0,
            bgra: Vec::new(),
        };
        assert!(encode_jpeg(&empty).is_err());
    }
}
